import { useCallback, useEffect, useState } from "react";
import { setActiveAccount, useAccountState } from "@/lib/accounts";
import { ErrorBanner } from "@/components/ErrorBanner";
import { extractApiError, isApiErrorBody, type ApiErrorEnvelope } from "@/lib/errors";
import { formatPrice } from "@/lib/quotes";
import { cn } from "@/lib/utils";

type Account = {
  accountId: string;
  accountKey?: string;
  connectionId?: string;
  brokerId?: string;
  name: string;
  kind: string;
  brokerEnv: string;
  status: string;
  access: string;
};

type CashBalance = {
  currency: string;
  available: string;
  blocked: string;
  total: string;
};

type PortfolioPosition = {
  accountId: string;
  ticker: string;
  venue: string;
  kind: string;
  qty: string;
  avgPrice?: string | null;
  currentPrice?: string | null;
  currency: string;
  expectedYield?: string | null;
  dailyYield?: string | null;
  blocked: boolean;
};

type PortfolioSnapshot = {
  accountId?: string | null;
  valuation: string;
  valuationCurrency: string;
  totalShares?: string | null;
  totalBonds?: string | null;
  totalEtf?: string | null;
  totalCurrencies?: string | null;
  totalFutures?: string | null;
  expectedYieldPct?: string | null;
  dailyYield?: string | null;
  dailyYieldPct?: string | null;
  balances: CashBalance[];
  positions: PortfolioPosition[];
  code?: string;
};

type AccountsResponse = {
  items?: Account[];
  code?: string;
};

type PortfolioProps = {
  feed: "loading" | "live" | "offline";
  refreshNonce: number;
};

function yieldColor(value?: string | null): string {
  if (!value) return "text-[var(--color-muted)]";
  const num = Number(value);
  if (Number.isNaN(num) || num === 0) return "text-[var(--color-muted)]";
  return num > 0 ? "text-[var(--color-bid)]" : "text-[var(--color-ask)]";
}

function formatSigned(value?: string | null, suffix = ""): string {
  if (!value) return "—";
  const num = Number(value);
  if (Number.isNaN(num)) return `${value}${suffix}`;
  const sign = num > 0 ? "+" : "";
  return `${sign}${value}${suffix}`;
}

