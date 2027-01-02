/**
 * P6-2: Headless UI E2E of the W-ticket crypto dry-run (first launch -> market-data notice ->
 * TopBar badges -> preview with live OFF -> live ON -> preview -> place -> blotter -> cancel).
 *
 * Uses zero external npm dependencies: Node built-in HTTP + WebSocket + system Chromium/Chrome CDP.
 * All mock prices are strictly fictitious (100.00 / 100.50) per PR #46 policy.
 */
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const DIST = path.join(ROOT, "ui", "dist");
const CDP_LAUNCH_TIMEOUT_MS = 30_000;
const CDP_CALL_TIMEOUT_MS = 15_000;
const E2E_TIMEOUT_MS = 90_000;

const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".svg": "image/svg+xml",
  ".json": "application/json; charset=utf-8",
  ".png": "image/png",
  ".ico": "image/x-icon",
};

function findBrowser() {
  const candidates = [
    process.env.CHROME_BIN,
    "/usr/bin/google-chrome",
    "/usr/bin/google-chrome-stable",
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  ].filter(Boolean);
  return candidates.find((p) => existsSync(p)) ?? null;
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function withTimeout(promise, ms, label) {
  let timer;
  const timeout = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(`${label} timed out after ${ms}ms`)), ms);
  });
  promise.catch(() => {});
  return Promise.race([promise, timeout]).finally(() => clearTimeout(timer));
}

function drainStream(stream) {
  if (!stream) return;
  stream.on("data", () => {});
  stream.on("error", () => {});
}

function killBrowserProcess(proc) {
  if (!proc?.pid) return;
  try {
    if (process.platform === "win32") {
      spawn("taskkill", ["/pid", String(proc.pid), "/T", "/F"], { stdio: "ignore" });
      return;
    }
    try {
      process.kill(-proc.pid, "SIGKILL");
    } catch {
      proc.kill("SIGKILL");
    }
  } catch {
    try {
      proc.kill("SIGKILL");
    } catch {}
  }
}

async function waitForExit(proc, ms = 2000) {
  if (!proc || proc.exitCode !== null || proc.signalCode !== null) return;
  let timer;
  try {
    await Promise.race([
      new Promise((resolve) => proc.once("exit", resolve)),
      new Promise((resolve) => {
        timer = setTimeout(resolve, ms);
      }),
    ]);
  } finally {
    clearTimeout(timer);
  }
}

function removeTempDir(dir) {
  if (!dir) return;
  try {
    rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 });
  } catch (err) {
    console.error(`UI e2e: failed to remove temp dir ${dir}:`, err);
  }
}

async function closeServer(server) {
  if (!server) return;
  await new Promise((resolve) => {
    const timer = setTimeout(resolve, 2000);
    try {
      server.closeAllConnections?.();
    } catch {}
    server.close(() => {
      clearTimeout(timer);
      resolve();
    });
  });
}

function readDevToolsActivePort(userDataDir) {
  try {
    const raw = readFileSync(path.join(userDataDir, "DevToolsActivePort"), "utf8");
    const [portLine, pathLine] = raw.split(/\r?\n/);
    const port = portLine?.trim();
    const wsPath = pathLine?.trim();
    if (port && /^\d+$/.test(port) && wsPath?.startsWith("/")) {
      return `ws://127.0.0.1:${port}${wsPath}`;
    }
  } catch {}
  return null;
}

