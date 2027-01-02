/**
 * P6-1 review: bid/ask for ccxt crypto pairs in W-watch and the chart BBO.
 *
 * The SSE hub (/api/hub/stream) only streams T-Invest quotes. When a ccxt account is
 * active, the UI polls unary GET /api/quote (ccxt get_quote through the local bridge)
 * for the watchlist rows of that exchange and the selected instruments, and merges
 * the result into the same quote map the widgets already read.
 */
import { useEffect, useMemo, useState } from "react";
import { splitAccountKey } from "./accounts.ts";
import { quoteKey, type LiveQuote } from "./quotes.ts";
import type { WatchlistRow } from "./watchlist.ts";

/** Poll interval for ccxt quotes (within the 2–5 s range from the review). */
export const CCXT_QUOTE_POLL_MS = 3000;
/** Upper bound of instruments polled per cycle. */
export const CCXT_QUOTE_MAX_INSTRUMENTS = 20;

/** Venue of the active account when it is a ccxt account, otherwise null. */
export function ccxtVenueOfAccount(accountKey: string | null | undefined): string | null {
  const parts = splitAccountKey(accountKey);
  if (!parts || parts.brokerId !== "ccxt") return null;
  const venue = parts.accountId.trim().toUpperCase();
  return venue || null;
}

/**
 * Instruments to poll: selected instruments first, then watchlist rows, only those
 * on the ccxt venue, de-duplicated and capped at CCXT_QUOTE_MAX_INSTRUMENTS.
 */
export function ccxtQuoteTargets(
  venue: string | null,
  rows: WatchlistRow[],
  selected: WatchlistRow[],
  limit = CCXT_QUOTE_MAX_INSTRUMENTS,
): WatchlistRow[] {
  if (!venue) return [];
  const out: WatchlistRow[] = [];
  const seen = new Set<string>();
  for (const row of [...selected, ...rows]) {
    if (!row || row.venue.trim().toUpperCase() !== venue) continue;
    const key = quoteKey(row.ticker, row.venue);
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(row);
    if (out.length >= limit) break;
  }
  return out;
}

export function ccxtQuoteUrl(accountKey: string, row: WatchlistRow): string {
  const params = new URLSearchParams({
    ticker: row.ticker,
    venue: row.venue,
    accountKey,
  });
  return "/api/quote?" + params.toString();
}

function priceOrNull(value: unknown): string | null {
  if (typeof value === "string") return value.length > 0 ? value : null;
  if (typeof value === "number" && Number.isFinite(value)) return String(value);
  return null;
}

/** Converts a GET /api/quote response into the LiveQuote shape used by the SSE board. */
export function liveQuoteFromCcxt(body: unknown, row: WatchlistRow): LiveQuote | null {
  if (!body || typeof body !== "object") return null;
  const b = body as Record<string, unknown>;
  if (b.isError === true) return null;
  return {
    ticker: typeof b.ticker === "string" && b.ticker ? b.ticker : row.ticker,
    venue: typeof b.venue === "string" && b.venue ? b.venue : row.venue,
    name: row.name,
    bid: priceOrNull(b.bid),
    ask: priceOrNull(b.ask),
    last: priceOrNull(b.last),
  };
}

/** Overlay wins over the SSE board for the same ticker:venue key. */
export function mergeQuoteOverlay(
  base: Map<string, LiveQuote>,
  overlay: LiveQuote[],
): Map<string, LiveQuote> {
  if (overlay.length === 0) return base;
  const next = new Map(base);
  for (const q of overlay) next.set(quoteKey(q.ticker, q.venue), q);
  return next;
}

export type CcxtQuoteFetcher = (url: string, signal: AbortSignal) => Promise<unknown>;

const defaultFetcher: CcxtQuoteFetcher = async (url, signal) => {
  const response = await fetch(url, { signal });
  const body = (await response.json()) as unknown;
  if (!response.ok) return { isError: true };
  return body;
};

/** One polling cycle: sequential unary requests, failures skip that instrument. */
export async function pollCcxtQuotes(
  accountKey: string,
  targets: WatchlistRow[],
  signal: AbortSignal,
  fetcher: CcxtQuoteFetcher = defaultFetcher,
): Promise<LiveQuote[]> {
  const out: LiveQuote[] = [];
  for (const row of targets.slice(0, CCXT_QUOTE_MAX_INSTRUMENTS)) {
    if (signal.aborted) break;
    try {
      const body = await fetcher(ccxtQuoteUrl(accountKey, row), signal);
      const quote = liveQuoteFromCcxt(body, row);
      if (quote) out.push(quote);
    } catch {
      /* aborted or bridge unavailable: keep the previous value out of this cycle */
    }
  }
  return out;
}

/**
 * Polls ccxt quotes while a ccxt account is active and there is something to poll.
 * Stops (clears timers, aborts in-flight requests, drops overlay) when the account
 * changes away from ccxt or the component unmounts. Cycles never overlap: the next
 * one is scheduled only after the previous finished.
 */
export function useCcxtQuoteOverlay(
  accountKey: string | null | undefined,
  rows: WatchlistRow[],
  selected: WatchlistRow[],
): { active: boolean; quotes: LiveQuote[] } {
  const venue = ccxtVenueOfAccount(accountKey);
  const key = venue && accountKey ? accountKey.trim() : null;
  const targets = useMemo(
    () => ccxtQuoteTargets(venue, rows, selected),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [venue, JSON.stringify(rows.map((r) => [r.ticker, r.venue])), JSON.stringify(selected.map((r) => [r.ticker, r.venue]))],
  );
  const targetsKey = targets.map((r) => quoteKey(r.ticker, r.venue) + "|" + r.name).join(",");
  const [quotes, setQuotes] = useState<LiveQuote[]>([]);

  useEffect(() => {
    if (!key || targets.length === 0) {
      setQuotes([]);
      return;
    }
    let stopped = false;
    let timer: ReturnType<typeof setTimeout> | null = null;
    const controller = new AbortController();
    const cycle = async () => {
      const next = await pollCcxtQuotes(key, targets, controller.signal);
      if (stopped) return;
      if (next.length > 0) setQuotes(next);
      timer = setTimeout(() => void cycle(), CCXT_QUOTE_POLL_MS);
    };
    void cycle();
    return () => {
      stopped = true;
      controller.abort();
      if (timer) clearTimeout(timer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, targetsKey]);

  return { active: key !== null, quotes: key ? quotes : [] };
}
