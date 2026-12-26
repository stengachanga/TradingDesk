import { useCallback, useEffect, useRef, useState } from "react";
import {
  CandlestickSeries,
  ColorType,
  createChart,
  type IChartApi,
  type UTCTimestamp,
} from "lightweight-charts";
import { ErrorBanner } from "@/components/ErrorBanner";
import { InstrumentCard } from "@/components/InstrumentCard";
import { OrderTicket } from "@/components/OrderTicket";
import { extractApiError, isApiErrorBody, type ApiErrorEnvelope } from "@/lib/errors";
import { formatPrice, type LiveQuote } from "@/lib/quotes";
import { instrumentLabel, type WatchlistRow } from "@/lib/watchlist";
import { cn } from "@/lib/utils";

const INTERVALS = ["1m", "5m", "1h", "D"] as const;
export type ChartInterval = (typeof INTERVALS)[number];

type CandleBar = {
  time: number;
  open: string;
  high: string;
  low: string;
  close: string;
};

type ChartPaneProps = {
  instrument: WatchlistRow;
  quote?: LiveQuote;
  liveTrading: boolean;
  onOrderPlaced?: () => void;
  /** Controlled interval (workspace panel param). Uncontrolled when absent. */
  interval?: ChartInterval;
  onIntervalChange?: (interval: ChartInterval) => void;
  /** Workspace renders W-card and W-ticket as separate panels. */
  showCard?: boolean;
  showTicket?: boolean;
};

export function ChartPane({
  instrument,
  quote,
  liveTrading,
  onOrderPlaced,
  interval: controlledInterval,
  onIntervalChange,
  showCard = true,
  showTicket = true,
}: ChartPaneProps) {
  const [ownInterval, setOwnInterval] = useState<ChartInterval>("D");
  const interval = controlledInterval ?? ownInterval;
  const setChartInterval = (next: ChartInterval) => {
    setOwnInterval(next);
    onIntervalChange?.(next);
  };
  const [bars, setBars] = useState<CandleBar[]>([]);
  const [phase, setPhase] = useState<"loading" | "ready" | "empty" | "error">(
    "loading",
  );
  const [error, setError] = useState<ApiErrorEnvelope | null>(null);
  const [reloadNonce, setReloadNonce] = useState(0);
  const host = useRef<HTMLDivElement>(null);
  const chartRef = useRef<IChartApi | null>(null);

  const retry = useCallback(() => setReloadNonce((n) => n + 1), []);

  useEffect(() => {
    const controller = new AbortController();
    setPhase("loading");
    setError(null);
    const params = new URLSearchParams({
      ticker: instrument.ticker,
      interval,
    });
    fetch(`/api/candles?${params}`, { signal: controller.signal })
      .then(async (response) => {
        const body = (await response.json()) as {
          items?: CandleBar[];
        };
        if (!response.ok || isApiErrorBody(body)) {
          setBars([]);
          setPhase("error");
          setError(
            extractApiError(
              body,
              "Unavailable",
              "Свечи недоступны. Проверьте quote_feed и токен в локальном .env.",
            ),
          );
          return;
        }
        const items = body.items ?? [];
        setBars(items);
        setPhase(items.length === 0 ? "empty" : "ready");
      })
      .catch((err: unknown) => {
        if (err instanceof DOMException && err.name === "AbortError") return;
        setBars([]);
        setPhase("error");
        setError({
          isError: true,
          code: "Unavailable",
          message:
            "Свечи недоступны. Проверьте quote_feed и токен в локальном .env.",
          retryable: true,
        });
      });
    return () => controller.abort();
  }, [instrument.ticker, interval, reloadNonce]);

  useEffect(() => {
    const node = host.current;
    if (!node || bars.length === 0) {
      chartRef.current?.remove();
      chartRef.current = null;
      return;
    }
    const chart = createChart(node, {
      autoSize: true,
      layout: {
        background: { type: ColorType.Solid, color: "#080b10" },
        textColor: "#8b95a5",
      },
      grid: {
        vertLines: { color: "#232b36" },
        horzLines: { color: "#232b36" },
      },
      rightPriceScale: { borderColor: "#232b36" },
      timeScale: { borderColor: "#232b36" },
    });
    const series = chart.addSeries(CandlestickSeries, {
      upColor: "#3ecf8e",
      downColor: "#e05d5d",
      borderVisible: false,
      wickUpColor: "#3ecf8e",
      wickDownColor: "#e05d5d",
    });
    series.setData(
      bars.map((bar) => ({
        time: bar.time as UTCTimestamp,
        open: Number(bar.open),
        high: Number(bar.high),
        low: Number(bar.low),
        close: Number(bar.close),
      })),
    );
    chart.timeScale().fitContent();
    chartRef.current = chart;
    return () => {
      chart.remove();
      chartRef.current = null;
    };
  }, [bars]);

  return (
    <section className="flex min-h-0 min-w-0 flex-1 flex-col bg-[var(--color-bg)]">
      <div className="flex h-9 shrink-0 items-center justify-between border-b border-[var(--color-line)] px-3">
        <div className="flex items-baseline gap-2">
          <h2 className="font-mono text-sm font-semibold">
            {instrumentLabel(instrument)}
          </h2>
          <span className="hidden text-[11px] text-[var(--color-muted)] sm:inline">
            {quote?.name || instrument.name}
          </span>
          <span className="font-mono text-[11px] text-[var(--color-text)]">
            {formatPrice(quote?.last)}
          </span>
        </div>
        <div className="flex items-center gap-1 text-[10px] font-semibold uppercase tracking-wider text-[var(--color-muted)]">
          {INTERVALS.map((tf) => (
            <button
              key={tf}
              type="button"
              onClick={() => setChartInterval(tf)}
              className={cn(
                "rounded-sm px-1.5 py-0.5",
                tf === interval
                  ? "bg-[var(--color-panel-2)] text-[var(--color-text)]"
                  : "opacity-50 hover:opacity-100",
              )}
            >
              {tf}
            </button>
          ))}
        </div>
      </div>
      {showCard && (
        <InstrumentCard ticker={instrument.ticker} venue={instrument.venue} />
      )}
      {error && <ErrorBanner error={error} onRetry={retry} />}
      <div className="relative min-h-[200px] flex-1">
        <div ref={host} className="absolute inset-0" />
        {phase !== "ready" && (
          <div className="absolute inset-0 flex items-center justify-center p-6">
            <div className="max-w-md rounded-md border border-[var(--color-line)] bg-[var(--color-panel)]/90 px-5 py-4 text-center shadow-lg">
              <p className="text-sm font-medium">
                {phase === "loading"
                  ? "Загрузка свечей"
                  : phase === "empty"
                    ? "Свечей за этот интервал нет"
                    : "Свечи недоступны"}
              </p>
              {error && (
                <p className="mt-1 text-[12px] leading-relaxed text-[var(--color-muted)]">
                  {error.code}: {error.message}
                </p>
              )}
            </div>
          </div>
        )}
      </div>
      <div className="flex h-8 shrink-0 items-center justify-between border-t border-[var(--color-line)] px-3 font-mono text-[11px] text-[var(--color-muted)]">
        <span>
          BBO · bid {formatPrice(quote?.bid)} / ask {formatPrice(quote?.ask)}
        </span>
        <span>Не стакан. Лестница уровней будет отдельным срезом.</span>
      </div>
      {showTicket && (
      <OrderTicket
        ticker={instrument.ticker}
        quote={quote}
        liveTrading={liveTrading}
        onOrderPlaced={onOrderPlaced}
      />
      )}
    </section>
  );
}
