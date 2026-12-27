/** Shared pieces of the portfolio analytics widgets (V2-7). */
import { useEffect, useState, useSyncExternalStore, type ReactNode } from "react";
import { splitAccountKey, useAccountState } from "@/lib/accounts";
import { extractApiError } from "@/lib/errors";
import {
  ANALYTICS_PERIODS,
  BASE_CURRENCIES,
  PERIOD_LABELS,
  analyticsNotices,
  analyticsUrl,
  getAnalyticsView,
  isAnalyticsPeriod,
  setAnalyticsBaseCurrency,
  setAnalyticsPeriod,
  subscribeAnalyticsView,
  syncAnalytics,
  type AnalyticsEndpoint,
  type AnalyticsNotice,
} from "@/lib/analytics";
import { cn } from "@/lib/utils";

export function useAnalyticsView() {
  return useSyncExternalStore(subscribeAnalyticsView, getAnalyticsView, getAnalyticsView);
}

export type LoadState<T> = {
  data: T | null;
  error: string | null;
  loading: boolean;
};

/** Loads one analytics endpoint for the active account, period and base currency. */
export function useAnalyticsData<T>(
  endpoint: AnalyticsEndpoint,
  extra?: Record<string, string | number | undefined>,
): LoadState<T> & { accountKey: string | null } {
  const accounts = useAccountState();
  const view = useAnalyticsView();
  const accountKey = accounts.activeKey;
  const extraKey = JSON.stringify(extra ?? {});
  const [state, setState] = useState<LoadState<T>>({ data: null, error: null, loading: true });
  useEffect(() => {
    const controller = new AbortController();
    const url = analyticsUrl(endpoint, {
      accountKey,
      period: view.period,
      baseCurrency: view.baseCurrency,
      extra: JSON.parse(extraKey) as Record<string, string | number | undefined>,
    });
    setState((prev) => ({ ...prev, loading: true }));
    fetch(url, { signal: controller.signal })
      .then(async (resp) => {
        const body = (await resp.json().catch(() => null)) as unknown;
        if (controller.signal.aborted) return;
        if (!resp.ok || !body || typeof body !== "object") {
          const err = extractApiError(body, "Unavailable", "Аналитика недоступна.");
          setState({ data: null, error: err.message, loading: false });
          return;
        }
        setState({ data: body as T, error: null, loading: false });
      })
      .catch(() => {
        if (controller.signal.aborted) return;
        setState({
          data: null,
          error: "Аналитика недоступна: локальный сервис не отвечает.",
          loading: false,
        });
      });
    return () => controller.abort();
  }, [endpoint, accountKey, view.period, view.baseCurrency, view.revision, extraKey]);
  return { ...state, accountKey };
}

export function ScopeLabel() {
  const accounts = useAccountState();
  const active = accounts.accounts.find((a) => a.accountKey === accounts.activeKey);
  const text = accounts.activeKey
    ? (active?.name ?? splitAccountKey(accounts.activeKey)?.accountId ?? accounts.activeKey)
    : "Все счета";
  return (
    <span
      className="hidden min-w-0 truncate text-[11px] text-[var(--color-muted)] @[400px]:inline"
      title={accounts.activeKey ?? "Все счета"}
      data-analytics-scope={accounts.activeKey ?? "all"}
    >
      {text}
    </span>
  );
}

