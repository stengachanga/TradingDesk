import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { ErrorBanner } from "@/components/ErrorBanner";
import { extractApiError, isApiErrorBody, type ApiErrorEnvelope } from "@/lib/errors";
import {
  TICKET_HOTKEYS,
  formatHotkeyKeys,
  matchTicketHotkey,
  pickLastCancellableOrder,
} from "@/lib/hotkeys";
import { formatPrice, type LiveQuote } from "@/lib/quotes";
import { cn } from "@/lib/utils";
import { activeAccount, brokerLabel, useAccountState } from "@/lib/accounts";
import { CCXT_NO_SANDBOX_MESSAGE, isCcxtSandboxUnavailable } from "@/lib/ccxt-sandbox";
import { ccxtVenueMismatch, createLatestRequest, type LatestRequestSequence } from "@/lib/latest-request";

export type OrderSide = "buy" | "sell";

type PreviewIssue = { code: string; message: string };

type PreviewResponse = {
  ok?: boolean;
  dryRun?: boolean;
  side?: OrderSide;
  notional?: string | null;
  issues?: PreviewIssue[];
  lot?: number;
  priceStep?: string;
  currency?: string | null;
  commission?: string | null;
  commissionNote?: string | null;
  /** P6-2 crypto dry-run fields (ccxt accounts). */
  price?: string;
  crypto?: boolean;
  ticker?: string;
  venue?: string;
  qty?: string;
  qtyRounded?: string;
  priceRounded?: string;
  rounded?: boolean;
  estimatedFee?: string | null;
  feeRate?: string | null;
  feeRole?: string | null;
  feeCurrency?: string | null;
  amountStep?: string | null;
  minAmount?: string | null;
  minCost?: string | null;
  checks?: Array<{ code: string; ok: boolean; message: string }>;
  placementNote?: string | null;
  sandboxTrading?: boolean | null;
  accountKey?: string | null;
  brokerId?: string | null;
  mode?: string | null;
  code?: string;
  message?: string;
  retryable?: boolean;
};

type OrderTicketProps = {
  ticker: string;
  quote?: LiveQuote;
  liveTrading: boolean;
  onOrderPlaced?: () => void;
  priceHint?: { price: string; nonce: number } | null;
  qtyHint?: { qtyLots: string; nonce: number } | null;
  /** Instrument venue; sent as venue for the ccxt crypto dry-run. */
  venue?: string | null;
};

type PreviewKey = string;

/** Money with at least two decimals (kopecks): `255` -> `255.00`, `10.5` -> `10.50`. */
export function formatMoney(value: string | null | undefined): string {
  if (!value) return "—";
  const text = value.trim();
  if (!/^-?\d+(\.\d*)?$/.test(text)) return text;
  const [whole, frac = ""] = text.split(".");
  return `${whole}.${frac.padEnd(2, "0")}`;
}

const COMMISSION_UNAVAILABLE_NOTE = "Комиссия песочницы: не возвращается pre-check API";


function previewKey(
  ticker: string,
  side: OrderSide,
  qtyLots: string,
  price: string,
): PreviewKey {
  return JSON.stringify([ticker, side, qtyLots.trim(), price.trim()]);
}

