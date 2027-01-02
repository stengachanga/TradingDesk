/** Pure helpers and types for W-backtest (P6-3). */

export type BacktestStrategyId = "sma_cross" | "rsi_reversion" | "buy_and_hold" | "limit_grid";

export type BacktestTrade = {
  tradeId: number;
  orderId: string;
  barIndex: number;
  time: number;
  side: "buy" | "sell";
  orderType: "market" | "limit";
  qty: number;
  price: number;
  notional: number;
  commission: number;
  realizedPnl: number;
  positionAfter: number;
};

export type EquityPoint = {
  time: number;
  equity: number;
  cash: number;
  positionQty: number;
  drawdownPct: number;
};

export type BacktestMetrics = {
  initialCash: number;
  finalEquity: number;
  netProfit: number;
  totalReturnPct: number;
  maxDrawdownPct: number;
  tradesCount: number;
  closedTradesCount: number;
  winningTrades: number;
  losingTrades: number;
  winRatePct: number | null;
  profitFactor: number | null;
  sharpeRatio: number | null;
  sharpePeriodsPerYear: number;
  sharpeFormula: string;
  exposurePct: number;
  totalCommission: number;
  barsProcessed: number;
};

export type BacktestResult = {
  ticker: string;
  venue: string;
  interval: string;
  strategy: string;
  params: Record<string, unknown>;
  fillModel: string;
  cancelled: boolean;
  elapsedMs: number;
  metrics: BacktestMetrics;
  equityCurve: EquityPoint[];
  trades: BacktestTrade[];
  tradesTruncated: boolean;
  disclaimer: string;
};

export type BacktestExports = {
  tradesCsv: string;
  equityCsv: string;
};

export const BACKTEST_DISCLAIMER_LINES = [
  "Результаты тестирования на исторических данных не гарантируют будущей доходности. Бэктест работает только на истории и никогда не выставляет реальных заявок.",
  "Использование исторических рыночных данных должно соответствовать условиям провайдера данных и биржи.",
] as const;

export const STRATEGY_OPTIONS: Array<{ id: BacktestStrategyId; label: string }> = [
  { id: "sma_cross", label: "Пересечение SMA" },
  { id: "rsi_reversion", label: "Возврат к среднему (RSI)" },
  { id: "buy_and_hold", label: "Купи и держи" },
  { id: "limit_grid", label: "Лимитная сетка (отступ)" },
];

export function defaultStrategyParams(strategy: BacktestStrategyId): Record<string, string | number> {
  switch (strategy) {
    case "sma_cross":
      return { fastPeriod: 5, slowPeriod: 15, qty: 1, orderType: "market", limitOffsetBps: 0 };
    case "rsi_reversion":
      return { period: 14, oversold: 30, overbought: 70, qty: 1, orderType: "limit" };
    case "buy_and_hold":
      return { qty: 1, orderType: "market" };
    case "limit_grid":
      return { buyOffsetBps: 50, takeProfitBps: 100, qty: 1 };
  }
}

/** Generates a small fictional OHLCV CSV sample for quick offline testing. */
export function buildSampleFictionalCsv(bars = 60): string {
  const lines = ["time,open,high,low,close,volume"];
  let price = 100;
  const start = Date.UTC(2026, 0, 1) / 1000;
  for (let i = 0; i < bars; i += 1) {
    const open = price;
    const close = Math.max(10, open + Math.sin(i * 0.25) * 2.2);
    const high = Math.max(open, close) + 0.7;
    const low = Math.max(1, Math.min(open, close) - 0.7);
    const day = new Date((start + i * 86400) * 1000).toISOString().slice(0, 10);
    lines.push(
      `${day},${open.toFixed(2)},${high.toFixed(2)},${low.toFixed(2)},${close.toFixed(2)},${1000 + (i % 10) * 50}`,
    );
    price = close;
  }
  return lines.join("\n");
}

export function formatPctVal(v: number | null | undefined): string {
  if (v == null || !Number.isFinite(v)) return "—";
  return `${v >= 0 ? "+" : ""}${v.toFixed(2)}%`;
}

export function formatNumVal(v: number | null | undefined, digits = 2): string {
  if (v == null || !Number.isFinite(v)) return "—";
  return v.toFixed(digits);
}

export function formatUnixUtc(ts: number): string {
  if (!Number.isFinite(ts) || ts <= 0) return "—";
  return new Date(ts * 1000).toISOString().replace("T", " ").slice(0, 16);
}

export function parseDateToUnix(raw: string): number | undefined {
  const s = raw.trim();
  if (!s) return undefined;
  const ms = Date.parse(s.length === 10 ? `${s}T00:00:00Z` : s);
  if (!Number.isFinite(ms)) return undefined;
  return Math.floor(ms / 1000);
}
