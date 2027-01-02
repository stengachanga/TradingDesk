import { useEffect, useMemo, useState, type KeyboardEvent } from "react";
import { ErrorBanner } from "@/components/ErrorBanner";
import { activeAccount, transaqAccountKey, useAccountState } from "@/lib/accounts";
import { ccxtVenueMismatch } from "@/lib/latest-request";
import type { ApiErrorEnvelope } from "@/lib/errors";
import { extractApiError, isApiErrorBody } from "@/lib/errors";
import {
  DEFAULT_ORDERBOOK_DEPTH,
  MAX_ORDERBOOK_DEPTH,
  fetchOrderBook,
  fitFrameToDepth,
  orderbookKey,
  parseOrderBookSnapshot,
  spreadLabel,
  type OrderBookSnapshot,
} from "@/lib/orderbook";
import { formatPrice } from "@/lib/quotes";
import {
  listCancellableOrders,
  matchScalperHotkey,
  parseLevelQtyLots,
} from "@/lib/scalper";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/workspace/WorkspaceContext";

type Props = {
  ticker: string;
  venue: string;
};

const DEPTH_OPTIONS = [5, 10, 20, 50] as const;
/** Snapshot refresh pause when the stream is shallower than the selected depth. */
const DEEP_REFRESH_MS = 2000;