export function AnalyticsToolbar() {
  const view = useAnalyticsView();
  const accounts = useAccountState();
  return (
    <div className="@container flex min-h-8 shrink-0 flex-wrap items-center gap-x-1.5 gap-y-0.5 border-b border-[var(--color-line)] bg-[var(--color-panel)] px-2 py-0.5">
      <div className="flex min-w-0 flex-wrap items-center gap-0.5" role="group" aria-label="Период">
        {ANALYTICS_PERIODS.map((p) => (
          <button
            key={p}
            type="button"
            data-analytics-period={p}
            aria-pressed={view.period === p}
            onClick={() => setAnalyticsPeriod(p)}
            className={cn(
              "rounded-sm px-1.5 py-0.5 text-[10px] font-semibold",
              view.period === p
                ? "bg-[var(--color-panel-2)] text-[var(--color-text)]"
                : "text-[var(--color-muted)] hover:text-[var(--color-text)]",
            )}
          >
            {PERIOD_LABELS[p]}
          </button>
        ))}
      </div>
      <select
        aria-label="Базовая валюта"
        data-analytics-currency=""
        value={view.baseCurrency}
        onChange={(e) => {
          if (isAnalyticsPeriod(view.period)) setAnalyticsBaseCurrency(e.target.value);
        }}
        className="h-6 shrink-0 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-1 text-[11px] text-[var(--color-text)]"
      >
        {(BASE_CURRENCIES as readonly string[]).includes(view.baseCurrency)
          ? null
          : <option value={view.baseCurrency}>{view.baseCurrency}</option>}
        {BASE_CURRENCIES.map((c) => (
          <option key={c} value={c}>
            {c}
          </option>
        ))}
      </select>
      <ScopeLabel />
      <button
        type="button"
        data-analytics-sync=""
        disabled={view.syncing}
        onClick={() => void syncAnalytics(accounts.activeKey)}
        title="Сохранить снимок портфеля и догрузить операции, затем обновить все виджеты аналитики"
        className="ml-auto h-6 shrink-0 rounded-sm border border-[var(--color-line)] bg-[var(--color-panel-2)] px-2 text-[11px] text-[var(--color-text)] hover:border-[var(--color-accent)] disabled:opacity-60"
      >
        {view.syncing ? (
          "…"
        ) : (
          <>
            <span className="@[400px]:hidden">Синхр.</span>
            <span className="hidden @[400px]:inline">Синхронизировать</span>
          </>
        )}
      </button>
    </div>
  );
}

export function Notices({ payload }: { payload: Parameters<typeof analyticsNotices>[0] }) {
  const notices: AnalyticsNotice[] = analyticsNotices(payload);
  if (notices.length === 0) return null;
  return (
    <div className="flex shrink-0 flex-col gap-1 px-2 pt-1.5">
      {notices.map((n) => (
        <div
          key={n.kind}
          data-analytics-notice={n.kind}
          className={cn(
            "rounded-sm border px-2 py-1 text-[11px] leading-snug",
            n.kind === "missingFx"
              ? "border-[#7a5b1e] bg-[#2a2110] text-[#f0c674]"
              : "border-[var(--color-line)] bg-[var(--color-panel)] text-[var(--color-muted)]",
          )}
        >
          {n.text}
        </div>
      ))}
    </div>
  );
}

export function SyncStatus() {
  const view = useAnalyticsView();
  if (!view.syncMessage) return null;
  return (
    <div
      data-analytics-sync-status=""
      className={cn(
        "shrink-0 truncate px-2 py-0.5 text-[10px]",
        view.syncError ? "text-[var(--color-ask)]" : "text-[var(--color-muted)]",
      )}
      title={view.syncMessage}
    >
      {view.syncMessage}
    </div>
  );
}

export function WidgetState({
  loading,
  error,
  children,
}: {
  loading: boolean;
  error: string | null;
  children: ReactNode;
}) {
  if (error) {
    return (
      <div className="px-3 py-2 text-[12px] text-[var(--color-ask)]" data-analytics-error="">
        {error}
      </div>
    );
  }
  if (loading && !children) {
    return <div className="px-3 py-2 text-[12px] text-[var(--color-muted)]">Загрузка…</div>;
  }
  return <>{children}</>;
}

export function toneClass(tone: "pos" | "neg" | "flat"): string {
  return tone === "pos"
    ? "text-[var(--color-bid)]"
    : tone === "neg"
      ? "text-[var(--color-ask)]"
      : "text-[var(--color-text)]";
}
