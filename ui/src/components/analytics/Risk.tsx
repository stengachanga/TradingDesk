/** W-risk: volatility, Sharpe, Sortino and drawdown details (V2-7). */
import { formatPct, metricReason, metricText, reasonLabel, type Metric } from "@/lib/analytics";
import { AnalyticsToolbar, Notices, WidgetState, useAnalyticsData } from "./shared";

type Summary = {
  accountKeys: string[];
  baseCurrency: string;
  risk: {
    observations: number;
    annualizedVolatilityPct: string | null;
    sharpe: string | null;
    sortino: string | null;
    riskFreeRatePct: string;
    annualizationDays: number;
    reason?: string | null;
  };
  drawdown: {
    maxDrawdownPct: string | null;
    peakDate: string | null;
    troughDate: string | null;
    recoveryDate: string | null;
    recovered: boolean;
    durationDays: number | null;
    currentDrawdownPct: string | null;
    reason?: string | null;
  };
  benchmark?: { seriesId: string; benchmarkReturnPct: string | null; excessReturnPct: string | null; reason?: string | null } | null;
  twrPct: Metric;
  fxComplete: boolean;
  missingFx: Array<{ currency: string; baseCurrency: string; date: string }>;
};

function Row({ label, value, hint }: { label: string; value: string; hint?: string | null }) {
  return (
    <div className="flex items-baseline justify-between gap-2 border-b border-[var(--color-line)]/50 py-[2px] text-[11px]">
      <span className="min-w-0 truncate text-[var(--color-muted)]" title={label}>
        {label}
      </span>
      <span className="flex min-w-0 shrink-0 items-baseline gap-1.5">
        {hint && (
          <span className="max-w-[120px] truncate text-[10px] text-[var(--color-muted)]" title={hint}>
            {hint}
          </span>
        )}
        <span className="whitespace-nowrap font-mono text-[var(--color-text)]">{value}</span>
      </span>
    </div>
  );
}

export function Risk() {
  const { data, error, loading } = useAnalyticsData<Summary>("summary");
  const risk = data?.risk;
  const dd = data?.drawdown;
  const riskReason = risk?.reason ? reasonLabel(risk.reason) : null;
  const ddReason = dd && dd.maxDrawdownPct === null ? reasonLabel(dd.reason) : null;
  return (
    <section className="flex h-full min-h-0 flex-col" data-analytics-widget="risk">
      <AnalyticsToolbar />
      <Notices payload={data} />
      <WidgetState loading={loading} error={error}>
        {data && risk && dd && (
          <div className="min-h-0 flex-1 overflow-auto px-2 py-1">
            <Row
              label="Волатильность (год.)"
              value={risk.annualizedVolatilityPct ? formatPct(risk.annualizedVolatilityPct, false) : "—"}
              hint={risk.annualizedVolatilityPct ? null : riskReason}
            />
            <Row
              label="Коэффициент Шарпа"
              value={risk.sharpe ? metricText({ value: risk.sharpe }, "ratio") : "—"}
              hint={risk.sharpe ? null : riskReason}
            />
            <Row
              label="Коэффициент Сортино"
              value={risk.sortino ? metricText({ value: risk.sortino }, "ratio") : "—"}
              hint={risk.sortino ? null : riskReason}
            />
            <Row label="Наблюдений" value={String(risk.observations)} hint={"безрисковая ставка " + formatPct(risk.riskFreeRatePct, false)} />
            <Row
              label="Максимальная просадка"
              value={dd.maxDrawdownPct ? formatPct(dd.maxDrawdownPct, false) : "—"}
              hint={ddReason}
            />
            <Row
              label="Текущая просадка"
              value={dd.currentDrawdownPct ? formatPct(dd.currentDrawdownPct, false) : "—"}
            />
            <Row label="Пик → дно" value={(dd.peakDate ?? "—") + " → " + (dd.troughDate ?? "—")} />
            <Row
              label="Восстановление"
              value={dd.recovered ? (dd.recoveryDate ?? "—") : dd.maxDrawdownPct ? "не восстановлена" : "—"}
            />
            <Row label="Длительность, дней" value={dd.durationDays === null ? "—" : String(dd.durationDays)} />
            {data.benchmark && (
              <Row
                label={"Превышение над " + data.benchmark.seriesId}
                value={data.benchmark.excessReturnPct ? formatPct(data.benchmark.excessReturnPct) : "—"}
                hint={data.benchmark.excessReturnPct ? null : metricReason({ value: null, reason: data.benchmark.reason })}
              />
            )}
          </div>
        )}
      </WidgetState>
    </section>
  );
}
