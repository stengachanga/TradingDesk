/**
 * Market-data notice (phase 8, A0). Pure logic, unit-tested with node:test.
 *
 * The notice is shown on the first launch until the user presses «Понятно»
 * (acknowledgement is stored in localStorage), and again each time a broker
 * connection is added in W-connections. It can be reopened from W-connections.
 */

export const MARKET_DATA_NOTICE_KEY = "tradingdesk.marketDataNotice.v1";
export const MARKET_DATA_NOTICE_ACK = "acknowledged";
/** Window event dispatched after a broker connection is added successfully. */
export const BROKER_CONNECTED_EVENT = "desk-broker-connected";
/** Window event that reopens the notice on request. */
export const MARKET_DATA_NOTICE_OPEN_EVENT = "desk-market-data-notice-open";

export const MARKET_DATA_NOTICE_TITLE = "Рыночные данные";

export const MARKET_DATA_NOTICE_PARAGRAPHS: readonly string[] = [
  "TradingDesk поставляется без рыночных данных. Котировки, стаканы, лента сделок и история свечей появляются только после подключения вашего брокерского счёта или другого источника.",
  "Эти данные вы получаете от своего брокера на условиях ваших договоров с брокером и правил биржи. Используйте их только для личного участия в торгах.",
  "Не передавайте данные третьим лицам, не публикуйте скриншоты с текущими рыночными данными и не открывайте локальный API и MCP другим людям или сервисам, если условия брокера и биржи этого не разрешают.",
  "Соблюдение этих условий — ваша ответственность. Этот текст не является юридической консультацией.",
];

export type NoticeStorage = Pick<Storage, "getItem" | "setItem">;

function safeStorage(storage?: NoticeStorage | null): NoticeStorage | null {
  if (storage) return storage;
  try {
    return typeof window !== "undefined" ? window.localStorage : null;
  } catch {
    return null;
  }
}

/** True once the user has pressed «Понятно» on this computer. */
export function isMarketDataNoticeAcknowledged(storage?: NoticeStorage | null): boolean {
  const store = safeStorage(storage);
  if (!store) return false;
  try {
    return store.getItem(MARKET_DATA_NOTICE_KEY) === MARKET_DATA_NOTICE_ACK;
  } catch {
    return false;
  }
}

export function acknowledgeMarketDataNotice(storage?: NoticeStorage | null): void {
  const store = safeStorage(storage);
  if (!store) return;
  try {
    store.setItem(MARKET_DATA_NOTICE_KEY, MARKET_DATA_NOTICE_ACK);
  } catch {
    // Storage may be unavailable; the notice is then shown again next launch.
  }
}

export type NoticeReason = "first-run" | "broker-connected" | "manual";

/**
 * Whether the notice is visible. First launch shows it in the main window only
 * until acknowledged; a broker connection or a manual request shows it again.
 */
export function shouldShowMarketDataNotice(input: {
  reason: NoticeReason | null;
  acknowledged: boolean;
  mainWindow: boolean;
}): boolean {
  if (input.reason === "broker-connected" || input.reason === "manual") return true;
  if (input.reason === "first-run") return input.mainWindow && !input.acknowledged;
  return false;
}

/** Called by W-connections after POST /api/connections succeeds. */
export function notifyBrokerConnected(): void {
  if (typeof window === "undefined") return;
  window.dispatchEvent(new Event(BROKER_CONNECTED_EVENT));
}

/** Called by the «Рыночные данные» button in W-connections. */
export function requestMarketDataNotice(): void {
  if (typeof window === "undefined") return;
  window.dispatchEvent(new Event(MARKET_DATA_NOTICE_OPEN_EVENT));
}
