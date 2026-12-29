import { useCallback, useEffect, useMemo, useState } from "react";
import { ErrorBanner } from "@/components/ErrorBanner";
import type { ApiErrorEnvelope } from "@/lib/errors";
import {
  DEFAULT_ORDERBOOK_DEPTH,
  MAX_ORDERBOOK_DEPTH,
  fetchOrderBook,
  orderbookKey,
  parseOrderBookSnapshot,
  spreadLabel,
  type OrderBookSnapshot,
} from "@/lib/orderbook";
import { formatPrice } from "@/lib/quotes";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/workspace/WorkspaceContext";

type Props = {
  ticker: string;
  venue: string;
};

const DEPTH_OPTIONS = [5, 10, 20, 50] as const;

export function DomLadder({ ticker, venue }: Props) {
  const ws = useWorkspace();
  const [depth, setDepth] = useState(DEFAULT_ORDERBOOK_DEPTH);
  const [book, setBook] = useState<OrderBookSnapshot | null>(null);
  const [error, setError] = useState<ApiErrorEnvelope | null>(null);
  const [loading, setLoading] = useState(true);
  const key = orderbookKey(ticker, venue);

  const load = useCallback(async () => {
    setLoading(true);
    const result = await fetchOrderBook(ticker, venue, depth);
    if ("error" in result) {
      setBook(null);
      setError(result.error);
    } else {
      setBook(result.book);
      setError(null);
    }
    setLoading(false);
  }, [depth, ticker, venue]);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    const handler = (event: Event) => {
      const message = event as MessageEvent<string>;
      const parsed = parseOrderBookSnapshot(JSON.parse(message.data));
      if (!parsed) return;
      if (orderbookKey(parsed.ticker, parsed.venue) !== key) return;
      setBook(parsed);
      setError(null);
      setLoading(false);
    };
    window.addEventListener("desk-orderbook", handler);
    return () => window.removeEventListener("desk-orderbook", handler);
  }, [key]);

  const rows = useMemo(() => {
    if (!book) return [];
    const size = Math.max(book.bids.length, book.asks.length);
    return Array.from({ length: size }, (_, index) => ({
      bid: book.bids[index],
      ask: book.asks[index],
    }));
  }, [book]);

  const pickPrice = (price: string) => {
    ws.pushTicketPrice(ticker, price);
  };

  if (error) {
    return (
      <div className="flex h-full flex-col gap-2 p-3">
        <ErrorBanner error={error} />
        <p className="text-[11px] text-[var(--color-muted)]">
          Лестница строится только из <code>get_orderbook</code>. BBO котировок
          для DOM не используется.
        </p>
      </div>
    );
  }

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex h-7 shrink-0 items-center justify-between border-b border-[var(--color-line)] bg-[var(--color-panel)] px-3 text-[11px]">
        <span className="font-semibold uppercase tracking-[0.14em] text-[var(--color-muted)]">
          Стакан
        </span>
        <div className="flex items-center gap-2 font-mono">
          <label className="flex items-center gap-1 text-[var(--color-muted)]">
            глубина
            <select
              className="rounded border border-[var(--color-line)] bg-[var(--color-bg)] px-1 py-0.5 text-[var(--color-text)]"
              value={depth}
              onChange={(event) => {
                const next = Number(event.target.value);
                setDepth(Math.min(MAX_ORDERBOOK_DEPTH, Math.max(1, next)));
              }}
            >
              {DEPTH_OPTIONS.map((option) => (
                <option key={option} value={option}>
                  {option}
                </option>
              ))}
            </select>
          </label>
          <span>
            {ticker} · {venue}
          </span>
        </div>
      </div>
      {book && (book.limitUp || book.limitDown) && (
        <div className="flex shrink-0 justify-between border-b border-[var(--color-line)] px-3 py-1 font-mono text-[10px] text-[var(--color-muted)]">
          <span>↓ {formatPrice(book.limitDown)}</span>
          <span>↑ {formatPrice(book.limitUp)}</span>
        </div>
      )}
      <div className="grid shrink-0 grid-cols-3 border-b border-[var(--color-line)] bg-[var(--color-panel-2)] px-2 py-1 text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
        <span className="text-right">Bid qty</span>
        <span className="text-center">Цена</span>
        <span>Ask qty</span>
      </div>
      <div className="min-h-0 flex-1 overflow-auto font-mono text-[11px]">
        {loading && !book && (
          <p className="p-3 text-[var(--color-muted)]">Загрузка стакана…</p>
        )}
        {!loading && book && rows.length === 0 && (
          <p className="p-3 text-[var(--color-muted)]">Нет уровней глубины.</p>
        )}
        {rows.map((row, index) => (
          <div
            key={index}
            className="grid grid-cols-3 border-b border-[var(--color-line)]/40 px-2 py-0.5"
          >
            <button
              type="button"
              className={cn(
                "text-right tabular-nums hover:bg-[var(--color-panel-2)]",
                row.bid ? "text-emerald-400" : "text-transparent",
              )}
              disabled={!row.bid}
              onClick={() => row.bid && pickPrice(row.bid.price)}
            >
              {row.bid?.qty ?? "·"}
            </button>
            <div className="flex items-center justify-center gap-1 tabular-nums">
              {row.bid ? (
                <button
                  type="button"
                  className="text-emerald-400 hover:underline"
                  onClick={() => pickPrice(row.bid!.price)}
                >
                  {formatPrice(row.bid.price)}
                </button>
              ) : (
                <span className="text-[var(--color-muted)]">·</span>
              )}
              <span className="text-[var(--color-muted)]">/</span>
              {row.ask ? (
                <button
                  type="button"
                  className="text-rose-400 hover:underline"
                  onClick={() => pickPrice(row.ask!.price)}
                >
                  {formatPrice(row.ask.price)}
                </button>
              ) : (
                <span className="text-[var(--color-muted)]">·</span>
              )}
            </div>
            <button
              type="button"
              className={cn(
                "text-left tabular-nums hover:bg-[var(--color-panel-2)]",
                row.ask ? "text-rose-400" : "text-transparent",
              )}
              disabled={!row.ask}
              onClick={() => row.ask && pickPrice(row.ask.price)}
            >
              {row.ask?.qty ?? "·"}
            </button>
          </div>
        ))}
      </div>
      <div className="flex shrink-0 items-center justify-between border-t border-[var(--color-line)] px-3 py-1 text-[10px] text-[var(--color-muted)]">
        <span>Спред {book ? spreadLabel(book) : "—"}</span>
        <span>{book?.asOf ? `с ${book.asOf}` : "клик → цена в тикет"}</span>
      </div>
    </div>
  );
}