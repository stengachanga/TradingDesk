/** W-equity-curve: NAV / TWR index and drawdown on lightweight-charts (V2-7). */
import { useEffect, useMemo, useRef, useState } from "react";
import {
  AreaSeries,
  ColorType,
  HistogramSeries,
  LineSeries,
  createChart,
  type IChartApi,
  type MouseEventParams,
  type Time,
} from "lightweight-charts";
import { formatDecimal, formatMoney, formatPct, metricText, type Metric } from "@/lib/analytics";
import { AnalyticsToolbar, Notices, WidgetState, useAnalyticsData } from "./shared";

type Point = {
  date: string;
  nav: string | null;
  externalFlow: string;
  periodReturn: string | null;
  twrIndex: string | null;
  drawdownPct: string | null;
  complete: boolean;
};

type Curve = {
  accountKeys: string[];
  baseCurrency: string;
  points: Point[];
  drawdown: {
    maxDrawdownPct: string | null;
    peakDate: string | null;
    troughDate: string | null;
    recoveryDate: string | null;
    recovered: boolean;
    currentDrawdownPct: string | null;
    reason?: string | null;
  };
  twrPct: Metric;
  benchmark?: { seriesId: string; benchmarkReturnPct: string | null; excessReturnPct: string | null } | null;
  fxComplete: boolean;
  missingFx: Array<{ currency: string; baseCurrency: string; date: string }>;
};

type Hover = { point: Point; x: number; y: number };

