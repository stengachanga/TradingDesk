import { useState } from "react";
import { ErrorBanner } from "@/components/ErrorBanner";
import { extractApiError, isApiErrorBody, type ApiErrorEnvelope } from "@/lib/errors";

/** W-kill: one button stops every robot. Cancels stay behind the live lock. */
export function KillSwitch() {
  const [error, setError] = useState<ApiErrorEnvelope | null>(null);
  const [pending, setPending] = useState(false);
  const [done, setDone] = useState<string | null>(null);

  async function kill() {
    setPending(true);
    setError(null);
    setDone(null);
    try {
      const response = await fetch("/api/robots/kill", { method: "POST" });
      const data = (await response.json()) as unknown;
      if (!response.ok || isApiErrorBody(data)) {
        setError(extractApiError(data, "Unavailable", "Роботы не остановлены."));
        return;
      }
      const body = data as { items?: Array<{ status?: string; dryRun?: boolean }> };
      const stopped = (body.items ?? []).filter((item) => item.status === "stopped").length;
      const dry = (body.items ?? []).some((item) => item.dryRun);
      setDone(
        dry
          ? `Остановлено роботов: ${stopped}. Снятие заявок без live не ушло к брокеру.`
          : `Остановлено роботов: ${stopped}.`,
      );
    } catch {
      setError({
        isError: true,
        code: "Unavailable",
        message: "Локальный feed не отвечает.",
        retryable: true,
      });
    } finally {
      setPending(false);
    }
  }

  return (
    <div className="flex h-full min-h-0 flex-col" data-testid="kill-switch">
      <div className="flex h-7 shrink-0 items-center border-b border-[var(--color-line)] bg-[var(--color-panel)] px-3 text-[11px] font-semibold uppercase tracking-[0.14em] text-[var(--color-muted)]">
        Стоп роботов
      </div>
      {error && <ErrorBanner error={error} />}
      <div className="flex flex-col gap-2 px-3 py-2">
        <button
          type="button"
          disabled={pending}
          data-testid="kill-robots"
          className="self-start rounded-sm border border-[var(--color-line)] px-2 py-1 text-[12px]"
          onClick={() => void kill()}
        >
          Остановить роботов
        </button>
        {done && (
          <p className="text-[11px] text-[var(--color-muted)]" data-testid="kill-result">
            {done}
          </p>
        )}
      </div>
    </div>
  );
}
