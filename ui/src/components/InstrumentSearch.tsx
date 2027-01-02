import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Search, Plus, X } from "lucide-react";
import { ErrorBanner } from "@/components/ErrorBanner";
import { extractApiError, isApiErrorBody, type ApiErrorEnvelope } from "@/lib/errors";
import type { WatchlistRow } from "@/lib/watchlist";
import { searchDropdownPosition, type SearchDropdownPosition } from "@/lib/search-dropdown";
import { brokerOfAccountKey, transaqAccountKey, useAccountState } from "@/lib/accounts";
import { createLatestRequest, type LatestRequestSequence } from "@/lib/latest-request";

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
  const [dismissed, setDismissed] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const dropdownRef = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState<SearchDropdownPosition | null>(null);
  const open = !dismissed && (results !== null || error !== null);

  // Dock panels clip their content (the default search panel is only ~92 px high),
  // so results are rendered in a portal above neighbouring panels.
  useLayoutEffect(() => {
    const root = rootRef.current;
    if (!open || !root) {
      setPosition(null);
      return;
    }
    const doc = root.ownerDocument;
    const win = doc.defaultView ?? window;
    const update = () => {
      const form = root.querySelector("form") ?? root;
      const rect = root.getBoundingClientRect();
      const formRect = form.getBoundingClientRect();
      const next = searchDropdownPosition(
        {
          left: rect.left,
          top: rect.top,
          bottom: formRect.bottom,
          width: rect.width,
          height: rect.height,
        },
        win.innerWidth,
        win.innerHeight,
      );
      setPosition((prev) =>
        prev === next ||
        (prev && next &&
          prev.left === next.left &&
          prev.top === next.top &&
          prev.bottom === next.bottom &&
          prev.width === next.width &&
          prev.maxHeight === next.maxHeight)
          ? prev
          : next,
      );
    };
    update();
    win.addEventListener("resize", update);
    doc.addEventListener("scroll", update, true);
    const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(update) : null;
    // Dock resizing moves ancestor panels; hidden tabs change their container style.
    const mutations = new MutationObserver(update);
    for (let el: HTMLElement | null = root; el; el = el.parentElement) {
      observer?.observe(el);
      mutations.observe(el, { attributes: true, attributeFilter: ["style", "class"] });
    }
    return () => {
      win.removeEventListener("resize", update);
      doc.removeEventListener("scroll", update, true);
      observer?.disconnect();
      mutations.disconnect();
    };
  }, [open]);

  useEffect(() => {
    const root = rootRef.current;
    if (!open || !root) return;
    const doc = root.ownerDocument;
    const inside = (target: EventTarget | null) =>
      target instanceof (doc.defaultView ?? window).Node &&
      (root.contains(target as Node) || Boolean(dropdownRef.current?.contains(target as Node)));
    const onPointerDown = (event: Event) => {
      if (!inside(event.target)) setDismissed(true);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setDismissed(true);
    };
    doc.addEventListener("pointerdown", onPointerDown, true);
    doc.addEventListener("keydown", onKeyDown);
    return () => {
      doc.removeEventListener("pointerdown", onPointerDown, true);
      doc.removeEventListener("keydown", onKeyDown);
    };
  }, [open]);

  const searchRequests = useRef<LatestRequestSequence | null>(null);
  if (!searchRequests.current) searchRequests.current = createLatestRequest();

  useEffect(() => {
    const sequence = searchRequests.current!;
    return () => {
      sequence.cancel();
      setResults(null);
      setError(null);
      setLoading(false);
    };
  }, [accounts.activeKey]);

  async function runSearch(rawQuery: string) {
    const trimmed = rawQuery.trim();
    const request = searchRequests.current!.begin();
    setDismissed(false);
    if (!trimmed) {
      setLoading(false);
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
      const response = await fetch(`/api/instruments/search?${params}`, { signal: request.signal });
      const body = (await response.json()) as {
        items?: SearchInstrumentItem[];
      };
      if (!request.isCurrent()) return;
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
      if (!request.isCurrent()) return;
      setError({
        isError: true,
        code: "Unavailable",
        message: "Локальный feed не отвечает на /api/instruments/search.",
        retryable: true,
      });
      setResults(null);
    } finally {
      if (request.isCurrent()) setLoading(false);
    }
  }

  function clear() {
    searchRequests.current!.cancel();
    setLoading(false);
    setQuery("");
    setResults(null);
    setError(null);
  }

  return (
    <div
      ref={rootRef}
      className="shrink-0 border-b border-[var(--color-line)] bg-[var(--color-panel)]"
      onClick={() => {
        if (dismissed && (results !== null || error !== null)) setDismissed(false);
      }}
      onFocus={() => setDismissed(false)}
    >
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

      {open && position && rootRef.current
        ? createPortal(
            <div
              ref={dropdownRef}
              data-testid="instrument-search-results"
              role="region"
              aria-label="Результаты поиска инструментов"
              className="fixed z-40 overflow-auto border border-[var(--color-line)] bg-[var(--color-panel)] shadow-2xl"
              style={{
                left: position.left,
                top: position.top,
                bottom: position.bottom,
                width: position.width,
                maxHeight: position.maxHeight,
              }}
            >
              {error && (
                <ErrorBanner
                  error={error}
                  onRetry={() => void runSearch(query)}
                />
              )}
              {results !== null && (
                <>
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
                </>
              )}
            </div>,
            rootRef.current.ownerDocument.body,
          )
        : null}
    </div>
  );
}
