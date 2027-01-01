import { useCallback, useEffect, useState } from "react";
import { brokerLabel, setActiveAccount, useAccountState } from "@/lib/accounts";
import { ErrorBanner } from "@/components/ErrorBanner";
import { extractApiError, isApiErrorBody, type ApiErrorEnvelope } from "@/lib/errors";
import { formatPrice } from "@/lib/quotes";
import { cn } from "@/lib/utils";
import {
  buildClosePlacePayload,
  buildClosePreviewPayload,
  canSubmitCloseOrder,
  computeCloseLimitPrice,
  oppositeSide,
  positionLots,
  supportsMarketClose,
  type CloseOrderType,
  type ClosePositionTarget,
  type ClosePreviewResult,
} from "@/lib/close-position";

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
  accountKey?: string | null;
  brokerId?: string | null;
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
  onOrderPlaced?: () => void;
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

function ClosePositionPanel({
  target,
  onClose,
  onPlaced,
}: {
  target: ClosePositionTarget;
  onClose: () => void;
  onPlaced: () => void;
}) {
  const side = oppositeSide(target.qty) ?? "sell";
  const marketAllowed = supportsMarketClose(target.brokerId);

  const [lotSize, setLotSize] = useState(1);
  const [priceStep, setPriceStep] = useState("0.01");
  const [brokerBid, setBrokerBid] = useState<string | null>(null);
  const [brokerAsk, setBrokerAsk] = useState<string | null>(null);
  const [qtyLots, setQtyLots] = useState(() => String(Math.max(1, positionLots(target.qty, 1))));
  const [orderType, setOrderType] = useState<CloseOrderType>("limit");
  const [offsetTicks, setOffsetTicks] = useState("0");
  const [price, setPrice] = useState(() => target.currentPrice ?? "");
  const [preview, setPreview] = useState<ClosePreviewResult | null>(null);
  const [busy, setBusy] = useState<"preview" | "place" | null>(null);
  const [panelError, setPanelError] = useState<ApiErrorEnvelope | null>(null);
  const [placedId, setPlacedId] = useState<string | null>(null);

  // Load executing broker's own instrument rules & top-of-book quote (never cross-broker).
  useEffect(() => {
    let cancelled = false;
    async function loadBrokerQuote() {
      let step = "0.01";
      let lot = 1;
      let bid: string | null = null;
      let ask: string | null = null;
      try {
        const instResp = await fetch(
          `/api/instrument?ticker=${encodeURIComponent(target.ticker)}&venue=${encodeURIComponent(target.venue)}&accountKey=${encodeURIComponent(target.accountKey)}`,
        );
        if (instResp.ok) {
          const inst = (await instResp.json()) as { lot?: number; priceStep?: string };
          if (typeof inst.lot === "number" && inst.lot > 0) lot = inst.lot;
          if (typeof inst.priceStep === "string" && inst.priceStep.trim()) step = inst.priceStep.trim();
        }
      } catch {
        // fallback to lot=1, step=0.01
      }
      try {
        const obResp = await fetch(
          `/api/orderbook?ticker=${encodeURIComponent(target.ticker)}&venue=${encodeURIComponent(target.venue)}&depth=1&accountKey=${encodeURIComponent(target.accountKey)}`,
        );
        if (obResp.ok) {
          const ob = (await obResp.json()) as {
            bids?: Array<{ price: string }>;
            asks?: Array<{ price: string }>;
          };
          bid = ob.bids?.[0]?.price ?? null;
          ask = ob.asks?.[0]?.price ?? null;
        }
      } catch {
        // fallback to position currentPrice
      }
      if (cancelled) return;
      setLotSize(lot);
      setPriceStep(step);
      setBrokerBid(bid);
      setBrokerAsk(ask);
      setQtyLots(String(Math.max(1, positionLots(target.qty, lot))));
      const suggested = computeCloseLimitPrice({
        side,
        bid,
        ask,
        fallbackPrice: target.currentPrice,
        offsetTicks: 0,
        priceStep: step,
      });
      if (suggested) setPrice(suggested);
    }
    void loadBrokerQuote();
    return () => {
      cancelled = true;
    };
  }, [target, side]);

  const maxLots = Math.max(1, positionLots(target.qty, lotSize));

  function applyOffset(nextOffset: string) {
    setOffsetTicks(nextOffset);
    setPreview(null);
    const ticks = Number(nextOffset);
    if (Number.isFinite(ticks)) {
      const nextPrice = computeCloseLimitPrice({
        side,
        bid: brokerBid,
        ask: brokerAsk,
        fallbackPrice: target.currentPrice,
        offsetTicks: ticks,
        priceStep,
      });
      if (nextPrice) setPrice(nextPrice);
    }
  }

  async function handlePreview() {
    setBusy("preview");
    setPanelError(null);
    setPlacedId(null);
    try {
      const payload = buildClosePreviewPayload({
        accountKey: target.accountKey,
        ticker: target.ticker,
        venue: target.venue,
        side,
        qtyLots: Number(qtyLots),
        orderType,
        price,
      });
      const resp = await fetch("/api/preview", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
      const body = (await resp.json()) as ClosePreviewResult & { code?: string };
      if (!resp.ok || isApiErrorBody(body)) {
        setPreview(null);
        setPanelError(extractApiError(body, "InvalidArgument", "Проверка заявки закрытия не пройдена."));
        return;
      }
      setPreview(body);
    } catch {
      setPreview(null);
      setPanelError({
        isError: true,
        code: "Unavailable",
        message: "Локальный feed не отвечает на /api/preview.",
        retryable: true,
      });
    } finally {
      setBusy(null);
    }
  }

  async function handlePlace() {
    if (!preview || !canSubmitCloseOrder(preview, target.accountKey)) return;
    setBusy("place");
    setPanelError(null);
    try {
      const payload = buildClosePlacePayload({
        preview,
        accountKey: target.accountKey,
        brokerId: target.brokerId,
        ticker: target.ticker,
        venue: target.venue,
        side,
        qtyLots: Number(qtyLots),
        orderType,
        price,
      });
      const resp = await fetch("/api/place", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
      const body = (await resp.json()) as { orderId?: string; code?: string };
      if (!resp.ok || isApiErrorBody(body)) {
        setPanelError(extractApiError(body, "Rejected", "Заявка закрытия отклонена."));
        return;
      }
      setPlacedId(body.orderId ?? "ok");
      setPreview(null);
      onPlaced();
    } catch {
      setPanelError({
        isError: true,
        code: "Unavailable",
        message: "Локальный feed не отвечает на /api/place.",
        retryable: true,
      });
    } finally {
      setBusy(null);
    }
  }

  const submitReady = canSubmitCloseOrder(preview, target.accountKey);

  return (
    <div
      data-testid="close-position-panel"
      className="border-b border-[var(--color-line)] bg-[var(--color-panel-2)]/70 px-3 py-2 text-[11px]"
    >
      <div className="mb-1.5 flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2 font-mono">
          <span className="font-semibold text-[var(--color-text)]">Закрыть позицию:</span>
          <span className="text-[var(--color-text)]">
            {target.ticker} · {target.venue}
          </span>
          <span className={side === "sell" ? "text-[var(--color-ask)]" : "text-[var(--color-bid)]"}>
            {side === "sell" ? "Продажа" : "Покупка"}
          </span>
          <span className="rounded border border-[var(--color-line)] px-1 text-[10px] text-[var(--color-muted)]">
            {brokerLabel(target.brokerId)} · {target.accountId}
          </span>
        </div>
        <button
          type="button"
          onClick={onClose}
          className="rounded-sm border border-[var(--color-line)] px-1.5 py-0.5 text-[10px] text-[var(--color-muted)] hover:text-[var(--color-text)]"
        >
          Закрыть панель
        </button>
      </div>

      <div className="flex flex-wrap items-end gap-2 font-mono">
        <label className="flex flex-col gap-0.5 text-[10px] text-[var(--color-muted)]">
          <span>Лоты (макс. {maxLots})</span>
          <input
            type="number"
            min={1}
            max={maxLots}
            value={qtyLots}
            onChange={(e) => {
              setQtyLots(e.target.value);
              setPreview(null);
            }}
            className="h-6 w-20 rounded border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 text-[11px] text-[var(--color-text)]"
          />
        </label>

        <label className="flex flex-col gap-0.5 text-[10px] text-[var(--color-muted)]">
          <span>Тип заявки</span>
          <select
            value={orderType}
            onChange={(e) => {
              setOrderType(e.target.value as CloseOrderType);
              setPreview(null);
            }}
            className="h-6 rounded border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 text-[11px] text-[var(--color-text)]"
          >
            <option value="limit">Лимитная (котировка брокера)</option>
            <option value="market" disabled={!marketAllowed}>
              {marketAllowed ? "Рыночная (Алор)" : "Рыночная (недоступна у брокера)"}
            </option>
          </select>
        </label>

        {orderType === "limit" && (
          <>
            <label className="flex flex-col gap-0.5 text-[10px] text-[var(--color-muted)]">
              <span>Смещение (шагов)</span>
              <input
                type="number"
                value={offsetTicks}
                onChange={(e) => applyOffset(e.target.value)}
                className="h-6 w-16 rounded border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 text-[11px] text-[var(--color-text)]"
              />
            </label>
            <label className="flex flex-col gap-0.5 text-[10px] text-[var(--color-muted)]">
              <span>Цена ({target.currency})</span>
              <input
                type="text"
                value={price}
                onChange={(e) => {
                  setPrice(e.target.value);
                  setPreview(null);
                }}
                className="h-6 w-24 rounded border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 text-[11px] text-[var(--color-text)]"
              />
            </label>
          </>
        )}

        <button
          type="button"
          disabled={busy !== null}
          onClick={() => void handlePreview()}
          data-testid="close-position-preview"
          className="h-6 rounded border border-[var(--color-line)] bg-[var(--color-panel)] px-2.5 text-[11px] text-[var(--color-text)] hover:border-[var(--color-accent)] disabled:opacity-50"
        >
          {busy === "preview" ? "Проверка…" : "Проверить"}
        </button>

        <button
          type="button"
          disabled={!submitReady || busy !== null}
          onClick={() => void handlePlace()}
          data-testid="close-position-submit"
          title={
            !preview?.ok
              ? "Сначала нажмите «Проверить»"
              : !preview.liveTrading
                ? "Live-торговля выключена для этого подключения (включите в W-connections)"
                : "Выставить встречную заявку у брокера позиции"
          }
          className="h-6 rounded border border-[var(--color-ask)]/60 bg-[var(--color-ask)]/15 px-2.5 text-[11px] font-medium text-[var(--color-text)] hover:bg-[var(--color-ask)]/25 disabled:cursor-not-allowed disabled:opacity-40"
        >
          {busy === "place" ? "Отправка…" : "Выставить"}
        </button>
      </div>

      {preview && (
        <div className="mt-1.5 font-mono text-[10px] text-[var(--color-muted)]">
          {preview.ok ? (
            <span>
              Проверка пройдена ({preview.orderType === "market" ? "рыночная" : "лимитная"}
              {preview.notional ? `, сумма ${preview.notional} ${preview.currency ?? target.currency}` : ""}) ·{" "}
              {preview.liveTrading
                ? "live включён — можно нажать «Выставить»"
                : "live выключен — включите в W-connections (для Финама — на подтверждённом демо-счёте)"}
            </span>
          ) : (
            <span className="text-[var(--color-ask)]">
              {(preview.issues ?? []).map((i) => i.message).join("; ") || "Проверка не пройдена"}
            </span>
          )}
        </div>
      )}

      {placedId && (
        <p className="mt-1.5 font-mono text-[11px] text-[var(--color-bid)]">
          Встречная заявка выставлена: {placedId}
        </p>
      )}

      {panelError && (
        <div className="mt-1.5">
          <ErrorBanner error={panelError} />
        </div>
      )}
    </div>
  );
}

function AllAccountsTable({
  snapshots,
  errors,
  loading,
  onSelectClose,
}: {
  snapshots: PortfolioSnapshot[];
  errors: Array<{ connectionId?: string; brokerId?: string; message?: string }>;
  loading: boolean;
  onSelectClose: (target: ClosePositionTarget) => void;
}) {
  const rows = snapshots.flatMap((s) =>
    s.positions.map((pos) => ({ ...pos, brokerId: s.brokerId ?? "tinvest", accountKey: s.accountKey ?? s.accountId ?? "" })),
  );
  return (
    <>
      {errors.length > 0 && (
        <p className="border-b border-[var(--color-line)] px-3 py-1 text-[11px] text-[var(--color-ask)]">
          {errors
            .map((e) => `${brokerLabel(e.brokerId ?? "")} ${e.connectionId ?? ""}: ${e.message ?? "ошибка"}`)
            .join(" · ")}
        </p>
      )}
      {loading && snapshots.length === 0 ? (
        <p className="px-3 py-3 text-[12px] text-[var(--color-muted)]">Загрузка портфелей…</p>
      ) : rows.length === 0 ? (
        <p className="px-3 py-3 text-[12px] text-[var(--color-muted)]">Позиций нет</p>
      ) : (
        <table className="w-full border-collapse text-left font-mono text-[11px]">
          <thead className="sticky top-0 bg-[var(--color-panel)] text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
            <tr className="border-b border-[var(--color-line)]">
              <th className="px-3 py-1.5 font-normal">Брокер</th>
              <th className="px-2 py-1.5 font-normal">Счёт</th>
              <th className="px-2 py-1.5 font-normal">Инструмент</th>
              <th className="px-2 py-1.5 font-normal text-right">Кол-во</th>
              <th className="px-2 py-1.5 font-normal text-right">Средняя</th>
              <th className="px-2 py-1.5 font-normal text-right">Текущая</th>
              <th className="px-3 py-1.5 font-normal text-right">Доходность</th>
              <th className="px-2 py-1.5 font-normal text-right">Действие</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((pos, i) => (
              <tr
                key={`${pos.accountKey}:${pos.ticker}:${pos.venue}:${i}`}
                className="border-b border-[var(--color-line)]/60 hover:bg-[var(--color-panel-2)]/60"
              >
                <td className="whitespace-nowrap px-3 py-1.5 text-[var(--color-muted)]">{brokerLabel(pos.brokerId)}</td>
                <td className="whitespace-nowrap px-2 py-1.5 text-[var(--color-muted)]">{pos.accountId}</td>
                <td className="px-2 py-1.5 text-[var(--color-text)]">
                  {pos.ticker}
                  <span className="ml-1 text-[var(--color-muted)]">{pos.venue}</span>
                </td>
                <td className="px-2 py-1.5 text-right text-[var(--color-text)]">{pos.qty}</td>
                <td className="px-2 py-1.5 text-right text-[var(--color-text)]">{formatPrice(pos.avgPrice)}</td>
                <td className="px-2 py-1.5 text-right text-[var(--color-text)]">{formatPrice(pos.currentPrice)}</td>
                <td className={cn("px-3 py-1.5 text-right font-medium", yieldColor(pos.expectedYield))}>
                  {formatSigned(pos.expectedYield)}
                </td>
                <td className="whitespace-nowrap px-2 py-1 text-right">
                  {!pos.blocked && oppositeSide(pos.qty) && pos.accountKey ? (
                    <button
                      type="button"
                      onClick={() =>
                        onSelectClose({
                          accountKey: pos.accountKey,
                          brokerId: pos.brokerId,
                          accountId: pos.accountId,
                          ticker: pos.ticker,
                          venue: pos.venue,
                          qty: pos.qty,
                          currentPrice: pos.currentPrice,
                          currency: pos.currency,
                          blocked: pos.blocked,
                        })
                      }
                      className="rounded-sm border border-[var(--color-line)] px-1.5 py-0.5 text-[10px] text-[var(--color-text)] hover:border-[var(--color-ask)]"
                    >
                      Закрыть
                    </button>
                  ) : (
                    <span className="text-[var(--color-muted)]">—</span>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </>
  );
}

export function Portfolio({ feed, refreshNonce, onOrderPlaced }: PortfolioProps) {
  const [closeTarget, setCloseTarget] = useState<ClosePositionTarget | null>(null);
  const [accounts, setAccounts] = useState<Account[]>([]);
  const [selectedAccountId, setSelectedAccountId] = useState<string>("");
  const globalActiveKey = useAccountState().activeKey;
  const [snapshot, setSnapshot] = useState<PortfolioSnapshot | null>(null);
  /** «Все счета»: snapshots of every account of every broker (V2-5). */
  const [allSnapshots, setAllSnapshots] = useState<PortfolioSnapshot[] | null>(null);
  const [allErrors, setAllErrors] = useState<Array<{ connectionId?: string; brokerId?: string; message?: string }>>([]);
  const showAll = globalActiveKey === null;
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<ApiErrorEnvelope | null>(null);

  const loadAll = useCallback(
    async (accountOverride?: string, silent = false) => {
      if (!silent) setLoading(true);
      try {
        if (globalActiveKey === null && accountOverride === undefined) {
          const allResp = await fetch("/api/portfolio?accountKey=all");
          const allBody = (await allResp.json()) as {
            items?: PortfolioSnapshot[];
            errors?: Array<{ connectionId?: string; brokerId?: string; message?: string }>;
          };
          if (!allResp.ok || isApiErrorBody(allBody)) {
            setError(extractApiError(allBody, "Unavailable", "Не удалось загрузить сводный портфель."));
          } else {
            setAllSnapshots(allBody.items ?? []);
            setAllErrors(allBody.errors ?? []);
            setError(null);
          }
          const accRespAll = await fetch("/api/accounts");
          const accBodyAll = (await accRespAll.json()) as AccountsResponse;
          if (accRespAll.ok && !accBodyAll.code) setAccounts(accBodyAll.items ?? []);
          return;
        }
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

        const keyForId =
          accountOverride === undefined && globalKey
            ? globalKey
            : nextAccounts.find((a) => a.accountId === effectiveId)?.accountKey;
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
          {showAll ? (
            <span className="whitespace-nowrap text-[var(--color-muted)]" data-testid="portfolio-scope">
              Все счета · {(allSnapshots ?? []).length}
            </span>
          ) : accounts.length > 1 ? (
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
                    {acc.name} ({acc.accountId.length > 18 ? acc.accountId.slice(0, 16) + "…" : acc.accountId})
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

          {!showAll && snapshot?.brokerId && (
            <span className="whitespace-nowrap rounded-sm border border-[var(--color-line)] px-1 text-[10px] text-[var(--color-muted)]">
              {brokerLabel(snapshot.brokerId)}
            </span>
          )}
          {showAll && allSnapshots && (
            <span className="text-[var(--color-muted)]">
              {allSnapshots
                .map(
                  (s) =>
                    `${brokerLabel(s.brokerId ?? "tinvest")} ${s.accountId ?? ""}: ${s.valuation} ${s.valuationCurrency}`,
                )
                .join(" · ")}
            </span>
          )}
          {!showAll && snapshot && (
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

      {closeTarget && (
        <ClosePositionPanel
          target={closeTarget}
          onClose={() => setCloseTarget(null)}
          onPlaced={() => {
            onOrderPlaced?.();
            void loadAll(undefined, false);
          }}
        />
      )}

      <div className="@container min-h-0 flex-1 overflow-auto">
        {showAll ? (
          <AllAccountsTable
            snapshots={allSnapshots ?? []}
            errors={allErrors}
            loading={loading}
            onSelectClose={setCloseTarget}
          />
        ) : loading && !snapshot ? (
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
                <th className="px-1.5 py-1.5 font-normal">Инструмент</th>
                <th className="hidden @min-[400px]:table-cell px-1.5 py-1.5 font-normal">Тип</th>
                <th className="px-1.5 py-1.5 font-normal text-right">Кол-во</th>
                <th className="px-1.5 py-1.5 font-normal text-right">Средняя</th>
                <th className="px-1.5 py-1.5 font-normal text-right">Текущая</th>
                <th className="px-1.5 py-1.5 font-normal text-right">Доходность</th>
                <th className="px-1.5 py-1.5 font-normal text-right">Действие</th>
              </tr>
            </thead>
            <tbody>
              {snapshot.positions.map((pos) => (
                <tr
                  key={`${pos.ticker}:${pos.venue}:${pos.kind}`}
                  className="border-b border-[var(--color-line)]/60 hover:bg-[var(--color-panel-2)]/60"
                >
                  <td className="px-1.5 py-1.5 text-[var(--color-text)]">
                    {pos.ticker}
                    <span className="ml-1 text-[var(--color-muted)]">{pos.venue}</span>
                  </td>
                  <td className="hidden @min-[400px]:table-cell px-1.5 py-1.5 text-[var(--color-muted)]">{pos.kind}</td>
                  <td className="px-1.5 py-1.5 text-right text-[var(--color-text)]">
                    {pos.qty}
                  </td>
                  <td className="px-1.5 py-1.5 text-right text-[var(--color-text)]">
                    {formatPrice(pos.avgPrice)}
                  </td>
                  <td className="px-1.5 py-1.5 text-right text-[var(--color-text)]">
                    {formatPrice(pos.currentPrice)}
                  </td>
                  <td
                    className={cn(
                      "px-1.5 py-1.5 text-right font-medium",
                      yieldColor(pos.expectedYield),
                    )}
                  >
                    {formatSigned(pos.expectedYield)}
                  </td>
                  <td className="whitespace-nowrap px-1.5 py-1 text-right">
                    {!pos.blocked && oppositeSide(pos.qty) && (snapshot.accountKey ?? activeAccount?.accountKey) ? (
                      <button
                        type="button"
                        data-testid={`close-position-${pos.ticker}`}
                        onClick={() =>
                          setCloseTarget({
                            accountKey: (snapshot.accountKey ?? activeAccount?.accountKey)!,
                            brokerId: snapshot.brokerId ?? activeAccount?.brokerId ?? "tinvest",
                            accountId: snapshot.accountId ?? activeAccount?.accountId ?? pos.accountId,
                            ticker: pos.ticker,
                            venue: pos.venue,
                            qty: pos.qty,
                            currentPrice: pos.currentPrice,
                            currency: pos.currency,
                            blocked: pos.blocked,
                          })
                        }
                        className="rounded-sm border border-[var(--color-line)] px-1.5 py-0.5 text-[10px] text-[var(--color-text)] hover:border-[var(--color-ask)]"
                      >
                        Закрыть
                      </button>
                    ) : (
                      <span className="text-[var(--color-muted)]">—</span>
                    )}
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
