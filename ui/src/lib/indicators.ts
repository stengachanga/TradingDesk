/**
 * Shared SMA/RSI settings for W-chart legend and W-indicators (P2-4).
 */

export type IndicatorId = "sma" | "rsi";

export type IndicatorSettings = {
  smaOn: boolean;
  smaPeriod: number;
  rsiOn: boolean;
  rsiPeriod: number;
};

export const DEFAULT_INDICATORS: IndicatorSettings = {
  smaOn: true,
  smaPeriod: 20,
  rsiOn: true,
  rsiPeriod: 14,
};

const MIN_PERIOD = 2;
const MAX_PERIOD = 500;

let current: IndicatorSettings = { ...DEFAULT_INDICATORS };
const listeners = new Set<() => void>();

export function clampPeriod(value: number): number {
  if (!Number.isFinite(value)) return MIN_PERIOD;
  return Math.min(MAX_PERIOD, Math.max(MIN_PERIOD, Math.round(value)));
}

export function getIndicators(): IndicatorSettings {
  return current;
}

export function subscribeIndicators(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function setIndicators(patch: Partial<IndicatorSettings>): IndicatorSettings {
  current = {
    smaOn: patch.smaOn ?? current.smaOn,
    rsiOn: patch.rsiOn ?? current.rsiOn,
    smaPeriod: clampPeriod(patch.smaPeriod ?? current.smaPeriod),
    rsiPeriod: clampPeriod(patch.rsiPeriod ?? current.rsiPeriod),
  };
  for (const listener of listeners) listener();
  return current;
}

export function resetIndicators(): IndicatorSettings {
  return setIndicators({ ...DEFAULT_INDICATORS });
}
