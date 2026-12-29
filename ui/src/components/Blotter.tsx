import { useCallback, useEffect, useMemo, useState } from "react";
import { brokerLabel, brokerOfAccountKey, orderLiveTrading, useAccountState } from "@/lib/accounts";
import { ErrorBanner } from "@/components/ErrorBanner";
import { extractApiError, isApiErrorBody, type ApiErrorEnvelope } from "@/lib/errors";
import { formatPrice } from "@/lib/quotes";
import { cn } from "@/lib/utils";

export type SandboxOrder = {
  orderId: string;
  clientOrderId?: string | null;
  accountId: string;
  accountKey?: string | null;
  ticker: string;
  venue: string;
  side: string;
  orderType: string;
  qtyLots: number;
  filledQtyLots: number;
  price?: string | null;
  avgFillPrice?: string | null;
  currency: string;
  status: string;
  cancellable: boolean;
  createdAt?: string | null;
  brokerId?: string | null;
};

function orderBroker(order: SandboxOrder): string {
  return order.brokerId ?? brokerOfAccountKey(order.accountKey) ?? "tinvest";
}

function BrokerBadge({ brokerId }: { brokerId: string }) {
  return (
    <span
      data-testid="broker-badge"
      data-broker={brokerId}
      className={
        "inline-block whitespace-nowrap rounded-sm border px-1 text-[10px] " +
        (brokerId === "finam"
          ? "border-[var(--color-accent)]/50 text-[var(--color-accent)]"
          : "border-[var(--color-line)] text-[var(--color-muted)]")
      }
    >
      {brokerLabel(brokerId)}
    </span>
  );
}

type OrdersResponse = {
  items?: SandboxOrder[];
};

type CancelResponse = {
  ok?: boolean;
  dryRun?: boolean;
};

type StatusFilter = "all" | "active" | "filled" | "cancelled";

type BlotterProps = {
  liveTrading: boolean;
  feed: "loading" | "live" | "offline";
  refreshNonce: number;
};

