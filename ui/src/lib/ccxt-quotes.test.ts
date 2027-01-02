import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  CCXT_QUOTE_MAX_INSTRUMENTS,
  CCXT_QUOTE_POLL_MS,
  ccxtQuoteTargets,
  ccxtQuoteUrl,
  ccxtVenueOfAccount,
  liveQuoteFromCcxt,
  mergeQuoteOverlay,
  pollCcxtQuotes,
} from "./ccxt-quotes.ts";
import { indexQuotes, quoteKey, type LiveQuote } from "./quotes.ts";

const btc = { ticker: "BTC/USDT", venue: "BINANCE", name: "Bitcoin / Tether (BINANCE)" };
const eth = { ticker: "ETH/USDT", venue: "BINANCE", name: "Ether / Tether (BINANCE)" };
const sber = { ticker: "SBER", venue: "MOEX", name: "Sberbank" };

describe("P6-1 ccxt quotes for W-watch and chart BBO", () => {
  it("detects the venue of an active ccxt account only", () => {
    assert.equal(ccxtVenueOfAccount("ccxt-bin:ccxt:BINANCE"), "BINANCE");
    assert.equal(ccxtVenueOfAccount("default:tinvest:123"), null);
    assert.equal(ccxtVenueOfAccount(null), null);
  });

  it("polls only rows on the ccxt venue, selected first, without duplicates, bounded", () => {
    const targets = ccxtQuoteTargets("BINANCE", [sber, btc, eth], [eth]);
    assert.deepEqual(targets.map((r) => r.ticker), ["ETH/USDT", "BTC/USDT"]);
    assert.deepEqual(ccxtQuoteTargets(null, [btc], []), []);
    const many = Array.from({ length: 40 }, (_, i) => ({
      ticker: "C" + i + "/USDT",
      venue: "BINANCE",
      name: "x",
    }));
    assert.equal(ccxtQuoteTargets("BINANCE", many, []).length, CCXT_QUOTE_MAX_INSTRUMENTS);
    assert.ok(CCXT_QUOTE_POLL_MS >= 2000 && CCXT_QUOTE_POLL_MS <= 5000);
  });

  it("builds a unary /api/quote URL with the ccxt accountKey", () => {
    const url = ccxtQuoteUrl("ccxt-bin:ccxt:BINANCE", btc);
    assert.ok(url.startsWith("/api/quote?"));
    const params = new URLSearchParams(url.split("?")[1]);
    assert.equal(params.get("ticker"), "BTC/USDT");
    assert.equal(params.get("venue"), "BINANCE");
    assert.equal(params.get("accountKey"), "ccxt-bin:ccxt:BINANCE");
  });

  it("merges polled ccxt quotes into the SSE quote map used by widgets", async () => {
    const sse: LiveQuote[] = [
      { ticker: "SBER", venue: "MOEX", name: "Sberbank", bid: "1.00", ask: "1.01", last: "1.00" },
    ];
    const calls: string[] = [];
    const fetcher = async (url: string) => {
      calls.push(url);
      const ticker = new URLSearchParams(url.split("?")[1]).get("ticker");
      // Fictitious prices.
      return ticker === "BTC/USDT"
        ? { ticker, venue: "BINANCE", bid: "10000.00", ask: "10005.00", last: "10002.50" }
        : { isError: true };
    };
    const polled = await pollCcxtQuotes(
      "ccxt-bin:ccxt:BINANCE",
      [btc, eth],
      new AbortController().signal,
      fetcher,
    );
    assert.equal(calls.length, 2);
    assert.equal(polled.length, 1);
    const merged = mergeQuoteOverlay(indexQuotes(sse), polled);
    const q = merged.get(quoteKey("BTC/USDT", "BINANCE"));
    assert.equal(q?.bid, "10000.00");
    assert.equal(q?.ask, "10005.00");
    assert.equal(merged.get(quoteKey("SBER", "MOEX"))?.bid, "1.00");
    assert.equal(liveQuoteFromCcxt({ isError: true }, btc), null);
  });
});