export function OrderTicket({
  ticker,
  quote,
  liveTrading,
  onOrderPlaced,
  priceHint,
  qtyHint,
  venue,
}: OrderTicketProps) {
  const [side, setSide] = useState<OrderSide>("buy");
  const [qtyLots, setQtyLots] = useState("1");
  const [price, setPrice] = useState("");
  const [result, setResult] = useState<PreviewResponse | null>(null);
  const [apiError, setApiError] = useState<ApiErrorEnvelope | null>(null);
  const [checkedKey, setCheckedKey] = useState<PreviewKey | null>(null);
  const [pending, setPending] = useState(false);
  const [placed, setPlaced] = useState<string | null>(null);
  const [lastOrderId, setLastOrderId] = useState<string | null>(null);
  const [cancelNotice, setCancelNotice] = useState<string | null>(null);
  const accountState = useAccountState();
  const account = activeAccount(accountState);
  const accountKey = account?.accountKey ?? null;
  const crypto = account?.brokerId === "ccxt";
  const [previewBinding, setPreviewBinding] = useState<{
    accountKey?: string | null;
    brokerId?: string | null;
    mode?: string | null;
  } | null>(null);

  const suggested =
    side === "buy"
      ? quote?.ask || quote?.last || ""
      : quote?.bid || quote?.last || "";
  const effectivePrice = price || suggested;
  const currentKey = previewKey(ticker, side, qtyLots, effectivePrice);

  useEffect(() => {
    setResult(null);
    setApiError(null);
    setCheckedKey(null);
    setPlaced(null);
    setCancelNotice(null);
  }, [ticker]);

  useEffect(() => {
    if (!priceHint?.price) return;
    setPrice(priceHint.price);
    setResult(null);
    setApiError(null);
    setCheckedKey(null);
    setPlaced(null);
  }, [priceHint?.nonce, priceHint?.price]);

  useEffect(() => {
    if (!qtyHint?.qtyLots) return;
    setQtyLots(qtyHint.qtyLots);
    setResult(null);
    setApiError(null);
    setCheckedKey(null);
    setPlaced(null);
  }, [qtyHint?.nonce, qtyHint?.qtyLots]);

  // V2-3: switching account or broker drops the preview and confirmation immediately.
  useEffect(() => {
    setResult(null);
    setApiError(null);
    setCheckedKey(null);
    setPlaced(null);
    setPreviewBinding(null);
    setLastOrderId(null);
    setCancelNotice(null);
  }, [accountKey]);

  const bindingMatches =
    previewBinding?.accountKey != null && previewBinding.accountKey === accountKey;
  const previewOk =
    result?.ok === true && checkedKey === currentKey && accountKey !== null && bindingMatches;
  const accountLive = account?.liveTrading ?? liveTrading;
  const sandboxUnavailable = isCcxtSandboxUnavailable(
    account,
    bindingMatches ? result?.sandboxTrading : null,
  );
  const canPlace = accountLive && previewOk && !pending && !sandboxUnavailable;
  const sideLabel = side === "buy" ? "покупку" : "продажу";

  const placeHint = sandboxUnavailable
    ? CCXT_NO_SANDBOX_MESSAGE
    : crypto
    ? !accountLive
      ? "Выставление в тестовую сеть (ccxt sandbox) выключено: включите live у подключения в «Подключениях». Доступен dry-run."
      : !previewOk
        ? "Сначала нажмите «Проверить (dry-run)» для текущих стороны, количества и цены. Заявка уйдёт только в тестовую сеть биржи (ccxt sandbox)."
        : `«Выставить» отправит лимитную заявку на ${sideLabel} в тестовую сеть биржи (ccxt sandbox), не на mainnet.`
    : !accountKey
    ? "Выберите конкретный счёт в верхней панели: place и cancel требуют accountKey."
    : !accountLive
    ? "«Выставить» недоступно: live песочницы выключен. Нужен quote_feed с TINVEST_SANDBOX_LIVE=1."
    : !previewOk
      ? `«Выставить» станет доступно после успешной проверки «Проверить» для текущих стороны (${side === "buy" ? "покупка" : "продажа"}), лотов и цены.`
      : `«Выставить» отправит лимит на ${sideLabel} в песочницу, не на боевой счёт.`;

  const previewRequests = useRef<LatestRequestSequence | null>(null);
  if (!previewRequests.current) previewRequests.current = createLatestRequest();
  const cryptoResultRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const sequence = previewRequests.current!;
    return () => {
      sequence.cancel();
      setPending(false);
    };
  }, [ticker, venue, accountKey]);

  useLayoutEffect(() => {
    if (crypto && result) {
      cryptoResultRef.current?.scrollIntoView({ block: "nearest", inline: "nearest" });
    }
  }, [crypto, result]);

  async function check() {
    const request = previewRequests.current!.begin();
    const mismatch = ccxtVenueMismatch(accountKey, ticker, venue);
    if (mismatch) {
      setResult(null);
      setCheckedKey(null);
      setPreviewBinding(null);
      setApiError(mismatch);
      setPending(false);
      return;
    }
    setPending(true);
    setPlaced(null);
    setCancelNotice(null);
    setApiError(null);
    const key = currentKey;
    try {
      const response = await fetch("/api/preview", {
        method: "POST",
        headers: { "content-type": "application/json" },
        signal: request.signal,
        body: JSON.stringify({
          ticker,
          side,
          ...(crypto
            ? { qty: qtyLots.trim().replace(",", "."), orderType: "limit", ...(venue ? { venue } : {}) }
            : { qtyLots: Number(qtyLots) }),
          price: effectivePrice,
          ...(accountKey ? { accountKey } : {}),
        }),
      });
      const body = (await response.json()) as PreviewResponse;
      if (!request.isCurrent()) return;
      if (!response.ok || isApiErrorBody(body)) {
        setResult(null);
        setCheckedKey(null);
        setPreviewBinding(null);
        setApiError(
          extractApiError(
            body,
            "Unavailable",
            "Проверка заявки не выполнена.",
          ),
        );
      } else {
        setResult(body);
        setCheckedKey(key);
        setPreviewBinding({
          accountKey: body.accountKey ?? null,
          brokerId: body.brokerId ?? null,
          mode: body.mode ?? null,
        });
      }
    } catch {
      if (!request.isCurrent()) return;
      setResult(null);
      setCheckedKey(null);
      setApiError({
        isError: true,
        code: "Unavailable",
        message: "Локальный feed не отвечает на /api/preview.",
        retryable: true,
      });
    } finally {
      if (request.isCurrent()) setPending(false);
    }
  }

  async function place() {
    if (!canPlace) return;
    setPending(true);
    setPlaced(null);
    setApiError(null);
    try {
      const response = await fetch("/api/place", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          ticker,
          side,
          ...(crypto
            ? {
                qty: qtyLots.trim().replace(",", "."),
                orderType: "limit",
                ...(venue ? { venue } : {}),
              }
            : { qtyLots: Number(qtyLots) }),
          price: effectivePrice,
          accountKey,
          previewAccountKey: previewBinding?.accountKey ?? accountKey,
          previewBrokerId: previewBinding?.brokerId ?? account?.brokerId,
          previewMode: previewBinding?.mode ?? account?.mode,
        }),
      });
      const body = (await response.json()) as PreviewResponse & {
        orderId?: string;
        status?: string;
      };
      if (response.ok && body.orderId) {
        setResult(null);
        setCheckedKey(null);
        setLastOrderId(body.orderId);
        setPlaced(
          crypto
            ? `Тестовая сеть (ccxt sandbox) приняла лимитную заявку на ${sideLabel} ${body.orderId}, статус ${body.status ?? "new"}. Только тестовая сеть, не mainnet.`
            : `Песочница приняла заявку на ${sideLabel} ${body.orderId}, статус ${body.status ?? "new"}. Исполнение только внутри песочницы.`,
        );
        onOrderPlaced?.();
      } else if (!response.ok || isApiErrorBody(body)) {
        setPlaced(null);
        setCheckedKey(null);
        setApiError(
          extractApiError(body, "Unavailable", "Заявка не отправлена."),
        );
      } else {
        setPlaced(null);
        setResult(body);
        setCheckedKey(null);
      }
    } catch {
      setCheckedKey(null);
      setApiError({
        isError: true,
        code: "Unavailable",
        message: "Локальный feed не отвечает на /api/place.",
        retryable: true,
      });
    } finally {
      setPending(false);
    }
  }

  async function cancelLast() {
    if (!accountLive || pending) return;
    setPending(true);
    setCancelNotice(null);
    setApiError(null);
    try {
      const ordersUrl = accountKey
        ? "/api/orders?accountKey=" + encodeURIComponent(accountKey)
        : "/api/orders";
      const listResponse = await fetch(ordersUrl);
      const listBody = (await listResponse.json()) as {
        items?: Array<{
          orderId: string;
          ticker?: string | null;
          cancellable: boolean;
          createdAt?: string | null;
          accountKey?: string | null;
        }>;
      };
      if (!listResponse.ok || isApiErrorBody(listBody)) {
        setApiError(
          extractApiError(listBody, "Unavailable", "Не удалось прочитать заявки для снятия."),
        );
        return;
      }
      const target = pickLastCancellableOrder(listBody.items ?? [], lastOrderId);
      if (!target) {
        setCancelNotice("Нет снимаемой заявки на этом счёте.");
        return;
      }
      const response = await fetch("/api/cancel", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          orderId: target.orderId,
          ticker:
            listBody.items?.find((item) => item.orderId === target.orderId)?.ticker ??
            ticker,
          accountKey:
            listBody.items?.find((item) => item.orderId === target.orderId)?.accountKey ??
            accountKey ??
            undefined,
        }),
      });
      const body = (await response.json()) as {
        ok?: boolean;
        code?: string;
        message?: string;
      };
      if (response.ok && body.ok) {
        if (lastOrderId === target.orderId) setLastOrderId(null);
        setCancelNotice(`Заявка ${target.orderId} отменена в песочнице.`);
        onOrderPlaced?.();
      } else {
        setApiError(
          extractApiError(body, "Unavailable", `Заявка ${target.orderId} не снята.`),
        );
      }
    } catch {
      setApiError({
        isError: true,
        code: "Unavailable",
        message: "Локальный feed не отвечает на снятие последней заявки.",
        retryable: true,
      });
    } finally {
      setPending(false);
    }
  }

  function onTicketKeyDown(event: KeyboardEvent<HTMLFormElement>) {
    const action = matchTicketHotkey(event);
    if (!action) return;
    if (action === "preview") return;
    event.preventDefault();
    event.stopPropagation();
    if (action === "place") void place();
    if (action === "cancelLast") void cancelLast();
  }

  return (
    <form
      className={cn(
        "flex shrink-0 flex-col border-t border-[var(--color-line)] px-3 text-[12px]",
        crypto ? "gap-1 py-1" : "gap-2 py-2",
      )}
      data-account-key={accountKey ?? ""}
      data-testid="order-ticket"
      tabIndex={0}
      onKeyDown={onTicketKeyDown}
      onSubmit={(event) => {
        event.preventDefault();
        void check();
      }}
    >
      <div
        className="flex items-center justify-between gap-2 text-[11px]"
        data-testid="ticket-account"
      >
        <span className="text-[var(--color-muted)]">Счёт</span>
        {account ? (
          <span className="truncate font-mono">
            {brokerLabel(account.brokerId)} · {account.name} ·{" "}
            {crypto ? (
              <span
                data-testid="ticket-testnet-badge"
                className="rounded-sm border border-[var(--color-accent)]/60 bg-[var(--color-accent)]/10 px-1 py-0.5 text-[10px] font-semibold text-[var(--color-accent)]"
              >
                ТЕСТОВАЯ СЕТЬ
              </span>
            ) : (
              <span
                className={
                  account.mode === "live"
                    ? "font-semibold text-[var(--color-ask)]"
                    : "font-semibold text-[var(--color-accent)]"
                }
              >
                {account.mode === "live" ? "LIVE" : "SANDBOX"}
              </span>
            )}
          </span>
        ) : (
          <span className="text-[var(--color-muted)]">не выбран (Все счета)</span>
        )}
      </div>
      {sandboxUnavailable && (
        <p
          data-testid="ticket-no-sandbox"
          className="shrink-0 text-[11px] leading-snug text-[var(--color-ask)]"
        >
          {CCXT_NO_SANDBOX_MESSAGE}
        </p>
      )}
      <div className="flex flex-wrap items-end gap-2">
        <div className="flex flex-col gap-1 text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
          <span>Сторона</span>
          <div
            role="group"
            aria-label="Сторона заявки"
            className="flex h-8 overflow-hidden rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)]"
          >
            <button
              type="button"
              aria-pressed={side === "buy"}
              onClick={() => setSide("buy")}
              className={cn(
                "px-2.5 text-[12px] font-medium transition-colors",
                side === "buy"
                  ? "bg-[var(--color-bid)]/20 text-[var(--color-bid)]"
                  : "text-[var(--color-muted)] hover:text-[var(--color-text)]",
              )}
            >
              Купить
            </button>
            <button
              type="button"
              aria-pressed={side === "sell"}
              onClick={() => setSide("sell")}
              className={cn(
                "border-l border-[var(--color-line)] px-2.5 text-[12px] font-medium transition-colors",
                side === "sell"
                  ? "bg-[var(--color-ask)]/20 text-[var(--color-ask)]"
                  : "text-[var(--color-muted)] hover:text-[var(--color-text)]",
              )}
            >
              Продать
            </button>
          </div>
        </div>
        <label className="flex flex-col gap-1 text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
          {crypto ? "Количество" : "Лоты"}
          <input
            value={qtyLots}
            onChange={(event) => setQtyLots(event.target.value)}
            inputMode={crypto ? "decimal" : "numeric"}
            data-testid="ticket-qty"
            className="h-8 w-20 rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] px-2 font-mono text-[13px] text-[var(--color-text)]"
          />
        </label>
        <label className="flex flex-col gap-1 text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
          Цена
          <input
            value={price}
            placeholder={formatPrice(suggested)}
            onChange={(event) => setPrice(event.target.value)}
            className="h-8 w-28 rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] px-2 font-mono text-[13px] text-[var(--color-text)]"
          />
        </label>
        <button
          type="submit"
          disabled={pending}
          title="Проверить заявку (Enter)"
          className="h-8 rounded-sm bg-[var(--color-panel-2)] px-3 font-medium text-[var(--color-text)] disabled:opacity-50"
        >
          {crypto ? "Проверить (dry-run)" : "Проверить"}
        </button>
        <button
          type="button"
          disabled={!canPlace}
          title={`${placeHint} Ctrl/⌘+Enter`}
          aria-describedby="place-hint"
          onClick={() => void place()}
          className={cn(
            "h-8 rounded-sm border px-3 font-medium transition-colors disabled:cursor-not-allowed disabled:border-[var(--color-line)] disabled:bg-transparent disabled:text-[var(--color-muted)]",
            side === "buy"
              ? "border-[var(--color-bid)]/60 bg-[var(--color-bid)]/15 text-[var(--color-bid)] hover:bg-[var(--color-bid)]/25"
              : "border-[var(--color-ask)]/60 bg-[var(--color-ask)]/15 text-[var(--color-ask)] hover:bg-[var(--color-ask)]/25",
          )}
        >
          {pending
            ? "Отправляю…"
            : side === "buy"
              ? "Выставить покупку"
              : "Выставить продажу"}
        </button>
      </div>
      {crypto && apiError && (
        <ErrorBanner
          error={apiError}
          onRetry={() => void check()}
          className="rounded-sm border"
        />
      )}
      {result && crypto && (
        <div
          ref={cryptoResultRef}
          data-testid="ticket-crypto-preview"
          className="flex shrink-0 flex-col gap-0.5 rounded-sm border border-[var(--color-line)] px-2 py-1 font-mono text-[11px] leading-tight text-[var(--color-muted)]"
        >
          <p className={result.ok ? "text-[var(--color-bid)]" : "text-[var(--color-ask)]"}>
            {result.ok ? "Dry-run прошёл" : "Dry-run не прошёл"}: {result.ticker ?? ticker} ·{" "}
            {result.venue ?? venue ?? ""} · {side === "buy" ? "покупка" : "продажа"}
            <span className="text-[var(--color-muted)]"> · заявка не отправлена</span>
          </p>
          <p>
            Количество {result.qtyRounded || "—"}
            {result.qty && result.qtyRounded && result.qty !== result.qtyRounded ? " (введено " + result.qty + ")" : ""}
            , цена {result.priceRounded || "—"}
            {result.price && result.priceRounded && result.price !== result.priceRounded ? " (введено " + result.price + ")" : ""}
            , сумма {result.notional ?? "—"} {result.currency ?? ""}
          </p>
          <p>
            {result.estimatedFee
              ? "Комиссия (" + (result.feeRole ?? "maker") + " " + (result.feeRate ?? "—") + "): " + result.estimatedFee + " " + (result.feeCurrency ?? result.currency ?? "")
              : (result.commissionNote ?? "Комиссия неизвестна.")}
            {result.amountStep ? " · шаг кол-ва " + result.amountStep : ""}
            {result.priceStep ? " · шаг цены " + result.priceStep : ""}
            {result.minCost ? " · мин. сумма " + result.minCost : ""}
          </p>
          {(result.checks ?? []).filter((c) => !c.ok).map((c) => (
            <p key={c.code} className="text-[var(--color-ask)]">✗ {c.message}</p>
          ))}
          <details data-testid="ticket-crypto-checks">
            <summary className="cursor-pointer">
              Проверки: {(result.checks ?? []).filter((c) => c.ok).length} из {(result.checks ?? []).length} пройдено
            </summary>
            <ul className="flex flex-col">
              {(result.checks ?? []).filter((c) => c.ok).map((c) => (
                <li key={c.code}>✓ {c.message}</li>
              ))}
            </ul>
            <p>Заявка не отправлена. {result.placementNote ?? ""}</p>
          </details>
        </div>
      )}
      {crypto && (
        <p
          data-testid="ticket-crypto-note"
          className={result ? "sr-only" : "text-[11px] leading-snug text-[var(--color-muted)]"}
        >
          {sandboxUnavailable ? "Крипто-счёт ccxt" : "Крипто-счёт ccxt (ТЕСТОВАЯ СЕТЬ)"}: {ticker}
          {venue ? " · " + venue : ""}. Только лимитная заявка, количество дробное.
          «Проверить (dry-run)» сверяет шаг, лимиты и комиссию;{" "}
          {sandboxUnavailable
            ? "выставление заявок на этой бирже недоступно."
            : "выставление работает только в тестовой сети биржи (ccxt sandbox) при включённом live подключения, mainnet запрещён."}
        </p>
      )}
      <p
        id="place-hint"
        className={crypto && result ? "sr-only" : "text-[11px] leading-snug text-[var(--color-muted)]"}
      >
        {placeHint}
      </p>
      <ul
        data-testid="ticket-hotkeys"
        className={crypto && result ? "hidden" : "flex flex-wrap gap-x-3 gap-y-1 text-[10px] text-[var(--color-muted)]"}
      >
        {TICKET_HOTKEYS.map((row) => (
          <li key={row.action} className="flex items-center gap-1">
            <kbd className="rounded-sm border border-[var(--color-line)] bg-[var(--color-panel-2)] px-1 font-mono text-[10px] text-[var(--color-text)]">
              {formatHotkeyKeys(row.keys)}
            </kbd>
            <span>{row.label}</span>
          </li>
        ))}
      </ul>
      {cancelNotice && (
        <p
          data-testid="ticket-cancel-notice"
          className="font-mono text-[11px] leading-snug text-[var(--color-bid)]"
        >
          {cancelNotice}
        </p>
      )}
      {apiError && !crypto && (
        <ErrorBanner
          error={apiError}
          onRetry={() => void check()}
          className="rounded-sm border"
        />
      )}
      {placed && (
        <p className="font-mono text-[11px] leading-snug text-[var(--color-bid)]">
          {placed}
        </p>
      )}
      {result && !crypto && (
        <p className="font-mono text-[11px] leading-snug text-[var(--color-muted)]">
          {(result.issues ?? []).length > 0
            ? result
                .issues!.map((issue) => `${issue.code}: ${issue.message}`)
                .join(" ")
            : result.ok && checkedKey !== currentKey
              ? "Сторона, лоты, цена или бумага изменились после проверки. Нажмите «Проверить» ещё раз."
              : result.ok
                ? `Проверка (${side === "buy" ? "покупка" : "продажа"}) прошла. Сумма ${formatMoney(result.notional)}${
                    result.currency ? ` ${result.currency}` : ""
                  }, лот ${result.lot}, шаг ${result.priceStep}. ${
                    result.commission
                      ? `Комиссия: ${formatMoney(result.commission)}${result.currency ? ` ${result.currency}` : ""}.`
                      : `${result.commissionNote ?? COMMISSION_UNAVAILABLE_NOTE}.`
                  } Заявка не отправлена.${
                    liveTrading
                      ? ` Нажмите «Выставить ${sideLabel}», чтобы отправить лимит в песочницу.`
                      : ""
                  }`
                : "Проверка не прошла."}
        </p>
      )}
    </form>
  );
}
