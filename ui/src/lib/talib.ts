/**
 * TA-Lib SMA and RSI via the official npm package `ta-lib` (BSD-3-Clause).
 * We do not ship a hand-rolled RSI.
 */
import { rsi, sma } from "ta-lib/js";
import { talibOverlay, type OverlayPoint } from "./talib-align.ts";

export async function smaOverlay(
  times: number[],
  closes: number[],
  period: number,
): Promise<OverlayPoint[]> {
  return talibOverlay(times, closes, (c) => sma(c, { timePeriod: period }));
}

export async function rsiOverlay(
  times: number[],
  closes: number[],
  period: number,
): Promise<OverlayPoint[]> {
  return talibOverlay(times, closes, (c) => rsi(c, { timePeriod: period }));
}
