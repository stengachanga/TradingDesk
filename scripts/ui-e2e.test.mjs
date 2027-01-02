/**
 * R-4: Headless UI E2E test of Persona P1 journey (first launch -> market-data notice ->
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

/** True when a blotter action button for `orderId` is in the DOM, visible, and enabled. */
function blotterOrderButtonReadyJs(orderId, buttonFinderJs) {
  return `(() => {
    const orderId = ${JSON.stringify(orderId)};
    const rows = [...document.querySelectorAll("table tbody tr")].filter(
      (row) => row.getAttribute("data-testid") !== "modify-order-row",
    );
    const row = rows.find((candidate) => candidate.textContent.includes(orderId));
    if (!row) return false;
    const btn = ${buttonFinderJs};
    if (!btn || btn.disabled) return false;
    const rect = btn.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return false;
    const style = window.getComputedStyle(btn);
    return style.display !== "none" && style.visibility !== "hidden" && Number(style.opacity) !== 0;
  })()`;
}

function clickBlotterOrderButtonJs(orderId, buttonFinderJs) {
  return `(() => {
    const orderId = ${JSON.stringify(orderId)};
    const rows = [...document.querySelectorAll("table tbody tr")].filter(
      (row) => row.getAttribute("data-testid") !== "modify-order-row",
    );
    const row = rows.find((candidate) => candidate.textContent.includes(orderId));
    const btn = row ? (${buttonFinderJs}) : null;
    if (!btn) throw new Error("blotter button missing for " + orderId);
    btn.click();
  })()`;
}

