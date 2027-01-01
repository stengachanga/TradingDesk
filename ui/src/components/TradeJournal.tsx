import { useCallback, useEffect, useState } from "react";
import { brokerLabel, useAccountState } from "@/lib/accounts";
import { ErrorBanner } from "@/components/ErrorBanner";
import { extractApiError, isApiErrorBody, type ApiErrorEnvelope } from "@/lib/errors";
import { formatPrice } from "@/lib/quotes";
import {
  buildTradesQueryUrl,
  formatCurrencyMap,
  formatTradeSource,
  formatTradeTime,
  pnlTone,
  tradeSideLabel,
  type TradeJournalFilters,
  type TradeJournalResponse,
} from "@/lib/trade-journal";
import { cn } from "@/lib/utils";

type TradeJournalProps = {
  feed: "loading" | "live" | "offline";
  refreshNonce: number;
};

export function TradeJournal({ feed, refreshNonce }: TradeJournalProps) {
  const accountState = useAccountState();
  const scopeKey = accountState.activeKey ?? "all";

  const [instrument, setInstrument] = useState("");
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [side, setSide] = useState<"" | "buy" | "sell">("");
  const [data, setData] = useState<TradeJournalResponse | null>(null);
  const [loading, setLoading] = useState(false);
  const [syncing, setSyncing] = useState(false);
  const [apiError, setApiError] = useState<ApiErrorEnvelope | null>(null);

  const load = useCallback(
    async (sync = false) => {
      if (feed === "offline") return;
      if (sync) setSyncing(true);
      else setLoading(true);
      setApiError(null);
      try {
        const filters: TradeJournalFilters = {
          accountKey: scopeKey,
          instrument,
          from,
          to,
          side,
        };
        const url = buildTradesQueryUrl(filters, sync);
        const res = await fetch(url);
        const body = (await res.json()) as TradeJournalResponse & { code?: string };
        if (!res.ok || isApiErrorBody(body)) {
          setApiError(extractApiError(body, "Unavailable", "Журнал сделок недоступен."));
          return;
        }
        setData(body);
      } catch {
        setApiError({
          isError: true,
          code: "Unavailable",
          message: "Нет связи с локальным фидом при загрузке журнала сделок.",
          retryable: true,
        });
      } finally {
        setLoading(false);
        setSyncing(false);
      }
    },
    [feed, scopeKey, instrument, from, to, side],
  );

  useEffect(() => {
    void load(false);
  }, [load, refreshNonce]);

  const items = data?.items ?? [];
  const summary = data?.summary;
  const showAccountCols = scopeKey === "all";

  return (
    <div className="flex h-full min-h-0 flex-col bg-[var(--color-panel)] text-[var(--color-text)]">
      {/* Header + filters */}
      <div className="flex flex-wrap items-center gap-2 border-b border-[var(--color-line)] px-3 py-1.5 text-[11px]">
        <span className="font-medium text-[var(--color-text)]">Журнал сделок</span>
        <span className="rounded bg-[var(--color-panel-2)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--color-muted)]">
          {scopeKey === "all" ? "Все счета" : scopeKey}
        </span>
        <input
          type="text"
          value={instrument}
          onChange={(e) => setInstrument(e.target.value)}
          placeholder="Тикер / инструмент"
          aria-label="Фильтр по инструменту"
          className="h-6 w-32 rounded border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 font-mono text-[11px] text-[var(--color-text)] outline-none focus:border-[var(--color-accent)]"
        />
        <select
          value={side}
          onChange={(e) => setSide(e.target.value as "" | "buy" | "sell")}
          aria-label="Сторона сделки"
          className="h-6 rounded border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 text-[11px] text-[var(--color-text)] outline-none"
        >
          <option value="">Все стороны</option>
          <option value="buy">Покупка</option>
          <option value="sell">Продажа</option>
        </select>
        <input
          type="date"
          value={from}
          onChange={(e) => setFrom(e.target.value)}
          aria-label="Дата с"
          className="h-6 rounded border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 font-mono text-[11px] text-[var(--color-text)] outline-none"
        />
        <span className="text-[var(--color-muted)]">—</span>
        <input
          type="date"
          value={to}
          onChange={(e) => setTo(e.target.value)}
          aria-label="Дата по"
          className="h-6 rounded border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 font-mono text-[11px] text-[var(--color-text)] outline-none"
        />
        <button
          type="button"
          onClick={() => void load(true)}
          disabled={syncing || feed === "offline"}
          className="ml-auto rounded border border-[var(--color-line)] bg-[var(--color-panel-2)] px-2 py-0.5 text-[11px] text-[var(--color-text)] hover:border-[var(--color-accent)] disabled:opacity-50"
        >
          {syncing ? "Синхронизация…" : "Обновить"}
        </button>
      </div>

      {/* Summary strip */}
      <div className="flex flex-wrap items-center gap-4 border-b border-[var(--color-line)] bg-[var(--color-bg)]/50 px-3 py-1 font-mono text-[11px] text-[var(--color-muted)]">
        <span>
          Сделок: <strong className="text-[var(--color-text)]">{summary?.totalTrades ?? 0}</strong>
        </span>
        <span>
          Закрытых циклов:{" "}
          <strong className="text-[var(--color-text)]">{summary?.closedRoundTrips ?? 0}</strong>
        </span>
        <span>
          Реализ. P&amp;L:{" "}
          <strong className="text-[var(--color-text)]">
            {formatCurrencyMap(summary?.realizedPnlByCurrency, true)}
          </strong>
        </span>
        <span>
          Комиссии:{" "}
          <strong className="text-[var(--color-text)]">
            {formatCurrencyMap(summary?.totalFeesByCurrency, false)}
          </strong>
        </span>
        {data?.journalBackend && (
          <span className="ml-auto text-[10px]">хранилище: {data.journalBackend}</span>
        )}
      </div>

      {apiError && (
        <div className="px-3 py-1.5">
          <ErrorBanner error={apiError} />
        </div>
      )}

      {data?.errors && data.errors.length > 0 && (
        <p className="border-b border-[var(--color-line)] px-3 py-1 text-[11px] text-[var(--color-ask)]">
          {data.errors
            .map((e) => `${e.brokerId ? brokerLabel(e.brokerId) + ": " : ""}${e.message ?? "ошибка"}`)
            .join(" · ")}
        </p>
      )}

      {/* Table */}
      <div className="min-h-0 flex-1 overflow-auto">
        {loading && !data ? (
          <p className="px-3 py-3 text-[12px] text-[var(--color-muted)]">Загрузка журнала сделок…</p>
        ) : items.length === 0 ? (
          <p className="px-3 py-3 text-[12px] text-[var(--color-muted)]">
            Исполненных сделок по выбранным фильтрам пока нет. Нажмите «Обновить», чтобы загрузить сделки из подключённых брокеров.
          </p>
        ) : (
          <table className="w-full border-collapse text-left font-mono text-[11px]">
            <thead className="sticky top-0 bg-[var(--color-panel)] text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
              <tr className="border-b border-[var(--color-line)]">
                <th className="px-3 py-1.5 font-normal">Время (UTC)</th>
                {showAccountCols && <th className="px-2 py-1.5 font-normal">Брокер / счёт</th>}
                <th className="px-2 py-1.5 font-normal">Инструмент</th>
                <th className="px-2 py-1.5 font-normal">Сторона</th>
                <th className="px-2 py-1.5 font-normal text-right">Кол-во</th>
                <th className="px-2 py-1.5 font-normal text-right">Цена</th>
                <th className="px-2 py-1.5 font-normal text-right">Комиссия</th>
                <th className="px-2 py-1.5 font-normal text-right">Реализ. P&amp;L</th>
                <th className="px-2 py-1.5 font-normal">Заявка</th>
                <th className="px-3 py-1.5 font-normal">Источник</th>
              </tr>
            </thead>
            <tbody>
              {items.map((item) => {
                const tone = pnlTone(item.realizedPnl);
                return (
                  <tr
                    key={`${item.accountKey}:${item.tradeId}`}
                    className="border-b border-[var(--color-line)]/60 hover:bg-[var(--color-panel-2)]/60"
                  >
                    <td className="whitespace-nowrap px-3 py-1.5 text-[var(--color-muted)]">
                      {formatTradeTime(item.executedAt)}
                    </td>
                    {showAccountCols && (
                      <td className="whitespace-nowrap px-2 py-1.5 text-[var(--color-muted)]">
                        {brokerLabel(item.brokerId)} · {item.accountId}
                      </td>
                    )}
                    <td className="whitespace-nowrap px-2 py-1.5 text-[var(--color-text)]" title={item.canonicalInstrument}>
                      {item.ticker}
                      <span className="ml-1 text-[var(--color-muted)]">{item.venue}</span>
                    </td>
                    <td
                      className={cn(
                        "whitespace-nowrap px-2 py-1.5",
                        item.side === "sell"
                          ? "text-[var(--color-ask)]"
                          : "text-[var(--color-bid)]",
                      )}
                    >
                      {tradeSideLabel(item.side)}
                    </td>
                    <td className="whitespace-nowrap px-2 py-1.5 text-right text-[var(--color-text)]">
                      {item.qty}
                    </td>
                    <td className="whitespace-nowrap px-2 py-1.5 text-right text-[var(--color-text)]">
                      {formatPrice(item.price)} {item.currency}
                    </td>
                    <td className="whitespace-nowrap px-2 py-1.5 text-right text-[var(--color-muted)]">
                      {item.fee ? `${item.fee} ${item.currency}` : "—"}
                    </td>
                    <td
                      className={cn(
                        "whitespace-nowrap px-2 py-1.5 text-right font-medium",
                        tone === "positive" && "text-[var(--color-bid)]",
                        tone === "negative" && "text-[var(--color-ask)]",
                        tone === "neutral" && "text-[var(--color-muted)]",
                      )}
                    >
                      {item.realizedPnl
                        ? `${Number(item.realizedPnl) > 0 ? "+" : ""}${item.realizedPnl} ${item.currency}`
                        : "—"}
                    </td>
                    <td className="whitespace-nowrap px-2 py-1.5 text-[var(--color-muted)]">
                      {item.orderId ?? "—"}
                    </td>
                    <td className="whitespace-nowrap px-3 py-1.5 text-[10px] text-[var(--color-muted)]">
                      <span className="rounded bg-[var(--color-panel-2)] px-1.5 py-0.5">
                        {formatTradeSource(item.source)}
                      </span>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        )}
      </div>
    </div>
  );
}