function startMockAppServer() {
  const state = {
    liveTrading: false,
    showKraken: false,
    orders: [],
    calls: { preview: 0, place: 0, modifyPreview: 0, modify: 0, cancel: 0 },
    lastPreview: null,
    marketRequests: [],
    holdInstrument: false,
    releaseInstrument: null,
  };
  const accountKey = "tinvest-sandbox-default:tinvest:mock-acc-1";

  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url ?? "/", "http://127.0.0.1");
    const pathname = url.pathname;

    if (pathname.startsWith("/api/")) {
      let bodyText = "";
      for await (const chunk of req) bodyText += chunk;
      const body = bodyText ? JSON.parse(bodyText) : {};

      const sendJson = (code, obj) => {
        const raw = JSON.stringify(obj);
        res.writeHead(code, { "content-type": "application/json; charset=utf-8" });
        res.end(raw);
      };

      if (pathname === "/api/hub/stream" || pathname === "/api/stream") {
        res.writeHead(200, {
          "content-type": "text/event-stream",
          "cache-control": "no-cache",
          connection: "keep-alive",
        });
        const quotes = JSON.stringify({
          connected: true,
          error: null,
          items: [
            { ticker: "SBER", venue: "MOEX", bid: "100.00", ask: "100.50", last: "100.00", asOf: "2027-01-01T00:00:00Z" },
          ],
        });
        res.write(`event: quotes\ndata: ${quotes}\n\n`);
        req.on("close", () => res.end());
        return;
      }

      if (pathname === "/api/status") {
        return sendJson(200, {
          brokerEnv: "sandbox",
          liveTrading: state.liveTrading,
          tokenConfigured: true,
          connected: true,
          product: "Desk Terminal",
        });
      }
      if (pathname === "/api/brokers") {
        return sendJson(200, {
          items: [
            { brokerId: "tinvest", name: "T-Invest", available: true, reason: null },
            { brokerId: "finam", name: "Финам", available: true, reason: null },
            { brokerId: "alor", name: "Алор", available: true, reason: null },
            { brokerId: "transaq", name: "TRANSAQ", available: false, reason: "недоступен на этой ОС" },
            { brokerId: "quik", name: "QUIK", available: false, reason: "адаптер ещё не подключён" },
          ],
        });
      }
      if (state.showKraken) {
        if (pathname === "/api/connections") {
          return sendJson(200, {
            items: [
              { connectionId: "ccxt-kraken", brokerId: "ccxt", mode: "sandbox", label: "Kraken ccxt", isDefault: false,
                tokenConfigured: false, tokenSource: null, liveEnabled: false, liveTrading: false, status: "ok" },
              { connectionId: "ccxt-bin", brokerId: "ccxt", mode: "sandbox", label: "Binance ccxt", isDefault: false,
                tokenConfigured: false, tokenSource: null, liveEnabled: true, liveTrading: true, status: "ok" },
            ],
          });
        }
        if (pathname === "/api/accounts") {
          return sendJson(200, {
            items: [
              { accountId: "KRAKEN", accountKey: "ccxt-kraken:ccxt:KRAKEN", connectionId: "ccxt-kraken", brokerId: "ccxt",
                name: "Kraken (ccxt)", kind: "crypto", status: "active", mode: "sandbox", liveTrading: state.liveTrading,
                testnet: true, sandboxTrading: false },
              { accountId: "BINANCE", accountKey: "ccxt-bin:ccxt:BINANCE", connectionId: "ccxt-bin", brokerId: "ccxt",
                name: "Binance (ccxt)", kind: "crypto", status: "active", mode: "sandbox", liveTrading: true,
                testnet: true, sandboxTrading: true },
            ],
            errors: [],
          });
        }
        if (pathname === "/api/instrument" && url.searchParams.get("accountKey") === "ccxt-kraken:ccxt:KRAKEN") {
          return sendJson(200, {
            ticker: url.searchParams.get("ticker"), venue: "KRAKEN", name: "Demo crypto", kind: "crypto",
            currency: "USDT", lot: 1, priceStep: "0.01", tradingStatus: "trading", apiTradeAvailable: true,
          });
        }
        if (pathname === "/api/instruments/search" && url.searchParams.get("q") === "BTC") {
          return sendJson(200, {
            items: [{ ticker: "BTC/USDT", venue: "KRAKEN", name: "Demo crypto BTC/USDT", kind: "crypto", lot: 1 }],
          });
        }
        if (pathname === "/api/preview" && body.accountKey === "ccxt-kraken:ccxt:KRAKEN") {
          state.calls.preview += 1;
          state.lastPreview = body;
          return sendJson(200, {
            ok: true, dryRun: true, side: body.side ?? "buy", orderType: "limit",
            ticker: "BTC/USDT", venue: "KRAKEN", qty: body.qty, qtyRounded: "0.0015",
            price: body.price, priceRounded: "10000", notional: "15", currency: "USDT",
            estimatedFee: "0.012", feeCurrency: "USDT", checks: [], issues: [],
            accountKey: "ccxt-kraken:ccxt:KRAKEN", brokerId: "ccxt", mode: "sandbox",
            liveTrading: state.liveTrading, testnet: true, sandboxTrading: false,
            placementNote: "Тестовая сеть у этой биржи недоступна — только рыночные данные и dry-run",
          });
        }
      }

      if (pathname === "/api/connections") {
        return sendJson(200, {
          items: [
            {
              connectionId: "ccxt-bin",
              brokerId: "ccxt",
              mode: "sandbox",
              label: "Binance ccxt",
              isDefault: false,
              tokenConfigured: false,
              tokenSource: null,
              liveEnabled: state.liveTrading,
              liveTrading: state.liveTrading,
              status: "ok",
            },
            {
              connectionId: "tinvest-sandbox-default",
              brokerId: "tinvest",
              mode: "sandbox",
              label: "T-Invest sandbox",
              isDefault: true,
              tokenConfigured: true,
              tokenSource: "env",
              liveEnabled: state.liveTrading,
              liveTrading: state.liveTrading,
              status: "ok",
            },
          ],
        });
      }
      if (pathname === "/api/accounts") {
        return sendJson(200, {
          items: [
            {
              accountId: "BINANCE",
              accountKey: "ccxt-bin:ccxt:BINANCE",
              connectionId: "ccxt-bin",
              brokerId: "ccxt",
              name: "Binance (ccxt)",
              kind: "crypto",
              status: "active",
              mode: "sandbox",
              liveTrading: state.liveTrading,
              testnet: true,
              sandboxTrading: true,
            },
            {
              accountId: "mock-acc-1",
              accountKey,
              connectionId: "tinvest-sandbox-default",
              brokerId: "tinvest",
              name: "Mock Sandbox",
              kind: "brokerage",
              status: "active",
              mode: "sandbox",
              liveTrading: state.liveTrading,
            },
          ],
          errors: [],
        });
      }
      if (pathname === "/api/quotes") {
        return sendJson(200, {
          connected: true,
          error: null,
          items: [
            { ticker: "SBER", venue: "MOEX", bid: "100.00", ask: "100.50", last: "100.00", asOf: "2027-01-01T00:00:00Z" },
          ],
        });
      }
      if (["/api/instrument", "/api/candles", "/api/orderbook"].includes(pathname)) {
        state.marketRequests.push({
          path: pathname,
          ticker: url.searchParams.get("ticker"),
          venue: url.searchParams.get("venue"),
          accountKey: url.searchParams.get("accountKey"),
        });
      }
      if (pathname === "/api/instrument" && url.searchParams.get("accountKey") === "ccxt-bin:ccxt:BINANCE") {
        return sendJson(200, {
          ticker: url.searchParams.get("ticker"),
          venue: "BINANCE",
          name: "Demo crypto",
          kind: "crypto",
          currency: "USDT",
          lot: 1,
          priceStep: "0.01",
          tradingStatus: "trading",
          apiTradeAvailable: true,
        });
      }
      if (pathname === "/api/instrument" && state.holdInstrument) {
        await new Promise((resolve) => {
          const previous = state.releaseInstrument;
          state.releaseInstrument = () => { previous?.(); resolve(); };
        });
        return sendJson(404, { isError: true, code: "NotFound", message: "Stale instrument response", retryable: false });
      }
      if (pathname === "/api/instrument") {
        return sendJson(200, {
          ticker: "SBER",
          venue: "MOEX",
          name: "Demo Share",
          kind: "share",
          currency: "RUB",
          lot: 10,
          priceStep: "0.01",
          isin: "RU0000000001",
          tradingStatus: "trading",
          apiTradeAvailable: true,
        });
      }
      if (pathname === "/api/instruments/search" && url.searchParams.get("q") === "BTC") {
        return sendJson(200, {
          items: ["BTC/USDT", "BTC/USD", "BTC/USDC", "BTC/EUR", "BTC/GBP", "BTC/JPY", "BTC/CHF", "BTC/AUD", "AAVE/BTC"].map((ticker) => ({
            ticker,
            venue: "BINANCE",
            name: "Demo crypto " + ticker,
            kind: "crypto",
            lot: 1,
          })),
        });
      }
      if (pathname === "/api/instruments/search") {
        return sendJson(200, {
          items: [
            { ticker: "SBER", venue: "MOEX", name: "Demo Share", kind: "share", currency: "RUB", lot: 10 },
          ],
        });
      }
      if (pathname === "/api/candles") {
        return sendJson(200, {
          items: [
            { time: 1798761600, open: "99.50", high: "101.00", low: "99.00", close: "100.50", volume: 100 },
          ],
        });
      }
      if (pathname === "/api/orderbook") {
        return sendJson(200, {
          ticker: "SBER",
          venue: "MOEX",
          depth: 10,
          bids: [{ price: "100.00", qty: "5" }],
          asks: [{ price: "100.50", qty: "7" }],
        });
      }
      if (pathname === "/api/portfolio") {
        return sendJson(200, {
          accountId: "mock-acc-1",
          accountKey,
          brokerId: "tinvest",
          valuation: "100000.00",
          valuationCurrency: "RUB",
          balances: [{ currency: "RUB", available: "100000.00", blocked: "0.00" }],
          positions: [],
        });
      }
      if (pathname === "/api/orders") {
        return sendJson(200, { accountKey, items: state.orders });
      }
      if (pathname === "/api/preview" && body.accountKey === "ccxt-bin:ccxt:BINANCE") {
        state.calls.preview += 1;
        state.lastPreview = body;
        return sendJson(200, {
          ok: true,
          dryRun: true,
          side: body.side ?? "buy",
          orderType: "limit",
          ticker: "BTC/USDT",
          venue: "BINANCE",
          canonicalKey: "tv:BTC/USDT@BINANCE",
          qty: body.qty ?? "",
          qtyRounded: "0.0015",
          price: body.price ?? "",
          priceRounded: "10000",
          rounded: true,
          notional: "15",
          estimatedFee: "0.012",
          feeRate: "0.0008",
          feeRole: "maker",
          feeCurrency: "USDT",
          amountStep: "0.0001",
          priceStep: "0.01",
          minAmount: "0.0001",
          minCost: "5",
          base: "BTC",
          currency: "USDT",
          lot: 1,
          checks: [
            { code: "QtyFormat", ok: true, message: "Количество 0.00155 — корректное положительное число." },
            { code: "AmountStep", ok: true, message: "Количество 0.00155 округлено вниз до шага 0.0001: 0.0015." },
            { code: "PriceStep", ok: true, message: "Цена 10000.005 округлена вниз до шага 0.01: 10000." },
            { code: "MinCost", ok: true, message: "Сумма не меньше минимальной 5 USDT." },
          ],
          issues: [],
          placementNote: "P6-2: выставление и снятие крипто-заявок выключены (LiveDisabled), включая testnet и mainnet.",
          accountKey: "ccxt-bin:ccxt:BINANCE",
          brokerId: "ccxt",
          mode: "sandbox",
          liveTrading: state.liveTrading,
          testnet: true,
        });
      }
      if (pathname === "/api/preview") {
        state.calls.preview += 1;
        return sendJson(200, {
          ok: true,
          dryRun: true,
          ticker: body.ticker ?? "SBER",
          venue: body.venue ?? "MOEX",
          side: body.side ?? "buy",
          qtyLots: body.qtyLots ?? 1,
          lot: 10,
          price: body.price ?? "100.00",
          priceStep: "0.01",
          notional: "1000.00",
          currency: "RUB",
          accountKey,
          brokerId: "tinvest",
          mode: "sandbox",
          issues: [],
        });
      }
      if (pathname === "/api/place" && body.accountKey === "ccxt-bin:ccxt:BINANCE") {
        state.calls.place += 1;
        state.lastPlace = body;
        if (!state.liveTrading) {
          return sendJson(403, { isError: true, code: "LiveDisabled", message: "Live выключен.", retryable: false });
        }
        const order = {
          orderId: "TN-E2E-1",
          accountId: "BINANCE",
          accountKey: "ccxt-bin:ccxt:BINANCE",
          brokerId: "ccxt",
          testnet: true,
          ticker: body.ticker ?? "BTC/USDT",
          venue: body.venue ?? "BINANCE",
          side: body.side ?? "buy",
          orderType: "limit",
          qty: "0.0015",
          filledQty: "0",
          qtyLots: 0.0015,
          filledQtyLots: 0,
          price: "10000",
          currency: "USDT",
          status: "new",
          cancellable: true,
          createdAt: "2027-01-02T00:00:00Z",
        };
        state.orders.push(order);
        return sendJson(200, {
          dryRun: false,
          testnet: true,
          orderId: order.orderId,
          ticker: order.ticker,
          venue: order.venue,
          side: order.side,
          orderType: "limit",
          qty: order.qty,
          filledQty: order.filledQty,
          price: order.price,
          status: "new",
          accountKey: order.accountKey,
          brokerId: "ccxt",
          mode: "sandbox",
        });
      }
      if (pathname === "/api/cancel" && body.accountKey === "ccxt-bin:ccxt:BINANCE") {
        state.calls.cancel += 1;
        state.lastCancel = body;
        state.orders = state.orders.filter((o) => o.orderId !== body.orderId);
        return sendJson(200, { ok: true, testnet: true, orderId: body.orderId, accountKey: body.accountKey, brokerId: "ccxt" });
      }
      if (pathname === "/api/place") {
        state.calls.place += 1;
        if (!state.liveTrading) {
          return sendJson(200, {
            ok: false,
            dryRun: true,
            issues: [{ code: "LiveDisabled", message: "Live выключен." }],
          });
        }
        const order = {
          orderId: "E2E-ORD-1",
          accountKey,
          brokerId: "tinvest",
          ticker: body.ticker ?? "SBER",
          venue: "MOEX",
          side: body.side ?? "buy",
          orderType: "limit",
          qtyLots: body.qtyLots ?? 1,
          filledQtyLots: 0,
          price: body.price ?? "100.00",
          currency: "RUB",
          status: "new",
          cancellable: true,
          createdAt: "2027-01-01T00:00:00Z",
        };
        state.orders = [order, ...state.orders];
        return sendJson(200, { ok: true, dryRun: false, ...order });
      }
      if (pathname === "/api/orders/modify/preview") {
        state.calls.modifyPreview += 1;
        const qty = Number(body.qtyLots ?? 1);
        const price = Number(body.price ?? 100);
        return sendJson(200, {
          ok: true,
          dryRun: true,
          modifySupported: true,
          orderId: body.orderId,
          notional: (qty * price * 10).toFixed(2),
          issues: [],
          lot: 10,
          priceStep: "0.01",
          currency: "RUB",
          accountKey,
          brokerId: "tinvest",
          mode: "sandbox",
          liveTrading: state.liveTrading,
        });
      }
      if (pathname === "/api/orders/modify") {
        state.calls.modify += 1;
        const newId = "E2E-ORD-2";
        state.orders = state.orders.map((o) =>
          o.orderId === body.orderId
            ? { ...o, orderId: newId, price: String(body.price), qtyLots: Number(body.qtyLots) }
            : o,
        );
        return sendJson(200, {
          ok: true,
          dryRun: false,
          orderId: newId,
          previousOrderId: body.orderId,
          accountKey,
          brokerId: "tinvest",
        });
      }
      if (pathname === "/api/cancel") {
        state.calls.cancel += 1;
        state.orders = state.orders.map((o) =>
          o.orderId === body.orderId ? { ...o, status: "cancelled", cancellable: false } : o,
        );
        return sendJson(200, { ok: true, orderId: body.orderId, status: "cancelled" });
      }
      if (pathname === "/api/robots") return sendJson(200, { items: [] });
      if (pathname === "/api/robots/log") return sendJson(200, { items: [] });
      return sendJson(200, { items: [] });
    }

    // Serve static files from ui/dist
    const rel = pathname === "/" ? "index.html" : pathname.replace(/^\/+/, "");
    let filePath = path.join(DIST, rel);
    if (!existsSync(filePath) || statSync(filePath).isDirectory()) {
      filePath = path.join(DIST, "index.html");
    }
    const ext = path.extname(filePath);
    res.writeHead(200, { "content-type": MIME[ext] ?? "application/octet-stream" });
    res.end(readFileSync(filePath));
  });

  return new Promise((resolve) => {
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address();
      resolve({ server, url: `http://127.0.0.1:${addr.port}`, state });
    });
  });
}

