// P6-1 review fixes: ranked ccxt bridge search and exact market lookup.
// Fixture markets are Kraken-like and use no prices (market metadata only).
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { spawn } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { once } from "node:events";
import {
  checkBridgeSecurity,
  collectSecrets,
  createTestnetExchange,
  findExactMarket,
  hasSandboxUrl,
  marketRules,
  normalizeCcxtOrder,
  readTestnetCredentials,
  redactSecrets,
  searchMarkets,
  stepFromPrecision,
} from "./ccxt-bridge.mjs";

function m(symbol, extra = {}) {
  const [base, quote] = symbol.split("/");
  return { symbol, base, quote, spot: true, active: true, precision: { price: 0.01 }, ...extra };
}

// Kraken-like order: pairs quoted in BTC and coins containing "BTC" come first,
// BTC/USDT is far down the list.
const KRAKEN_LIKE = Object.fromEntries(
  [
    "AAVE/BTC", "ADA/BTC", "ALGO/BTC", "ATOM/BTC", "AVAX/BTC", "BCH/BTC", "DOT/BTC",
    "EOS/BTC", "ETH/BTC", "FIL/BTC", "LINK/BTC", "LTC/BTC", "SOL/BTC", "UNI/BTC",
    "XLM/BTC", "XRP/BTC", "XTZ/BTC", "TBTC/USD", "TBTC/EUR", "WBTC/USD", "WBTC/EUR",
    "BTC/EUR", "BTC/GBP", "BTC/USDC", "BTC/USD", "BTC/USDT", "BTC/JPY", "ETH/USDT",
  ].map((s) => [s, m(s)]),
);

describe("ccxt bridge ranked search", () => {
  it("returns BTC/USDT for query BTC with limit 20 on a Kraken-like market list", () => {
    const rows = searchMarkets(KRAKEN_LIKE, "BTC", 20, "KRAKEN");
    const symbols = rows.map((r) => r.symbol);
    assert.equal(rows.length, 20);
    assert.ok(symbols.includes("BTC/USDT"), symbols.join(","));
    assert.deepEqual(symbols.slice(0, 6), [
      "BTC/USDT",
      "BTC/USD",
      "BTC/USDC",
      "BTC/EUR",
      "BTC/GBP",
      "BTC/JPY",
    ]);
    assert.ok(rows.every((r) => r.venue === "KRAKEN"));
  });

  it("ranks an exact symbol first", () => {
    const rows = searchMarkets(KRAKEN_LIKE, "btc/usd", 20, "KRAKEN");
    assert.equal(rows[0].symbol, "BTC/USD");
  });

  it("collects every match before truncating and skips non-spot markets", () => {
    const loaded = { ...KRAKEN_LIKE, "BTC/USDT:USDT": m("BTC/USDT:USDT", { spot: false }) };
    const all = searchMarkets(loaded, "BTC", 50, "KRAKEN");
    assert.equal(all.length, 27);
    assert.ok(!all.some((r) => r.symbol === "BTC/USDT:USDT"));
  });

  it("finds a market by exact symbol regardless of list order", () => {
    assert.equal(findExactMarket(KRAKEN_LIKE, "btc/usdt", "KRAKEN").symbol, "BTC/USDT");
    assert.equal(findExactMarket(KRAKEN_LIKE, "BTC", "KRAKEN"), null);
    assert.equal(findExactMarket(KRAKEN_LIKE, "DOGE/USDT", "KRAKEN"), null);
  });
});

