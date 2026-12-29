export type OverlayPoint = { time: number; value: number };

/** `values[0]` belongs to input bar `begIdx`. */
type TalibOutput = { begIdx: number; values: ArrayLike<number> };

/** Run a TA-Lib function on the closes and put its output on candle times. */
export function talibOverlay(
  times: number[],
  closes: number[],
  indicator: (closes: number[]) => TalibOutput,
): OverlayPoint[] {
  // One NaN close would spoil every later value, so skip such a candle.
  const bars = closes
    .map((close, i) => ({ time: times[i], close }))
    .filter((bar) => Number.isFinite(bar.close));
  if (bars.length === 0) return [];
  const { begIdx, values } = indicator(bars.map((bar) => bar.close));
  return Array.from(values, (value, i) => ({
    time: bars[begIdx + i].time,
    value,
  }));
}
