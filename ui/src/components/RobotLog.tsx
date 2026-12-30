import { useEffect, useState } from "react";
import { ErrorBanner } from "@/components/ErrorBanner";
import { extractApiError, isApiErrorBody, type ApiErrorEnvelope } from "@/lib/errors";

type RobotEvent = {
  at?: string;
  robotId: string;
  kind: string;
  message: string;
  method?: string;
  code?: string;
  ticker?: string;
  qtyLots?: number | string;
  dryRun?: boolean;
  reason?: string;
};

const KIND_LABEL: Record<string, string> = {
  start: "старт",
  preview: "проверка",
  place: "заявка",
  cancel: "снятие",
  reject: "отказ",
  stop: "остановка",
};

function eventDetail(event: RobotEvent): string {
  const parts = [
    event.method,
    event.code,
    event.ticker,
    event.qtyLots !== undefined ? `${event.qtyLots} лот.` : undefined,
    event.dryRun === undefined ? undefined : event.dryRun ? "dry-run" : "live",
    event.reason,
  ].filter((part): part is string => Boolean(part));
  return parts.join(" · ");
}

/** W-robot-log: latest robot events. Empty until a robot has started. */
export function RobotLog() {
  const [items, setItems] = useState<RobotEvent[] | null>(null);
  const [error, setError] = useState<ApiErrorEnvelope | null>(null);

  async function load() {
    try {
      const response = await fetch("/api/robots/log");
      const data = (await response.json()) as unknown;
      if (!response.ok || isApiErrorBody(data)) {
        setError(extractApiError(data, "Unavailable", "Журнал робота недоступен."));
        return;
      }
      const body = data as { items?: RobotEvent[] };
      setItems(Array.isArray(body.items) ? body.items : []);
      setError(null);
    } catch {
      setError({
        isError: true,
        code: "Unavailable",
        message: "Локальный feed не отвечает.",
        retryable: true,
      });
    }
  }

  useEffect(() => {
    void load();
    const timer = window.setInterval(() => void load(), 2000);
    return () => window.clearInterval(timer);
  }, []);

  return (
    <div className="flex h-full min-h-0 flex-col" data-testid="robot-log">
      <div className="flex h-7 shrink-0 items-center border-b border-[var(--color-line)] bg-[var(--color-panel)] px-3 text-[11px] font-semibold uppercase tracking-[0.14em] text-[var(--color-muted)]">
        Журнал робота
      </div>
      {error && <ErrorBanner error={error} onRetry={() => void load()} />}
      {items && items.length === 0 && (
        <p className="px-3 py-2 text-[12px] text-[var(--color-muted)]" data-testid="robot-log-empty">
          Робот ещё не запускался
        </p>
      )}
      {items && items.length > 0 && (
        <ul className="min-h-0 overflow-auto px-3 py-1 text-[12px]">
          {items.map((event, index) => (
            <li key={`${event.kind}-${index}`} className="border-b border-[var(--color-line)] py-1" data-testid="robot-log-row">
              <span className="font-mono text-[11px] text-[var(--color-muted)]">
                {event.at ?? ""} {KIND_LABEL[event.kind] ?? event.kind}
              </span>{" "}
              {event.message}
              {eventDetail(event) ? ` ${eventDetail(event)}` : ""}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
