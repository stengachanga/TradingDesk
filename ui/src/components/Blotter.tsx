import { useCallback, useEffect, useState } from "react";
import { formatPrice } from "@/lib/quotes";
import { cn } from "@/lib/utils";

export type SandboxOrder = {
  orderId: string;
  clientOrderId?: string | null;
  accountId: string;
  ticker: string;
  venue: string;
  side: string;
  orderType: string;
  qtyLots: number;
  filledQtyLots: number;
  price?: string | null;
  currency: string;
  status: string;
  cancellable: boolean;
  createdAt?: string | null;
};

type OrdersResponse = {
  items?: SandboxOrder[];
  code?: string;
};

type CancelResponse = {
  ok?: boolean;
  code?: string;
  dryRun?: boolean;
};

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

function statusLabel(status: string): string {
  switch (status) {
    case "new":
      return "активна";
    case "partiallyFilled":
      return "частично";
    case "filled":
      return "исполнена";
    case "cancelled":
      return "снята";
    case "rejected":
      return "отклонена";
    default:
      return status;
  }
}

export function Blotter({ liveTrading, feed, refreshNonce }: BlotterProps) {
  const [orders, setOrders] = useState<SandboxOrder[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [cancellingId, setCancellingId] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const loadOrders = useCallback(async (silent = false) => {
    if (!silent) setLoading(true);
    try {
      const response = await fetch("/api/orders");
      const body = (await response.json()) as OrdersResponse;
      if (!response.ok || body.code) {
        setError(`Ошибка ${body.code ?? "Unavailable"}: не удалось загрузить заявки песочницы.`);
      } else {
        setOrders(body.items ?? []);
        setError(null);
      }
    } catch {
      setError("Unavailable: локальный feed не отвечает на /api/orders.");
    } finally {
      if (!silent) setLoading(false);
    }
  }, []);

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

  async function cancelOrder(orderId: string) {
    if (!liveTrading || cancellingId) return;
    setCancellingId(orderId);
    setNotice(null);
    setError(null);
    try {
      const response = await fetch("/api/cancel", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ orderId }),
      });
      const body = (await response.json()) as CancelResponse;
      if (body.ok) {
        setNotice(`Заявка ${orderId} отменена в песочнице.`);
        await loadOrders(true);
      } else {
        setError(
          `Ошибка ${body.code ?? "Unavailable"}: заявка ${orderId} не снята.`,
        );
      }
    } catch {
      setError(`Unavailable: не удалось отправить снятие заявки ${orderId}.`);
    } finally {
      setCancellingId(null);
    }
  }

  return (
    <section className="flex max-h-56 shrink-0 flex-col border-t border-[var(--color-line)] bg-[var(--color-panel)]">
      <div className="flex h-8 shrink-0 items-center justify-between border-b border-[var(--color-line)] px-3 text-[11px]">
        <div className="flex items-center gap-2">
          <span className="font-medium uppercase tracking-wider text-[var(--color-muted)]">
            Блоттер · Sandbox
          </span>
          <span className="font-mono text-[var(--color-muted)]">
            {orders.length}
          </span>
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
        <p className="border-b border-[var(--color-line)] px-3 py-1 font-mono text-[11px] text-[var(--color-ask)]">
          {error}
        </p>
      )}

      <div className="min-h-0 flex-1 overflow-auto">
        {loading && orders.length === 0 ? (
          <p className="px-3 py-3 text-[12px] text-[var(--color-muted)]">
            Загрузка заявок песочницы…
          </p>
        ) : orders.length === 0 ? (
          <p className="px-3 py-3 text-[12px] text-[var(--color-muted)]">
            Нет заявок за сессию
          </p>
        ) : (
          <table className="w-full border-collapse text-left font-mono text-[11px]">
            <thead className="sticky top-0 bg-[var(--color-panel)] text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
              <tr className="border-b border-[var(--color-line)]">
                <th className="px-3 py-1.5 font-normal">Время</th>
                <th className="px-2 py-1.5 font-normal">Инструмент</th>
                <th className="px-2 py-1.5 font-normal">Сторона</th>
                <th className="px-2 py-1.5 font-normal">Тип</th>
                <th className="px-2 py-1.5 font-normal text-right">Лоты</th>
                <th className="px-2 py-1.5 font-normal text-right">Цена</th>
                <th className="px-2 py-1.5 font-normal">Статус</th>
                <th className="px-2 py-1.5 font-normal">ID</th>
                <th className="px-3 py-1.5 font-normal text-right">Действие</th>
              </tr>
            </thead>
            <tbody>
              {orders.map((order) => {
                const isCancelling = cancellingId === order.orderId;
                return (
                  <tr
                    key={order.orderId}
                    className="border-b border-[var(--color-line)]/60 hover:bg-[var(--color-panel-2)]/60"
                  >
                    <td className="px-3 py-1.5 text-[var(--color-muted)]">
                      {formatTime(order.createdAt)}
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
                    <td className="px-2 py-1.5 text-[var(--color-muted)]">
                      {statusLabel(order.status)}
                    </td>
                    <td
                      className="max-w-[120px] truncate px-2 py-1.5 text-[var(--color-muted)]"
                      title={order.orderId}
                    >
                      {order.orderId}
                    </td>
                    <td className="px-3 py-1.5 text-right">
                      {order.cancellable ? (
                        <button
                          type="button"
                          disabled={!liveTrading || cancellingId !== null}
                          title={
                            liveTrading
                              ? "Снять активную заявку в песочнице"
                              : "Снятие недоступно: live песочницы выключен (TINVEST_SANDBOX_LIVE=1)."
                          }
                          onClick={() => void cancelOrder(order.orderId)}
                          className="rounded-sm border border-[var(--color-ask)]/50 px-2 py-0.5 text-[11px] text-[var(--color-ask)] hover:bg-[var(--color-ask)]/15 disabled:cursor-not-allowed disabled:border-[var(--color-line)] disabled:text-[var(--color-muted)]"
                        >
                          {isCancelling ? "Отменяю…" : "Отменить"}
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
    </section>
  );
}
