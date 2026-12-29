/**
 * Chart history scale (P2-6). `firstCandleAt` is the earliest daily candle
 * the broker has; the time scale must not scroll left of it.
 */

export function firstCandleUnix(
  value: string | null | undefined,
): number | null {
  if (typeof value !== "string" || value.trim().length === 0) return null;
  const ms = Date.parse(value);
  if (!Number.isFinite(ms)) return null;
  return Math.floor(ms / 1000);
}

export function clampTimeFrom(
  from: number,
  firstCandleAt: number | null,
): number {
  if (firstCandleAt == null) return from;
  return Math.max(from, firstCandleAt);
}

export function formatFirstCandleDay(
  value: string | null | undefined,
): string | null {
  const unix = firstCandleUnix(value);
  if (unix == null) return null;
  return new Date(unix * 1000).toISOString().slice(0, 10);
}
