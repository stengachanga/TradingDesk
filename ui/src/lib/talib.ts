/**
 * TA-Lib SMA and RSI via the BSD-3-Clause WASM port (`talib-web`).
 * We do not ship a hand-rolled RSI.
 */
import { init, SMA, RSI } from "talib-web";
import {
  alignTalibOverlay,
  sliceTalibOutput,
  talibLookback,
  type OverlayPoint,
} from "./talib-align";

import wasmUrl from "talib-web/lib/talib.wasm?url";

let ready: Promise<void> | null = null;

export function ensureTalib(): Promise<void> {
  if (!ready) {
    ready = init(wasmUrl).then(() => undefined);
  }
  return ready;
}

export async function smaOverlay(
  times: number[],
  closes: number[],
  period: number,
): Promise<OverlayPoint[]> {
  await ensureTalib();
  const raw = SMA({ inReal: closes, timePeriod: period }).output;
  const values = sliceTalibOutput("sma", raw, closes.length, period);
  return alignTalibOverlay(times, values, talibLookback("sma", period));
}

export async function rsiOverlay(
  times: number[],
  closes: number[],
  period: number,
): Promise<OverlayPoint[]> {
  await ensureTalib();
  const raw = RSI({ inReal: closes, timePeriod: period }).output;
  const values = sliceTalibOutput("rsi", raw, closes.length, period);
  return alignTalibOverlay(times, values, talibLookback("rsi", period));
}