async function waitForCdpEndpoint(proc, userDataDir, timeoutMs) {
  return await new Promise((resolve, reject) => {
    let settled = false;
    let output = "";

    const finish = (err, wsUrl) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      clearInterval(poll);
      proc.stdout?.off("data", onData);
      proc.stderr?.off("data", onData);
      proc.off("exit", onExit);
      proc.off("error", onError);
      drainStream(proc.stdout);
      drainStream(proc.stderr);
      if (err) reject(err);
      else resolve(wsUrl);
    };

    const tryDiscover = () => {
      const fromOutput = /DevTools listening on (ws:\/\/[^\s]+)/.exec(output);
      if (fromOutput) return fromOutput[1];
      return readDevToolsActivePort(userDataDir);
    };

    const onData = (chunk) => {
      output += chunk.toString();
      const wsUrl = tryDiscover();
      if (wsUrl) finish(null, wsUrl);
    };
    const onExit = (code) => finish(new Error(`Chrome exited early (${code}): ${output}`));
    const onError = (err) => finish(err instanceof Error ? err : new Error(String(err)));

    const timer = setTimeout(() => finish(new Error(`Chrome CDP timeout: ${output}`)), timeoutMs);
    const poll = setInterval(() => {
      const wsUrl = tryDiscover();
      if (wsUrl) finish(null, wsUrl);
    }, 50);

    proc.stdout?.on("data", onData);
    proc.stderr?.on("data", onData);
    proc.on("exit", onExit);
    proc.on("error", onError);
    if (proc.exitCode !== null) onExit(proc.exitCode);
    else {
      const already = tryDiscover();
      if (already) finish(null, already);
    }
  });
}

