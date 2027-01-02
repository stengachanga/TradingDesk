/** W-backtest: deterministic historical strategy backtester (P6-3, read-only). */
import { useEffect, useRef, useState } from "react";
import { AreaSeries, ColorType, createChart, type IChartApi, type Time } from "lightweight-charts";
import { ErrorBanner } from "@/components/ErrorBanner";
import { extractApiError, isApiErrorBody, type ApiErrorEnvelope } from "@/lib/errors";
import { activeAccount, useAccountState } from "@/lib/accounts";
import {
  BACKTEST_DISCLAIMER_LINES,
  STRATEGY_OPTIONS,
  buildSampleFictionalCsv,
  defaultStrategyParams,
  formatNumVal,
  formatPctVal,
  formatUnixUtc,
  parseDateToUnix,
  type BacktestExports,
  type BacktestResult,
  type BacktestStrategyId,
} from "@/lib/backtest";

type BacktestProps = {
  ticker: string;
  venue?: string;
};

type JobStatusResponse = {
  jobId?: string;
  status?: "running" | "done" | "cancelled" | "error";
  progressPct?: number;
  barsProcessed?: number;
  totalBars?: number;
  result?: BacktestResult;
  exports?: BacktestExports;
  error?: ApiErrorEnvelope;
};

function downloadTextFile(filename: string, content: string, mime: string) {
  const blob = new Blob([content], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export function Backtest({ ticker, venue }: BacktestProps) {
  const accountState = useAccountState();
  const account = activeAccount(accountState);
  const isCrypto = account?.brokerId === "ccxt";

  const [source, setSource] = useState<"adapter" | "csv">("adapter");
  const [strategy, setStrategy] = useState<BacktestStrategyId>("sma_cross");
  const [params, setParams] = useState<Record<string, string | number>>(() =>
    defaultStrategyParams("sma_cross"),
  );
  const [interval, setIntervalVal] = useState("D");
  const [fromDate, setFromDate] = useState("");
  const [toDate, setToDate] = useState("");
  const [initialCash, setInitialCash] = useState("100000");
  const [commissionBps, setCommissionBps] = useState("5");
  const [slippageBps, setSlippageBps] = useState("2");
  const [lotSize, setLotSize] = useState(isCrypto ? "0.0001" : "1");
  const [priceStep, setPriceStep] = useState("0.01");
  const [fractional, setFractional] = useState(isCrypto);
  const [csvText, setCsvText] = useState("");

  const [running, setRunning] = useState(false);
  const [jobId, setJobId] = useState<string | null>(null);
  const [progressPct, setProgressPct] = useState(0);
  const [result, setResult] = useState<BacktestResult | null>(null);
  const [exportsData, setExportsData] = useState<BacktestExports | null>(null);
  const [error, setError] = useState<ApiErrorEnvelope | null>(null);

  const chartHost = useRef<HTMLDivElement | null>(null);
  const chartRef = useRef<IChartApi | null>(null);
  const pollTimer = useRef<number | null>(null);

  useEffect(() => {
    setFractional(isCrypto);
    setLotSize(isCrypto ? "0.0001" : "1");
  }, [isCrypto]);

  useEffect(() => {
    return () => {
      if (pollTimer.current != null) window.clearTimeout(pollTimer.current);
      chartRef.current?.remove();
    };
  }, []);

  useEffect(() => {
    const node = chartHost.current;
    const pts = result?.equityCurve ?? [];
    if (!node || pts.length === 0) {
      chartRef.current?.remove();
      chartRef.current = null;
      return;
    }
    chartRef.current?.remove();
    const chart = createChart(node, {
      autoSize: true,
      layout: {
        background: { type: ColorType.Solid, color: "#080b10" },
        textColor: "#8b95a5",
        fontSize: 10,
      },
      grid: {
        vertLines: { color: "#1a212b" },
        horzLines: { color: "#1a212b" },
      },
      rightPriceScale: { borderColor: "#232b36" },
      timeScale: { borderColor: "#232b36", timeVisible: true },
    });
    const series = chart.addSeries(AreaSeries, {
      lineColor: "#38bdf8",
      topColor: "rgba(56, 189, 248, 0.25)",
      bottomColor: "rgba(56, 189, 248, 0.02)",
      lineWidth: 2,
    });
    series.setData(
      pts.map((p) => ({
        time: p.time as Time,
        value: p.equity,
      })),
    );
    chart.timeScale().fitContent();
    chartRef.current = chart;
    return () => {
      chart.remove();
      chartRef.current = null;
    };
  }, [result]);

  function onStrategyChange(next: BacktestStrategyId) {
    setStrategy(next);
    setParams(defaultStrategyParams(next));
  }

  async function pollStatus(id: string) {
    try {
      const resp = await fetch(`/api/backtest/status?jobId=${encodeURIComponent(id)}`);
      const body = (await resp.json()) as JobStatusResponse;
      if (!resp.ok || isApiErrorBody(body)) {
        setError(extractApiError(body, "Unavailable", "Не удалось получить статус бэктеста."));
        setRunning(false);
        return;
      }
      if (body.status === "running") {
        setProgressPct(Math.round(body.progressPct ?? 0));
        pollTimer.current = window.setTimeout(() => void pollStatus(id), 150);
        return;
      }
      setRunning(false);
      setProgressPct(100);
      if (body.status === "done" && body.result) {
        setResult(body.result);
        setExportsData(body.exports ?? null);
      } else if (body.status === "cancelled") {
        if (body.result) setResult(body.result);
      } else if (body.error) {
        setError(body.error);
      }
    } catch {
      setRunning(false);
      setError({
        isError: true,
        code: "Unavailable",
        message: "Локальный feed не отвечает на /api/backtest/status.",
        retryable: true,
      });
    }
  }

  async function runBacktest() {
    if (running) return;
    setRunning(true);
    setError(null);
    setProgressPct(0);
    setResult(null);
    setExportsData(null);

    const parsedParams: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(params)) {
      if (k === "orderType") parsedParams[k] = v;
      else parsedParams[k] = Number(v);
    }

    const payload: Record<string, unknown> = {
      source,
      ticker: ticker || "DEMO",
      venue: venue || (isCrypto ? "BINANCE" : "MOEX"),
      accountKey: account?.accountKey ?? undefined,
      interval,
      strategy,
      params: parsedParams,
      initialCash: Number(initialCash) || 100000,
      commissionBps: Number(commissionBps) || 0,
      slippageBps: Number(slippageBps) || 0,
      lotSize: Number(lotSize) || (fractional ? 0.0001 : 1),
      priceStep: Number(priceStep) || 0.01,
      fractional,
      from: parseDateToUnix(fromDate),
      to: parseDateToUnix(toDate),
      ...(source === "csv" ? { csv: csvText } : {}),
    };

    try {
      const resp = await fetch("/api/backtest/run", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(payload),
      });
      const body = (await resp.json()) as JobStatusResponse;
      if (!resp.ok || isApiErrorBody(body)) {
        setError(extractApiError(body, "Unavailable", "Запуск бэктеста не удался."));
        setRunning(false);
        return;
      }
      if (body.status === "done" && body.result) {
        setResult(body.result);
        setExportsData(body.exports ?? null);
        setRunning(false);
        setProgressPct(100);
        return;
      }
      if (body.jobId) {
        setJobId(body.jobId);
        void pollStatus(body.jobId);
      } else {
        setRunning(false);
      }
    } catch {
      setRunning(false);
      setError({
        isError: true,
        code: "Unavailable",
        message: "Локальный feed не отвечает на /api/backtest/run.",
        retryable: true,
      });
    }
  }

  async function cancelBacktest() {
    if (!jobId) return;
    try {
      await fetch("/api/backtest/cancel", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ jobId }),
      });
    } catch {
      /* ignore */
    }
  }

  function handleCsvFile(file: File | null) {
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") setCsvText(reader.result);
    };
    reader.readAsText(file);
  }

  const m = result?.metrics;

  return (
    <div
      data-testid="w-backtest"
      className="flex h-full min-h-0 flex-col gap-2 overflow-auto p-2 text-[11px]"
    >
      {/* Disclaimer banner (MarketDataNotice style) */}
      <div
        data-testid="backtest-disclaimer"
        className="rounded-sm border border-[var(--color-accent)]/40 bg-[var(--color-accent)]/10 px-2.5 py-1.5 text-[10px] leading-snug text-[var(--color-text)]"
      >
        <p className="font-semibold text-[var(--color-accent)]">
          Исторический бэктест (только симуляция, без реальных заявок)
        </p>
        {BACKTEST_DISCLAIMER_LINES.map((line) => (
          <p key={line} className="text-[var(--color-muted)]">
            {line}
          </p>
        ))}
      </div>

      {/* Controls */}
      <div className="flex flex-wrap items-end gap-2 rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] p-2">
        <div className="flex flex-col gap-0.5">
          <span className="text-[10px] uppercase text-[var(--color-muted)]">Источник</span>
          <div className="flex h-7 overflow-hidden rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)]">
            <button
              type="button"
              data-testid="backtest-source-adapter"
              onClick={() => setSource("adapter")}
              className={
                source === "adapter"
                  ? "bg-[var(--color-accent)]/20 px-2 font-medium text-[var(--color-accent)]"
                  : "px-2 text-[var(--color-muted)]"
              }
            >
              Адаптер ({ticker || "DEMO"})
            </button>
            <button
              type="button"
              data-testid="backtest-source-csv"
              onClick={() => setSource("csv")}
              className={
                source === "csv"
                  ? "border-l border-[var(--color-line)] bg-[var(--color-accent)]/20 px-2 font-medium text-[var(--color-accent)]"
                  : "border-l border-[var(--color-line)] px-2 text-[var(--color-muted)]"
              }
            >
              CSV импорт
            </button>
          </div>
        </div>

        <label className="flex flex-col gap-0.5">
          <span className="text-[10px] uppercase text-[var(--color-muted)]">Стратегия</span>
          <select
            aria-label="Стратегия бэктеста"
            data-testid="backtest-strategy"
            value={strategy}
            onChange={(e) => onStrategyChange(e.target.value as BacktestStrategyId)}
            className="h-7 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5"
          >
            {STRATEGY_OPTIONS.map((opt) => (
              <option key={opt.id} value={opt.id}>
                {opt.label}
              </option>
            ))}
          </select>
        </label>

        <label className="flex flex-col gap-0.5">
          <span className="text-[10px] uppercase text-[var(--color-muted)]">Интервал</span>
          <select
            aria-label="Интервал свечей"
            value={interval}
            onChange={(e) => setIntervalVal(e.target.value)}
            className="h-7 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 font-mono"
          >
            <option value="1m">1m</option>
            <option value="5m">5m</option>
            <option value="1h">1h</option>
            <option value="D">D</option>
          </select>
        </label>

        <label className="flex flex-col gap-0.5">
          <span className="text-[10px] uppercase text-[var(--color-muted)]">От</span>
          <input
            type="date"
            aria-label="Начало периода"
            value={fromDate}
            onChange={(e) => setFromDate(e.target.value)}
            className="h-7 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 font-mono"
          />
        </label>

        <label className="flex flex-col gap-0.5">
          <span className="text-[10px] uppercase text-[var(--color-muted)]">До</span>
          <input
            type="date"
            aria-label="Конец периода"
            value={toDate}
            onChange={(e) => setToDate(e.target.value)}
            className="h-7 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 font-mono"
          />
        </label>

        <label className="flex flex-col gap-0.5">
          <span className="text-[10px] uppercase text-[var(--color-muted)]">Капитал</span>
          <input
            aria-label="Начальный капитал"
            value={initialCash}
            onChange={(e) => setInitialCash(e.target.value)}
            className="h-7 w-24 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 font-mono"
          />
        </label>

        <label className="flex flex-col gap-0.5">
          <span className="text-[10px] uppercase text-[var(--color-muted)]">Комиссия bps</span>
          <input
            aria-label="Комиссия bps"
            value={commissionBps}
            onChange={(e) => setCommissionBps(e.target.value)}
            className="h-7 w-16 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 font-mono"
          />
        </label>

        <label className="flex flex-col gap-0.5">
          <span className="text-[10px] uppercase text-[var(--color-muted)]">Слиппедж bps</span>
          <input
            aria-label="Проскальзывание bps"
            value={slippageBps}
            onChange={(e) => setSlippageBps(e.target.value)}
            className="h-7 w-16 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 font-mono"
          />
        </label>

        <label className="flex flex-col gap-0.5">
          <span className="text-[10px] uppercase text-[var(--color-muted)]">Шаг лота</span>
          <input
            aria-label="Шаг лота"
            value={lotSize}
            onChange={(e) => setLotSize(e.target.value)}
            className="h-7 w-16 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 font-mono"
          />
        </label>

        <label className="flex flex-col gap-0.5">
          <span className="text-[10px] uppercase text-[var(--color-muted)]">Шаг цены</span>
          <input
            aria-label="Шаг цены"
            value={priceStep}
            onChange={(e) => setPriceStep(e.target.value)}
            className="h-7 w-16 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 font-mono"
          />
        </label>

        <label className="flex items-center gap-1 pb-1">
          <input
            type="checkbox"
            checked={fractional}
            onChange={(e) => setFractional(e.target.checked)}
          />
          <span className="text-[10px] text-[var(--color-muted)]">Дробное кол-во</span>
        </label>

        {/* Dynamic strategy parameters */}
        {Object.entries(params).map(([key, val]) => (
          <label key={key} className="flex flex-col gap-0.5">
            <span className="text-[10px] uppercase text-[var(--color-muted)]">{key}</span>
            {key === "orderType" ? (
              <select
                value={String(val)}
                onChange={(e) => setParams((prev) => ({ ...prev, [key]: e.target.value }))}
                className="h-7 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 font-mono"
              >
                <option value="market">market</option>
                <option value="limit">limit</option>
              </select>
            ) : (
              <input
                value={String(val)}
                onChange={(e) => setParams((prev) => ({ ...prev, [key]: e.target.value }))}
                className="h-7 w-16 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 font-mono"
              />
            )}
          </label>
        ))}

        <div className="ml-auto flex items-center gap-1.5">
          <button
            type="button"
            data-testid="backtest-run-btn"
            disabled={running}
            onClick={() => void runBacktest()}
            className="h-7 rounded-sm border border-[var(--color-accent)]/60 bg-[var(--color-accent)]/15 px-3 font-medium text-[var(--color-accent)] hover:bg-[var(--color-accent)]/25 disabled:opacity-50"
          >
            {running ? `Расчёт… ${progressPct}%` : "Запустить бэктест"}
          </button>
          {running && (
            <button
              type="button"
              data-testid="backtest-cancel-btn"
              onClick={() => void cancelBacktest()}
              className="h-7 rounded-sm border border-[var(--color-ask)]/60 px-2.5 text-[var(--color-ask)]"
            >
              Отменить
            </button>
          )}
        </div>
      </div>

      {/* CSV input when source === "csv" */}
      {source === "csv" && (
        <div className="flex flex-col gap-1 rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] p-2">
          <div className="flex items-center justify-between gap-2">
            <span className="text-[10px] uppercase text-[var(--color-muted)]">
              CSV свечей (time,open,high,low,close,volume)
            </span>
            <div className="flex items-center gap-2">
              <button
                type="button"
                data-testid="backtest-sample-csv"
                onClick={() => setCsvText(buildSampleFictionalCsv(60))}
                className="rounded-sm border border-[var(--color-line)] px-2 py-0.5 text-[10px] hover:border-[var(--color-accent)]"
              >
                Пример (вымышленные цены)
              </button>
              <input
                type="file"
                accept=".csv,text/csv"
                onChange={(e) => handleCsvFile(e.target.files?.[0] ?? null)}
                className="text-[10px]"
              />
            </div>
          </div>
          <textarea
            data-testid="backtest-csv-input"
            rows={4}
            value={csvText}
            onChange={(e) => setCsvText(e.target.value)}
            placeholder="time,open,high,low,close,volume&#10;2026-01-01,100,102,99,101,1000"
            className="w-full rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] p-1.5 font-mono text-[10px]"
          />
        </div>
      )}

      {error && <ErrorBanner error={error} className="rounded-sm border" />}

      {/* Metrics & Equity Chart */}
      {result && m && (
        <>
          <div
            data-testid="backtest-metrics"
            className="grid grid-cols-2 gap-1.5 sm:grid-cols-4 lg:grid-cols-7"
          >
            <div className="rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] px-2 py-1">
              <div className="text-[10px] text-[var(--color-muted)]">Доходность</div>
              <div
                className={
                  m.totalReturnPct >= 0
                    ? "font-mono text-xs font-semibold text-[var(--color-bid)]"
                    : "font-mono text-xs font-semibold text-[var(--color-ask)]"
                }
              >
                {formatPctVal(m.totalReturnPct)}
              </div>
            </div>
            <div className="rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] px-2 py-1">
              <div className="text-[10px] text-[var(--color-muted)]">Макс. просадка</div>
              <div className="font-mono text-xs font-semibold text-[var(--color-ask)]">
                -{formatNumVal(m.maxDrawdownPct)}%
              </div>
            </div>
            <div className="rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] px-2 py-1">
              <div className="text-[10px] text-[var(--color-muted)]">Win rate</div>
              <div className="font-mono text-xs font-semibold">
                {m.winRatePct != null ? `${m.winRatePct.toFixed(1)}%` : "—"}
              </div>
            </div>
            <div className="rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] px-2 py-1">
              <div className="text-[10px] text-[var(--color-muted)]">Profit factor</div>
              <div className="font-mono text-xs font-semibold">
                {formatNumVal(m.profitFactor, 2)}
              </div>
            </div>
            <div
              className="rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] px-2 py-1"
              title={m.sharpeFormula}
            >
              <div className="text-[10px] text-[var(--color-muted)]">Sharpe</div>
              <div className="font-mono text-xs font-semibold">
                {formatNumVal(m.sharpeRatio, 2)}
              </div>
            </div>
            <div className="rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] px-2 py-1">
              <div className="text-[10px] text-[var(--color-muted)]">Сделок</div>
              <div className="font-mono text-xs font-semibold">
                {m.tradesCount} ({m.closedTradesCount} закр.)
              </div>
            </div>
            <div className="rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] px-2 py-1">
              <div className="text-[10px] text-[var(--color-muted)]">Экспозиция</div>
              <div className="font-mono text-xs font-semibold">
                {formatNumVal(m.exposurePct, 1)}% · {result.elapsedMs} мс
              </div>
            </div>
          </div>

          <div className="flex items-center justify-between gap-2 text-[10px] text-[var(--color-muted)]">
            <span>
              Свечей: {m.barsProcessed} · Итоговый капитал: {formatNumVal(m.finalEquity, 2)} ·
              Комиссия: {formatNumVal(m.totalCommission, 2)}
            </span>
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                data-testid="backtest-export-trades-csv"
                onClick={() =>
                  exportsData &&
                  downloadTextFile(
                    `backtest-${result.strategy}-trades.csv`,
                    exportsData.tradesCsv,
                    "text/csv;charset=utf-8",
                  )
                }
                className="rounded-sm border border-[var(--color-line)] px-2 py-0.5 hover:border-[var(--color-accent)]"
              >
                Экспорт CSV (сделки)
              </button>
              <button
                type="button"
                data-testid="backtest-export-equity-csv"
                onClick={() =>
                  exportsData &&
                  downloadTextFile(
                    `backtest-${result.strategy}-equity.csv`,
                    exportsData.equityCsv,
                    "text/csv;charset=utf-8",
                  )
                }
                className="rounded-sm border border-[var(--color-line)] px-2 py-0.5 hover:border-[var(--color-accent)]"
              >
                Экспорт CSV (кривая)
              </button>
              <button
                type="button"
                data-testid="backtest-export-json"
                onClick={() =>
                  downloadTextFile(
                    `backtest-${result.strategy}.json`,
                    JSON.stringify(result, null, 2),
                    "application/json;charset=utf-8",
                  )
                }
                className="rounded-sm border border-[var(--color-line)] px-2 py-0.5 hover:border-[var(--color-accent)]"
              >
                Экспорт JSON
              </button>
            </div>
          </div>

          {/* Equity Curve Chart */}
          <div
            ref={chartHost}
            data-testid="backtest-equity-chart"
            className="h-44 min-h-[160px] w-full shrink-0 rounded-sm border border-[var(--color-line)]"
          />

          {/* Trades table */}
          <div className="rounded-sm border border-[var(--color-line)]">
            <div className="border-b border-[var(--color-line)] bg-[var(--color-panel)] px-2 py-1 text-[10px] uppercase text-[var(--color-muted)]">
              Сделки бэктеста ({result.trades.length}
              {result.tradesTruncated ? ", усечено" : ""})
            </div>
            <div className="max-h-48 overflow-auto">
              <table data-testid="backtest-trades-table" className="w-full font-mono text-[10px]">
                <thead className="sticky top-0 bg-[var(--color-panel)] text-[var(--color-muted)]">
                  <tr>
                    <th className="px-2 py-1 text-left">#</th>
                    <th className="px-2 py-1 text-left">Время (UTC)</th>
                    <th className="px-2 py-1 text-left">Сторона</th>
                    <th className="px-2 py-1 text-left">Тип</th>
                    <th className="px-2 py-1 text-right">Кол-во</th>
                    <th className="px-2 py-1 text-right">Цена</th>
                    <th className="px-2 py-1 text-right">Комиссия</th>
                    <th className="px-2 py-1 text-right">P&amp;L</th>
                  </tr>
                </thead>
                <tbody>
                  {result.trades.map((t) => (
                    <tr key={t.tradeId} className="border-t border-[var(--color-line)]/50">
                      <td className="px-2 py-0.5">{t.tradeId}</td>
                      <td className="px-2 py-0.5">{formatUnixUtc(t.time)}</td>
                      <td
                        className={
                          t.side === "buy"
                            ? "px-2 py-0.5 text-[var(--color-bid)]"
                            : "px-2 py-0.5 text-[var(--color-ask)]"
                        }
                      >
                        {t.side === "buy" ? "ПОКУПКА" : "ПРОДАЖА"}
                      </td>
                      <td className="px-2 py-0.5">{t.orderType}</td>
                      <td className="px-2 py-0.5 text-right">{t.qty}</td>
                      <td className="px-2 py-0.5 text-right">{t.price.toFixed(2)}</td>
                      <td className="px-2 py-0.5 text-right">{t.commission.toFixed(2)}</td>
                      <td
                        className={
                          t.realizedPnl > 0
                            ? "px-2 py-0.5 text-right text-[var(--color-bid)]"
                            : t.realizedPnl < 0
                              ? "px-2 py-0.5 text-right text-[var(--color-ask)]"
                              : "px-2 py-0.5 text-right text-[var(--color-muted)]"
                        }
                      >
                        {t.realizedPnl !== 0 ? t.realizedPnl.toFixed(2) : "—"}
                      </td>
                    </tr>
                  ))}
                  {result.trades.length === 0 && (
                    <tr>
                      <td colSpan={8} className="px-2 py-2 text-center text-[var(--color-muted)]">
                        Сделок за выбранный период не было.
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>
          </div>
        </>
      )}
    </div>
  );
}
