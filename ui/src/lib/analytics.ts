/**
 * Portfolio analytics UI helpers and shared view state (V2-7).
 * Pure helpers have no React imports so they can be unit-tested with node:test.
 * Numbers arrive from the API as decimal strings and are formatted as strings,
 * never re-computed through floating point.
 */

export const ANALYTICS_PERIODS = ["1m", "3m", "6m", "ytd", "1y", "all"] as const;
export type AnalyticsPeriod = (typeof ANALYTICS_PERIODS)[number];

export const PERIOD_LABELS: Record<AnalyticsPeriod, string> = {
  "1m": "1М",
  "3m": "3М",
  "6m": "6М",
  ytd: "YTD",
  "1y": "1Г",
  all: "Всё",
};

export const BASE_CURRENCIES = ["RUB", "USD", "EUR", "CNY"] as const;

export function isAnalyticsPeriod(value: unknown): value is AnalyticsPeriod {
  return (
    typeof value === "string" &&
    (ANALYTICS_PERIODS as readonly string[]).includes(value)
  );
}

export type AnalyticsEndpoint = "summary" | "equity-curve" | "allocation" | "pnl";

type QueryInput = {
  accountKey: string | null | undefined;
  period: AnalyticsPeriod;
  baseCurrency: string;
  extra?: Record<string, string | number | undefined>;
};

function scopeKey(accountKey: string | null | undefined): string {
  const key = accountKey?.trim();
  return key && key !== "__all__" ? key : "all";
}

/** Query string for /api/analytics/*; null accountKey = «Все счета». */
export function buildAnalyticsQuery(input: QueryInput): string {
  const params = new URLSearchParams();
  params.set("accountKey", scopeKey(input.accountKey));
  params.set("period", input.period);
  params.set("baseCurrency", (input.baseCurrency || "RUB").toUpperCase());
  for (const [k, v] of Object.entries(input.extra ?? {})) {
    if (v !== undefined && v !== "") params.set(k, String(v));
  }
  return params.toString();
}

export function analyticsUrl(endpoint: AnalyticsEndpoint, input: QueryInput): string {
  return "/api/analytics/" + endpoint + "?" + buildAnalyticsQuery(input);
}

/** Body of POST /api/analytics/sync for the active scope. */
export function buildSyncBody(accountKey: string | null | undefined): string {
  return JSON.stringify({ accountKey: scopeKey(accountKey) });
}

const MINUS = "\u2212";
const NBSP = "\u00a0";

/**
 * Formats a decimal string exactly: groups thousands with a no-break space,
 * uses comma as decimal separator and keeps the stored precision.
 */
export function formatDecimal(
  value: string | null | undefined,
  options: { signed?: boolean; suffix?: string; maxFraction?: number } = {},
): string {
  if (value === null || value === undefined || value === "") return "—";
  const raw = String(value).trim();
  const m = /^([+-]?)(\d+)(?:\.(\d+))?$/.exec(raw);
  if (!m) return raw;
  const negative = m[1] === "-";
  const intPart = m[2].replace(/^0+(?=\d)/, "");
  let frac = m[3] ?? "";
  if (options.maxFraction !== undefined && frac.length > options.maxFraction) {
    frac = frac.slice(0, options.maxFraction);
  }
  const grouped = intPart.replace(/\B(?=(\d{3})+(?!\d))/g, NBSP);
  const isZero = /^0*$/.test(intPart) && /^0*$/.test(frac);
  const sign = negative && !isZero ? MINUS : options.signed && !isZero ? "+" : "";
  return sign + grouped + (frac ? "," + frac : "") + (options.suffix ?? "");
}

export function currencySymbol(currency: string): string {
  switch (currency.toUpperCase()) {
    case "RUB":
      return "₽";
    case "USD":
      return "$";
    case "EUR":
      return "€";
    case "CNY":
      return "¥";
    default:
      return currency.toUpperCase();
  }
}

export function formatMoney(
  value: string | null | undefined,
  currency?: string | null,
  signed = false,
): string {
  const text = formatDecimal(value, { signed });
  if (text === "—" || !currency) return text;
  return text + NBSP + currencySymbol(currency);
}

