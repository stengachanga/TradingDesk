#!/usr/bin/env node
/**
 * Live check of order placement against real broker APIs:
 * T-Invest sandbox and a Finam demo account.
 *
 * Starts quote_feed with a temporary data directory and, per account:
 * gate closed -> enable live -> preview -> place 1 lot -> find it -> cancel -> live off.
 * The buy limit sits at the session's lower price limit, or 2% below Finam's best
 * bid when only Finam is configured, so it should not fill. If Finam rejects the
 * price and names a minimum, the script retries once at that minimum when it
 * stays at least 1% below the bid.
 *
 * Finam demo and real accounts share one API, and its documentation gives no
 * demo marker. Orders are therefore sent only to FINAM_DEMO_ACCOUNT_ID, which
 * the owner copies from the token page.
 */
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const FEED = "http://127.0.0.1:3921";
const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const FINAM_CONNECTION = "finam-live-check";
const TICKER = "SBER";
const VENUE = "MOEX";
/** An automatic price must stay at least this far below the best bid. */
const MIN_DISTANCE = 0.02;
/** A price the broker itself named as its minimum may be this close to the bid. */
const BROKER_MIN_DISTANCE = 0.01;

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const mask = (id) => `…${String(id).slice(-4)}`;

export function parseEnvFile(text) {
  const out = {};
  for (const line of text.split(/\r?\n/)) {
    const match = /^\s*([A-Z][A-Z0-9_]*)=(.*)$/.exec(line);
    if (match) out[match[1]] = match[2].trim().replace(/^(['"])(.*)\1$/, "$2");
  }
  return out;
}

/** Lower session limit, or null when the book cannot prove it is far from the market. */
export function restingBuyPrice(book) {
  const low = Number(book?.limitDown);
  const bid = Number(book?.bids?.[0]?.price);
  if (!(low > 0) || !(bid > 0) || low > bid * (1 - MIN_DISTANCE)) return null;
  return book.limitDown;
}

/**
 * A buy `share` below the best bid, rounded down to whole kopecks; null without a bid.
 * An automatic price is refused when kopecks would leave it closer than `MIN_DISTANCE`.
 */
export function priceBelowBid(book, share) {
  const bid = Number(book?.bids?.[0]?.price);
  if (!(bid > 0)) return null;
  const price = (Math.floor(bid * (1 - share) * 100 + 1e-6) / 100).toFixed(2);
  return Number(price) <= bid * (1 - MIN_DISTANCE) ? price : null;
}

/** Finam sends decimals as `{ value: "274.53" }`; a plain string is accepted too. */
function finamDecimal(value) {
  const raw = value && typeof value === "object" ? value.value : value;
  return raw == null || raw === "" ? null : String(raw);
}

/** Text of a rejection: the envelope message, the broker's own text, and preview issues. */
export function rejectionText(body) {
  return [body?.message, body?.details?.brokerMessage, issuesText(body)].filter(Boolean).join(" ");
}

/** Lowest buy price named in a broker rejection such as «цена должна быть не меньше 269.12». */
export function brokerMinimumPrice(message) {
  return /не меньше\s+(\d+(?:[.,]\d+)?)/.exec(message ?? "")?.[1].replace(",", ".") ?? null;
}

/** Map Finam order-book rows to bids and asks. */
export function finamBookFromRows(rows) {
  const side = (field) =>
    rows
      .map((row) => ({ price: finamDecimal(row?.price), size: Number(finamDecimal(row?.[field])) }))
      .filter((row) => row.size > 0 && Number(row.price) > 0)
      .map((row) => ({ price: row.price }));
  return {
    bids: side("buy_size").sort((a, b) => Number(b.price) - Number(a.price)),
    asks: side("sell_size").sort((a, b) => Number(a.price) - Number(b.price)),
  };
}

/** Finam's own book, read straight from its API; used when there is no T-Invest token. */
async function finamBook(secret, base) {
  const finam = base.replace(/\/+$/, "");
  const json = (response) => response.json().catch(() => null);
  const session = await fetch(`${finam}/v1/sessions`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ secret, source_app_id: "deskterminal.TradingDesk" }),
    signal: AbortSignal.timeout(20_000),
  });
  const jwt = (await json(session))?.token;
  if (!session.ok || !jwt) throw new Error(`Финам не открыл сессию (HTTP ${session.status})`);
  const reply = await fetch(`${finam}/v1/instruments/SBER@MISX/orderbook`, {
    headers: { authorization: `Bearer ${jwt}` },
    signal: AbortSignal.timeout(20_000),
  });
  const rows = (await json(reply))?.orderbook?.rows;
  if (!reply.ok || !Array.isArray(rows)) throw new Error(`Финам не отдал стакан (HTTP ${reply.status})`);
  return finamBookFromRows(rows);
}

