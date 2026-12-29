import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  clampTimeFrom,
  firstCandleUnix,
  formatFirstCandleDay,
} from "./chart-scale.ts";

describe("firstCandleAt scale", () => {
  it("parses RFC3339 and ignores empty or invalid values", () => {
    assert.equal(firstCandleUnix("2007-07-20T00:00:00Z"), 1_184_889_600);
    assert.equal(firstCandleUnix(null), null);
    assert.equal(firstCandleUnix(""), null);
    assert.equal(firstCandleUnix("not-a-date"), null);
  });

  it("does not let the visible from go before the first daily candle", () => {
    const first = 1_184_889_600;
    assert.equal(clampTimeFrom(1_000_000_000, first), first);
    assert.equal(clampTimeFrom(1_700_000_000, first), 1_700_000_000);
    assert.equal(clampTimeFrom(1_000_000_000, null), 1_000_000_000);
  });

  it("formats the bound as a UTC calendar day for the chart label", () => {
    assert.equal(formatFirstCandleDay("2007-07-20T00:00:00Z"), "2007-07-20");
    assert.equal(formatFirstCandleDay(null), null);
  });
});