export function DomLadder({ ticker, venue }: Props) {
  const ws = useWorkspace();
  const accountState = useAccountState();
  const account = activeAccount(accountState);
  const accountKey = account?.accountKey ?? null;
  const accountLive = account?.liveTrading ?? ws.liveTrading;
  const [depth, setDepth] = useState(DEFAULT_ORDERBOOK_DEPTH);
  const [book, setBook] = useState<OrderBookSnapshot | null>(null);
  const [error, setError] = useState<ApiErrorEnvelope | null>(null);
  const [loading, setLoading] = useState(true);
  const [pending, setPending] = useState(false);
  const [cancelNotice, setCancelNotice] = useState<string | null>(null);
  const [cancelError, setCancelError] = useState<ApiErrorEnvelope | null>(null);
  const key = orderbookKey(ticker, venue);

  useEffect(() => {
    let disposed = false;
    let fetching = false;
    let timer: number | null = null;
    let sequence = 0;
    let controller: AbortController | null = null;
    const mismatch = ccxtVenueMismatch(accountKey, ticker, venue);

    const load = async () => {
      controller?.abort();
      const current = ++sequence;
      controller = new AbortController();
      fetching = true;
      const result = mismatch
        ? { error: mismatch }
        : await fetchOrderBook(
            ticker,
            venue,
            depth,
            transaqAccountKey(accountKey),
            controller.signal,
          );
      if (disposed || current !== sequence) return;
      fetching = false;
      if (disposed) return;
      if ("error" in result) {
        setBook(null);
        setError(result.error);
      } else {
        setBook(result.book);
        setError(null);
      }
      setLoading(false);
    };

    const onFrame = (event: Event) => {
      if (mismatch || disposed) return;
      const message = event as MessageEvent<string>;
      const parsed = parseOrderBookSnapshot(JSON.parse(message.data));
      if (!parsed) return;
      if (orderbookKey(parsed.ticker, parsed.venue) !== key) return;
      const fitted = fitFrameToDepth(parsed, depth);
      if (fitted) {
        setBook(fitted);
        setError(null);
        setLoading(false);
      } else if (!fetching && timer === null) {
        timer = window.setTimeout(() => {
          timer = null;
          void load();
        }, DEEP_REFRESH_MS);
      }
    };

    // Levels of the previous instrument must not stay clickable under a new ticker.
    setBook(null);
    setError(null);
    setLoading(true);
    void load();
    window.addEventListener("desk-orderbook", onFrame);
    return () => {
      disposed = true;
      controller?.abort();
      if (timer !== null) window.clearTimeout(timer);
      window.removeEventListener("desk-orderbook", onFrame);
    };
  }, [depth, key, ticker, venue, accountKey]);

  const rows = useMemo(() => {
    if (!book) return [];
    const size = Math.max(book.bids.length, book.asks.length);
    return Array.from({ length: size }, (_, index) => ({
      bid: book.bids[index],
      ask: book.asks[index],
    }));
  }, [book]);

  const pickPrice = (price: string) => {
    ws.pushTicketPrice(ticker, price);
  };

  const pickQty = (qty: string) => {
    const lots = parseLevelQtyLots(qty);
    if (!lots) return;
    ws.pushTicketQty(ticker, lots);
  };

  const cancelHint = !accountKey
    ? "Выберите конкретный счёт: снятие требует accountKey."
    : !accountLive
      ? "«Снять все» недоступно: live песочницы выключен."
      : "Ctrl/⌘+Alt+Backspace снимает все рабочие заявки счёта.";

  async function cancelAll() {
    if (!accountLive || !accountKey || pending) return;
    setPending(true);
    setCancelNotice(null);
    setCancelError(null);
    try {
      const listResponse = await fetch(
        "/api/orders?accountKey=" + encodeURIComponent(accountKey),
      );
      const listBody = (await listResponse.json()) as {
        items?: Array<{
          orderId: string;
          cancellable: boolean;
          createdAt?: string | null;
          accountKey?: string | null;
        }>;
      };
      if (!listResponse.ok || isApiErrorBody(listBody)) {
        setCancelError(
          extractApiError(listBody, "Unavailable", "Не удалось прочитать заявки для снятия."),
        );
        return;
      }
      const targets = listCancellableOrders(listBody.items ?? []);
      if (targets.length === 0) {
        setCancelNotice("Нет снимаемых заявок на этом счёте.");
        return;
      }
      let cancelled = 0;
      let failure: { orderId: string; body: unknown } | null = null;
      for (const target of targets) {
        let body: unknown = null;
        try {
          const response = await fetch("/api/cancel", {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({
              orderId: target.orderId,
              accountKey:
                listBody.items?.find((item) => item.orderId === target.orderId)?.accountKey ??
                accountKey,
            }),
          });
          body = await response.json();
          if (response.ok && (body as { ok?: boolean } | null)?.ok === true) {
            cancelled += 1;
            continue;
          }
        } catch {
          body = null;
        }
        failure ??= { orderId: target.orderId, body };
      }
      if (failure) {
        const cause = extractApiError(failure.body, "Unavailable", "Feed не подтвердил снятие.");
        setCancelError({
          ...cause,
          message: `Снято ${cancelled} из ${targets.length}. Заявка ${failure.orderId}: ${cause.message}`,
        });
      } else {
        setCancelNotice(`Снято заявок: ${cancelled}.`);
      }
      ws.bumpOrders();
    } catch {
      setCancelError({
        isError: true,
        code: "Unavailable",
        message: "Локальный feed не отвечает на снятие всех заявок.",
        retryable: true,
      });
    } finally {
      setPending(false);
    }
  }

  function onDomKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (matchScalperHotkey(event) !== "cancelAll") return;
    event.preventDefault();
    event.stopPropagation();
    void cancelAll();
  }

  return (
    <div
      className="flex h-full min-h-0 flex-col outline-none"
      data-testid="dom-ladder"
      tabIndex={0}
      onKeyDown={onDomKeyDown}
    >
      <div className="flex h-7 shrink-0 items-center justify-between border-b border-[var(--color-line)] bg-[var(--color-panel)] px-3 text-[11px]">
        <span className="font-semibold uppercase tracking-[0.14em] text-[var(--color-muted)]">
          Стакан
        </span>
        <div className="flex items-center gap-2 font-mono">
          <label className="flex items-center gap-1 text-[var(--color-muted)]">
            глубина
            <select
              className="rounded border border-[var(--color-line)] bg-[var(--color-bg)] px-1 py-0.5 text-[var(--color-text)]"
              value={depth}
              onChange={(event) => {
                const next = Number(event.target.value);
                setDepth(Math.min(MAX_ORDERBOOK_DEPTH, Math.max(1, next)));
              }}
            >
              {DEPTH_OPTIONS.map((option) => (
                <option key={option} value={option}>
                  {option}
                </option>
              ))}
            </select>
          </label>
          <span>
            {ticker} · {venue}
          </span>
        </div>
      </div>
      {book && (book.limitUp || book.limitDown) && (
        <div className="flex shrink-0 justify-between border-b border-[var(--color-line)] px-3 py-1 font-mono text-[10px] text-[var(--color-muted)]">
          <span>↓ {formatPrice(book.limitDown)}</span>
          <span>↑ {formatPrice(book.limitUp)}</span>
        </div>
      )}
      <div className="grid shrink-0 grid-cols-[minmax(0,1fr)_minmax(0,1.7fr)_minmax(0,1fr)] gap-1 border-b border-[var(--color-line)] bg-[var(--color-panel-2)] px-2 py-1 text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
        <span className="truncate text-right">Bid qty</span>
        <span className="truncate text-center">Цена</span>
        <span className="truncate">Ask qty</span>
      </div>
      <div className="min-h-0 flex-1 overflow-auto font-mono text-[11px]">
        {error && (
          <div className="flex flex-col gap-2 p-3 font-sans">
            <ErrorBanner error={error} />
            <p className="text-[var(--color-muted)]">
              Лестница строится только из <code>get_orderbook</code>. BBO котировок
              для DOM не используется.
            </p>
          </div>
        )}
        {loading && !book && (
          <p className="p-3 text-[var(--color-muted)]">Загрузка стакана…</p>
        )}
        {!loading && book && rows.length === 0 && (
          <p className="p-3 text-[var(--color-muted)]">Нет уровней глубины.</p>
        )}
        {rows.map((row, index) => (
          <div
            key={index}
            className="grid grid-cols-[minmax(0,1fr)_minmax(0,1.7fr)_minmax(0,1fr)] gap-1 border-b border-[var(--color-line)]/40 px-2 py-0.5"
          >
            <button
              type="button"
              className={cn(
                "min-w-0 truncate text-right tabular-nums hover:bg-[var(--color-panel-2)]",
                row.bid ? "text-emerald-400" : "text-transparent",
              )}
              disabled={!row.bid}
              title="Клик по объёму пишет лоты в тикет, заявку не отправляет"
              onClick={() => row.bid && pickQty(row.bid.qty)}
            >
              {row.bid?.qty ?? "·"}
            </button>
            <div className="flex min-w-0 items-center justify-center gap-1 overflow-hidden tabular-nums">
              {row.bid ? (
                <button
                  type="button"
                  className="text-emerald-400 hover:underline"
                  title="Клик по цене пишет цену в тикет, заявку не отправляет"
                  onClick={() => pickPrice(row.bid!.price)}
                >
                  {formatPrice(row.bid.price)}
                </button>
              ) : (
                <span className="text-[var(--color-muted)]">·</span>
              )}
              <span className="text-[var(--color-muted)]">/</span>
              {row.ask ? (
                <button
                  type="button"
                  className="text-rose-400 hover:underline"
                  title="Клик по цене пишет цену в тикет, заявку не отправляет"
                  onClick={() => pickPrice(row.ask!.price)}
                >
                  {formatPrice(row.ask.price)}
                </button>
              ) : (
                <span className="text-[var(--color-muted)]">·</span>
              )}
            </div>
            <button
              type="button"
              className={cn(
                "min-w-0 truncate text-left tabular-nums hover:bg-[var(--color-panel-2)]",
                row.ask ? "text-rose-400" : "text-transparent",
              )}
              disabled={!row.ask}
              title="Клик по объёму пишет лоты в тикет, заявку не отправляет"
              onClick={() => row.ask && pickQty(row.ask.qty)}
            >
              {row.ask?.qty ?? "·"}
            </button>
          </div>
        ))}
      </div>
      {cancelError && (
        <div className="shrink-0 px-3 py-1">
          <ErrorBanner error={cancelError} />
        </div>
      )}
      {cancelNotice && (
        <p
          className="shrink-0 px-3 py-1 text-[11px] text-[var(--color-muted)]"
          data-testid="dom-cancel-notice"
        >
          {cancelNotice}
        </p>
      )}
      <div className="flex shrink-0 items-center justify-between gap-2 border-t border-[var(--color-line)] px-3 py-1 text-[10px] text-[var(--color-muted)]">
        <span>Спред {book ? spreadLabel(book) : "—"}</span>
        <button
          type="button"
          data-testid="dom-cancel-all"
          className="rounded-sm border border-[var(--color-line)] px-2 py-0.5 text-[11px] text-[var(--color-text)] disabled:opacity-50"
          disabled={!accountLive || !accountKey || pending}
          title={cancelHint}
          onClick={() => void cancelAll()}
        >
          Снять все
        </button>
      </div>
    </div>
  );
}
