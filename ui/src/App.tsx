import { useEffect, useState } from "react";
import { Blotter } from "@/components/Blotter";
import { Portfolio } from "@/components/Portfolio";
import { ChartPane } from "@/components/ChartPane";
import { StatusBar } from "@/components/StatusBar";
import { TopBar } from "@/components/TopBar";
import { Watchlist } from "@/components/Watchlist";
import { indexQuotes, type LiveQuote, type QuoteBoard } from "@/lib/quotes";
import { readAppStatus, type AppStatus } from "@/lib/status";
import {
  DEFAULT_WATCHLIST_ROW,
  SAMPLE_WATCHLIST,
  type WatchlistRow,
} from "@/lib/watchlist";

const FALLBACK_STATUS: AppStatus = {
  liveTrading: false,
  engine: "loading",
  product: "Desk Terminal",
};

export default function App() {
  const [status, setStatus] = useState<AppStatus>(FALLBACK_STATUS);
  const [selected, setSelected] = useState<WatchlistRow>(DEFAULT_WATCHLIST_ROW);
  const [quotes, setQuotes] = useState<Map<string, LiveQuote>>(new Map());
  const [feed, setFeed] = useState<"loading" | "live" | "offline">("loading");
  const [feedError, setFeedError] = useState<string | null>(null);
  const [liveTrading, setLiveTrading] = useState(false);
  const [ordersRefresh, setOrdersRefresh] = useState(0);
  const [bottomTab, setBottomTab] = useState<"orders" | "portfolio">("orders");

  useEffect(() => {
    let cancelled = false;
    readAppStatus().then((next) => {
      if (!cancelled) setStatus(next);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    const pull = () => {
      fetch("/api/status")
        .then((response) => response.json())
        .then((body: { liveTrading?: boolean }) => {
          if (!cancelled) setLiveTrading(Boolean(body.liveTrading));
        })
        .catch(() => {
          if (!cancelled) setLiveTrading(false);
        });
    };
    pull();
    const timer = window.setInterval(pull, 2000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, []);

  useEffect(() => {
    const source = new EventSource("/api/stream");
    const apply = (raw: string) => {
      const board = JSON.parse(raw) as QuoteBoard;
      setQuotes(indexQuotes(board.items));
      setFeed(board.items.length > 0 ? "live" : "loading");
      setFeedError(board.error);
    };
    source.onmessage = (event) => apply(event.data);
    source.onerror = () => {
      setFeed("offline");
      setFeedError(
        "Поток котировок недоступен. Запустите quote_feed и оставьте токен в локальном .env.",
      );
    };
    return () => source.close();
  }, []);

  const selectedQuote = quotes.get(`${selected.ticker}:${selected.venue}`);

  return (
    <div className="flex h-full min-h-0 flex-col bg-[var(--color-bg)]">
      <TopBar status={{ ...status, liveTrading }} />
      <div className="grid min-h-0 flex-1 grid-cols-1 md:grid-cols-[300px_minmax(0,1fr)]">
        <Watchlist
          rows={SAMPLE_WATCHLIST}
          quotes={quotes}
          feed={feed}
          feedError={feedError}
          selected={selected}
          onSelect={setSelected}
        />
        <div className="flex min-h-0 flex-col">
          <ChartPane
            instrument={selected}
            quote={selectedQuote}
            liveTrading={liveTrading}
            onOrderPlaced={() => setOrdersRefresh((n) => n + 1)}
          />
          <section className="flex h-56 shrink-0 flex-col border-t border-[var(--color-line)] bg-[var(--color-panel)]">
            <div className="flex h-8 shrink-0 items-center gap-1 border-b border-[var(--color-line)] px-3 text-[11px]">
              <button
                type="button"
                onClick={() => setBottomTab("orders")}
                className={
                  bottomTab === "orders"
                    ? "rounded-sm bg-[var(--color-panel-2)] px-2.5 py-0.5 font-medium text-[var(--color-text)]"
                    : "rounded-sm px-2.5 py-0.5 text-[var(--color-muted)] hover:text-[var(--color-text)]"
                }
              >
                Заявки
              </button>
              <button
                type="button"
                onClick={() => setBottomTab("portfolio")}
                className={
                  bottomTab === "portfolio"
                    ? "rounded-sm bg-[var(--color-panel-2)] px-2.5 py-0.5 font-medium text-[var(--color-text)]"
                    : "rounded-sm px-2.5 py-0.5 text-[var(--color-muted)] hover:text-[var(--color-text)]"
                }
              >
                Портфель
              </button>
            </div>
            {bottomTab === "orders" ? (
              <Blotter
                liveTrading={liveTrading}
                feed={feed}
                refreshNonce={ordersRefresh}
              />
            ) : (
              <Portfolio feed={feed} refreshNonce={ordersRefresh} />
            )}
          </section>
        </div>
      </div>
      <StatusBar status={{ ...status, liveTrading }} feed={feed} />
    </div>
  );
}