describe("ccxt bridge market rules for dry-run (P6-2)", () => {
  it("converts decimal-place precision and tick-size precision to steps", () => {
    assert.equal(stepFromPrecision(4, 2), "0.0001");
    assert.equal(stepFromPrecision(0, 2), "1");
    assert.equal(stepFromPrecision(0.01, 4), "0.01");
    assert.equal(stepFromPrecision(5, 3), null);
    assert.equal(stepFromPrecision(undefined, 2), null);
  });

  it("reports steps, limits and fees as decimal strings (fictional values)", () => {
    const market = {
      symbol: "BTC/USDT",
      base: "BTC",
      quote: "USDT",
      active: true,
      precision: { amount: 4, price: 2 },
      limits: { amount: { min: 0.0001, max: 9000 }, price: { min: 0.01 }, cost: { min: 5 } },
      taker: 0.001,
      maker: 0.0008,
    };
    const rules = marketRules(market, "BINANCE", { precisionMode: 2 });
    assert.equal(rules.amountStep, "0.0001");
    assert.equal(rules.priceStep, "0.01");
    assert.equal(rules.minAmount, "0.0001");
    assert.equal(rules.minCost, "5");
    assert.equal(rules.maxCost, null);
    assert.equal(rules.maker, "0.0008");
    assert.equal(rules.taker, "0.001");
    assert.equal(rules.venue, "BINANCE");
  });

  it("falls back to exchange trading fees and marks inactive markets", () => {
    const rules = marketRules(
      { symbol: "ETH/USDT", base: "ETH", quote: "USDT", active: false, precision: { amount: 0.001, price: 0.01 } },
      "KRAKEN",
      { precisionMode: 4, fees: { trading: { taker: 0.002, maker: 0.001 } } },
    );
    assert.equal(rules.active, false);
    assert.equal(rules.amountStep, "0.001");
    assert.equal(rules.taker, "0.002");
    assert.equal(rules.maker, "0.001");
  });
});

