/** W-analytics-summary: NAV, returns, P&L and flows for the selected scope (V2-7). */
import {
  formatMoney,
  metricReason,
  metricText,
  signTone,
  type Metric,
} from "@/lib/analytics";
import { AnalyticsToolbar, Notices, SyncStatus, WidgetState, toneClass, useAnalyticsData, useAnalyticsView } from "./shared";

type Summary = {
  scope: string;
  accountKeys: string[];
  baseCurrency: string;
  period: { from: string | null; to: string | null; startSnapshot: string | null; endSnapshot: string | null; days: number | null };
  navStart: string | null;
  navEnd: string | null;
  netExternalFlow: string;
  absolutePnl: string | null;
  twrPct: Metric;
  twrAnnualizedPct: Metric;
  mwrPct: Metric;
  drawdown: { maxDrawdownPct: string | null; reason?: string | null };
  fxComplete: boolean;
  missingFx: Array<{ currency: string; baseCurrency: string; date: string }>;
};

function Cell({
  label,
  value,
  hint,
  tone,
}: {
  label: string;
  value: string;
  hint?: string | null;
  tone?: "pos" | "neg" | "flat";
}) {
  return (
    <div className="min-w-0 rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] px-2 py-1.5">
      <div className="truncate text-[10px] uppercase tracking-wider text-[var(--color-muted)]" title={label}>
        {label}
      </div>
      <div
        className={"truncate font-mono text-[13px] font-semibold " + toneClass(tone ?? "flat")}
        title={hint ? value + " — " + hint : value}
      >
        {value}
      </div>
      {hint && (
        <div className="truncate text-[10px] text-[var(--color-muted)]" title={hint}>
          {hint}
        </div>
      )}
    </div>
  );
}

export function AnalyticsSummary() {
  const { data, error, loading } = useAnalyticsData<Summary>("summary");
  const view = useAnalyticsView();
  const cur = data?.baseCurrency ?? view.baseCurrency;
  return (
    <section className="flex h-full min-h-0 flex-col" data-analytics-widget="summary">
      <AnalyticsToolbar />
      <SyncStatus />
      <Notices payload={data} />
      <WidgetState loading={loading} error={error}>
        {data && (
          <div className="grid min-h-0 flex-1 auto-rows-min grid-cols-2 gap-1.5 overflow-auto p-2">
            <Cell label="На конец периода" value={formatMoney(data.navEnd, cur)} hint={data.period.endSnapshot} />
            <Cell label="На начало периода" value={formatMoney(data.navStart, cur)} hint={data.period.startSnapshot} />
            <Cell
              label="Абсолютный P&L"
              value={formatMoney(data.absolutePnl, cur, true)}
              tone={signTone(data.absolutePnl)}
              hint={data.absolutePnl === null ? "нет данных" : null}
            />
            <Cell
              label="Внешние потоки"
              value={formatMoney(data.netExternalFlow, cur, true)}
              tone={signTone(data.netExternalFlow)}
            />
            <Cell label="TWR" value={metricText(data.twrPct)} tone={signTone(data.twrPct?.value)} hint={metricReason(data.twrPct)} />
            <Cell
              label="TWR годовых"
              value={metricText(data.twrAnnualizedPct)}
              tone={signTone(data.twrAnnualizedPct?.value)}
              hint={metricReason(data.twrAnnualizedPct)}
            />
            <Cell label="MWR (XIRR)" value={metricText(data.mwrPct)} tone={signTone(data.mwrPct?.value)} hint={metricReason(data.mwrPct)} />
            <Cell
              label="Макс. просадка"
              value={data.drawdown?.maxDrawdownPct ? formatDrawdown(data.drawdown.maxDrawdownPct) : "—"}
              tone={data.drawdown?.maxDrawdownPct && Number(data.drawdown.maxDrawdownPct) !== 0 ? "neg" : "flat"}
              hint={data.drawdown?.maxDrawdownPct ? null : metricReason({ value: null, reason: data.drawdown?.reason })}
            />
          </div>
        )}
      </WidgetState>
    </section>
  );
}

function formatDrawdown(value: string): string {
  return metricText({ value }, "pct");
}
