import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  BACKTEST_DISCLAIMER_LINES,
  buildSampleFictionalCsv,
  defaultStrategyParams,
  formatNumVal,
  formatPctVal,
  parseDateToUnix,
} from "./backtest.ts";

describe("W-backtest helpers (P6-3)", () => {
  it("provides Russian disclaimers and strategy defaults", () => {
    assert.ok(BACKTEST_DISCLAIMER_LINES[0].includes("не гарантируют"));
    assert.ok(BACKTEST_DISCLAIMER_LINES[1].includes("провайдера данных"));
    assert.equal(defaultStrategyParams("sma_cross").fastPeriod, 5);
    assert.equal(defaultStrategyParams("rsi_reversion").period, 14);
    assert.equal(defaultStrategyParams("limit_grid").takeProfitBps, 100);
  });

  it("generates valid fictional CSV and formats metrics", () => {
    const csv = buildSampleFictionalCsv(10);
    const lines = csv.split("\n");
    assert.equal(lines.length, 11);
    assert.equal(lines[0], "time,open,high,low,close,volume");
    assert.equal(formatPctVal(12.345), "+12.35%");
    assert.equal(formatPctVal(-3.2), "-3.20%");
    assert.equal(formatPctVal(null), "—");
    assert.equal(formatNumVal(1.567, 2), "1.57");
    assert.equal(parseDateToUnix("2026-01-01"), 1767225600);
    assert.equal(parseDateToUnix(""), undefined);
  });
});