async function closeBrowserSession(session) {
  if (!session || session.closed) return;
  session.closed = true;
  for (const { reject, timer } of session.pending?.values() ?? []) {
    clearTimeout(timer);
    reject(new Error("CDP session closed"));
  }
  session.pending?.clear();
  try {
    session.ws?.close();
  } catch {}
  killBrowserProcess(session.proc);
  await waitForExit(session.proc);
  try {
    session.proc?.stdout?.destroy();
    session.proc?.stderr?.destroy();
  } catch {}
  removeTempDir(session.userDataDir);
}

async function launchCdp(browserBin, url) {
  const session = {
    userDataDir: mkdtempSync(path.join(tmpdir(), "desk-e2e-")),
    proc: null,
    ws: null,
    pending: new Map(),
    closed: false,
  };

  try {
    session.proc = spawn(
      browserBin,
      [
        "--headless=new",
        "--no-sandbox",
        "--disable-gpu",
        "--disable-dev-shm-usage",
        "--no-first-run",
        "--no-default-browser-check",
        "--remote-debugging-address=127.0.0.1",
        "--remote-debugging-port=0",
        `--user-data-dir=${session.userDataDir}`,
        "--window-size=1440,900",
        url,
      ],
      {
        stdio: ["ignore", "pipe", "pipe"],
        detached: process.platform !== "win32",
      },
    );

    const wsUrl = await waitForCdpEndpoint(session.proc, session.userDataDir, CDP_LAUNCH_TIMEOUT_MS);
    const base = wsUrl.replace(/^ws:\/\/([^/]+)\/.*/, "http://$1");
    let pageWsUrl = null;
    for (let i = 0; i < 50; i++) {
      try {
        const targets = await (await fetch(`${base}/json/list`, { signal: AbortSignal.timeout(1000) })).json();
        const page = targets.find((t) => t.type === "page" && t.webSocketDebuggerUrl);
        if (page) {
          pageWsUrl = page.webSocketDebuggerUrl;
          break;
        }
      } catch {}
      await sleep(100);
    }
    assert.ok(pageWsUrl, "CDP page target found");

    session.ws = new WebSocket(pageWsUrl);
    await withTimeout(
      new Promise((resolve, reject) => {
        session.ws.addEventListener("open", resolve, { once: true });
        session.ws.addEventListener("error", reject, { once: true });
      }),
      10_000,
      "CDP WebSocket open",
    );

    let seq = 0;
    session.ws.addEventListener("message", (event) => {
      const msg = JSON.parse(String(event.data));
      if (msg.id && session.pending.has(msg.id)) {
        const { resolve, reject, timer } = session.pending.get(msg.id);
        session.pending.delete(msg.id);
        clearTimeout(timer);
        if (msg.error) reject(new Error(msg.error.message));
        else resolve(msg.result);
      }
    });
    session.ws.addEventListener("close", () => {
      for (const { reject, timer } of session.pending.values()) {
        clearTimeout(timer);
        reject(new Error("CDP WebSocket closed"));
      }
      session.pending.clear();
    });

    const send = (method, params = {}) =>
      new Promise((resolve, reject) => {
        if (session.closed) {
          reject(new Error("CDP session closed"));
          return;
        }
        const id = ++seq;
        const timer = setTimeout(() => {
          session.pending.delete(id);
          reject(new Error(`CDP timeout: ${method}`));
        }, CDP_CALL_TIMEOUT_MS);
        session.pending.set(id, { resolve, reject, timer });
        try {
          session.ws.send(JSON.stringify({ id, method, params }));
        } catch (err) {
          clearTimeout(timer);
          session.pending.delete(id);
          reject(err);
        }
      });

    const evalJs = async (expression) => {
      const res = await send("Runtime.evaluate", {
        expression,
        returnByValue: true,
        awaitPromise: true,
      });
      if (res.exceptionDetails) {
        throw new Error(res.exceptionDetails.text ?? "JS evaluation error");
      }
      return res.result?.value;
    };

    const waitFor = async (predicateJs, label, timeoutMs = 10000) => {
      const deadline = Date.now() + timeoutMs;
      while (Date.now() < deadline) {
        const val = await evalJs(predicateJs);
        if (val) return val;
        await sleep(100);
      }
      throw new Error(`Timed out waiting for: ${label}`);
    };

    await send("Runtime.enable");
    return {
      evalJs,
      waitFor,
      send,
      close: () => closeBrowserSession(session),
    };
  } catch (err) {
    await closeBrowserSession(session);
    throw err;
  }
}

