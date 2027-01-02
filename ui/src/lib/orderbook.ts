import { extractApiError, type ApiErrorEnvelope, isApiErrorBody } from "./errors.ts";

export type BookLevel = {
  price: string;
  qty: string;
};

export type OrderBookSnapshot = {
  ticker: string;
  venue: string;
  depth: number;
  bids: BookLevel[];
  asks: BookLevel[];
  limitUp?: string | null;
  limitDown?: string | null;
  asOf?: string | null;
};

export const DEFAULT_ORDERBOOK_DEPTH = 10;
export const MAX_ORDERBOOK_DEPTH = 50;

export function orderbookKey(ticker: string, venue: string): string {
  return `${ticker}@${venue}`;
}

export function parseOrderBookSnapshot(raw: unknown): OrderBookSnapshot | null {
  if (!raw || typeof raw !== "object") return null;
  const body = raw as Record<string, unknown>;
  const bids = Array.isArray(body.bids) ? (body.bids as BookLevel[]) : [];
  const asks = Array.isArray(body.asks) ? (body.asks as BookLevel[]) : [];
  if (typeof body.ticker !== "string" || typeof body.venue !== "string") return null;
  return {
    ticker: body.ticker,
    venue: body.venue,
    depth: typeof body.depth === "number" ? body.depth : DEFAULT_ORDERBOOK_DEPTH,
    bids,
    asks,
    limitUp: typeof body.limitUp === "string" ? body.limitUp : null,
    limitDown: typeof body.limitDown === "string" ? body.limitDown : null,
    asOf: typeof body.asOf === "string" ? body.asOf : null,
  };
}

/**
 * Fit a stream frame to the depth the user selected. A frame shallower than
 * that depth returns null: applying it would silently drop the deeper levels,
 * so the caller refetches the full snapshot instead.
 */
export function fitFrameToDepth(
  frame: OrderBookSnapshot,
  depth: number,
): OrderBookSnapshot | null {
  if (frame.depth < depth) return null;
  return {
    ...frame,
    depth,
    bids: frame.bids.slice(0, depth),
    asks: frame.asks.slice(0, depth),
  };
}

export async function fetchOrderBook(
  ticker: string,
  venue: string,
  depth: number,
  accountKey?: string | null,
  signal?: AbortSignal,
): Promise<{ book: OrderBookSnapshot } | { error: ApiErrorEnvelope }> {
  const params = new URLSearchParams({
    ticker,
    venue,
    depth: String(depth),
  });
  if (accountKey) params.set("accountKey", accountKey);
  let body: unknown;
  try {
    const response = await fetch(`/api/orderbook?${params}`, signal ? { signal } : undefined);
    body = await response.json().catch(() => null);
  } catch {
    return {
      error: {
        isError: true,
        code: "Unavailable",
        message: "Локальный feed не отвечает на /api/orderbook.",
        retryable: true,
      },
    };
  }
  if (isApiErrorBody(body)) {
    return { error: extractApiError(body) };
  }
  const book = parseOrderBookSnapshot(body);
  if (!book) {
    return {
      error: {
        isError: true,
        code: "Unavailable",
        message: "Стакан недоступен: ответ не распознан.",
        retryable: true,
      },
    };
  }
  return { book };
}

export function bestPrices(book: OrderBookSnapshot): {
  bestBid?: string;
  bestAsk?: string;
} {
  return {
    bestBid: book.bids[0]?.price,
    bestAsk: book.asks[0]?.price,
  };
}

export function spreadLabel(book: OrderBookSnapshot): string {
  const { bestBid, bestAsk } = bestPrices(book);
  if (!bestBid || !bestAsk) return "—";
  const bid = Number(bestBid);
  const ask = Number(bestAsk);
  if (!Number.isFinite(bid) || !Number.isFinite(ask)) return "—";
  const spread = ask - bid;
  return spread.toFixed(Math.max(decimals(bestBid), decimals(bestAsk)));
}

function decimals(value: string): number {
  const idx = value.indexOf(".");
  return idx === -1 ? 0 : value.length - idx - 1;
}