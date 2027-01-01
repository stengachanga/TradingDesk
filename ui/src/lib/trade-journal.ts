/**
 * Pure helpers for W-trade-journal (R-11): query builder, formatting and
 * client-side filtering/summary so unit tests run directly with `node --test`.
 */

export type TradeJournalItem = {
  tradeId: string;
  accountKey: string;
  connectionId: string;
  brokerId: string;
  accountId: string;
  orderId?: string | null;
  canonicalInstrument: string;
  ticker: string;
  venue: string;
  side: "buy" | "sell" | string;
  qty: string;
  price: string;
  currency: string;
  fee?: string | null;
  executedAt: string;
  source: string;
  realizedPnl?: string | null;
};

export type TradeJournalSummary = {
  totalTrades: number;
  closedRoundTrips: number;
  realizedPnlByCurrency: Record<string, string>;
  totalFeesByCurrency: Record<string, string>;
};

export type TradeJournalSourceStatus = {
  accountKey?: string;
  brokerId?: string;
  source?: string;
  status?: string;
  fetched?: number;
  message?: string;
};

export type TradeJournalResponse = {
  items: TradeJournalItem[];
  summary: TradeJournalSummary;
  sources?: TradeJournalSourceStatus[];
  errors?: Array<{ accountKey?: string; brokerId?: string; code?: string; message?: string }>;
  journalBackend?: string;
};

export type TradeJournalFilters = {
  accountKey: string; // "" or "all" for «Все счета»
  instrument: string;
  from: string;
  to: string;
  side: "" | "buy" | "sell";
};

export function buildTradesQueryUrl(filters: TradeJournalFilters, sync = false): string {
  const params = new URLSearchParams();
  const acc = filters.accountKey.trim();
  if (acc && acc !== "all") params.set("accountKey", acc);
  const inst = filters.instrument.trim();
  if (inst) params.set("instrument", inst);
  const from = filters.from.trim();
  if (from) params.set("from", from);
  const to = filters.to.trim();
  if (to) params.set("to", to);
  if (filters.side) params.set("side", filters.side);
  if (sync) params.set("sync", "true");
  const qs = params.toString();
  return qs ? `/api/trades?${qs}` : "/api/trades";
}

export function tradeSideLabel(side: string): string {
  return side.toLowerCase() === "sell" ? "Продажа" : "Покупка";
}

export function formatTradeSource(source: string): string {
  switch (source) {
    case "tinvest:operations":
      return "T-Invest (операции)";
    case "finam:trades":
      return "Финам (сделки)";
    case "alor:trades":
      return "Алор (сделки)";
    case "orders:snapshot":
      return "Снимок заявок";
    case "mock:trades":
      return "Mock";
    default:
      return source || "—";
  }
}

export function formatTradeTime(iso: string): string {
  if (!iso) return "—";
  // Compact UTC display: YYYY-MM-DD HH:MM:SSZ
  const clean = iso.replace("T", " ").replace(/\.\d+Z$/, "Z");
  return clean;
}

export function formatCurrencyMap(map: Record<string, string> | undefined, signed = false): string {
  if (!map) return "—";
  const entries = Object.entries(map);
  if (entries.length === 0) return "—";
  return entries
    .map(([ccy, raw]) => {
      const n = Number(raw);
      const prefix = signed && !Number.isNaN(n) && n > 0 ? "+" : "";
      return `${prefix}${raw} ${ccy}`;
    })
    .join(" · ");
}

export function pnlTone(value?: string | null): "positive" | "negative" | "neutral" {
  if (!value) return "neutral";
  const n = Number(value);
  if (Number.isNaN(n) || n === 0) return "neutral";
  return n > 0 ? "positive" : "negative";
}
