import { useEffect, useState } from "react";
import {
  formatTapeTime,
  parseTapePrint,
  pushTapeRow,
  type TapePrint,
} from "@/lib/tape";
import { formatPrice } from "@/lib/quotes";
import { orderbookKey } from "@/lib/orderbook";
import { cn } from "@/lib/utils";

type Props = {
  ticker: string;
  venue: string;
};

export function TimeAndSales({ ticker, venue }: Props) {
  const [rows, setRows] = useState<TapePrint[]>([]);
  const key = orderbookKey(ticker, venue);

  useEffect(() => {
    setRows([]);
  }, [key]);

  useEffect(() => {
    const handler = (event: Event) => {
      const message = event as MessageEvent<string>;
      const print = parseTapePrint(JSON.parse(message.data));
      if (!print) return;
      if (orderbookKey(print.ticker, print.venue) !== key) return;
      setRows((current) => pushTapeRow(current, print));
    };
    window.addEventListener("desk-trade", handler);
    return () => window.removeEventListener("desk-trade", handler);
  }, [key]);

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex h-7 shrink-0 items-center justify-between border-b border-[var(--color-line)] bg-[var(--color-panel)] px-3 text-[11px]">
        <span className="font-semibold uppercase tracking-[0.14em] text-[var(--color-muted)]">
          Лента
        </span>
        <span className="font-mono">
          {ticker} · {venue}
        </span>
      </div>
      <div className="grid shrink-0 grid-cols-4 border-b border-[var(--color-line)] bg-[var(--color-panel-2)] px-2 py-1 text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
        <span>Время</span>
        <span>Цена</span>
        <span>Qty</span>
        <span>Сторона</span>
      </div>
      <div className="min-h-0 flex-1 overflow-auto font-mono text-[11px]">
        {rows.length === 0 && (
          <p className="p-3 text-[var(--color-muted)]">
            Ждём сделки из потока market data (котировки в вочлисте).
          </p>
        )}
        {rows.map((row, index) => (
          <div
            key={`${row.at ?? "t"}-${row.price}-${index}`}
            className="grid grid-cols-4 border-b border-[var(--color-line)]/40 px-2 py-0.5 tabular-nums"
          >
            <span className="text-[var(--color-muted)]">
              {formatTapeTime(row.at)}
            </span>
            <span>{formatPrice(row.price)}</span>
            <span>{row.qty}</span>
            <span
              className={cn(
                row.side === "buy" && "text-emerald-400",
                row.side === "sell" && "text-rose-400",
              )}
            >
              {row.side === "buy" ? "buy" : row.side === "sell" ? "sell" : row.side}
            </span>
          </div>
        ))}
      </div>
    </div>
  );
}