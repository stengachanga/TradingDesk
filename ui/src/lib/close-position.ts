/**
 * Pure helpers for the «Закрыть позицию» flow in W-portfolio (R-11).
 * Tested directly with `node --test` without React or DOM.
 */

export type CloseOrderType = "limit" | "market";

export type ClosePreviewResult = {
  ok: boolean;
  dryRun?: boolean;
  orderType?: CloseOrderType | string;
  side?: "buy" | "sell" | string;
  notional?: string | null;
  lot?: number;
  priceStep?: string;
  currency?: string;
  accountKey?: string;
  brokerId?: string;
  mode?: string;
  liveTrading?: boolean;
  issues?: Array<{ code?: string; field?: string; message: string }>;
};

export type ClosePositionTarget = {
  accountKey: string;
  brokerId: string;
  accountId: string;
  ticker: string;
  venue: string;
  qty: string;
  currentPrice?: string | null;
  currency: string;
  blocked: boolean;
};

/** Opposite side needed to close an open position; null for zero/invalid qty. */
export function oppositeSide(qty: string): "sell" | "buy" | null {
  const n = Number(qty.replace(",", "."));
  if (!Number.isFinite(n) || n === 0) return null;
  return n > 0 ? "sell" : "buy";
}

/** Whole lots needed to close the full position (at least 1 when qty != 0). */
export function positionLots(qty: string, lotSize: number): number {
  const n = Math.abs(Number(qty.replace(",", ".")));
  if (!Number.isFinite(n) || n <= 0) return 0;
  const lot = Number.isFinite(lotSize) && lotSize > 0 ? lotSize : 1;
  return Math.max(1, Math.floor(n / lot));
}

/** Only Alor supports market orders via the local API; other brokers refuse explicitly. */
export function supportsMarketClose(brokerId: string): boolean {
  return brokerId.trim().toLowerCase() === "alor";
}

function stepDecimals(priceStep: string): number {
  const clean = priceStep.trim();
  const dot = clean.indexOf(".");
  if (dot === -1) return 2;
  return Math.min(6, Math.max(0, clean.length - dot - 1));
}

/**
 * Compute default limit price from the executing broker's own quote + configurable
 * offset in price steps.
 *
 * - Closing long (side = "sell"): starts from broker bid (fallback: last, currentPrice);
 *   positive offsetTicks makes the sell more aggressive (lower price by offsetTicks * step).
 * - Closing short (side = "buy"): starts from broker ask (fallback: last, currentPrice);
 *   positive offsetTicks makes the buy more aggressive (higher price by offsetTicks * step).
 */
export function computeCloseLimitPrice(input: {
  side: "buy" | "sell";
  bid?: string | null;
  ask?: string | null;
  last?: string | null;
  fallbackPrice?: string | null;
  offsetTicks?: number;
  priceStep?: string | null;
}): string | null {
  const rawBase =
    input.side === "sell"
      ? (input.bid ?? input.last ?? input.fallbackPrice)
      : (input.ask ?? input.last ?? input.fallbackPrice);
  if (!rawBase) return null;
  const base = Number(String(rawBase).replace(",", "."));
  if (!Number.isFinite(base) || base <= 0) return null;

  const stepStr = input.priceStep?.trim() || "0.01";
  const stepNum = Number(stepStr.replace(",", "."));
  const step = Number.isFinite(stepNum) && stepNum > 0 ? stepNum : 0.01;
  const ticks = Number.isFinite(input.offsetTicks ?? 0) ? Math.trunc(input.offsetTicks ?? 0) : 0;

  const rawAdjusted = input.side === "sell" ? base - ticks * step : base + ticks * step;
  if (rawAdjusted <= 0) return null;

  const snapped = Math.round(rawAdjusted / step) * step;
  const decimals = stepDecimals(stepStr);
  return snapped.toFixed(decimals);
}

/** Build the POST /api/preview payload bound strictly to the position's own accountKey. */
export function buildClosePreviewPayload(input: {
  accountKey: string;
  ticker: string;
  venue: string;
  side: "buy" | "sell";
  qtyLots: number;
  orderType: CloseOrderType;
  price: string;
}) {
  return {
    accountKey: input.accountKey,
    ticker: input.ticker,
    venue: input.venue,
    side: input.side,
    qtyLots: input.qtyLots,
    orderType: input.orderType,
    price: input.orderType === "market" ? "" : input.price.trim(),
  };
}

/** Build the POST /api/place payload with preview binding (never cross-broker). */
export function buildClosePlacePayload(input: {
  preview: ClosePreviewResult;
  accountKey: string;
  brokerId: string;
  ticker: string;
  venue: string;
  side: "buy" | "sell";
  qtyLots: number;
  orderType: CloseOrderType;
  price: string;
}) {
  return {
    accountKey: input.accountKey,
    previewAccountKey: input.preview.accountKey ?? input.accountKey,
    previewBrokerId: input.preview.brokerId ?? input.brokerId,
    previewMode: input.preview.mode ?? "sandbox",
    ticker: input.ticker,
    venue: input.venue,
    side: input.side,
    qtyLots: input.qtyLots,
    orderType: input.orderType,
    price: input.orderType === "market" ? "" : input.price.trim(),
  };
}

/**
 * Safety gate check for enabling «Выставить» in the close-position drawer:
 * requires a fresh passing preview bound to the exact position accountKey AND liveTrading enabled.
 */
export function canSubmitCloseOrder(
  preview: ClosePreviewResult | null,
  targetAccountKey: string,
): boolean {
  if (!preview || !preview.ok) return false;
  if (!preview.liveTrading) return false;
  if (preview.accountKey && preview.accountKey !== targetAccountKey) return false;
  return true;
}