function issuesText(body) {
  return (body?.issues ?? []).map((i) => i.message ?? i.code).join("; ");
}

/** A broker minimum may be retried only when the bid is known and the price stays at least 1% below it. */
function minimumFitsBid(minimum, book) {
  const bid = Number(book?.bids?.[0]?.price);
  return bid > 0 && Number(minimum) <= bid * (1 - BROKER_MIN_DISTANCE);
}

function failure(step, reply) {
  const body = reply.body ?? {};
  const issues = issuesText(body);
  return new Error(`${step}: ${body.code ?? `HTTP ${reply.status}`} ${body.message ?? issues}`.trim());
}

/**
 * Run the order cycle on one account. `api(method, path, body)` resolves to
 * `{ status, body }`. Cleanup always runs: cancel what appeared, then live off.
 */
export async function checkOrderCycle(api, { accountKey, connectionId, demoAccountId, price, book, log, pause = sleep }) {
  const list = async () => {
    const reply = await api("GET", `/api/orders?accountKey=${encodeURIComponent(accountKey)}`);
    if (reply.status !== 200 || !Array.isArray(reply.body?.items)) throw failure("список заявок", reply);
    return reply.body.items;
  };
  const setLive = async (liveEnabled) => {
    const reply = await api("POST", "/api/connections/live", { connectionId, liveEnabled, demoAccountId });
    if (reply.status !== 200) throw failure(`live ${liveEnabled ? "вкл" : "выкл"}`, reply);
    return reply.body?.connection?.liveTrading;
  };
  const order = { ticker: TICKER, venue: VENUE, side: "buy", qtyLots: 1, price, accountKey };
  const known = new Set((await list()).map((o) => o.orderId));
  const prices = new Set([Number(price)]);
  const ours = (o) => !known.has(o.orderId) && o.ticker === TICKER && o.side === "buy" && prices.has(Number(o.price));
  const placedIds = new Set();
  const problems = [];

  try {
    const accountLive = await setLive(false);
    if (accountLive === false) {
      const refused = await api("POST", "/api/place", order);
      if (refused.body?.orderId) placedIds.add(refused.body.orderId);
      if (refused.body?.code !== "LiveDisabled") throw failure("заявка при выключенном live не отклонена", refused);
      log("ok", "live выключен: заявка отклонена (LiveDisabled)");
    } else {
      log("skip", "замок live не проверен: live подключения уже включён");
    }

    await setLive(true);
    let preview = await api("POST", "/api/preview", order);
    const minimum = preview.body?.ok === true ? null : brokerMinimumPrice(rejectionText(preview.body));
    if (minimum && !minimumFitsBid(minimum, book)) {
      throw new Error(`минимум брокера ${minimum} слишком близок к рынку или стакан неизвестен, заявка не отправлена`);
    }
    if (minimum) {
      // The session's lower limit can sit below the broker's own band; retry once at its edge.
      log("ok", `брокер отклонил цену ${order.price}: минимум ${minimum}, повтор`);
      order.price = Number(minimum).toFixed(2);
      prices.add(Number(order.price));
      preview = await api("POST", "/api/preview", order);
    }
    if (preview.status !== 200 || preview.body?.ok !== true) throw failure("preview", preview);
    log("ok", `preview: 1 лот (${preview.body.lot} шт.) ${TICKER} по ${order.price}, сумма ${preview.body.notional}`);

    const send = async () => {
      const reply = await api("POST", "/api/place", {
        ...order,
        previewAccountKey: preview.body.accountKey,
        previewBrokerId: preview.body.brokerId,
        previewMode: preview.body.mode,
      });
      if (reply.body?.orderId) placedIds.add(reply.body.orderId);
      return reply;
    };
    let placed = await send();
    const floor = placed.body?.orderId ? null : brokerMinimumPrice(rejectionText(placed.body));
    if (floor && placedIds.size === 0) {
      if (!minimumFitsBid(floor, book)) {
        throw new Error(`минимум брокера ${floor} слишком близок к рынку или стакан неизвестен, повтор не отправлен`);
      }
      log("ok", `брокер отклонил цену ${order.price}: минимум ${floor}, повтор`);
      order.price = Number(floor).toFixed(2);
      prices.add(Number(order.price));
      preview = await api("POST", "/api/preview", order);
      if (preview.status !== 200 || preview.body?.ok !== true) throw failure("preview", preview);
      placed = await send();
    }
    if (!placed.body?.orderId) throw failure("place", placed);
    const id = placed.body.orderId;
    log("ok", `place: заявка принята, статус ${placed.body.status}`);

    let row;
    for (let i = 0; i < 5 && !row; i += 1) {
      if (i > 0) await pause(1000);
      row = (await list()).find((o) => o.orderId === id);
    }
    if (!row) throw new Error("выставленной заявки нет в списке");
    if (row.filledQtyLots > 0) throw new Error(`заявка исполнена: ${row.filledQtyLots} лот, проверьте позицию`);
    log("ok", `в блоттере: статус ${row.status}, снимаемая: ${row.cancellable ? "да" : "нет"}`);

    const cancelled = await api("POST", "/api/cancel", { orderId: id, accountKey });
    if (cancelled.body?.ok !== true) throw failure("cancel", cancelled);
    let active = true;
    for (let i = 0; i < 5 && active; i += 1) {
      if (i > 0) await pause(1000);
      active = (await list()).some((o) => o.orderId === id && o.cancellable);
    }
    if (active) throw new Error("заявка осталась активной после снятия");
    log("ok", "cancel: заявка снята");
  } catch (err) {
    problems.push(err.message);
  }

  // A timed-out place may still have reached the broker, so match by order terms too.
  try {
    for (const row of (await list()).filter((o) => o.cancellable && (placedIds.has(o.orderId) || ours(o)))) {
      const reply = await api("POST", "/api/cancel", { orderId: row.orderId, accountKey });
      if (reply.body?.ok === true) log("ok", "уборка: оставшаяся заявка снята");
      else problems.push(`ОСТАЛАСЬ АКТИВНАЯ ЗАЯВКА ${row.orderId}: снимите её вручную`);
    }
  } catch (err) {
    problems.push(`не удалось проверить, остались ли заявки (${err.message}): проверьте вручную`);
  }
  await setLive(false).catch((err) => problems.push(err.message));
  for (const problem of problems) log("fail", problem);
  return problems.length === 0;
}

