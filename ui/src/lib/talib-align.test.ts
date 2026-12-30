import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { rsiOverlay, smaOverlay } from "./talib.ts";
import type { OverlayPoint } from "./talib-align.ts";
import {
  DEFAULT_INDICATORS,
  clampPeriod,
  getIndicators,
  resetIndicators,
  setIndicators,
} from "./indicators.ts";

describe("TA-Lib overlays", () => {
  const times = [10, 20, 30, 40, 50, 60, 70];
  const closes = [10, 11, 10.5, 12, 11.25, 13, 12.5];
  const rounded = (points: OverlayPoint[]) =>
    points.map(({ time, value }) => ({ time, value: Number(value.toFixed(6)) }));

  it("puts SMA on the candles from bar period-1", async () => {
    assert.deepEqual(rounded(await smaOverlay(times, closes, 3)), [
      { time: 30, value: 10.5 },
      { time: 40, value: 11.166667 },
      { time: 50, value: 11.25 },
      { time: 60, value: 12.083333 },
      { time: 70, value: 12.25 },
    ]);
  });

  it("puts Wilder's RSI on the candles from bar period", async () => {
    assert.deepEqual(rounded(await rsiOverlay(times, closes, 3)), [
      { time: 40, value: 83.333333 },
      { time: 50, value: 60.606061 },
      { time: 60, value: 79.844961 },
      { time: 70, value: 66.025641 },
    ]);
  });

  it("reads RSI as neutral while the price has not moved", async () => {
    const points = await rsiOverlay(times, [5, 5, 5, 5, 5, 5, 5], 5);
    assert.deepEqual(points, [
      { time: 60, value: 50 },
      { time: 70, value: 50 },
    ]);
  });

  it("skips a candle whose close is not a number", async () => {
    const gapTimes = [...times.slice(0, 4), 45, ...times.slice(4)];
    const gapCloses = [...closes.slice(0, 4), NaN, ...closes.slice(4)];
    for (const overlay of [smaOverlay, rsiOverlay]) {
      assert.deepEqual(
        await overlay(gapTimes, gapCloses, 3),
        await overlay(times, closes, 3),
      );
    }
  });

  it("returns no points when the history is too short", async () => {
    assert.deepEqual(await smaOverlay([], [], 3), []);
    assert.deepEqual(await smaOverlay(times, closes, 8), []);
    assert.deepEqual(await rsiOverlay(times, closes, 7), []);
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
