import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { bestPrices, parseOrderBookSnapshot, spreadLabel } from "./orderbook.ts";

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
});