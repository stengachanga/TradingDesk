import { useCallback, useEffect, useState } from "react";
import { ErrorBanner } from "@/components/ErrorBanner";
import { extractApiError, isApiErrorBody, type ApiErrorEnvelope } from "@/lib/errors";
import { cn } from "@/lib/utils";
import { transaqAccountKey, useAccountState } from "@/lib/accounts";

export type InstrumentDetails = {
  ticker: string;
  venue: string;
  name: string;
  isin?: string | null;
  figi?: string | null;
  brokerInstrumentId?: string | null;
  classCode?: string | null;
  kind: string;
  currency: string;
  lot: number;
  priceStep?: string | null;
  tradingStatus: string;
  apiTradeAvailable: boolean;
  forQualInvestor: boolean;
  exchange?: string | null;
  firstCandleAt?: string | null;
};

type InstrumentCardProps = {
  ticker: string;
  venue: string;
};

function tradingStatusMeta(status: string): { label: string; className: string } {
  switch (status) {
    case "trading":
      return { label: "Торги идут", className: "text-[var(--color-bid)]" };
    case "openingAuction":
      return { label: "Аукцион открытия", className: "text-[var(--color-accent)]" };
    case "closingAuction":
      return { label: "Аукцион закрытия", className: "text-[var(--color-accent)]" };
    case "break":
      return { label: "Перерыв", className: "text-[var(--color-muted)]" };
    case "halted":
      return { label: "Приостановлены", className: "text-[var(--color-ask)]" };
    case "closed":
      return { label: "Сессия закрыта", className: "text-[var(--color-muted)]" };
    default:
      return { label: "Статус неизвестен", className: "text-[var(--color-muted)]" };
  }
}

export function InstrumentCard({ ticker, venue }: InstrumentCardProps) {
  const accounts = useAccountState();
  const [card, setCard] = useState<InstrumentDetails | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<ApiErrorEnvelope | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const params = new URLSearchParams({ ticker, venue });
      const transaqKey = transaqAccountKey(accounts.activeKey);
      if (transaqKey) params.set("accountKey", transaqKey);
      const response = await fetch(`/api/instrument?${params}`);
      const body = (await response.json()) as InstrumentDetails;
      if (!response.ok || isApiErrorBody(body)) {
        setCard(null);
        setError(
          extractApiError(
            body,
            "Unavailable",
            `Не удалось загрузить карточку ${ticker}:${venue}.`,
          ),
        );
      } else {
        setCard(body);
      }
    } catch {
      setCard(null);
      setError({
        isError: true,
        code: "Unavailable",
        message: "Локальный feed не отвечает на /api/instrument.",
        retryable: true,
      });
    } finally {
      setLoading(false);
    }
  }, [ticker, venue, accounts.activeKey]);

  useEffect(() => {
    void load();
  }, [load]);

  if (error) {
    return <ErrorBanner error={error} onRetry={() => void load()} />;
  }

  if (loading && !card) {
    return (
      <div className="flex h-7 shrink-0 items-center border-b border-[var(--color-line)] bg-[var(--color-panel)]/50 px-3 font-mono text-[10px] text-[var(--color-muted)]">
        Карточка инструмента {ticker} · {venue}: загрузка…
      </div>
    );
  }

  if (!card) return null;

  const statusMeta = tradingStatusMeta(card.tradingStatus);

  return (
    <div className="flex shrink-0 flex-wrap items-center justify-between gap-x-4 gap-y-1 border-b border-[var(--color-line)] bg-[var(--color-panel)]/50 px-3 py-1 font-mono text-[10px] text-[var(--color-muted)]">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-0.5">
        <span>
          Лот <strong className="text-[var(--color-text)]">{card.lot}</strong>
        </span>
        <span>
          Шаг{" "}
          <strong className="text-[var(--color-text)]">
            {card.priceStep ?? "—"}
          </strong>
        </span>
        <span>
          Валюта{" "}
          <strong className="text-[var(--color-text)]">
            {card.currency || "—"}
          </strong>
        </span>
        {card.classCode && (
          <span>
            Режим{" "}
            <strong className="text-[var(--color-text)]">{card.classCode}</strong>
          </span>
        )}
        {card.isin && (
          <span>
            ISIN{" "}
            <strong className="text-[var(--color-text)]">{card.isin}</strong>
          </span>
        )}
        <span className={cn("font-sans font-medium", statusMeta.className)}>
          {statusMeta.label}
        </span>
        {!card.apiTradeAvailable && (
          <span className="font-sans text-[var(--color-ask)]">API закрыт</span>
        )}
        {card.forQualInvestor && (
          <span className="font-sans text-[var(--color-accent)]">Квал</span>
        )}
      </div>
      {card.figi && (
        <span className="text-[10px] opacity-65">FIGI {card.figi}</span>
      )}
    </div>
  );
}
