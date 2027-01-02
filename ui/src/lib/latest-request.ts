import { splitAccountKey } from "./accounts.ts";
import type { ApiErrorEnvelope } from "./errors.ts";

export type LatestRequest = {
  signal: AbortSignal;
  isCurrent: () => boolean;
};

/** Only the most recently started request may update the widget. */
export function createLatestRequest() {
  let current: AbortController | null = null;
  return {
    begin(): LatestRequest {
      current?.abort();
      const controller = new AbortController();
      current = controller;
      return {
        signal: controller.signal,
        isCurrent: () => current === controller && !controller.signal.aborted,
      };
    },
    cancel() {
      current?.abort();
      current = null;
    },
  };
}

export type LatestRequestSequence = ReturnType<typeof createLatestRequest>;

/** Local error for an instrument that the active ccxt account cannot serve. */
export function ccxtVenueMismatch(
  accountKey: string | null | undefined,
  ticker: string,
  venue: string | null | undefined,
): ApiErrorEnvelope | null {
  const account = splitAccountKey(accountKey);
  if (!account || account.brokerId !== "ccxt") return null;
  const requested = (venue ?? "").trim().toUpperCase();
  const expected = account.accountId.trim().toUpperCase();
  if (!requested || requested === expected) return null;
  return {
    isError: true,
    code: "NotFound",
    message:
      "Для счёта ccxt (" + expected + ") выберите криптопару этой биржи: " +
      ticker + " · " + requested + " относится к другой площадке.",
    retryable: false,
  };
}