describe("P6-2b UI headless E2E crypto testnet place -> blotter -> cancel", () => {
  it("places and cancels a ccxt testnet limit order from W-ticket to Blotter", { timeout: E2E_TIMEOUT_MS + 10_000 }, async (t) => {
    const browser = findBrowser();
    if (!browser) {
      t.skip("No Chromium/Chrome binary found on this machine");
      return;
    }
    assert.ok(existsSync(path.join(DIST, "index.html")), "Run npm run build:ui before test:e2e");

    let server;
    let cdp;
    let overallTimer;
    const overallTimeout = new Promise((_, reject) => {
      overallTimer = setTimeout(() => reject(new Error(`UI e2e exceeded ${E2E_TIMEOUT_MS}ms`)), E2E_TIMEOUT_MS);
    });

    const runJourney = async () => {
      const started = await startMockAppServer();
      server = started.server;
      const { url, state } = started;
      cdp = await launchCdp(browser, url);
      // 1. First launch shows Russian market-data notice
      await cdp.waitFor(
        `Boolean(document.querySelector('[data-testid="market-data-notice"]'))`,
        "market-data notice modal",
      );
      const noticeText = await cdp.evalJs(
        `document.querySelector('[data-testid="market-data-notice"]').textContent`,
      );
      assert.match(noticeText, /Рыночные данные/);

      // 2. Acknowledge notice -> modal closes & localStorage persists
      await cdp.evalJs(`document.querySelector('[data-testid="market-data-notice-ack"]').click()`);
      await cdp.waitFor(
        `!document.querySelector('[data-testid="market-data-notice"]')`,
        "notice closed",
      );
      const ack = await cdp.evalJs(`localStorage.getItem('tradingdesk.marketDataNotice.v1')`);
      assert.equal(ack, "acknowledged");


      await cdp.send("Page.enable");
      await cdp.send("Page.addScriptToEvaluateOnNewDocument", {
        source: "try { localStorage.setItem('tradingdesk.activeAccount.v1', 'ccxt-bin:ccxt:BINANCE'); localStorage.setItem('tradingdesk.marketDataNotice.v1', 'acknowledged'); } catch {}",
      });
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
      await cdp.send("Page.reload");
      await cdp.waitFor("Boolean(document.querySelector('[data-testid=\"ticket-crypto-note\"]'))", "crypto ticket mode");

      await cdp.evalJs("(() => { const input = document.querySelector('input[aria-label=\"Поиск инструмента\"]'); input.focus(); const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set; setter.call(input, 'BTC'); input.dispatchEvent(new Event('input', { bubbles: true })); input.closest('form').requestSubmit(); })()");
      await cdp.waitFor("Boolean(document.querySelector('[data-testid=\"instrument-search-results\"] li button'))", "crypto search results");
      await cdp.evalJs("document.querySelector('[data-testid=\"instrument-search-results\"] li button').click()");
      await cdp.evalJs("(() => { const rows = [...document.querySelectorAll('tr, li, button, [role=row]')].filter((el) => el.textContent.includes('BTC/USDT') && el.textContent.includes('BINANCE')); const row = rows.sort((a, b) => a.textContent.length - b.textContent.length)[0]; row.click(); })()");
      await cdp.waitFor(`document.querySelector('[data-testid="ticket-crypto-note"]').textContent.includes('BTC/USDT')`, 'crypto pair selected', 5000).catch(async (e) => { console.log(await cdp.evalJs('document.body.innerText')); throw e; });

      const setInput = (selector, value) => cdp.evalJs("(() => { const input = document.querySelector(" + JSON.stringify(selector) + "); const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set; setter.call(input, " + JSON.stringify(value) + "); input.dispatchEvent(new Event('input', { bubbles: true })); })()");
      await setInput('[data-testid="ticket-qty"]', "0.00155");
      const priceSelector = await cdp.evalJs("(() => { const inputs = [...document.querySelectorAll('[data-testid=\"order-ticket\"] input')]; const price = inputs.find((i) => i.dataset.testid !== 'ticket-qty'); price.setAttribute('data-testid', 'ticket-price'); return '[data-testid=\"ticket-price\"]'; })()");
      await setInput(priceSelector, "10000.005");
      const buttonLabel = await cdp.evalJs("[...document.querySelectorAll('[data-testid=\"order-ticket\"] button')].map((b) => b.textContent.trim()).join('|')");
      assert.match(buttonLabel, /Проверить \(dry-run\)/);
      await cdp.evalJs("[...document.querySelectorAll('[data-testid=\"order-ticket\"] button')].find((b) => b.textContent.includes('dry-run')).click()");
      await cdp.waitFor("Boolean(document.querySelector('[data-testid=\"ticket-crypto-preview\"]'))", "crypto dry-run result");
      const previewText = await cdp.evalJs("document.querySelector('[data-testid=\"ticket-crypto-preview\"]').textContent");
      assert.match(previewText, /Dry-run прошёл/);
      assert.match(previewText, /0\.0015/);
      assert.match(previewText, /15/);
      assert.match(previewText, /0\.012/);
      assert.equal(state.calls.preview, 1);
      assert.equal(state.lastPreview.qty, "0.00155");
      assert.equal(state.lastPreview.venue, "BINANCE");
      assert.equal(state.lastPreview.accountKey, "ccxt-bin:ccxt:BINANCE");
      assert.equal(state.calls.place, 0);
      const placeDisabled = await cdp.evalJs("[...document.querySelectorAll('[data-testid=\"order-ticket\"] button')].find((b) => b.textContent.includes('Выставить')).disabled");
      assert.equal(placeDisabled, true, "crypto place stays disabled after dry-run");

      // Verify explicit TESTNET badge in W-ticket
      const ticketBadge = await cdp.evalJs("document.querySelector('[data-testid=\"ticket-testnet-badge\"]')?.textContent");
      assert.match(ticketBadge ?? "", /ТЕСТОВАЯ СЕТЬ/);

      // Enable live opt-in for the ccxt testnet connection, reload, dry-run, then place
      state.liveTrading = true;
      await cdp.send("Page.reload");
      await cdp.waitFor("Boolean(document.querySelector('[data-testid=\"ticket-testnet-badge\"]'))", "ticket testnet badge after reload");
      await cdp.evalJs("(() => { const input = document.querySelector('input[aria-label=\"Поиск инструмента\"]'); input.focus(); const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set; setter.call(input, 'BTC'); input.dispatchEvent(new Event('input', { bubbles: true })); input.closest('form').requestSubmit(); })()");
      await cdp.waitFor("Boolean(document.querySelector('[data-testid=\"instrument-search-results\"] li button'))", "crypto search results 2");
      await cdp.evalJs("document.querySelector('[data-testid=\"instrument-search-results\"] li button').click()");
      await cdp.evalJs("(() => { const rows = [...document.querySelectorAll('tr, li, button, [role=row]')].filter((el) => el.textContent.includes('BTC/USDT') && el.textContent.includes('BINANCE')); const row = rows.sort((a, b) => a.textContent.length - b.textContent.length)[0]; row.click(); })()");
      await cdp.waitFor(`document.querySelector('[data-testid="ticket-crypto-note"]').textContent.includes('BTC/USDT')`, 'crypto pair selected 2', 5000);

      await setInput('[data-testid="ticket-qty"]', "0.00155");
      const priceSel2 = await cdp.evalJs("(() => { const inputs = [...document.querySelectorAll('[data-testid=\"order-ticket\"] input')]; const price = inputs.find((i) => i.dataset.testid !== 'ticket-qty'); price.setAttribute('data-testid', 'ticket-price'); return '[data-testid=\"ticket-price\"]'; })()");
      await setInput(priceSel2, "10000.005");
      await cdp.evalJs("[...document.querySelectorAll('[data-testid=\"order-ticket\"] button')].find((b) => b.textContent.includes('dry-run')).click()");
      await cdp.waitFor("Boolean(document.querySelector('[data-testid=\"ticket-crypto-preview\"]'))", "crypto dry-run result 2");
      await cdp.waitFor("![...document.querySelectorAll('[data-testid=\"order-ticket\"] button')].find((b) => b.textContent.includes('Выставить')).disabled", "place button enabled when live ON");

      // Place limit order on mock testnet
      await cdp.evalJs("[...document.querySelectorAll('[data-testid=\"order-ticket\"] button')].find((b) => b.textContent.includes('Выставить')).click()");
      await cdp.waitFor("document.body.textContent.includes('TN-E2E-1')", "testnet order appears in blotter");
      assert.equal(state.calls.place, 1);
      assert.equal(state.lastPlace.qty, "0.00155");
      assert.equal(state.lastPlace.orderType, "limit");
      assert.equal(state.lastPlace.venue, "BINANCE");

      // Verify ТЕСТОВАЯ СЕТЬ badge and fractional qty in Blotter
      const blotterBadge = await cdp.evalJs("document.querySelector('[data-testid=\"blotter-testnet-badge\"]')?.textContent");
      assert.match(blotterBadge ?? "", /ТЕСТОВАЯ СЕТЬ/);
      assert.equal(await cdp.evalJs("document.body.textContent.includes('0/0.0015')"), true, "fractional qty shown in blotter");

      if (process.env.P62B_SHOT_PATH) {
        const shot = await cdp.send("Page.captureScreenshot", { format: "png" });
        mkdirSync(path.dirname(process.env.P62B_SHOT_PATH), { recursive: true });
        writeFileSync(process.env.P62B_SHOT_PATH, Buffer.from(shot.data, "base64"));
      }

      // Cancel order from Blotter and verify ticker is passed to /api/cancel
      await cdp.evalJs("[...document.querySelectorAll('button')].find((b) => b.textContent.trim() === 'Отменить').click()");
      await cdp.waitFor("!document.querySelector('[data-testid=\"blotter-testnet-badge\"]')", "testnet order removed after cancel");
      assert.equal(state.calls.cancel, 1);
      assert.equal(state.lastCancel.orderId, "TN-E2E-1");
      assert.equal(state.lastCancel.ticker, "BTC/USDT");
      // Kraken has no sandbox: show the limitation up front and keep dry-run available.
      assert.equal(await cdp.evalJs('Boolean(document.querySelector("[data-testid=ticket-no-sandbox]"))'), false);
      state.showKraken = true;
      state.liveTrading = true;
      await cdp.send("Page.addScriptToEvaluateOnNewDocument", {
        source: "try { localStorage.setItem('tradingdesk.activeAccount.v1', 'ccxt-kraken:ccxt:KRAKEN'); } catch {}",
      });
      await cdp.send("Page.reload");
      await cdp.waitFor('Boolean(document.querySelector("[data-testid=ticket-no-sandbox]"))', "Kraken no-sandbox notice");
      const noSandbox = "Тестовая сеть у этой биржи недоступна — только рыночные данные и dry-run";
      assert.equal(await cdp.evalJs('document.querySelector("[data-testid=ticket-no-sandbox]").textContent'), noSandbox);
      const krakenPlaceDisabled = () => cdp.evalJs("[...document.querySelectorAll('[data-testid=order-ticket] button')].find((b) => b.textContent.includes('Выставить')).disabled");
      assert.equal(await krakenPlaceDisabled(), true);

      await cdp.evalJs("(() => { const input = document.querySelector('input[aria-label=\"Поиск инструмента\"]'); input.focus(); const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set; setter.call(input, 'BTC'); input.dispatchEvent(new Event('input', { bubbles: true })); input.closest('form').requestSubmit(); })()");
      await cdp.waitFor("Boolean(document.querySelector('[data-testid=instrument-search-results] li button'))", "Kraken search results");
      await cdp.evalJs("document.querySelector('[data-testid=instrument-search-results] li button').click()");
      await cdp.evalJs("(() => { const rows = [...document.querySelectorAll('tr, li, button, [role=row]')].filter((el) => el.textContent.includes('BTC/USDT') && el.textContent.includes('KRAKEN')); const row = rows.sort((a, b) => a.textContent.length - b.textContent.length)[0]; row?.click(); })()");
      await cdp.waitFor("document.querySelector('[data-testid=ticket-crypto-note]').textContent.includes('BTC/USDT')", "Kraken pair selected", 5000);

      await setInput('[data-testid="ticket-qty"]', "0.00155");
      await cdp.evalJs("(() => { const inputs = [...document.querySelectorAll('[data-testid=order-ticket] input')]; inputs.find((i) => i.dataset.testid !== 'ticket-qty').setAttribute('data-testid', 'ticket-price'); })()");
      await setInput('[data-testid="ticket-price"]', "10000.005");
      await cdp.evalJs("[...document.querySelectorAll('[data-testid=order-ticket] button')].find((b) => b.textContent.includes('dry-run')).click()");
      await cdp.waitFor("document.querySelector('[data-testid=ticket-crypto-preview]')?.textContent.includes('Dry-run прошёл')", "Kraken dry-run result");
      assert.equal(state.lastPreview.accountKey, "ccxt-kraken:ccxt:KRAKEN");
      assert.equal(await krakenPlaceDisabled(), true, "Kraken place stays disabled after successful dry-run with live ON");
      assert.equal(await cdp.evalJs('Boolean(document.querySelector("[data-testid=ticket-no-sandbox]"))'), true);
      assert.equal(state.calls.place, 1);

      await cdp.evalJs("document.querySelector('[data-testid=add-widget]').click()");
      await cdp.waitFor("Boolean(document.querySelector('[data-widget-id=W-connections]'))", "widget menu");
      await cdp.evalJs("document.querySelector('[data-widget-id=W-connections]').click()");
      await cdp.waitFor("Boolean(document.querySelector('[data-testid=ccxt-connection-no-sandbox]'))", "Kraken notice in connections");
      const notices = await cdp.evalJs("[...document.querySelectorAll('[data-testid=ccxt-connection-no-sandbox]')].map((el) => ({ text: el.textContent, row: el.closest('tr').textContent, liveDisabled: el.closest('tr').querySelector('button[aria-pressed]').disabled }))");
      assert.equal(notices.length, 1);
      assert.equal(notices[0].text, noSandbox);
      assert.match(notices[0].row, /Kraken/);
      assert.equal(notices[0].liveDisabled, true);
      const binanceLiveDisabled = await cdp.evalJs("[...document.querySelectorAll('tr')].find((tr) => tr.textContent.includes('Binance ccxt')).querySelector('button[aria-pressed]').disabled");
      assert.equal(binanceLiveDisabled, false);
    };
    const journey = runJourney();
    journey.catch(() => {});
    try {
      await Promise.race([journey, overallTimeout]);
    } finally {
      clearTimeout(overallTimer);
      try {
        await cdp?.close();
      } catch (err) {
        console.error("UI e2e: browser cleanup failed:", err);
      }
      try {
        await closeServer(server);
      } catch (err) {
        console.error("UI e2e: server cleanup failed:", err);
      }
    }
  });
});
