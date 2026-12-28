/**
 * Align TA-Lib outputs (valid values packed at the start of the array, with
 * leftover heap bytes after outNBElement) onto candle times.
 *
 * TA-Lib lookback: SMA = period - 1, RSI = period.
 * https://ta-lib.org/ — BSD-3-Clause.
 */

export type OverlayPoint = { time: number; value: number };

export function talibValidLength(
  kind: "sma" | "rsi",
  inputLength: number,
  period: number,
): number {
  if (period < 2 || inputLength <= 0) return 0;
  if (kind === "sma") return Math.max(0, inputLength - period + 1);
  return Math.max(0, inputLength - period);
}

export function talibLookback(kind: "sma" | "rsi", period: number): number {
  if (period < 2) return 0;
  return kind === "sma" ? period - 1 : period;
}

/** Slice the wrapper's full-length array to the real TA-Lib output. */
export function sliceTalibOutput(
  kind: "sma" | "rsi",
  output: number[],
  inputLength: number,
  period: number,
): number[] {
  const n = talibValidLength(kind, inputLength, period);
  return output.slice(0, n).filter((value) => Number.isFinite(value));
}

export function alignTalibOverlay(
  times: number[],
  values: number[],
  lookback: number,
): OverlayPoint[] {
  const points: OverlayPoint[] = [];
  for (let i = 0; i < values.length; i += 1) {
    const time = times[i + lookback];
    const value = values[i];
    if (time == null || !Number.isFinite(value)) {
      continue;
    }
    points.push({ time, value });
  }
  return points;
}
