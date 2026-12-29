export type TapePrint = {
  ticker: string;
  venue: string;
  price: string;
  qty: string;
  side: "buy" | "sell" | string;
  at?: string | null;
};

export const MAX_TAPE_ROWS = 500;

export function parseTapePrint(raw: unknown): TapePrint | null {
  if (!raw || typeof raw !== "object") return null;
  const body = raw as Record<string, unknown>;
  if (
    typeof body.ticker !== "string" ||
    typeof body.price !== "string" ||
    typeof body.qty !== "string"
  ) {
    return null;
  }
  return {
    ticker: body.ticker,
    venue: typeof body.venue === "string" ? body.venue : "MOEX",
    price: body.price,
    qty: body.qty,
    side: typeof body.side === "string" ? body.side : "buy",
    at: typeof body.at === "string" ? body.at : null,
  };
}

export function pushTapeRow(rows: TapePrint[], next: TapePrint): TapePrint[] {
  return [next, ...rows].slice(0, MAX_TAPE_ROWS);
}

export function formatTapeTime(at: string | null | undefined): string {
  if (!at) return "—";
  const date = new Date(at);
  if (Number.isNaN(date.getTime())) return at;
  return date.toLocaleTimeString("ru-RU", {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  });
}