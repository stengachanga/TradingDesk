#!/usr/bin/env node
/**
 * Live check of order placement against real broker APIs:
 * T-Invest sandbox and a Finam demo account.
 *
 * Starts quote_feed with a temporary data directory and, per account:
 * gate closed -> enable live -> preview -> place 1 lot -> find it -> cancel -> live off.
 * The buy limit sits at the session's lower price limit, so it should not fill.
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
/** The order must stay at least this far below the best bid. */
const MIN_DISTANCE = 0.02;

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

function failure(step, reply) {
  const body = reply.body ?? {};
  const issues = (body.issues ?? []).map((i) => i.message ?? i.code).join("; ");
  return new Error(`${step}: ${body.code ?? `HTTP ${reply.status}`} ${body.message ?? issues}`.trim());
}

/**
 * Run the order cycle on one account. `api(method, path, body)` resolves to
 * `{ status, body }`. Cleanup always runs: cancel what appeared, then live off.
 */
export async function checkOrderCycle(api, { accountKey, connectionId, demoAccountId, price, log, pause = sleep }) {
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
  const ours = (o) => !known.has(o.orderId) && o.ticker === TICKER && o.side === "buy" && Number(o.price) === Number(price);
  const placedIds = new Set();
  const problems = [];

  try {
    if ((await setLive(false)) === false) {
      const refused = await api("POST", "/api/place", order);
      if (refused.body?.orderId) placedIds.add(refused.body.orderId);
      if (refused.body?.code !== "LiveDisabled") throw failure("заявка при выключенном live не отклонена", refused);
      log("ok", "live выключен: заявка отклонена (LiveDisabled)");
    } else {
      log("skip", "замок live не проверен: в .env стоит TINVEST_SANDBOX_LIVE=1");
    }

    await setLive(true);
    const preview = await api("POST", "/api/preview", order);
    if (preview.status !== 200 || preview.body?.ok !== true) throw failure("preview", preview);
    log("ok", `preview: 1 лот (${preview.body.lot} шт.) ${TICKER} по ${price}, сумма ${preview.body.notional}`);

    const placed = await api("POST", "/api/place", {
      ...order,
      previewAccountKey: preview.body.accountKey,
      previewBrokerId: preview.body.brokerId,
      previewMode: preview.body.mode,
    });
    if (!placed.body?.orderId) throw failure("place", placed);
    const id = placed.body.orderId;
    placedIds.add(id);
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
    const price = env.LIVE_CHECK_PRICE || restingBuyPrice(book);
    const accountsOf = async (brokerId) => {
      const reply = await http("GET", "/api/accounts");
      const items = (reply.body?.items ?? []).filter((a) => a.brokerId === brokerId);
      if (items.length === 0) throw failure("счета", { status: reply.status, body: reply.body?.errors?.[0] ?? reply.body });
      return items;
    };
    const needPrice = () => {
      if (!price) throw new Error("нет безопасной цены: стакан пуст (торги закрыты?). Повторите в торговые часы или задайте LIVE_CHECK_PRICE");
      return price;
    };

    if (hasTinvest) {
      await run("T-Invest, песочница", async (log) => {
        const [account] = await accountsOf("tinvest");
        log("ok", `подключение: счёт ${mask(account.accountId)}`);
        if (!book?.bids?.length) throw failure("стакан", { status: 200, body: book?.code ? book : { message: "пуст, торги закрыты?" } });
        log("ok", `стакан ${TICKER}: bid ${book.bids[0].price}, ask ${book.asks?.[0]?.price ?? "—"}`);
        return checkOrderCycle(http, { accountKey: account.accountKey, connectionId: account.connectionId, price: needPrice(), log });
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
        return checkOrderCycle(http, { accountKey: account.accountKey, connectionId: FINAM_CONNECTION, demoAccountId: wanted, price: needPrice(), log });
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
