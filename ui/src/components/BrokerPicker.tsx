import { useEffect, useState } from "react";
import { ErrorBanner } from "@/components/ErrorBanner";
import { extractApiError, isApiErrorBody, type ApiErrorEnvelope } from "@/lib/errors";

type BrokerRow = {
  brokerId: string;
  name: string;
  available: boolean;
  reason?: string | null;
};

/** W-broker: adapter list. Unavailable brokers stay visible with a reason and no action. */
export function BrokerPicker() {
  const [items, setItems] = useState<BrokerRow[]>([]);
  const [error, setError] = useState<ApiErrorEnvelope | null>(null);

  async function refresh() {
    setError(null);
    try {
      const response = await fetch("/api/brokers");
      const data = (await response.json()) as unknown;
      if (!response.ok || isApiErrorBody(data)) {
        setError(extractApiError(data, "Unavailable", "Список брокеров недоступен."));
        return;
      }
      const rows = (data as { items?: BrokerRow[] }).items ?? [];
      setItems(rows);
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
    void refresh();
  }, []);

  return (
    <div className="flex h-full min-h-0 flex-col overflow-auto text-[11px]">
      <div className="flex items-center justify-between border-b border-[var(--color-line)] bg-[var(--color-panel)] px-3 py-1.5">
        <span className="font-semibold uppercase tracking-[0.14em] text-[var(--color-muted)]">
          Брокеры
        </span>
        <button
          type="button"
          className="rounded-sm border border-[var(--color-line)] px-2 py-0.5 hover:border-[var(--color-accent)]"
          onClick={() => void refresh()}
        >
          Обновить
        </button>
      </div>
      {error && <ErrorBanner error={error} className="m-2 rounded-sm border" />}
      <table className="w-full">
        <tbody>
          {items.map((item) => (
            <tr key={item.brokerId} className="border-b border-[var(--color-line)]">
              <td className="px-3 py-1.5">{item.name}</td>
              <td className="px-3 py-1.5 text-[var(--color-muted)]">
                {item.available ? "доступен" : (item.reason ?? "недоступен")}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