function formatTime(iso?: string | null): string {
  if (!iso) return "—";
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return date.toLocaleTimeString("ru-RU", {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

function statusMeta(status: string): { label: string; className: string } {
  switch (status) {
    case "pendingNew":
      return {
        label: "отправляется",
        className: "border-[var(--color-accent)]/40 text-[var(--color-accent)]",
      };
    case "new":
      return {
        label: "активна",
        className: "border-[var(--color-accent)]/50 bg-[var(--color-accent)]/10 text-[var(--color-accent)]",
      };
    case "partiallyFilled":
      return {
        label: "частично",
        className: "border-[var(--color-bid)]/40 bg-[var(--color-bid)]/10 text-[var(--color-bid)]",
      };
    case "filled":
      return {
        label: "исполнена",
        className: "border-[var(--color-bid)]/50 bg-[var(--color-bid)]/15 text-[var(--color-bid)]",
      };
    case "pendingCancel":
      return {
        label: "снимается",
        className: "border-[var(--color-line)] text-[var(--color-muted)]",
      };
    case "cancelled":
      return {
        label: "снята",
        className: "border-[var(--color-line)] text-[var(--color-muted)]",
      };
    case "rejected":
      return {
        label: "отклонена",
        className: "border-[var(--color-ask)]/50 bg-[var(--color-ask)]/10 text-[var(--color-ask)]",
      };
    case "expired":
      return {
        label: "истекла",
        className: "border-[var(--color-line)] text-[var(--color-muted)]",
      };
    default:
      return {
        label: status,
        className: "border-[var(--color-line)] text-[var(--color-muted)]",
      };
  }
}

export function Blotter({ liveTrading, feed, refreshNonce }: BlotterProps) {
  const [orders, setOrders] = useState<SandboxOrder[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<ApiErrorEnvelope | null>(null);
  const [cancellingId, setCancellingId] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [statusFilter, setStatusFilter] = useState<StatusFilter>("all");
  const [selectedOrderId, setSelectedOrderId] = useState<string | null>(null);

  const accountState = useAccountState();
  const activeKey = accountState.activeKey;
  const accountKeys = accountState.accounts.map((a) => a.accountKey).join(",");

  const loadOrders = useCallback(async (silent = false) => {
    if (!silent) setLoading(true);
    try {
      // V2-3: a concrete active account scopes the blotter; «Все счета» merges every account.
      const keys = activeKey ? [activeKey] : accountKeys ? accountKeys.split(",") : [];
      const urls = keys.length
        ? keys.map((k) => "/api/orders?accountKey=" + encodeURIComponent(k))
        : ["/api/orders"];
      const responses = await Promise.all(urls.map((u) => fetch(u)));
      const bodies = (await Promise.all(responses.map((r) => r.json()))) as OrdersResponse[];
      const failed = responses.findIndex((r, i) => !r.ok || isApiErrorBody(bodies[i]));
      // A failing account (e.g. Finam outage) must not hide orders of other brokers.
      const okBodies = bodies.filter((b, i) => responses[i].ok && !isApiErrorBody(b));
      const body: OrdersResponse =
        okBodies.length === 0 && failed >= 0
          ? bodies[failed]
          : { ...(okBodies[0] ?? {}), items: okBodies.flatMap((b) => b.items ?? []) };
      const response = okBodies.length > 0 ? responses[0] : responses[Math.max(failed, 0)];
      if (!response.ok || isApiErrorBody(body)) {
        setError(
          extractApiError(
            body,
            "Unavailable",
            "Не удалось загрузить снимок заявок песочницы.",
          ),
        );
      } else {
        setOrders(body.items ?? []);
        setError(null);
      }
    } catch {
      setError({
        isError: true,
        code: "Unavailable",
        message: "Локальный feed не отвечает на /api/orders.",
        retryable: true,
      });
    } finally {
      if (!silent) setLoading(false);
    }
  }, [activeKey, accountKeys]);

  useEffect(() => {
    void loadOrders(false);
  }, [loadOrders, refreshNonce]);

  useEffect(() => {
    if (feed !== "live") return;
    const timer = window.setInterval(() => {
      void loadOrders(true);
    }, 5000);
    return () => window.clearInterval(timer);
  }, [feed, loadOrders]);

  const filteredOrders = useMemo(() => {
    return orders.filter((order) => {
      if (statusFilter === "active") {
        return (
          order.status === "new" ||
          order.status === "partiallyFilled" ||
          order.status === "pendingNew" ||
          order.status === "pendingCancel"
        );
      }
      if (statusFilter === "filled") return order.status === "filled";
      if (statusFilter === "cancelled") {
        return (
          order.status === "cancelled" ||
          order.status === "rejected" ||
          order.status === "expired"
        );
      }
      return true;
    });
  }, [orders, statusFilter]);

  const selectedOrder = useMemo(
    () => orders.find((o) => o.orderId === selectedOrderId) ?? null,
    [orders, selectedOrderId],
  );

  async function cancelOrder(orderId: string) {
    const orderKey = orders.find((o) => o.orderId === orderId)?.accountKey ?? activeKey;
    if (!orderLiveTrading(accountState.accounts, orderKey, liveTrading) || cancellingId) return;
    setCancellingId(orderId);
    setNotice(null);
    setError(null);
    try {
      const response = await fetch("/api/cancel", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          orderId,
          accountKey:
            orderKey ?? undefined,
        }),
      });
      const body = (await response.json()) as CancelResponse;
      if (response.ok && body.ok) {
        setNotice(`Заявка ${orderId} отменена в песочнице.`);
        await loadOrders(true);
      } else {
        setError(
          extractApiError(
            body,
            "Unavailable",
            `Заявка ${orderId} не снята.`,
          ),
        );
      }
    } catch {
      setError({
        isError: true,
        code: "Unavailable",
        message: `Не удалось отправить снятие заявки ${orderId}.`,
        retryable: true,
      });
    } finally {
      setCancellingId(null);
    }
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex h-8 shrink-0 items-center justify-between gap-2 border-b border-[var(--color-line)] px-3 text-[11px]">
        <div className="flex items-center gap-2">
          <span className="font-medium uppercase tracking-wider text-[var(--color-muted)]">
            Блоттер · Sandbox
          </span>
          <span className="font-mono text-[var(--color-muted)]">
            {filteredOrders.length}/{orders.length}
          </span>
          <div className="ml-1 flex items-center gap-1 text-[10px]">
            {(
              [
                ["all", "Все"],
                ["active", "Активные"],
                ["filled", "Исполненные"],
                ["cancelled", "Снятые"],
              ] as const
            ).map(([key, label]) => (
              <button
                key={key}
                type="button"
                onClick={() => setStatusFilter(key)}
                className={cn(
                  "rounded-sm px-1.5 py-0.5 transition-colors",
                  statusFilter === key
                    ? "bg-[var(--color-panel-2)] text-[var(--color-text)]"
                    : "text-[var(--color-muted)] hover:text-[var(--color-text)]",
                )}
              >
                {label}
              </button>
            ))}
          </div>
        </div>
        <button
          type="button"
          disabled={loading}
          onClick={() => void loadOrders(false)}
          className="rounded-sm border border-[var(--color-line)] px-2 py-0.5 text-[11px] text-[var(--color-text)] hover:bg-[var(--color-panel-2)] disabled:opacity-50"
        >
          {loading ? "Загрузка…" : "Обновить"}
        </button>
      </div>

      {notice && (
        <p className="border-b border-[var(--color-line)] px-3 py-1 font-mono text-[11px] text-[var(--color-bid)]">
          {notice}
        </p>
      )}
      {error && (
        <ErrorBanner error={error} onRetry={() => void loadOrders(false)} />
      )}

      {selectedOrder && (
        <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-[var(--color-line)] bg-[var(--color-bg)]/60 px-3 py-1 font-mono text-[10px] text-[var(--color-muted)]">
          <span>
            Заявка{" "}
            <strong className="text-[var(--color-text)]">
              {selectedOrder.orderId}
            </strong>
            {selectedOrder.clientOrderId &&
              ` · clientId ${selectedOrder.clientOrderId}`}
            {" · счёт "}
            {brokerLabel(orderBroker(selectedOrder))} · {selectedOrder.accountId}
            {selectedOrder.avgFillPrice &&
              ` · ср. цена ${formatPrice(selectedOrder.avgFillPrice)}`}
          </span>
          <button
            type="button"
            onClick={() => setSelectedOrderId(null)}
            className="text-[var(--color-text)] hover:underline"
          >
            Скрыть
          </button>
        </div>
      )}

      <div className="min-h-0 flex-1 overflow-auto">
        {loading && orders.length === 0 ? (
          <p className="px-3 py-3 text-[12px] text-[var(--color-muted)]">
            Загрузка заявок песочницы…
          </p>
        ) : filteredOrders.length === 0 ? (
          <p className="px-3 py-3 text-[12px] text-[var(--color-muted)]">
            {orders.length === 0
              ? "Нет заявок за сессию"
              : "Нет заявок с выбранным статусом"}
          </p>
        ) : (
          <table className="w-full border-collapse whitespace-nowrap text-left font-mono text-[11px]">
            <thead className="sticky top-0 bg-[var(--color-panel)] text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
              <tr className="border-b border-[var(--color-line)]">
                <th className="px-3 py-1.5 font-normal">Время</th>
                <th className="px-2 py-1.5 font-normal">Брокер</th>
                <th className="px-2 py-1.5 font-normal">Инструмент</th>
                <th className="px-2 py-1.5 font-normal">Сторона</th>
                <th className="px-2 py-1.5 font-normal">Тип</th>
                <th className="px-2 py-1.5 font-normal text-right">Лоты</th>
                <th className="px-2 py-1.5 font-normal text-right">Цена</th>
                <th className="px-2 py-1.5 font-normal">Статус</th>
                <th className="min-w-10 px-2 py-1.5 font-normal">ID</th>
                <th className="sticky right-0 z-10 bg-[var(--color-panel)] px-2 py-1.5 font-normal text-right">Действие</th>
              </tr>
            </thead>
            <tbody>
              {filteredOrders.map((order) => {
                const isCancelling = cancellingId === order.orderId;
                const orderLive = orderLiveTrading(
                  accountState.accounts,
                  order.accountKey ?? activeKey,
                  liveTrading,
                );
                const badge = statusMeta(order.status);
                const isSelected = selectedOrderId === order.orderId;
                return (
                  <tr
                    key={order.orderId}
                    onClick={() =>
                      setSelectedOrderId(isSelected ? null : order.orderId)
                    }
                    className={cn(
                      "cursor-pointer border-b border-[var(--color-line)]/60 hover:bg-[var(--color-panel-2)]/60",
                      isSelected && "bg-[var(--color-panel-2)]/80",
                    )}
                  >
                    <td className="px-3 py-1.5 text-[var(--color-muted)]">
                      {formatTime(order.createdAt)}
                    </td>
                    <td className="px-2 py-1.5">
                      <BrokerBadge brokerId={orderBroker(order)} />
                    </td>
                    <td className="px-2 py-1.5 text-[var(--color-text)]">
                      {order.ticker}
                      <span className="ml-1 text-[var(--color-muted)]">
                        {order.venue}
                      </span>
                    </td>
                    <td
                      className={cn(
                        "px-2 py-1.5 font-medium",
                        order.side === "buy"
                          ? "text-[var(--color-bid)]"
                          : order.side === "sell"
                            ? "text-[var(--color-ask)]"
                            : "text-[var(--color-muted)]",
                      )}
                    >
                      {order.side === "buy"
                        ? "Купить"
                        : order.side === "sell"
                          ? "Продать"
                          : order.side}
                    </td>
                    <td className="px-2 py-1.5 text-[var(--color-muted)]">
                      {order.orderType}
                    </td>
                    <td className="px-2 py-1.5 text-right text-[var(--color-text)]">
                      {order.filledQtyLots}/{order.qtyLots}
                    </td>
                    <td className="px-2 py-1.5 text-right text-[var(--color-text)]">
                      {formatPrice(order.price)}
                    </td>
                    <td className="px-2 py-1.5">
                      <span
                        className={cn(
                          "inline-block rounded-sm border px-1.5 py-0.5 font-sans text-[10px] font-medium",
                          badge.className,
                        )}
                      >
                        {badge.label}
                      </span>
                    </td>
                    <td className="px-2 py-1.5 text-[var(--color-muted)]">
                      {order.orderId.slice(0, 10)}
                    </td>
                    <td
                      className="sticky right-0 bg-[var(--color-panel)] px-2 py-1.5 text-right"
                      onClick={(event) => event.stopPropagation()}
                    >
                      {order.cancellable ? (
                        <button
                          type="button"
                          disabled={!orderLive || isCancelling}
                          title={
                            orderLive
                              ? "Отменить заявку в песочнице"
                              : "Снятие недоступно: live выключен для счёта этой заявки."
                          }
                          onClick={() => void cancelOrder(order.orderId)}
                          className="rounded-sm border border-[var(--color-ask)]/50 px-2 py-0.5 font-sans text-[11px] text-[var(--color-ask)] hover:bg-[var(--color-ask)]/15 disabled:cursor-not-allowed disabled:border-[var(--color-line)] disabled:text-[var(--color-muted)] disabled:opacity-50"
                        >
                          {isCancelling ? "Снимаю…" : "Отменить"}
                        </button>
                      ) : (
                        <span className="text-[var(--color-muted)]">—</span>
                      )}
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
