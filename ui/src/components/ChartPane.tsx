import { formatPrice, type LiveQuote } from "@/lib/quotes";
import { instrumentLabel, type WatchlistRow } from "@/lib/watchlist";
import { cn } from "@/lib/utils";

type ChartPaneProps = {
  instrument: WatchlistRow;
  quote?: LiveQuote;
};

export function ChartPane({ instrument, quote }: ChartPaneProps) {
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
          {["1m", "5m", "1h", "D"].map((tf) => (
            <span
              key={tf}
              className={cn(
                "rounded-sm px-1.5 py-0.5",
                tf === "D"
                  ? "bg-[var(--color-panel-2)] text-[var(--color-text)]"
                  : "opacity-50",
              )}
            >
              {tf}
            </span>
          ))}
        </div>
      </div>
      <div className="relative min-h-[220px] flex-1 chart-grid">
        <div className="pointer-events-none absolute inset-y-0 right-14 flex flex-col justify-between py-6 text-right font-mono text-[10px] text-[var(--color-muted)]">
          <span>—</span>
          <span>—</span>
          <span>—</span>
          <span>—</span>
        </div>
        <div className="absolute inset-0 flex items-center justify-center p-6">
          <div className="max-w-md rounded-md border border-[var(--color-line)] bg-[var(--color-panel)]/90 px-5 py-4 text-center shadow-lg">
            <p className="text-sm font-medium">No candles yet</p>
            <p className="mt-1 text-[12px] leading-relaxed text-[var(--color-muted)]">
              Chart pane is empty on purpose. Lightweight Charts (Apache-2.0)
              will render series here after the sandbox adapter can load bars
              for {instrument.ticker} on {instrument.venue}.
            </p>
          </div>
        </div>
      </div>
      <div className="flex h-8 shrink-0 items-center justify-between border-t border-[var(--color-line)] px-3 font-mono text-[11px] text-[var(--color-muted)]">
        <span>
          BBO · bid {formatPrice(quote?.bid)} / ask {formatPrice(quote?.ask)}
        </span>
        <span>Не стакан. Лестница уровней будет отдельным срезом.</span>
      </div>
    </section>
  );
}