export function Portfolio({ feed, refreshNonce }: PortfolioProps) {
  const [accounts, setAccounts] = useState<Account[]>([]);
  const [selectedAccountId, setSelectedAccountId] = useState<string>("");
  const globalActiveKey = useAccountState().activeKey;
  const [snapshot, setSnapshot] = useState<PortfolioSnapshot | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<ApiErrorEnvelope | null>(null);

  const loadAll = useCallback(
    async (accountOverride?: string, silent = false) => {
      if (!silent) setLoading(true);
      try {
        const accResp = await fetch("/api/accounts");
        const accBody = (await accResp.json()) as AccountsResponse;
        let nextAccounts: Account[] = [];
        if (accResp.ok && !accBody.code) {
          nextAccounts = accBody.items ?? [];
          setAccounts(nextAccounts);
        }

        const globalKey = globalActiveKey;
        const globalMatch = globalKey
          ? nextAccounts.find((a) => a.accountKey === globalKey)?.accountId
          : undefined;
        const effectiveId =
          accountOverride !== undefined
            ? accountOverride
            : globalMatch || selectedAccountId || nextAccounts[0]?.accountId || "";
        if (!selectedAccountId && effectiveId) {
          setSelectedAccountId(effectiveId);
        }

        const keyForId = nextAccounts.find((a) => a.accountId === effectiveId)?.accountKey;
        const url = keyForId
          ? `/api/portfolio?accountKey=${encodeURIComponent(keyForId)}`
          : effectiveId
            ? `/api/portfolio?accountId=${encodeURIComponent(effectiveId)}`
            : "/api/portfolio";
        const portResp = await fetch(url);
        const portBody = (await portResp.json()) as PortfolioSnapshot;
        if (!portResp.ok || isApiErrorBody(portBody)) {
          setError(
            extractApiError(
              portBody,
              "Unavailable",
              "Не удалось загрузить портфель песочницы.",
            ),
          );
        } else {
          setSnapshot(portBody);
          setError(null);
        }
      } catch {
        setError({
          isError: true,
          code: "Unavailable",
          message: "Локальный feed не отвечает на /api/portfolio.",
          retryable: true,
        });
      } finally {
        if (!silent) setLoading(false);
      }
    },
    [selectedAccountId, globalActiveKey],
  );

  useEffect(() => {
    void loadAll(undefined, false);
  }, [loadAll, refreshNonce]);

  useEffect(() => {
    if (feed !== "live") return;
    const timer = window.setInterval(() => {
      void loadAll(undefined, true);
    }, 10000);
    return () => window.clearInterval(timer);
  }, [feed, loadAll]);

  const activeAccount =
    accounts.find((a) => a.accountId === selectedAccountId) ?? accounts[0];

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--color-line)] px-3 py-1.5 text-[11px]">
        <div className="flex flex-wrap items-center gap-3 font-mono">
          {accounts.length > 1 ? (
            <label className="flex items-center gap-1.5 text-[var(--color-muted)]">
              <span>Счёт:</span>
              <select
                value={selectedAccountId}
                onChange={(event) => {
                  const id = event.target.value;
                  setSelectedAccountId(id);
                  const key = accounts.find((a) => a.accountId === id)?.accountKey;
                  if (key) setActiveAccount(key);
                  void loadAll(id, false);
                }}
                className="rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 py-0.5 text-[11px] text-[var(--color-text)]"
              >
                {accounts.map((acc) => (
                  <option key={acc.accountId} value={acc.accountId}>
                    {acc.name} ({acc.accountId.slice(0, 8)}…)
                  </option>
                ))}
              </select>
            </label>
          ) : activeAccount ? (
            <span className="text-[var(--color-muted)]" title={activeAccount.accountId}>
              Счёт: <span className="text-[var(--color-text)]">{activeAccount.name}</span>{" "}
              ({activeAccount.status})
            </span>
          ) : (
            <span className="text-[var(--color-muted)]">Счёт песочницы не найден</span>
          )}

          {snapshot && (
            <>
              <span className="text-[var(--color-muted)]">
                Оценка:{" "}
                <span className="text-[var(--color-text)]">
                  {snapshot.valuation} {snapshot.valuationCurrency}
                </span>
              </span>
              {snapshot.expectedYieldPct && (
                <span className={yieldColor(snapshot.expectedYieldPct)}>
                  Доходность: {formatSigned(snapshot.expectedYieldPct, "%")}
                </span>
              )}
              {snapshot.balances.length > 0 && (
                <span className="text-[var(--color-muted)]">
                  Деньги:{" "}
                  {snapshot.balances
                    .map(
                      (b) =>
                        `${b.available} ${b.currency}${b.blocked !== "0" ? ` (блок ${b.blocked})` : ""}`,
                    )
                    .join(" · ")}
                </span>
              )}
            </>
          )}
        </div>
        <button
          type="button"
          disabled={loading}
          onClick={() => void loadAll(undefined, false)}
          className="rounded-sm border border-[var(--color-line)] px-2 py-0.5 text-[11px] text-[var(--color-text)] hover:bg-[var(--color-panel-2)] disabled:opacity-50"
        >
          {loading ? "Загрузка…" : "Обновить"}
        </button>
      </div>

      {error && (
        <ErrorBanner
          error={error}
          onRetry={() => void loadAll(selectedAccountId, false)}
        />
      )}

      <div className="min-h-0 flex-1 overflow-auto">
        {loading && !snapshot ? (
          <p className="px-3 py-3 text-[12px] text-[var(--color-muted)]">
            Загрузка портфеля песочницы…
          </p>
        ) : !snapshot || snapshot.positions.length === 0 ? (
          <p className="px-3 py-3 text-[12px] text-[var(--color-muted)]">
            Позиций нет
          </p>
        ) : (
          <table className="w-full border-collapse text-left font-mono text-[11px]">
            <thead className="sticky top-0 bg-[var(--color-panel)] text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
              <tr className="border-b border-[var(--color-line)]">
                <th className="px-3 py-1.5 font-normal">Инструмент</th>
                <th className="px-2 py-1.5 font-normal">Тип</th>
                <th className="px-2 py-1.5 font-normal text-right">Кол-во</th>
                <th className="px-2 py-1.5 font-normal text-right">Средняя</th>
                <th className="px-2 py-1.5 font-normal text-right">Текущая</th>
                <th className="px-3 py-1.5 font-normal text-right">Доходность</th>
              </tr>
            </thead>
            <tbody>
              {snapshot.positions.map((pos) => (
                <tr
                  key={`${pos.ticker}:${pos.venue}:${pos.kind}`}
                  className="border-b border-[var(--color-line)]/60 hover:bg-[var(--color-panel-2)]/60"
                >
                  <td className="px-3 py-1.5 text-[var(--color-text)]">
                    {pos.ticker}
                    <span className="ml-1 text-[var(--color-muted)]">{pos.venue}</span>
                  </td>
                  <td className="px-2 py-1.5 text-[var(--color-muted)]">{pos.kind}</td>
                  <td className="px-2 py-1.5 text-right text-[var(--color-text)]">
                    {pos.qty}
                  </td>
                  <td className="px-2 py-1.5 text-right text-[var(--color-text)]">
                    {formatPrice(pos.avgPrice)}
                  </td>
                  <td className="px-2 py-1.5 text-right text-[var(--color-text)]">
                    {formatPrice(pos.currentPrice)}
                  </td>
                  <td
                    className={cn(
                      "px-3 py-1.5 text-right font-medium",
                      yieldColor(pos.expectedYield),
                    )}
                  >
                    {formatSigned(pos.expectedYield)}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>
    </div>
  );
}
