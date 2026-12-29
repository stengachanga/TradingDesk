import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  alignTalibOverlay,
  sliceTalibOutput,
  talibLookback,
  talibValidLength,
} from "./talib-align.ts";
import {
  DEFAULT_INDICATORS,
  clampPeriod,
  getIndicators,
  resetIndicators,
  setIndicators,
} from "./indicators.ts";

describe("TA-Lib lookback", () => {
  it("uses period-1 for SMA and period for RSI", () => {
    assert.equal(talibLookback("sma", 20), 19);
    assert.equal(talibLookback("rsi", 14), 14);
    assert.equal(talibValidLength("sma", 100, 20), 81);
    assert.equal(talibValidLength("rsi", 100, 14), 86);
  });

  it("drops leftover heap values after the real TA-Lib output", () => {
    const padded = [3, 4, 5, 6, 14.8, 0, 0];
    assert.deepEqual(sliceTalibOutput("sma", padded, 7, 5), [3, 4, 5]);
  });

  it("aligns packed output onto candle times after the lookback", () => {
    const times = [10, 20, 30, 40, 50];
    const points = alignTalibOverlay(times, [3, 4], 3);
    assert.deepEqual(points, [
      { time: 40, value: 3 },
      { time: 50, value: 4 },
    ]);
  });
});

describe("indicator settings", () => {
  it("clamps period to TA-Lib's minimum of 2", () => {
    resetIndicators();
    assert.equal(clampPeriod(1), 2);
    assert.equal(clampPeriod(20.4), 20);
    const next = setIndicators({ smaPeriod: 0, rsiOn: false });
    assert.equal(next.smaPeriod, 2);
    assert.equal(next.rsiOn, false);
    assert.equal(getIndicators().smaOn, DEFAULT_INDICATORS.smaOn);
    resetIndicators();
  });
});