describe("ccxt bridge P6-2b testnet security, sandbox enforcement and redaction", () => {
  it("blocks DNS-rebinding Host and browser CSRF Origin/Referer on POST", () => {
    assert.equal(checkBridgeSecurity({ method: "GET", headers: { host: "127.0.0.1:3931" } }).ok, true);
    assert.equal(checkBridgeSecurity({ method: "GET", headers: { host: "evil.example:3931" } }).status, 403);
    assert.equal(
      checkBridgeSecurity({
        method: "POST",
        headers: { host: "127.0.0.1:3931", origin: "https://evil.example", "x-tradingdesk-bridge": "1" },
      }).status,
      403,
    );
    assert.equal(
      checkBridgeSecurity({
        method: "POST",
        headers: { host: "127.0.0.1:3931", referer: "https://evil.example/", "x-tradingdesk-bridge": "1" },
      }).status,
      403,
    );
    assert.equal(
      checkBridgeSecurity({ method: "POST", headers: { host: "127.0.0.1:3931" } }).status,
      403,
    );
    assert.equal(
      checkBridgeSecurity(
        { method: "POST", headers: { host: "127.0.0.1:3931", "x-tradingdesk-bridge": "1" } },
        { expectedToken: "" },
      ).ok,
      true,
    );
    assert.equal(
      checkBridgeSecurity(
        { method: "POST", headers: { host: "127.0.0.1:3931", "x-tradingdesk-bridge": "1" } },
        { expectedToken: "local-shared-secret" },
      ).status,
      403,
    );
    assert.equal(
      checkBridgeSecurity(
        {
          method: "POST",
          headers: {
            host: "127.0.0.1:3931",
            "x-tradingdesk-bridge": "1",
            "x-tradingdesk-bridge-token": "local-shared-secret",
          },
        },
        { expectedToken: "local-shared-secret" },
      ).ok,
      true,
    );
  });

  it("redacts API keys, secrets, passwords, bridge tokens and URL-encoded forms from errors", () => {
    const fakeEnv = {
      CCXT_TESTNET_BINANCE_API_KEY: "FAKE_KEY_999",
      CCXT_TESTNET_BINANCE_SECRET: "FAKE+SECRET/123=",
      CCXT_TESTNET_OKX_PASSWORD: "FAKE_PASS_456",
      CCXT_BRIDGE_TOKEN: "BRIDGE_TOK_789",
    };
    const secrets = collectSecrets(fakeEnv);
    const raw =
      "Auth failed for FAKE_KEY_999 with sig FAKE+SECRET/123= and " +
      encodeURIComponent("FAKE+SECRET/123=") +
      " pass FAKE_PASS_456 tok BRIDGE_TOK_789";
    const safe = redactSecrets(raw, secrets);
    assert.equal(safe.includes("FAKE_KEY_999"), false);
    assert.equal(safe.includes("FAKE+SECRET/123="), false);
    assert.equal(safe.includes(encodeURIComponent("FAKE+SECRET/123=")), false);
    assert.equal(safe.includes("FAKE_PASS_456"), false);
    assert.equal(safe.includes("BRIDGE_TOK_789"), false);
    assert.match(safe, /\[REDACTED\]/);
  });

  it("refuses missing testnet env keys with HTTP 401 and clear Russian message", () => {
    assert.throws(
      () => readTestnetCredentials("binance", {}),
      (err) => err.status === 401 && /CCXT_TESTNET_BINANCE_API_KEY/.test(err.message),
    );
  });

  it("unconditionally calls setSandboxMode(true) and refuses exchanges without sandbox URL", () => {
    const env = {
      CCXT_TESTNET_BINANCE_API_KEY: "TEST_K",
      CCXT_TESTNET_BINANCE_SECRET: "TEST_S",
      CCXT_TESTNET_NOSANDBOX_API_KEY: "TEST_K",
      CCXT_TESTNET_NOSANDBOX_SECRET: "TEST_S",
    };
    let sandboxCalledWith = null;
    class FakeSandboxExchange {
      constructor(opts) {
        this.opts = opts;
        this.urls = { api: "https://mainnet.invalid", test: "https://testnet.invalid" };
      }
      setSandboxMode(flag) {
        sandboxCalledWith = flag;
        this.urls.api = this.urls.test;
      }
    }
    const inst = createTestnetExchange(FakeSandboxExchange, "binance", env);
    assert.equal(sandboxCalledWith, true);
    assert.equal(inst.urls.api, "https://testnet.invalid");

    class FakeNoSandboxExchange {
      constructor() {
        this.urls = { api: "https://mainnet.invalid" };
      }
      setSandboxMode() {}
    }
    assert.equal(hasSandboxUrl(new FakeNoSandboxExchange()), false);
    assert.throws(
      () => createTestnetExchange(FakeNoSandboxExchange, "nosandbox", env),
      (err) => err.status === 501 && /не поддерживает тестовую сеть/.test(err.message),
    );
  });

  it("normalizes ccxt orders into secret-free testnet rows", () => {
    const row = normalizeCcxtOrder(
      {
        id: "tn-101",
        clientOrderId: "cli-1",
        symbol: "BTC/USDT",
        side: "buy",
        type: "limit",
        amount: 0.0015,
        filled: 0,
        price: 10000,
        status: "open",
        datetime: "2027-01-02T00:00:00Z",
      },
      "BINANCE",
    );
    assert.equal(row.orderId, "tn-101");
    assert.equal(row.amount, "0.0015");
    assert.equal(row.price, "10000");
    assert.equal(row.status, "new");
    assert.equal(row.cancellable, true);
    assert.equal(row.testnet, true);
  });
});