const MODIFY_ORDER_BTN_JS = `row.querySelector('[data-testid="modify-order-btn"]')`;
const CANCEL_ORDER_BTN_JS = `[...row.querySelectorAll("button")].find((b) => b.textContent.trim() === "Отменить")`;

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
    orders: [],
    calls: { preview: 0, place: 0, modifyPreview: 0, modify: 0, cancel: 0 },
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
      if (pathname === "/api/connections") {
        return sendJson(200, {
          items: [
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
            venue: "KRAKEN",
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

describe("R-4 UI headless E2E (Persona P1)", () => {
  it("runs first launch -> market-data notice -> preview (live off) -> live place -> blotter cancel", { timeout: E2E_TIMEOUT_MS + 10_000 }, async (t) => {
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

      // Search results are shown above neighbouring dock panels even when W-search is short.
      await cdp.waitFor("Boolean(document.querySelector('input[aria-label=\"Поиск инструмента\"]'))", "instrument search input");
      await cdp.evalJs(`(() => { const input = document.querySelector('input[aria-label="Поиск инструмента"]'); input.focus(); const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set; setter.call(input, 'BTC'); input.dispatchEvent(new Event('input', { bubbles: true })); })()`);
      await cdp.evalJs(`document.querySelector('input[aria-label="Поиск инструмента"]').closest('form').requestSubmit()`);
      await cdp.waitFor("Boolean(document.querySelector('[data-testid=\"instrument-search-results\"] li button'))", "search results dropdown");
      const dropdown = await cdp.evalJs(`(() => {
        const panel = document.querySelector('[data-testid="instrument-search-results"]');
        const rect = panel.getBoundingClientRect();
        const buttons = [...panel.querySelectorAll('li button')];
        const visible = buttons.slice(0, 3).every((button) => {
          const r = button.getBoundingClientRect();
          const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
          return Boolean(hit && button.contains(hit));
        });
        return {
          visible,
          first: buttons[0]?.textContent,
          count: buttons.length,
          inViewport: rect.top >= 0 && rect.left >= 0 && rect.bottom <= innerHeight && rect.right <= innerWidth,
          scrollable: panel.scrollHeight > panel.clientHeight && getComputedStyle(panel).overflowY === 'auto',
        };
      })()`);
      assert.equal(dropdown.visible, true, "first search results are not covered by other panels");
      assert.match(dropdown.first, /BTC\/USDT/);
      assert.equal(dropdown.count, 9);
      assert.equal(dropdown.inViewport, true, "search results stay inside the viewport");
      assert.equal(dropdown.scrollable, true, "long search results scroll");
      if (process.env.SEARCH_SHOT_PATH) {
        await cdp.send("Page.enable");
        const shot = await cdp.send("Page.captureScreenshot", { format: "png" });
        mkdirSync(path.dirname(process.env.SEARCH_SHOT_PATH), { recursive: true });
        writeFileSync(process.env.SEARCH_SHOT_PATH, Buffer.from(shot.data, "base64"));
      }
      await cdp.evalJs(`document.querySelector('[data-testid="instrument-search-results"] li button').click()`);
      await cdp.waitFor("!document.querySelector('[data-testid=\"instrument-search-results\"]') && document.body.textContent.includes('BTC/USDT')", "selecting a search result adds the instrument and closes the dropdown");
      await cdp.evalJs(`document.activeElement?.blur()`);

      // 3. Order ticket is rendered; with live OFF, Place button is disabled
      await cdp.waitFor(
        `Boolean(document.querySelector('[data-testid="order-ticket"]'))`,
        "order ticket rendered",
      );
      const placeDisabledWhenOff = await cdp.evalJs(`(() => {
        const btns = [...document.querySelectorAll('[data-testid="order-ticket"] button')];
        const place = btns.find((b) => b.textContent.includes('Выставить'));
        return place ? place.disabled : null;
      })()`);
      assert.equal(placeDisabledWhenOff, true);

      // Fill fictitious price 100.00 and click Preview
      await cdp.evalJs(`(() => {
        const inputs = [...document.querySelectorAll('[data-testid="order-ticket"] input')];
        const priceInput = inputs[inputs.length - 1];
        const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
        setter.call(priceInput, '100.00');
        priceInput.dispatchEvent(new Event('input', { bubbles: true }));
        const btns = [...document.querySelectorAll('[data-testid="order-ticket"] button')];
        btns.find((b) => b.textContent.trim() === 'Проверить').click();
      })()`);
      await cdp.waitFor(`document.querySelector('[data-testid="order-ticket"]').textContent.includes('1000.00')`, "preview notional");
      assert.ok(state.calls.preview >= 1, "POST /api/preview was called");

      // 4. Enable live on mock, reload (notice stays hidden!), preview -> place -> blotter -> cancel
      state.liveTrading = true;
      await cdp.send("Page.reload");
      await cdp.waitFor(
        `Boolean(document.querySelector('[data-testid="order-ticket"]'))`,
        "order ticket after reload",
      );
      const noticeReopened = await cdp.evalJs(
        `Boolean(document.querySelector('[data-testid="market-data-notice"]'))`,
      );
      assert.equal(noticeReopened, false, "notice must stay hidden after reload");

      await cdp.evalJs(`(() => {
        const inputs = [...document.querySelectorAll('[data-testid="order-ticket"] input')];
        const priceInput = inputs[inputs.length - 1];
        const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
        setter.call(priceInput, '100.00');
        priceInput.dispatchEvent(new Event('input', { bubbles: true }));
        const btns = [...document.querySelectorAll('[data-testid="order-ticket"] button')];
        btns.find((b) => b.textContent.trim() === 'Проверить').click();
      })()`);
      await cdp.waitFor(`(() => {
        const btns = [...document.querySelectorAll('[data-testid="order-ticket"] button')];
        const place = btns.find((b) => b.textContent.includes('Выставить'));
        return Boolean(place && !place.disabled);
      })()`, "Place button enabled after preview");

      await cdp.evalJs(`(() => {
        const btns = [...document.querySelectorAll('[data-testid="order-ticket"] button')];
        btns.find((b) => b.textContent.includes('Выставить')).click();
      })()`);
      // Ticket success text includes E2E-ORD-1 before the blotter row/button renders.
      await cdp.waitFor(
        blotterOrderButtonReadyJs("E2E-ORD-1", MODIFY_ORDER_BTN_JS),
        "modify button for E2E-ORD-1 visible and enabled",
      );
      assert.equal(state.calls.place, 1, "POST /api/place called once");

      // Modify order inline in blotter: Изменить -> Проверить -> Применить
      await cdp.evalJs(clickBlotterOrderButtonJs("E2E-ORD-1", MODIFY_ORDER_BTN_JS));
      await cdp.waitFor(
        `Boolean(document.querySelector('[data-testid="modify-order-row"]'))`,
        "modify inline row opened",
      );
      const applyDisabledBeforePreview = await cdp.evalJs(
        `document.querySelector('[data-testid="modify-apply-btn"]').disabled`,
      );
      assert.equal(applyDisabledBeforePreview, true, "Apply must stay disabled before Preview");

      await cdp.evalJs(`(() => {
        const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
        const p = document.querySelector('[data-testid="modify-price-input"]');
        const q = document.querySelector('[data-testid="modify-qty-input"]');
        setter.call(p, '101.50');
        p.dispatchEvent(new Event('input', { bubbles: true }));
        setter.call(q, '2');
        q.dispatchEvent(new Event('input', { bubbles: true }));
      })()`);
      await cdp.waitFor(
        `document.querySelector('[data-testid="modify-price-input"]')?.value === '101.50'`,
        "modify inputs flushed",
      );
      await cdp.evalJs(`document.querySelector('[data-testid="modify-preview-btn"]').click()`);
      await cdp.waitFor(
        `Boolean(document.querySelector('[data-testid="modify-preview-result"]')?.textContent?.includes('Проверка OK') && !document.querySelector('[data-testid="modify-apply-btn"]')?.disabled)`,
        "modify preview OK and Apply enabled",
      );
      assert.equal(state.calls.modifyPreview, 1, "POST /api/orders/modify/preview called once");

      if (process.env.MODIFY_SHOT_PATH) {
        await cdp.send("Page.enable");
        const shot = await cdp.send("Page.captureScreenshot", { format: "png" });
        mkdirSync(path.dirname(process.env.MODIFY_SHOT_PATH), { recursive: true });
        writeFileSync(process.env.MODIFY_SHOT_PATH, Buffer.from(shot.data, "base64"));
      }

      await cdp.evalJs(`document.querySelector('[data-testid="modify-apply-btn"]').click()`);
      // Blotter notice includes E2E-ORD-2 before the replacement row/cancel button renders.
      await cdp.waitFor(
        blotterOrderButtonReadyJs("E2E-ORD-2", CANCEL_ORDER_BTN_JS),
        "cancel button for E2E-ORD-2 visible and enabled",
      );
      assert.equal(state.calls.modify, 1, "POST /api/orders/modify called once");

      // Cancel order from blotter
      await cdp.evalJs(clickBlotterOrderButtonJs("E2E-ORD-2", CANCEL_ORDER_BTN_JS));
      await cdp.waitFor(`document.body.textContent.toLowerCase().includes('снята')`, "order cancelled in blotter");
      assert.equal(state.calls.cancel, 1, "POST /api/cancel called once");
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
