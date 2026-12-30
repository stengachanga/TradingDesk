import { useEffect, useState } from "react";
import { ErrorBanner } from "@/components/ErrorBanner";
import { extractApiError, isApiErrorBody, type ApiErrorEnvelope } from "@/lib/errors";

type AllowedTicker = { ticker: string; venue: string };

type RobotRow = {
  id: string;
  name: string;
  allowedTickers?: AllowedTicker[];
  maxQtyLots?: number;
  maxLoss?: string | null;
  robotEnabled?: boolean;
};

function formatTickers(items: AllowedTicker[] | undefined): string {
  return (items ?? []).map((item) => `${item.ticker} ${item.venue}`).join("\n");
}

function parseTickers(text: string): AllowedTicker[] {
  return text
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean)
    .map((line) => {
      const [ticker, venue] = line.split(/\s+/);
      return { ticker: (ticker ?? "").toUpperCase(), venue: (venue ?? "").toUpperCase() };
    });
}

/** W-robot-config: whitelist, size cap, stored maxLoss, robotEnabled. Live stays a separate toggle. */
export function RobotConfig() {
  const [robot, setRobot] = useState<RobotRow | null>(null);
  const [tickers, setTickers] = useState("");
  const [maxQtyLots, setMaxQtyLots] = useState("1");
  const [maxLoss, setMaxLoss] = useState("");
  const [robotEnabled, setRobotEnabled] = useState(false);
  const [error, setError] = useState<ApiErrorEnvelope | null>(null);
  const [pending, setPending] = useState(false);
  const [saved, setSaved] = useState(false);

  async function load() {
    try {
      const response = await fetch("/api/robots");
      const data = (await response.json()) as unknown;
      if (!response.ok || isApiErrorBody(data)) {
        setError(extractApiError(data, "Unavailable", "Настройка робота недоступна."));
        return;
      }
      const body = data as { items?: RobotRow[] };
      const first = body.items?.[0] ?? null;
      setRobot(first);
      if (first) {
        setTickers(formatTickers(first.allowedTickers));
        setMaxQtyLots(String(first.maxQtyLots ?? 1));
        setMaxLoss(first.maxLoss ?? "");
        setRobotEnabled(Boolean(first.robotEnabled));
      }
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
  }, []);

  async function save() {
    if (!robot) return;
    setPending(true);
    setSaved(false);
    setError(null);
    try {
      const response = await fetch("/api/robots/config", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          robotId: robot.id,
          allowedTickers: parseTickers(tickers),
          maxQtyLots: Number(maxQtyLots),
          maxLoss: maxLoss.trim() === "" ? null : maxLoss.trim(),
          robotEnabled,
        }),
      });
      const data = (await response.json()) as unknown;
      if (!response.ok || isApiErrorBody(data)) {
        setError(extractApiError(data, "Rejected", "Настройка робота не сохранена."));
        return;
      }
      setSaved(true);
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
    <div className="flex h-full min-h-0 flex-col" data-testid="robot-config">
      <div className="flex h-7 shrink-0 items-center border-b border-[var(--color-line)] bg-[var(--color-panel)] px-3 text-[11px] font-semibold uppercase tracking-[0.14em] text-[var(--color-muted)]">
        Настройка робота
      </div>
      {error && <ErrorBanner error={error} onRetry={() => void load()} />}
      {!robot && !error && (
        <p className="px-3 py-2 text-[12px] text-[var(--color-muted)]">Загрузка…</p>
      )}
      {robot && (
        <form
          className="flex min-h-0 flex-col gap-2 overflow-auto px-3 py-2 text-[12px]"
          onSubmit={(event) => {
            event.preventDefault();
            void save();
          }}
        >
          <p className="text-[var(--color-muted)]">{robot.name}</p>
          <label className="flex flex-col gap-1">
            <span>Белый список, строка: тикер и площадка</span>
            <textarea
              data-testid="robot-allowed"
              className="min-h-16 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2 py-1 font-mono"
              value={tickers}
              onChange={(event) => setTickers(event.target.value)}
              placeholder="SBER MOEX"
            />
          </label>
          <label className="flex items-center gap-2">
            <span>maxQtyLots</span>
            <input
              data-testid="robot-max-qty"
              className="w-20 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2 py-0.5 font-mono"
              value={maxQtyLots}
              onChange={(event) => setMaxQtyLots(event.target.value)}
              inputMode="numeric"
            />
          </label>
          <label className="flex items-center gap-2">
            <span>maxLoss</span>
            <input
              data-testid="robot-max-loss"
              className="w-28 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2 py-0.5 font-mono"
              value={maxLoss}
              onChange={(event) => setMaxLoss(event.target.value)}
              placeholder="не задан"
            />
          </label>
          <label className="flex items-center gap-2">
            <input
              data-testid="robot-enabled"
              type="checkbox"
              checked={robotEnabled}
              onChange={(event) => setRobotEnabled(event.target.checked)}
            />
            <span>Робот разрешён</span>
          </label>
          <p className="text-[11px] text-[var(--color-muted)]">
            Live заявка робота проходит только при robotEnabled и включённом live счёта. Пустой список отклоняет любую заявку.
          </p>
          <button
            type="submit"
            disabled={pending}
            className="self-start rounded-sm border border-[var(--color-line)] px-2 py-0.5 text-[11px]"
          >
            Сохранить
          </button>
          {saved && (
            <p className="text-[11px] text-[var(--color-muted)]" data-testid="robot-config-saved">
              Сохранено
            </p>
          )}
        </form>
      )}
    </div>
  );
}