describe("ccxt bridge sandbox capability discovery", () => {
  it("reports sandboxTrading without keys and keeps Kraken market data available", async (t) => {
    const tmp = mkdtempSync(path.join(tmpdir(), "ccxt-capability-"));
    let child = null;
    t.after(async () => {
      if (child && child.exitCode === null) {
        const exited = once(child, "exit");
        child.kill();
        await exited;
      }
      rmSync(tmp, { recursive: true, force: true });
    });
    const scripts = path.join(tmp, "scripts");
    const pkg = path.join(tmp, "node_modules", "ccxt");
    mkdirSync(scripts, { recursive: true });
    mkdirSync(pkg, { recursive: true });
    copyFileSync(new URL("./ccxt-bridge.mjs", import.meta.url), path.join(scripts, "ccxt-bridge.mjs"));
    writeFileSync(path.join(pkg, "package.json"), JSON.stringify({ type: "module", exports: "./index.js" }));
    writeFileSync(path.join(pkg, "index.js"), [
      "class Exchange {",
      " constructor() { this.urls = { api: 'https://mainnet.invalid' }; }",
      " setSandboxMode(flag) { if (flag !== true) throw new Error('mainnet forbidden'); this.urls.api = this.urls.test; }",
      " async loadMarkets() { return { 'BTC/USDT': { symbol: 'BTC/USDT', base: 'BTC', quote: 'USDT', spot: true, active: true, precision: { price: 0.01, amount: 0.0001 } } }; }",
      " async fetchTicker() { return { bid: 100, ask: 101, last: 100.5, datetime: '2027-01-02T00:00:00Z' }; }",
      "}",
      "class Sandbox extends Exchange { constructor() { super(); this.urls.test = 'https://testnet.invalid'; } }",
      "class NoMethod extends Exchange { constructor() { super(); this.urls.test = 'https://testnet.invalid'; this.setSandboxMode = undefined; } }",
      "export default { binance: Sandbox, bybit: Sandbox, okx: Sandbox, kraken: Exchange, nomethod: NoMethod };"
    ].join("\n"));
    const probe = net.createServer();
    probe.listen(0, "127.0.0.1");
    await once(probe, "listening");
    const { port } = probe.address();
    await new Promise((resolve) => probe.close(resolve));

    const env = { ...process.env, CCXT_BRIDGE_PORT: String(port) };
    for (const k of Object.keys(env)) {
      if (k.startsWith("CCXT_TESTNET_") || k === "CCXT_BRIDGE_TOKEN") delete env[k];
    }
    // Reproduce macOS temporary directories, where /var is a symlink to /private/var.
    // A junction does not require administrator privileges on Windows.
    const linkedScripts = path.join(tmp, "linked-scripts");
    symlinkSync(scripts, linkedScripts, process.platform === "win32" ? "junction" : "dir");
    child = spawn(process.execPath, [path.join(linkedScripts, "ccxt-bridge.mjs")], {
      env, stdio: ["ignore", "pipe", "pipe"],
    });
    let output = "";
    await new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error("bridge start timeout: " + output)), 10000);
      child.stdout.on("data", (d) => {
        output += String(d);
        if (output.includes("listening on")) { clearTimeout(timer); resolve(); }
      });
      child.stderr.on("data", (d) => { output += String(d); });
      child.once("exit", (code) => { clearTimeout(timer); reject(new Error("bridge exited " + code + ": " + output)); });
    });
    const base = "http://127.0.0.1:" + port + "/v1/exchanges/";
    const get = async (exchange, resource) => {
      const r = await fetch(base + exchange + "/" + resource);
      assert.equal(r.status, 200);
      return r.json();
    };
    for (const [exchange, expected] of [
      ["binance", true], ["bybit", true], ["okx", true], ["kraken", false], ["nomethod", false],
    ]) {
      assert.equal((await get(exchange, "capabilities")).sandboxTrading, expected);
      assert.equal((await get(exchange, "markets?query=BTC")).sandboxTrading, expected);
      const market = await get(exchange, "market?symbol=BTC%2FUSDT");
      assert.equal(market.sandboxTrading, expected);
      assert.equal(market.market.sandboxTrading, expected);
      assert.equal(market.market.symbol, "BTC/USDT");
    }
    await get("kraken", "ticker?symbol=BTC%2FUSDT");
    assert.equal((await fetch(base + "unknown/capabilities")).status, 404);
  });
});
