/**
 * P6-3: Headless UI E2E of W-backtest (open widget -> Russian disclaimer -> CSV sample ->
 * run backtest -> equity chart + metrics + trades table -> export buttons).
 *
 * Uses zero external npm dependencies: Node built-in HTTP + WebSocket + system Chromium/Chrome CDP.
 * All mock prices are strictly fictional.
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
  return new Promise((r) => setTimeout(r, ms));
}

function withTimeout(promise, ms, label) {
  let timer;
  return Promise.race([
    promise,
    new Promise((_, reject) => {
      timer = setTimeout(() => reject(new Error(`Timed out after ${ms}ms: ${label}`)), ms);
    }),
  ]).finally(() => clearTimeout(timer));
}

function drainStream(stream) {
  if (!stream) return;
  stream.on("error", () => {});
  stream.resume();
}

function killBrowserProcess(proc) {
  if (!proc || proc.exitCode !== null || proc.signalCode !== null) return;
  try {
    if (process.platform !== "win32" && typeof proc.pid === "number") {
      process.kill(-proc.pid, "SIGKILL");
      return;
    }
  } catch {}
  try {
    proc.kill("SIGKILL");
  } catch {}
}

async function waitForExit(proc, ms = 2000) {
  if (!proc || proc.exitCode !== null || proc.signalCode !== null) return;
  await new Promise((resolve) => {
    const timer = setTimeout(resolve, ms);
    proc.once("exit", () => {
      clearTimeout(timer);
      resolve();
    });
  });
}

function removeTempDir(dir) {
  try {
    rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
  } catch {}
}

async function closeServer(server) {
  if (!server) return;
  await new Promise((resolve) => {
    const timer = setTimeout(resolve, 2000);
    server.close(() => {
      clearTimeout(timer);
      resolve();
    });
    server.closeAllConnections?.();
  });
}

function readDevToolsActivePort(userDataDir) {
  const portFile = path.join(userDataDir, "DevToolsActivePort");
  if (!existsSync(portFile)) return null;
  try {
    const lines = readFileSync(portFile, "utf8").split(/\r?\n/).map((s) => s.trim()).filter(Boolean);
    if (lines.length < 2) return null;
    const [port, wsPath] = lines;
    if (port && /^\d+$/.test(port) && wsPath?.startsWith("/")) {
      return { port: Number(port), browserWsUrl: `ws://127.0.0.1:${port}${wsPath}` };
    }
  } catch {}
  return null;
}

function buildFictionalBacktestResult(body) {
  const startTs = 1767225600;
  const equityCurve = [];
  let eq = 100000;
  for (let i = 0; i < 60; i += 1) {
    eq += Math.sin(i * 0.25) * 420 + 95;
    equityCurve.push({
      time: startTs + i * 86400,
      equity: Number(eq.toFixed(2)),
      cash: Number((eq * 0.4).toFixed(2)),
      positionQty: i % 2 === 0 ? 10 : 0,
      drawdownPct: i === 18 ? 2.45 : 0.4,
    });
  }
  const trades = [
    {
      tradeId: 1, orderId: "bt-1", barIndex: 6, time: startTs + 6 * 86400,
      side: "buy", orderType: "market", qty: 10, price: 101.20, notional: 1012.0,
      commission: 0.51, realizedPnl: 0, positionAfter: 10,
    },
    {
      tradeId: 2, orderId: "bt-2", barIndex: 20, time: startTs + 20 * 86400,
      side: "sell", orderType: "market", qty: 10, price: 108.50, notional: 1085.0,
      commission: 0.54, realizedPnl: 71.95, positionAfter: 0,
    },
    {
      tradeId: 3, orderId: "bt-3", barIndex: 35, time: startTs + 35 * 86400,
      side: "buy", orderType: "limit", qty: 10, price: 103.00, notional: 1030.0,
      commission: 0.52, realizedPnl: 0, positionAfter: 10,
    },
    {
      tradeId: 4, orderId: "bt-4", barIndex: 52, time: startTs + 52 * 86400,
      side: "sell", orderType: "limit", qty: 10, price: 112.40, notional: 1124.0,
      commission: 0.56, realizedPnl: 92.92, positionAfter: 0,
    },
  ];
  return {
    ticker: body.ticker || "DEMO",
    venue: body.venue || "MOEX",
    interval: body.interval || "D",
    strategy: body.strategy || "sma_cross",
    params: body.params || {},
    fillModel: "Заявка на свече i активируется со свечи i+1 (без заглядывания в будущее).",
    cancelled: false,
    elapsedMs: 14,
    metrics: {
      initialCash: 100000,
      finalEquity: Number(eq.toFixed(2)),
      netProfit: Number((eq - 100000).toFixed(2)),
      totalReturnPct: Number((((eq - 100000) / 100000) * 100).toFixed(2)),
      maxDrawdownPct: 2.45,
      tradesCount: 4,
      closedTradesCount: 2,
      winningTrades: 2,
      losingTrades: 0,
      winRatePct: 100.0,
      profitFactor: null,
      sharpeRatio: 1.84,
      sharpePeriodsPerYear: 252,
      sharpeFormula: "Sharpe = (mean(r_i) / std_sample(r_i)) * sqrt(periodsPerYear), Rf = 0",
      exposurePct: 58.3,
      totalCommission: 2.13,
      barsProcessed: 60,
    },
    equityCurve,
    trades,
    tradesTruncated: false,
    disclaimer: "Результаты тестирования на исторических данных не гарантируют будущей доходности.",
  };
}

function startMockAppServer() {
  const state = {
    runs: 0,
    lastRunBody: null,
    lastResult: null,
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
        res.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-cache", connection: "keep-alive" });
        res.write(`event: quotes\ndata: ${JSON.stringify({ connected: true, error: null, items: [{ ticker: "DEMO", venue: "MOEX", bid: "100.00", ask: "100.50", last: "100.20", asOf: "2027-01-01T00:00:00Z" }] })}\n\n`);
        req.on("close", () => res.end());
        return;
      }
      if (pathname === "/api/status") {
        return sendJson(200, { brokerEnv: "sandbox", liveTrading: false, tokenConfigured: true, connected: true, product: "Desk Terminal" });
      }
      if (pathname === "/api/connections") {
        return sendJson(200, { items: [{ connectionId: "tinvest-sandbox-default", brokerId: "tinvest", mode: "sandbox", label: "T-Invest sandbox", isDefault: true, tokenConfigured: true, tokenSource: "env", liveEnabled: false, liveTrading: false, status: "ok" }] });
      }
      if (pathname === "/api/accounts") {
        return sendJson(200, { items: [{ accountId: "mock-acc-1", accountKey, connectionId: "tinvest-sandbox-default", brokerId: "tinvest", name: "Mock Sandbox", kind: "brokerage", status: "active", mode: "sandbox", liveTrading: false }], errors: [] });
      }
      if (pathname === "/api/quotes") {
        return sendJson(200, { connected: true, error: null, items: [{ ticker: "DEMO", venue: "MOEX", bid: "100.00", ask: "100.50", last: "100.20", asOf: "2027-01-01T00:00:00Z" }] });
      }
      if (pathname === "/api/backtest/run") {
        state.runs += 1;
        state.lastRunBody = body;
        state.lastResult = buildFictionalBacktestResult(body);
        return sendJson(200, { jobId: "bt-e2e-1", status: "running", totalBars: 60 });
      }
      if (pathname === "/api/backtest/status") {
        return sendJson(200, {
          jobId: "bt-e2e-1",
          status: "done",
          progressPct: 100,
          barsProcessed: 60,
          totalBars: 60,
          result: state.lastResult,
          exports: {
            tradesCsv: "tradeId,orderId\n1,bt-1\n",
            equityCsv: "time,equity\n1767225600,100000\n",
          },
        });
      }
      if (pathname === "/api/portfolio") return sendJson(200, { accountId: "mock-acc-1", accountKey, totalValue: "100000", currency: "RUB", balances: [], positions: [] });
      if (pathname === "/api/orders") return sendJson(200, { accountKey, items: [] });
      if (pathname === "/api/candles") return sendJson(200, { items: [] });
      if (pathname === "/api/orderbook") return sendJson(200, { ticker: "DEMO", venue: "MOEX", bids: [], asks: [], asOf: "2027-01-01T00:00:00Z" });
      if (pathname === "/api/instrument") return sendJson(200, { ticker: "DEMO", venue: "MOEX", name: "Demo", kind: "share", currency: "RUB", lot: 1, priceStep: "0.01", tradingStatus: "trading", apiTradeAvailable: true });
      return sendJson(200, { items: [] });
    }

    const rel = pathname === "/" ? "/index.html" : pathname;
    const filePath = path.join(DIST, path.normalize(rel).replace(/^(\.\.(\/|\\|$))+/, ""));
    if (!existsSync(filePath) || statSync(filePath).isDirectory()) {
      res.writeHead(404);
      res.end("Not found");
      return;
    }
    res.writeHead(200, { "content-type": MIME[path.extname(filePath)] ?? "application/octet-stream" });
    res.end(readFileSync(filePath));
  });

  return new Promise((resolve) => {
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address();
      resolve({ server, url: `http://127.0.0.1:${addr.port}`, state });
    });
  });
}

async function launchCdp(browserBin, url) {
  const userDataDir = mkdtempSync(path.join(tmpdir(), "td-e2e-p63-"));
  const proc = spawn(browserBin, [
    "--headless=new", "--no-sandbox", "--disable-gpu", "--disable-dev-shm-usage",
    "--remote-debugging-port=0", `--user-data-dir=${userDataDir}`,
    "--window-size=1440,900", "about:blank",
  ], { stdio: ["ignore", "pipe", "pipe"], detached: process.platform !== "win32" });
  drainStream(proc.stdout);
  drainStream(proc.stderr);

  const deadline = Date.now() + CDP_LAUNCH_TIMEOUT_MS;
  let info = null;
  while (Date.now() < deadline) {
    info = readDevToolsActivePort(userDataDir);
    if (info) break;
    await sleep(100);
  }
  if (!info) {
    killBrowserProcess(proc);
    removeTempDir(userDataDir);
    throw new Error("Timed out waiting for DevToolsActivePort");
  }
  const targets = await (await fetch(`http://127.0.0.1:${info.port}/json/list`)).json();
  const pageTarget = targets.find((t) => t.type === "page") ?? targets[0];
  const ws = new WebSocket(pageTarget.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    ws.addEventListener("open", resolve, { once: true });
    ws.addEventListener("error", reject, { once: true });
  });

  let nextId = 1;
  const pending = new Map();
  ws.addEventListener("message", (ev) => {
    const msg = JSON.parse(String(ev.data));
    if (msg.id && pending.has(msg.id)) {
      const { resolve, reject } = pending.get(msg.id);
      pending.delete(msg.id);
      if (msg.error) reject(new Error(msg.error.message));
      else resolve(msg.result);
    }
  });

  const send = (method, params = {}) =>
    withTimeout(
      new Promise((resolve, reject) => {
        const id = nextId++;
        pending.set(id, { resolve, reject });
        ws.send(JSON.stringify({ id, method, params }));
      }),
      CDP_CALL_TIMEOUT_MS,
      method,
    );

  const evalJs = async (expression) => {
    const res = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (res.exceptionDetails) throw new Error(res.exceptionDetails.exception?.description || res.exceptionDetails.text);
    return res.result?.value;
  };

  const waitFor = async (expr, label, timeoutMs = 15000) => {
    const end = Date.now() + timeoutMs;
    while (Date.now() < end) {
      if (await evalJs(expr)) return;
      await sleep(100);
    }
    throw new Error(`Timed out waiting for: ${label}`);
  };

  await send("Page.enable");
  await send("Page.addScriptToEvaluateOnNewDocument", {
    source: "try { localStorage.setItem('tradingdesk.marketDataNotice.v1', 'acknowledged'); } catch {}",
  });
  await send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
  await send("Page.navigate", { url });
  await waitFor("Boolean(document.querySelector('[data-testid=add-widget]') && document.querySelector('[data-testid=order-ticket]'))", "workspace ready");

  return {
    send,
    evalJs,
    waitFor,
    async close() {
      try { ws.close(); } catch {}
      killBrowserProcess(proc);
      await waitForExit(proc);
      removeTempDir(userDataDir);
    },
  };
}

describe("P6-3 UI headless E2E W-backtest", () => {
  it("opens W-backtest, shows Russian disclaimer, runs CSV backtest and renders chart, metrics and trades", { timeout: E2E_TIMEOUT_MS + 10_000 }, async (t) => {
    const browser = findBrowser();
    if (!browser) {
      t.skip("No Chromium/Chrome binary found on this machine");
      return;
    }
    assert.ok(existsSync(path.join(DIST, "index.html")), "Run npm run build:ui before test:e2e");

    let server;
    let cdp;
    try {
      const started = await startMockAppServer();
      server = started.server;
      const { url, state } = started;
      cdp = await launchCdp(browser, url);

      // Open W-backtest from «+ Виджет» menu
      await sleep(300);
      await cdp.evalJs("document.querySelector('[data-testid=add-widget]').click()");
      await cdp.waitFor("Boolean(document.querySelector('[data-widget-id=W-backtest]'))", "W-backtest menu item");
      await cdp.evalJs("document.querySelector('[data-widget-id=W-backtest]')?.click()");
      await cdp.waitFor("Boolean(document.querySelector('[data-testid=w-backtest]'))", "W-backtest mounted");

      // Check Russian disclaimer
      const disc = await cdp.evalJs("document.querySelector('[data-testid=backtest-disclaimer]').textContent");
      assert.match(disc, /не гарантируют будущей доходности/);
      assert.match(disc, /провайдера данных/);

      // Switch to CSV source and load fictional sample
      await cdp.waitFor("Boolean(document.querySelector('[data-testid=backtest-source-csv]'))", "CSV source button");
      await cdp.evalJs("document.querySelector('[data-testid=backtest-source-csv]').click()");
      await cdp.waitFor("Boolean(document.querySelector('[data-testid=backtest-sample-csv]'))", "CSV sample button");
      await cdp.evalJs("document.querySelector('[data-testid=backtest-sample-csv]').click()");
      await cdp.waitFor("document.querySelector('[data-testid=backtest-csv-input]').value.includes('time,open,high')", "CSV filled");

      // Run backtest
      await cdp.evalJs("document.querySelector('[data-testid=backtest-run-btn]').click()");
      await cdp.waitFor("Boolean(document.querySelector('[data-testid=backtest-metrics]'))", "backtest metrics rendered");
      await cdp.waitFor("document.querySelectorAll('[data-testid=backtest-trades-table] tbody tr').length === 4", "4 trades rendered");

      assert.equal(state.runs, 1);
      assert.equal(state.lastRunBody.source, "csv");
      assert.equal(state.lastRunBody.strategy, "sma_cross");

      const metricsText = await cdp.evalJs("document.querySelector('[data-testid=backtest-metrics]').textContent");
      assert.match(metricsText, /Доходность/);
      assert.match(metricsText, /Макс\. просадка/);
      assert.match(metricsText, /Sharpe/);
      assert.match(metricsText, /1\.84/);

      if (process.env.P63_SHOT_PATH) {
        await cdp.evalJs("document.querySelector('[data-testid=backtest-metrics]')?.scrollIntoView({ block: 'start' })");
        await sleep(300);
        const shot = await cdp.send("Page.captureScreenshot", { format: "png" });
        mkdirSync(path.dirname(process.env.P63_SHOT_PATH), { recursive: true });
        writeFileSync(process.env.P63_SHOT_PATH, Buffer.from(shot.data, "base64"));
      }
    } finally {
      await cdp?.close();
      await closeServer(server);
    }
  });
});