async function http(method, route, body) {
  const response = await fetch(FEED + route, {
    method,
    signal: AbortSignal.timeout(40_000),
    ...(body ? { headers: { "content-type": "application/json" }, body: JSON.stringify(body) } : {}),
  });
  return { status: response.status, body: await response.json().catch(() => null) };
}

async function startFeed(env) {
  if (await fetch(`${FEED}/api/status`).then(() => true, () => false)) {
    throw new Error("порт 3921 занят: остановите запущенный quote_feed");
  }
  const args = ["build", "-q", "-p", "desk-adapter-tinvest", "--example", "quote_feed", "--locked"];
  const build = spawn("cargo", args, { cwd: ROOT, stdio: "inherit" });
  const code = await new Promise((resolve, reject) => build.on("error", reject).on("exit", resolve));
  if (code !== 0) throw new Error("quote_feed не собрался");
  const target = process.env.CARGO_TARGET_DIR ?? path.join(ROOT, "target");
  const binary = path.join(target, "debug", "examples", process.platform === "win32" ? "quote_feed.exe" : "quote_feed");
  const feed = spawn(binary, { cwd: ROOT, env, stdio: "ignore" });
  for (let i = 0; i < 50; i += 1) {
    if (await fetch(`${FEED}/api/status`).then((r) => r.ok, () => false)) return feed;
    await sleep(200);
  }
  feed.kill();
  throw new Error("quote_feed не ответил на 127.0.0.1:3921");
}

