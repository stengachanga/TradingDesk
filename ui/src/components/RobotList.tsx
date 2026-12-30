import { useEffect, useState } from "react";
import { ErrorBanner } from "@/components/ErrorBanner";
import { extractApiError, isApiErrorBody, type ApiErrorEnvelope } from "@/lib/errors";
import { activeAccount, refreshAccounts, useAccountState } from "@/lib/accounts";

type RobotRow = {
  id: string;
  name: string;
  status: "running" | "stopped" | string;
  accountKey: string | null;
  robotEnabled: boolean;
};

/** W-robots: name, running/stopped, bound account. Start and stop stay on the sidecar. */
export function RobotList() {
  const accounts = useAccountState();
  const active = activeAccount(accounts);
  const [items, setItems] = useState<RobotRow[] | null>(null);
  const [error, setError] = useState<ApiErrorEnvelope | null>(null);
  const [pending, setPending] = useState(false);

  async function load() {
    try {
      const response = await fetch("/api/robots");
      const data = (await response.json()) as unknown;
      if (!response.ok || isApiErrorBody(data)) {
        setError(extractApiError(data, "Unavailable", "Список роботов недоступен."));
        return;
      }
      const body = data as { items?: RobotRow[] };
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
    void refreshAccounts();
    void load();
    const timer = window.setInterval(() => void load(), 2000);
    return () => window.clearInterval(timer);
  }, []);

  async function post(url: string, body: unknown) {
    setPending(true);
    setError(null);
    try {
      const response = await fetch(url, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(body),
      });
      const data = (await response.json()) as unknown;
      if (!response.ok || isApiErrorBody(data)) {
        setError(extractApiError(data, "Unavailable", "Операция с роботом не выполнена."));
      }
      await load();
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
    <div className="flex h-full min-h-0 flex-col" data-testid="robot-list">
      <div className="flex h-7 shrink-0 items-center border-b border-[var(--color-line)] bg-[var(--color-panel)] px-3 text-[11px] font-semibold uppercase tracking-[0.14em] text-[var(--color-muted)]">
        Роботы
      </div>
      {error && <ErrorBanner error={error} onRetry={() => void load()} />}
      {items === null && !error && (
        <p className="px-3 py-2 text-[12px] text-[var(--color-muted)]" data-testid="robot-loading">
          Загрузка…
        </p>
      )}
      {items && items.length === 0 && (
        <p className="px-3 py-2 text-[12px] text-[var(--color-muted)]" data-testid="robot-empty">
          Роботов нет
        </p>
      )}
      {items && items.length > 0 && (
        <ul className="min-w-0 divide-y divide-[var(--color-line)]">
          {items.map((robot) => {
            const running = robot.status === "running";
            return (
              <li
                key={robot.id}
                className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 px-3 py-1.5 text-[12px]"
                data-testid="robot-row"
              >
                <span className="min-w-0 font-medium">{robot.name}</span>
                <span className="font-mono" data-testid="robot-status">
                  {running ? "running" : "stopped"}
                </span>
                <span
                  className="min-w-0 flex-1 truncate font-mono text-[11px] text-[var(--color-muted)]"
                  data-testid="robot-account"
                  title={robot.accountKey ?? undefined}
                >
                  {robot.accountKey ?? "—"}
                </span>
                {running ? (
                  <button
                    type="button"
                    disabled={pending}
                    className="shrink-0 rounded-sm border border-[var(--color-line)] px-2 py-0.5 text-[11px]"
                    onClick={() => void post("/api/robots/stop", { robotId: robot.id })}
                  >
                    Остановить
                  </button>
                ) : (
                  <button
                    type="button"
                    disabled={pending || !active}
                    className="shrink-0 rounded-sm border border-[var(--color-line)] px-2 py-0.5 text-[11px] disabled:opacity-50"
                    onClick={() =>
                      void post("/api/robots/start", {
                        robotId: robot.id,
                        accountKey: active?.accountKey,
                      })
                    }
                  >
                    Запустить
                  </button>
                )}
              </li>
            );
          })}
        </ul>
      )}
      {!active && (
        <p className="px-3 py-2 text-[11px] text-[var(--color-muted)]">
          Выберите счёт, чтобы запустить робота. Live не включается.
        </p>
      )}
    </div>
  );
}
