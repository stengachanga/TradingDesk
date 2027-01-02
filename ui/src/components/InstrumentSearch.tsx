import { useState } from "react";
import { Search, Plus, X } from "lucide-react";
import { ErrorBanner } from "@/components/ErrorBanner";
import { extractApiError, isApiErrorBody, type ApiErrorEnvelope } from "@/lib/errors";
import type { WatchlistRow } from "@/lib/watchlist";
import { brokerOfAccountKey, transaqAccountKey, useAccountState } from "@/lib/accounts";

export type SearchInstrumentItem = {
  ticker: string;
  venue: string;
  name: string;
  isin?: string | null;
  figi?: string | null;
  kind: string;
  lot: number;
  apiTradeAvailable: boolean;
};

type InstrumentSearchProps = {
  onAddAndSelect: (row: WatchlistRow) => void;
};

function kindLabel(kind: string): string {
  switch (kind) {
    case "share":
      return "акция";
    case "bond":
      return "облиг.";
    case "etf":
      return "фонд";
    case "future":
      return "фьючерс";
    case "option":
      return "опцион";
    case "currency":
      return "валюта";
    case "crypto":
      return "крипто";
    default:
      return kind;
  }
}

export function InstrumentSearch({ onAddAndSelect }: InstrumentSearchProps) {
  const accounts = useAccountState();
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<SearchInstrumentItem[] | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<ApiErrorEnvelope | null>(null);

  async function runSearch(rawQuery: string) {
    const trimmed = rawQuery.trim();
    if (!trimmed) {
      setResults(null);
      setError(null);
      return;
    }
    setLoading(true);
    setError(null);
    try {
      const params = new URLSearchParams({ q: trimmed, limit: "20" });
      const transaqKey = transaqAccountKey(accounts.activeKey);
      if (transaqKey) params.set("accountKey", transaqKey);
      const response = await fetch(`/api/instruments/search?${params}`);
      const body = (await response.json()) as {
        items?: SearchInstrumentItem[];
      };
      if (!response.ok || isApiErrorBody(body)) {
        setError(
          extractApiError(
            body,
            "Unavailable",
            "Не удалось выполнить поиск инструментов.",
          ),
        );
        setResults(null);
      } else {
        setResults(body.items ?? []);
      }
    } catch {
      setError({
        isError: true,
        code: "Unavailable",
        message: "Локальный feed не отвечает на /api/instruments/search.",
        retryable: true,
      });
      setResults(null);
    } finally {
      setLoading(false);
    }
  }

  function clear() {
    setQuery("");
    setResults(null);
    setError(null);
  }

  return (
    <div className="border-b border-[var(--color-line)] bg-[var(--color-panel)]">
      <form
        className="flex items-center gap-1.5 px-2.5 py-2"
        onSubmit={(event) => {
          event.preventDefault();
          void runSearch(query);
        }}
      >
        <div className="relative flex min-w-0 flex-1 items-center">
          <Search
            className="pointer-events-none absolute left-2 size-3.5 text-[var(--color-muted)]"
            aria-hidden
          />
          <input
            type="text"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={brokerOfAccountKey(accounts.activeKey) === "ccxt" ? "Криптопара (BTC/USDT, ETH/USDT…)" : "Тикер, имя, ISIN…"}
            aria-label="Поиск инструмента"
            className="h-7 w-full rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] pl-7 pr-6 text-[11px] text-[var(--color-text)] placeholder:text-[var(--color-muted)] focus:border-[var(--color-accent)] focus:outline-none"
          />
          {query && (
            <button
              type="button"
              onClick={clear}
              aria-label="Очистить поиск"
              className="absolute right-1.5 text-[var(--color-muted)] hover:text-[var(--color-text)]"
            >
              <X className="size-3" />
            </button>
          )}
        </div>
        <button
          type="submit"
          disabled={loading || !query.trim()}
          className="h-7 shrink-0 rounded-sm bg-[var(--color-panel-2)] px-2 text-[11px] font-medium text-[var(--color-text)] hover:opacity-90 disabled:opacity-50"
        >
          {loading ? "…" : "Найти"}
        </button>
      </form>

      {error && (
        <ErrorBanner
          error={error}
          onRetry={() => void runSearch(query)}
        />
      )}

      {results !== null && (
        <div className="max-h-44 overflow-auto border-t border-[var(--color-line)] bg-[var(--color-bg)]/60">
          {results.length === 0 ? (
            <p className="px-3 py-2 text-[11px] text-[var(--color-muted)]">
              Ничего не найдено
            </p>
          ) : (
            <ul>
              {results.map((item) => (
                <li
                  key={`${item.ticker}:${item.venue}:${item.figi ?? ""}`}
                  className="border-b border-[var(--color-line)]/50 last:border-b-0"
                >
                  <button
                    type="button"
                    onClick={() => {
                      onAddAndSelect({
                        ticker: item.ticker,
                        venue: item.venue,
                        name: item.name || item.ticker,
                      });
                      clear();
                    }}
                    className="flex w-full items-center justify-between gap-2 px-3 py-1.5 text-left text-[11px] hover:bg-[var(--color-panel-2)]"
                  >
                    <span className="min-w-0 flex-1">
                      <span className="font-mono font-semibold text-[var(--color-text)]">
                        {item.ticker}
                      </span>
                      <span className="ml-1.5 font-mono text-[10px] text-[var(--color-muted)]">
                        {item.venue}
                      </span>
                      <span className="ml-1.5 text-[10px] text-[var(--color-muted)]">
                        · {kindLabel(item.kind)}
                      </span>
                      <span className="block truncate text-[10px] text-[var(--color-muted)]">
                        {item.name}
                      </span>
                    </span>
                    <Plus className="size-3.5 shrink-0 text-[var(--color-accent)]" />
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </div>
  );
}