export function EquityCurve() {
  const { data, error, loading } = useAnalyticsData<Curve>("equity-curve");
  const host = useRef<HTMLDivElement | null>(null);
  const chartRef = useRef<IChartApi | null>(null);
  const [hover, setHover] = useState<Hover | null>(null);
  const [mode, setMode] = useState<"nav" | "index">("nav");
  const points = useMemo(() => data?.points ?? [], [data]);

  useEffect(() => {
    const node = host.current;
    if (!node || points.length === 0) {
      chartRef.current?.remove();
      chartRef.current = null;
      return;
    }
    const chart = createChart(node, {
      autoSize: true,
      layout: {
        background: { type: ColorType.Solid, color: "#080b10" },
        textColor: "#8b95a5",
        fontSize: 10,
        panes: { separatorColor: "#232b36", enableResize: false },
      },
      grid: { vertLines: { color: "#1a212b" }, horzLines: { color: "#1a212b" } },
      rightPriceScale: { borderColor: "#232b36" },
      timeScale: { borderColor: "#232b36" },
      crosshair: { horzLine: { labelBackgroundColor: "#3d9cf0" }, vertLine: { labelBackgroundColor: "#3d9cf0" } },
    });
    const byDate = new Map(points.map((p) => [p.date, p]));
    if (mode === "nav") {
      const nav = chart.addSeries(AreaSeries, {
        lineColor: "#3d9cf0",
        topColor: "rgba(61,156,240,0.35)",
        bottomColor: "rgba(61,156,240,0.02)",
        lineWidth: 2,
        priceLineVisible: false,
      });
      nav.setData(
        points
          .filter((p) => p.nav !== null)
          .map((p) => ({ time: p.date as Time, value: Number(p.nav) })),
      );
    } else {
      const idx = chart.addSeries(LineSeries, { color: "#3d9cf0", lineWidth: 2, priceLineVisible: false });
      idx.setData(
        points
          .filter((p) => p.twrIndex !== null)
          .map((p) => ({ time: p.date as Time, value: Number(p.twrIndex) })),
      );
    }
    const dd = chart.addSeries(
      HistogramSeries,
      { color: "rgba(224,93,93,0.7)", priceLineVisible: false, base: 0 },
      1,
    );
    dd.setData(
      points
        .filter((p) => p.drawdownPct !== null)
        .map((p) => ({ time: p.date as Time, value: Number(p.drawdownPct) })),
    );
    const panes = chart.panes();
    if (panes.length > 1) {
      panes[0].setStretchFactor(3);
      panes[1].setStretchFactor(1);
    }
    chart.timeScale().fitContent();
    const onMove = (param: MouseEventParams<Time>) => {
      if (!param.point || param.time === undefined) {
        setHover(null);
        return;
      }
      const point = byDate.get(String(param.time));
      if (!point) {
        setHover(null);
        return;
      }
      setHover({ point, x: param.point.x, y: param.point.y });
    };
    chart.subscribeCrosshairMove(onMove);
    chartRef.current = chart;
    return () => {
      chart.unsubscribeCrosshairMove(onMove);
      chart.remove();
      chartRef.current = null;
      setHover(null);
    };
  }, [points, mode]);

  const cur = data?.baseCurrency ?? "RUB";
  const dd = data?.drawdown;
  return (
    <section className="flex h-full min-h-0 flex-col" data-analytics-widget="equity-curve">
      <AnalyticsToolbar />
      <Notices payload={data} />
      <WidgetState loading={loading} error={error}>
        {data && (
          <>
            <div className="flex h-6 shrink-0 items-center gap-3 overflow-hidden px-2 text-[11px] text-[var(--color-muted)]">
              <div className="flex shrink-0 gap-0.5">
                {(["nav", "index"] as const).map((m) => (
                  <button
                    key={m}
                    type="button"
                    onClick={() => setMode(m)}
                    className={
                      "rounded-sm px-1.5 text-[10px] font-semibold " +
                      (mode === m ? "bg-[var(--color-panel-2)] text-[var(--color-text)]" : "hover:text-[var(--color-text)]")
                    }
                  >
                    {m === "nav" ? "NAV" : "Индекс TWR"}
                  </button>
                ))}
              </div>
              <span className="truncate">
                TWR <span className="font-mono text-[var(--color-text)]">{metricText(data.twrPct)}</span>
              </span>
              <span className="truncate">
                Макс. просадка{" "}
                <span className="font-mono text-[var(--color-ask)]">
                  {dd?.maxDrawdownPct ? formatPct(dd.maxDrawdownPct, false) : "—"}
                </span>
              </span>
              {dd?.troughDate && <span className="truncate">дно {dd.troughDate}</span>}
            </div>
            <div className="relative min-h-0 flex-1">
              <div ref={host} className="absolute inset-0" data-analytics-chart="equity" />
              {points.length === 0 && !loading && (
                <div className="absolute inset-0 flex items-center justify-center text-[12px] text-[var(--color-muted)]">
                  Нет точек кривой капитала
                </div>
              )}
              {hover && (
                <div
                  data-analytics-tooltip="equity"
                  className="pointer-events-none absolute z-10 min-w-[150px] rounded-sm border border-[var(--color-line)] bg-[var(--color-panel-2)]/95 px-2 py-1 text-[11px] shadow-lg"
                  style={{
                    left: Math.min(hover.x + 12, Math.max(0, (host.current?.clientWidth ?? 300) - 180)),
                    top: Math.max(4, hover.y - 10),
                  }}
                >
                  <div className="font-mono text-[var(--color-text)]">{hover.point.date}</div>
                  <div className="flex justify-between gap-3">
                    <span className="text-[var(--color-muted)]">NAV</span>
                    <span className="font-mono">{formatMoney(hover.point.nav, cur)}</span>
                  </div>
                  <div className="flex justify-between gap-3">
                    <span className="text-[var(--color-muted)]">Индекс TWR</span>
                    <span className="font-mono">{formatDecimal(hover.point.twrIndex, { maxFraction: 4 })}</span>
                  </div>
                  <div className="flex justify-between gap-3">
                    <span className="text-[var(--color-muted)]">Доходность</span>
                    <span className="font-mono">{hover.point.periodReturn ? formatPct(hover.point.periodReturn) : "—"}</span>
                  </div>
                  <div className="flex justify-between gap-3">
                    <span className="text-[var(--color-muted)]">Внешний поток</span>
                    <span className="font-mono">{formatMoney(hover.point.externalFlow, cur, true)}</span>
                  </div>
                  <div className="flex justify-between gap-3">
                    <span className="text-[var(--color-muted)]">Просадка</span>
                    <span className="font-mono">{hover.point.drawdownPct ? formatPct(hover.point.drawdownPct, false) : "—"}</span>
                  </div>
                  {!hover.point.complete && <div className="text-[#f0c674]">неполные данные</div>}
                </div>
              )}
            </div>
          </>
        )}
      </WidgetState>
    </section>
  );
}
