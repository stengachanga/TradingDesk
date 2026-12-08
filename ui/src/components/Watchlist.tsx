import { instrumentLabel, type WatchlistRow } from "@/lib/watchlist";
import { cn } from "@/lib/utils";

type WatchlistProps = {
  rows: WatchlistRow[];
  selected: WatchlistRow;
  onSelect: (row: WatchlistRow) => void;
};

export function Watchlist({ rows, selected, onSelect }: WatchlistProps) {
  return (
    <aside className="flex min-h-0 flex-col border-b border-[var(--color-line)] bg-[var(--color-panel)] md:border-b-0 md:border-r">
      <div className="flex h-9 shrink-0 items-center justify-between border-b border-[var(--color-line)] px-3">
        <h1 className="text-[11px] font-semibold uppercase tracking-[0.14em] text-[var(--color-muted)]">
          Watchlist
        </h1>
        <span className="text-[10px] text-[var(--color-muted)]">sample</span>
      </div>
      <div className="grid grid-cols-[1fr_auto_4.5rem_4.5rem] gap-x-2 px-3 py-1.5 text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
        <span>Ticker</span>
        <span>Venue</span>
        <span className="text-right">Bid</span>
        <span className="text-right">Ask</span>
      </div>
      <ul className="min-h-0 flex-1 overflow-auto pb-2 md:max-h-none max-h-[40vh]">
        {rows.map((row) => {
          const active =
            row.ticker === selected.ticker && row.venue === selected.venue;
          return (
            <li key={`${row.ticker}:${row.venue}`}>
              <button
                type="button"
                onClick={() => onSelect(row)}
                className={cn(
                  "grid w-full grid-cols-[1fr_auto_4.5rem_4.5rem] items-center gap-x-2 border-l-2 px-3 py-2 text-left font-mono text-[13px] transition-colors",
                  active
                    ? "border-l-[var(--color-accent)] bg-[var(--color-panel-2)]"
                    : "border-l-transparent hover:bg-[var(--color-panel-2)]/70",
                )}
              >
                <span className="flex min-w-0 flex-col">
                  <span className="font-semibold tracking-wide">{row.ticker}</span>
                  <span className="truncate font-sans text-[10px] text-[var(--color-muted)]">
                    {row.name}
                  </span>
                </span>
                <span className="text-[11px] text-[var(--color-muted)]">
                  {row.venue}
                </span>
                <span className="text-right text-[var(--color-muted)]">—</span>
                <span className="text-right text-[var(--color-muted)]">—</span>
              </button>
            </li>
          );
        })}
      </ul>
      <p className="border-t border-[var(--color-line)] px-3 py-2 text-[10px] leading-snug text-[var(--color-muted)]">
        Quotes stay empty until the T-Invest sandbox adapter lands. Identity is{" "}
        <span className="font-mono text-[var(--color-text)]">
          {instrumentLabel(selected)}
        </span>
        , never a FIGI in this pane.
      </p>
    </aside>
  );
}