export function formatPct(value: string | null | undefined, signed = true): string {
  return formatDecimal(value, { signed, suffix: NBSP + "%", maxFraction: 2 });
}

export type Metric = { value: string | null; reason?: string | null };

export const REASON_LABELS: Record<string, string> = {
  noSnapshots: "нет снимков портфеля",
  insufficientHistory: "недостаточно истории",
  insufficientData: "недостаточно данных",
  incompleteData: "неполные данные",
  periodTooShort: "период меньше суток",
  periodShorterThanYear: "период короче года",
  noSignChange: "нет смены знака потоков",
  didNotConverge: "расчёт не сошёлся",
  nonPositiveGrowth: "неположительный рост",
  overflow: "переполнение",
  missingFx: "нет курса валют",
};

export function reasonLabel(reason: string | null | undefined): string {
  if (!reason) return "нет данных";
  return REASON_LABELS[reason] ?? reason;
}

/** Metric text: formatted value, or «—» when the metric cannot be computed. */
export function metricText(
  metric: Metric | null | undefined,
  kind: "pct" | "ratio" | "money" = "pct",
  currency?: string | null,
): string {
  if (!metric || metric.value === null || metric.value === undefined) return "—";
  if (kind === "pct") return formatPct(metric.value);
  if (kind === "money") return formatMoney(metric.value, currency, true);
  return formatDecimal(metric.value, { maxFraction: 2 });
}

export function metricReason(metric: Metric | null | undefined): string | null {
  if (!metric || (metric.value !== null && metric.value !== undefined)) return null;
  return reasonLabel(metric.reason);
}

export function signTone(value: string | null | undefined): "pos" | "neg" | "flat" {
  if (value === null || value === undefined || value === "") return "flat";
  const n = Number(value);
  if (!Number.isFinite(n) || n === 0) return "flat";
  return n > 0 ? "pos" : "neg";
}

export type FxMissing = { currency: string; baseCurrency: string; date: string };

export type AnalyticsNotice = { kind: "missingFx" | "empty"; text: string };

/** Human-readable notices; never invents values for missing data. */
export function analyticsNotices(
  payload: {
    fxComplete?: boolean;
    missingFx?: FxMissing[] | null;
    points?: unknown[];
    accountKeys?: string[];
    twrPct?: Metric;
  } | null,
): AnalyticsNotice[] {
  if (!payload) return [];
  const out: AnalyticsNotice[] = [];
  const missing = payload.missingFx ?? [];
  if (payload.fxComplete === false || missing.length > 0) {
    const pairs = [...new Set(missing.map((m) => m.currency + "/" + m.baseCurrency))];
    out.push({
      kind: "missingFx",
      text: pairs.length
        ? "Нет курса " + pairs.join(", ") + " — пересчитанные итоги не показаны."
        : "Нет курса для пересчёта в базовую валюту — итоги неполные.",
    });
  }
  const noHistory =
    (Array.isArray(payload.points) && payload.points.length === 0) ||
    (payload.accountKeys !== undefined && payload.accountKeys.length === 0) ||
    payload.twrPct?.reason === "noSnapshots";
  if (noHistory) {
    out.push({
      kind: "empty",
      text: "Нет локальной истории. Нажмите «Синхронизировать», чтобы сохранить снимок портфеля.",
    });
  }
  return out;
}

export const ASSET_CLASS_LABELS: Record<string, string> = {
  share: "Акции",
  bond: "Облигации",
  etf: "Фонды",
  future: "Фьючерсы",
  option: "Опционы",
  currency: "Валюта",
  metal: "Металлы",
  cash: "Денежные средства",
  other: "Прочее",
};

// ---- Shared view state (period, base currency, refresh revision) ----

export type AnalyticsViewState = {
  period: AnalyticsPeriod;
  baseCurrency: string;
  /** Incremented after a sync or manual refresh; widgets refetch. */
  revision: number;
  syncing: boolean;
  syncMessage: string | null;
  syncError: boolean;
};

const VIEW_KEY = "tradingdesk.analyticsView.v1";

