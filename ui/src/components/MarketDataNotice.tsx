import { useEffect, useState } from "react";
import { MAIN_WINDOW_LABEL } from "@/workspace/windows";
import {
  BROKER_CONNECTED_EVENT,
  MARKET_DATA_NOTICE_OPEN_EVENT,
  MARKET_DATA_NOTICE_PARAGRAPHS,
  MARKET_DATA_NOTICE_TITLE,
  acknowledgeMarketDataNotice,
  isMarketDataNoticeAcknowledged,
  shouldShowMarketDataNotice,
  type NoticeReason,
} from "@/lib/market-data-notice";

const REASON_LABELS: Record<NoticeReason, string> = {
  "first-run": "Первый запуск",
  "broker-connected": "Подключение брокера",
  manual: "",
};

/** Market-data notice (phase 8, A0): first launch, broker connection, manual reopen. */
export function MarketDataNotice({ windowLabel }: { windowLabel: string }) {
  const [reason, setReason] = useState<NoticeReason | null>("first-run");
  const [acknowledged, setAcknowledged] = useState(() => isMarketDataNoticeAcknowledged());

  useEffect(() => {
    const onConnected = () => setReason("broker-connected");
    const onOpen = () => setReason("manual");
    window.addEventListener(BROKER_CONNECTED_EVENT, onConnected);
    window.addEventListener(MARKET_DATA_NOTICE_OPEN_EVENT, onOpen);
    return () => {
      window.removeEventListener(BROKER_CONNECTED_EVENT, onConnected);
      window.removeEventListener(MARKET_DATA_NOTICE_OPEN_EVENT, onOpen);
    };
  }, []);

  const visible = shouldShowMarketDataNotice({
    reason,
    acknowledged,
    mainWindow: windowLabel === MAIN_WINDOW_LABEL,
  });
  if (!visible || reason === null) return null;

  const dismiss = () => {
    acknowledgeMarketDataNotice();
    setAcknowledged(true);
    setReason(null);
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4"
      data-testid="market-data-notice-backdrop"
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="market-data-notice-title"
        data-testid="market-data-notice"
        data-reason={reason}
        className="w-full max-w-lg rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] p-4 text-[12px] leading-relaxed text-[var(--color-text)] shadow-lg"
      >
        <div className="mb-2 flex items-baseline justify-between gap-2">
          <h2 id="market-data-notice-title" className="text-sm font-semibold">
            {MARKET_DATA_NOTICE_TITLE}
          </h2>
          {REASON_LABELS[reason] && (
            <span className="text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
              {REASON_LABELS[reason]}
            </span>
          )}
        </div>
        {MARKET_DATA_NOTICE_PARAGRAPHS.map((text) => (
          <p key={text} className="mb-2">
            {text}
          </p>
        ))}
        <div className="mt-3 flex justify-end">
          <button
            type="button"
            autoFocus
            data-testid="market-data-notice-ack"
            className="rounded-sm border border-[var(--color-line)] bg-[var(--color-panel-2)] px-3 py-1 hover:border-[var(--color-accent)]"
            onClick={dismiss}
          >
            Понятно
          </button>
        </div>
      </div>
    </div>
  );
}
