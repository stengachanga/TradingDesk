import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  bestPrices,
  fitFrameToDepth,
  parseOrderBookSnapshot,
  spreadLabel,
} from "./orderbook.ts";

describe("orderbook helpers", () => {
  it("parses ladder snapshots and never invents levels from BBO", () => {
    const book = parseOrderBookSnapshot({
      ticker: "SBER",
      venue: "MOEX",
      depth: 10,
      bids: [{ price: "273.97", qty: "10" }],
      asks: [{ price: "273.98", qty: "5" }],
    });
    assert.ok(book);
    assert.equal(book?.bids.length, 1);
    assert.equal(bestPrices(book!).bestBid, "273.97");
    assert.equal(spreadLabel(book!), "0.01");
    assert.equal(parseOrderBookSnapshot({ ticker: "SBER" }), null);
  });

  it("trims a stream frame to the selected depth and refuses a shallower one", () => {
    const levels = Array.from({ length: 10 }, (_, i) => ({ price: String(100 + i), qty: "1" }));
    const frame = { ticker: "SBER", venue: "MOEX", depth: 10, bids: levels, asks: levels };
    assert.equal(fitFrameToDepth(frame, 5)?.bids.length, 5);
    assert.equal(fitFrameToDepth(frame, 5)?.asks.length, 5);
    assert.equal(fitFrameToDepth(frame, 10)?.bids.length, 10);
    assert.equal(fitFrameToDepth(frame, 20), null);
  });
});