function readView(): Pick<AnalyticsViewState, "period" | "baseCurrency"> {
  try {
    const raw = window.localStorage.getItem(VIEW_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as { period?: unknown; baseCurrency?: unknown };
      return {
        period: isAnalyticsPeriod(parsed.period) ? parsed.period : "all",
        baseCurrency:
          typeof parsed.baseCurrency === "string" && /^[A-Z]{3}$/.test(parsed.baseCurrency)
            ? parsed.baseCurrency
            : "RUB",
      };
    }
  } catch {
    /* ignore */
  }
  return { period: "all", baseCurrency: "RUB" };
}

let view: AnalyticsViewState = {
  period: "all",
  baseCurrency: "RUB",
  revision: 0,
  syncing: false,
  syncMessage: null,
  syncError: false,
};
let viewLoaded = false;
const viewListeners = new Set<() => void>();

function emitView(next: AnalyticsViewState) {
  view = next;
  for (const l of viewListeners) l();
}

export function subscribeAnalyticsView(listener: () => void) {
  viewListeners.add(listener);
  return () => {
    viewListeners.delete(listener);
  };
}

export function getAnalyticsView(): AnalyticsViewState {
  if (!viewLoaded && typeof window !== "undefined") {
    viewLoaded = true;
    view = { ...view, ...readView() };
  }
  return view;
}

function persistView() {
  try {
    window.localStorage.setItem(
      VIEW_KEY,
      JSON.stringify({ period: view.period, baseCurrency: view.baseCurrency }),
    );
  } catch {
    /* ignore */
  }
}

export function setAnalyticsPeriod(period: AnalyticsPeriod) {
  getAnalyticsView();
  emitView({ ...view, period });
  persistView();
}

export function setAnalyticsBaseCurrency(baseCurrency: string) {
  getAnalyticsView();
  emitView({ ...view, baseCurrency: baseCurrency.toUpperCase() });
  persistView();
}

export function bumpAnalyticsRevision() {
  emitView({ ...view, revision: view.revision + 1 });
}

export type SyncResult = {
  accounts?: Array<{
    accountKey: string;
    snapshot?: { status?: string } | null;
    operations?: { status?: string; inserted?: number; received?: number } | null;
  }>;
  errors?: Array<{ message?: string; accountKey?: string }>;
};

export function describeSync(result: SyncResult): string {
  const accounts = result.accounts ?? [];
  const inserted = accounts.reduce((sum, a) => sum + (a.operations?.inserted ?? 0), 0);
  const errors = result.errors ?? [];
  const unsupported = accounts.filter((a) => a.operations?.status === "unsupported").length;
  const parts = ["счетов: " + accounts.length, "новых операций: " + inserted];
  if (unsupported) parts.push("без истории операций: " + unsupported);
  if (errors.length) parts.push("ошибок: " + errors.length);
  return "Синхронизировано — " + parts.join(", ");
}

/** POST /api/analytics/sync for the scope, then refresh every analytics widget. */
export async function syncAnalytics(
  accountKey: string | null | undefined,
  fetcher: typeof fetch = fetch,
): Promise<boolean> {
  if (view.syncing) return false;
  emitView({ ...view, syncing: true, syncMessage: null, syncError: false });
  try {
    const resp = await fetcher("/api/analytics/sync", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: buildSyncBody(accountKey),
    });
    const body = (await resp.json().catch(() => null)) as
      | (SyncResult & { isError?: boolean; message?: string })
      | null;
    if (!resp.ok || !body || body.isError) {
      emitView({
        ...view,
        syncing: false,
        syncError: true,
        syncMessage: body?.message ?? "Синхронизация недоступна (HTTP " + resp.status + ").",
        revision: view.revision + 1,
      });
      return false;
    }
    emitView({
      ...view,
      syncing: false,
      syncError: (body.errors?.length ?? 0) > 0 && (body.accounts?.length ?? 0) === 0,
      syncMessage: describeSync(body),
      revision: view.revision + 1,
    });
    return true;
  } catch {
    emitView({
      ...view,
      syncing: false,
      syncError: true,
      syncMessage: "Синхронизация недоступна: локальный сервис не отвечает.",
    });
    return false;
  }
}
