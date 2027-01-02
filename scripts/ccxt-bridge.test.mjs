// P6-1 review fixes: ranked ccxt bridge search and exact market lookup.
// Fixture markets are Kraken-like and use no prices (market metadata only).
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { findExactMarket, searchMarkets } from "./ccxt-bridge.mjs";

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
