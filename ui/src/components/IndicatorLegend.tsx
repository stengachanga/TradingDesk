import { useSyncExternalStore } from "react";
import {
  getIndicators,
  setIndicators,
  subscribeIndicators,
} from "@/lib/indicators";

export function IndicatorLegend() {
  const settings = useSyncExternalStore(
    subscribeIndicators,
    getIndicators,
    getIndicators,
  );
  return (
    <div
      className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px]"
      data-testid="indicator-legend"
    >
      <label className="flex items-center gap-1 text-[var(--color-muted)]">
        <input
          type="checkbox"
          checked={settings.smaOn}
          onChange={(event) => setIndicators({ smaOn: event.target.checked })}
          data-testid="sma-toggle"
        />
        <span className="text-[#7eb6ff]">SMA</span>
        <input
          type="number"
          min={2}
          max={500}
          value={settings.smaPeriod}
          aria-label="Период SMA"
          data-testid="sma-period"
          onChange={(event) =>
            setIndicators({ smaPeriod: Number(event.target.value) })
          }
          className="h-6 w-12 rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] px-1 font-mono text-[11px] text-[var(--color-text)]"
        />
      </label>
      <label className="flex items-center gap-1 text-[var(--color-muted)]">
        <input
          type="checkbox"
          checked={settings.rsiOn}
          onChange={(event) => setIndicators({ rsiOn: event.target.checked })}
          data-testid="rsi-toggle"
        />
        <span className="text-[#e0b05d]">RSI</span>
        <input
          type="number"
          min={2}
          max={500}
          value={settings.rsiPeriod}
          aria-label="Период RSI"
          data-testid="rsi-period"
          onChange={(event) =>
            setIndicators({ rsiPeriod: Number(event.target.value) })
          }
          className="h-6 w-12 rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] px-1 font-mono text-[11px] text-[var(--color-text)]"
        />
      </label>
      <span className="text-[10px] text-[var(--color-muted)]">TA-Lib</span>
    </div>
  );
}
