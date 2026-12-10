export type LiveQuote = {
  ticker: string;
  venue: string;
  name: string;
  bid: string | null;
  ask: string | null;
  last: string | null;
};

export type QuoteBoard = {
  connected: boolean;
  error: string | null;
  items: LiveQuote[];
};

export function quoteKey(ticker: string, venue: string): string {
  return `${ticker}:${venue}`;
}

export function indexQuotes(items: LiveQuote[]): Map<string, LiveQuote> {
  return new Map(items.map((item) => [quoteKey(item.ticker, item.venue), item]));
}

export function formatPrice(value: string | null | undefined): string {
  return value && value.length > 0 ? value : "—";
}
