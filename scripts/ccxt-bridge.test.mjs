// P6-1 review fixes: ranked ccxt bridge search and exact market lookup.
// Fixture markets are Kraken-like and use no prices (market metadata only).
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { findExactMarket, marketRules, searchMarkets, stepFromPrecision } from "./ccxt-bridge.mjs";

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