async function main() {
  const envFile = path.join(ROOT, ".env");
  const env = { ...(existsSync(envFile) ? parseEnvFile(readFileSync(envFile, "utf8")) : {}), ...process.env };
  const hasTinvest = Boolean(env.TINVEST_SANDBOX_TOKEN);
  const hasFinam = Boolean(env.FINAM_API_TOKEN);
  if (!hasTinvest && !hasFinam) {
    throw new Error("нет токенов: задайте TINVEST_SANDBOX_TOKEN и/или FINAM_API_TOKEN в окружении или .env");
  }
  const dataDir = mkdtempSync(path.join(tmpdir(), "desk-live-check-"));
  const results = [];
  const run = async (name, check) => {
    console.log(`\n${name}`);
    const log = (kind, text) => console.log(`  ${{ ok: "OK  ", skip: "ПРОПУСК", fail: "ОШИБКА" }[kind]} ${text}`);
    const verdict = await check(log).catch((err) => (log("fail", err.message), false));
    results.push([name, verdict]);
  };
  let feed;
  try {
    feed = await startFeed({ ...env, DESK_DATA_DIR: dataDir });
    const book = hasTinvest
      ? (await http("GET", `/api/orderbook?ticker=${TICKER}&venue=${VENUE}&depth=10`)).body
      : null;
    let price = env.LIVE_CHECK_PRICE || restingBuyPrice(book);
    const accountsOf = async (brokerId) => {
      const reply = await http("GET", "/api/accounts");
      const items = (reply.body?.items ?? []).filter((a) => a.brokerId === brokerId);
      if (items.length === 0) throw failure("счета", { status: reply.status, body: reply.body?.errors?.[0] ?? reply.body });
      return items;
    };
    const needPrice = () => {
      if (!price) throw new Error("нет безопасной цены: стакан пуст или цена у рынка (торги закрыты?). Повторите в торговые часы или задайте LIVE_CHECK_PRICE");
      return price;
    };

    if (hasTinvest) {
      await run("T-Invest, песочница", async (log) => {
        const [account] = await accountsOf("tinvest");
        log("ok", `подключение: счёт ${mask(account.accountId)}`);
        if (!book?.bids?.length) throw failure("стакан", { status: 200, body: book?.code ? book : { message: "пуст, торги закрыты?" } });
        log("ok", `стакан ${TICKER}: bid ${book.bids[0].price}, ask ${book.asks?.[0]?.price ?? "—"}`);
        return checkOrderCycle(http, { accountKey: account.accountKey, connectionId: account.connectionId, price: needPrice(), book, log });
      });
    }
    if (hasFinam) {
      await run("Финам, демо-счёт", async (log) => {
        const added = await http("POST", "/api/connections", { connectionId: FINAM_CONNECTION, brokerId: "finam", mode: "sandbox" });
        if (added.status !== 200) throw failure("подключение", added);
        const accounts = await accountsOf("finam");
        log("ok", `подключение: счета ${accounts.map((a) => mask(a.accountId)).join(", ")}`);
        const wanted = env.FINAM_DEMO_ACCOUNT_ID;
        if (!wanted) {
          log("skip", "заявки не отправлялись: задайте FINAM_DEMO_ACCOUNT_ID — номер демо-счёта со страницы api.finam.ru/tokens");
          return null;
        }
        const account = accounts.find((a) => a.accountId === wanted);
        if (!account) throw new Error("FINAM_DEMO_ACCOUNT_ID нет среди счетов токена, заявки не отправлялись");
        // Finam's own bid decides whether a named minimum is far enough from the market.
        const finam = await finamBook(env.FINAM_API_TOKEN, env.FINAM_API_BASE_URL || "https://api.finam.ru");
        if (finam.bids.length) log("ok", `стакан Финама ${TICKER}: bid ${finam.bids[0].price}, ask ${finam.asks[0]?.price ?? "—"}`);
        if (!hasTinvest && !env.LIVE_CHECK_PRICE) {
          // Without T-Invest the session limits are unknown; a buy 2% under Finam's bid rests too.
          if (!finam.bids.length) throw new Error("стакан Финама пуст (торги закрыты?): заявка не отправлена");
          price = priceBelowBid(finam, MIN_DISTANCE);
        }
        return checkOrderCycle(http, { accountKey: account.accountKey, connectionId: FINAM_CONNECTION, demoAccountId: wanted, price: needPrice(), book: finam, log });
      });
    }
  } finally {
    feed?.kill();
    rmSync(dataDir, { recursive: true, force: true });
  }
  console.log("\nИтог");
  for (const [name, verdict] of results) {
    console.log(`  ${name}: ${verdict === null ? "только чтение" : verdict ? "пройдено" : "НЕ пройдено"}`);
  }
  if (results.some(([, verdict]) => verdict === false)) process.exitCode = 1;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch((err) => {
    console.error(`Проверка не выполнена: ${err.message}`);
    process.exitCode = 1;
  });
}
