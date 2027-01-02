import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { brokerLabel, brokerOfAccountKey, orderLiveTrading, useAccountState } from "@/lib/accounts";
import { ErrorBanner } from "@/components/ErrorBanner";
import { extractApiError, isApiErrorBody, type ApiErrorEnvelope } from "@/lib/errors";
import {
  matchModifyEditorHotkey,
  modifyUnavailableReason,
  validateModifyDraft,
  type ModifyPreviewResponse,
} from "@/lib/order-modify";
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
  qty?: string | null;
  filledQty?: string | null;
  testnet?: boolean;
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
  const [editingOrderId, setEditingOrderId] = useState<string | null>(null);
  const modifyRowRef = useRef<HTMLTableRowElement | null>(null);
  const [editPrice, setEditPrice] = useState("");
  const [editQty, setEditQty] = useState("");
  const [modifyPreview, setModifyPreview] = useState<ModifyPreviewResponse | null>(null);
  const [modifyPreviewSig, setModifyPreviewSig] = useState<string | null>(null);
  const [previewingModify, setPreviewingModify] = useState(false);
  const [applyingModify, setApplyingModify] = useState(false);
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
    if (editingOrderId) {
      modifyRowRef.current?.scrollIntoView({ block: "nearest" });
    }
  }, [editingOrderId, modifyPreview]);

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

  function openModify(order: SandboxOrder) {
    setEditingOrderId(order.orderId);
    setSelectedOrderId(order.orderId);
    setEditPrice(order.price ?? "");
    setEditQty(String(order.qtyLots));
    setModifyPreview(null);
    setModifyPreviewSig(null);
    setNotice(null);
    setError(null);
  }

  function closeModify() {
    setEditingOrderId(null);
    setModifyPreview(null);
    setModifyPreviewSig(null);
  }

  async function runModifyPreview(order: SandboxOrder) {
    const draft = validateModifyDraft(order, editPrice, editQty);
    if (!draft.ok || draft.qtyLots === null) {
      setModifyPreview({
        ok: false,
        dryRun: true,
        modifySupported: true,
        issues: [{ code: "InvalidArgument", message: draft.error ?? "Проверьте параметры." }],
      });
      setModifyPreviewSig(null);
      return;
    }
    const orderKey = order.accountKey ?? activeKey;
    setPreviewingModify(true);
    setNotice(null);
    setError(null);
    try {
      const response = await fetch("/api/orders/modify/preview", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          orderId: order.orderId,
          accountKey: orderKey ?? undefined,
          ticker: order.ticker,
          venue: order.venue,
          side: order.side,
          qtyLots: draft.qtyLots,
          filledQtyLots: order.filledQtyLots,
          price: draft.price,
        }),
      });
      const body = (await response.json()) as ModifyPreviewResponse;
      if (!response.ok || isApiErrorBody(body)) {
        setModifyPreview(null);
        setModifyPreviewSig(null);
        setError(
          extractApiError(
            body,
            "Unavailable",
            `Не удалось проверить изменение заявки ${order.orderId}.`,
          ),
        );
      } else {
        setModifyPreview(body);
        setModifyPreviewSig(body.ok ? `${order.orderId}|${draft.price}|${draft.qtyLots}` : null);
      }
    } catch {
      setModifyPreview(null);
      setModifyPreviewSig(null);
      setError({
        isError: true,
        code: "Unavailable",
        message: "Локальный feed не отвечает на /api/orders/modify/preview.",
        retryable: true,
      });
    } finally {
      setPreviewingModify(false);
    }
  }

  async function applyModify(order: SandboxOrder) {
    const orderKey = order.accountKey ?? activeKey;
    const orderLive = orderLiveTrading(accountState.accounts, orderKey, liveTrading);
    const draft = validateModifyDraft(order, editPrice, editQty);
    const currentSig = draft.qtyLots !== null ? `${order.orderId}|${draft.price}|${draft.qtyLots}` : null;
    if (
      !orderLive ||
      applyingModify ||
      !draft.ok ||
      draft.qtyLots === null ||
      !modifyPreview?.ok ||
      modifyPreviewSig !== currentSig
    ) {
      return;
    }
    setApplyingModify(true);
    setNotice(null);
    setError(null);
    try {
      const response = await fetch("/api/orders/modify", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          orderId: order.orderId,
          accountKey: orderKey ?? undefined,
          previewAccountKey: modifyPreview.accountKey ?? orderKey ?? undefined,
          previewBrokerId: modifyPreview.brokerId ?? orderBroker(order),
          previewMode: modifyPreview.mode ?? "sandbox",
          ticker: order.ticker,
          venue: order.venue,
          side: order.side,
          qtyLots: draft.qtyLots,
          filledQtyLots: order.filledQtyLots,
          price: draft.price,
        }),
      });
      const body = (await response.json()) as {
        ok?: boolean;
        orderId?: string;
        issues?: Array<{ code: string; message: string }>;
      };
      if (response.ok && body.ok) {
        const newId = body.orderId ?? order.orderId;
        setNotice(
          newId !== order.orderId
            ? `Заявка ${order.orderId} заменена на ${newId} (${draft.qtyLots} лот. по ${draft.price}).`
            : `Заявка ${order.orderId} изменена (${draft.qtyLots} лот. по ${draft.price}).`,
        );
        closeModify();
        await loadOrders(true);
      } else if (response.ok && body.issues && body.issues.length > 0) {
        setModifyPreview({ ok: false, issues: body.issues });
        setModifyPreviewSig(null);
      } else {
        setError(
          extractApiError(
            body,
            "Unavailable",
            `Заявка ${order.orderId} не изменена.`,
          ),
        );
      }
    } catch {
      setError({
        isError: true,
        code: "Unavailable",
        message: `Не удалось отправить изменение заявки ${order.orderId}.`,
        retryable: true,
      });
    } finally {
      setApplyingModify(false);
    }
  }

  async function cancelOrder(orderId: string) {
    const orderObj = orders.find((o) => o.orderId === orderId);
    const orderKey = orderObj?.accountKey ?? activeKey;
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
          ticker: orderObj?.ticker ?? undefined,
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
    <div
      className="flex min-h-0 flex-1 flex-col"
      tabIndex={-1}
      onKeyDown={(event) => {
        if (event.key === "F2" && selectedOrder && editingOrderId !== selectedOrder.orderId) {
          const reason = modifyUnavailableReason(selectedOrder, orderBroker(selectedOrder));
          if (!reason) {
            event.preventDefault();
            openModify(selectedOrder);
          }
        }
      }}
    >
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
                const isEditing = editingOrderId === order.orderId;
                const orderLive = orderLiveTrading(
                  accountState.accounts,
                  order.accountKey ?? activeKey,
                  liveTrading,
                );
                const badge = statusMeta(order.status);
                const isSelected = selectedOrderId === order.orderId;
                const brokerId = orderBroker(order);
                const modifyReason = modifyUnavailableReason(order, brokerId);
                const draft = isEditing ? validateModifyDraft(order, editPrice, editQty) : null;
                const currentSig =
                  isEditing && draft?.qtyLots !== null && draft?.qtyLots !== undefined
                    ? `${order.orderId}|${draft.price}|${draft.qtyLots}`
                    : null;
                const canApply =
                  isEditing &&
                  orderLive &&
                  !applyingModify &&
                  Boolean(draft?.ok) &&
                  Boolean(modifyPreview?.ok) &&
                  modifyPreviewSig === currentSig;
                return (
                  <Fragment key={order.orderId}>
                  <tr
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
                      {(orderBroker(order) === "ccxt" || order.testnet) && (
                        <span
                          data-testid="blotter-testnet-badge"
                          className="ml-1 inline-block whitespace-nowrap rounded-sm border border-[var(--color-accent)]/60 bg-[var(--color-accent)]/10 px-1 text-[10px] font-semibold text-[var(--color-accent)]"
                        >
                          ТЕСТОВАЯ СЕТЬ
                        </span>
                      )}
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
                      {order.filledQty ?? order.filledQtyLots}/{order.qty ?? order.qtyLots}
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
                        <div className="inline-flex items-center gap-1">
                          <button
                            type="button"
                            data-testid="modify-order-btn"
                            disabled={Boolean(modifyReason) || isCancelling}
                            title={
                              modifyReason ??
                              (orderLive
                                ? "Изменить цену и/или количество лотов (F2)"
                                : "Доступна только проверка (live выключен для счёта этой заявки).")
                            }
                            onClick={() => (isEditing ? closeModify() : openModify(order))}
                            className="rounded-sm border border-[var(--color-accent)]/50 px-2 py-0.5 font-sans text-[11px] text-[var(--color-accent)] hover:bg-[var(--color-accent)]/15 disabled:cursor-not-allowed disabled:border-[var(--color-line)] disabled:text-[var(--color-muted)] disabled:opacity-50"
                          >
                            {isEditing ? "Скрыть" : "Изменить"}
                          </button>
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
                        </div>
                      ) : (
                        <span className="text-[var(--color-muted)]">—</span>
                      )}
                    </td>
                  </tr>
                  {isEditing && (
                    <tr
                      ref={modifyRowRef}
                      data-testid="modify-order-row"
                      className="border-b border-[var(--color-accent)]/40 bg-[var(--color-bg)]/90"
                      onClick={(event) => event.stopPropagation()}
                      onKeyDown={(event) => {
                        const action = matchModifyEditorHotkey(event);
                        if (!action) return;
                        event.preventDefault();
                        if (action === "close") closeModify();
                        if (action === "preview") void runModifyPreview(order);
                        if (action === "apply" && canApply) void applyModify(order);
                      }}
                    >
                      <td colSpan={10} className="px-3 py-2 font-sans text-[11px]">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="font-mono text-[10px] uppercase tracking-wider text-[var(--color-accent)]">
                            Изменить {order.ticker} ({order.orderId.slice(0, 10)})
                          </span>
                          <label className="inline-flex items-center gap-1 text-[var(--color-muted)]">
                            Цена
                            <input
                              type="text"
                              inputMode="decimal"
                              aria-label="Новая цена"
                              data-testid="modify-price-input"
                              value={editPrice}
                              onChange={(event) => {
                                setEditPrice(event.target.value);
                                setModifyPreviewSig(null);
                              }}
                              className="w-24 rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] px-2 py-0.5 font-mono text-[11px] text-[var(--color-text)] focus:border-[var(--color-accent)] focus:outline-none"
                            />
                          </label>
                          <label className="inline-flex items-center gap-1 text-[var(--color-muted)]">
                            Лоты
                            <input
                              type="number"
                              min={Math.max(1, order.filledQtyLots)}
                              step={1}
                              aria-label="Новое количество лотов"
                              data-testid="modify-qty-input"
                              value={editQty}
                              onChange={(event) => {
                                setEditQty(event.target.value);
                                setModifyPreviewSig(null);
                              }}
                              className="w-20 rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] px-2 py-0.5 font-mono text-[11px] text-[var(--color-text)] focus:border-[var(--color-accent)] focus:outline-none"
                            />
                          </label>
                          {order.filledQtyLots > 0 && (
                            <span className="font-mono text-[10px] text-[var(--color-muted)]">
                              Исполнено: {order.filledQtyLots} из {order.qtyLots} (минимум {order.filledQtyLots})
                            </span>
                          )}
                          <button
                            type="button"
                            data-testid="modify-preview-btn"
                            disabled={previewingModify || applyingModify}
                            onClick={() => void runModifyPreview(order)}
                            className="rounded-sm border border-[var(--color-line)] bg-[var(--color-panel-2)] px-2.5 py-0.5 text-[11px] text-[var(--color-text)] hover:border-[var(--color-accent)] disabled:opacity-50"
                          >
                            {previewingModify ? "Проверяю…" : "Проверить"}
                          </button>
                          <button
                            type="button"
                            data-testid="modify-apply-btn"
                            disabled={!canApply}
                            title={
                              !orderLive
                                ? "Применение недоступно: live выключен для счёта этой заявки."
                                : !modifyPreview?.ok || modifyPreviewSig !== currentSig
                                  ? "Сначала нажмите «Проверить» для новых параметров."
                                  : "Применить изменение заявки (Ctrl/⌘+Enter)"
                            }
                            onClick={() => void applyModify(order)}
                            className="rounded-sm border border-[var(--color-bid)]/60 bg-[var(--color-bid)]/15 px-2.5 py-0.5 text-[11px] font-medium text-[var(--color-bid)] hover:bg-[var(--color-bid)]/25 disabled:cursor-not-allowed disabled:border-[var(--color-line)] disabled:bg-transparent disabled:text-[var(--color-muted)] disabled:opacity-50"
                          >
                            {applyingModify ? "Применяю…" : "Применить"}
                          </button>
                          <button
                            type="button"
                            data-testid="modify-cancel-btn"
                            onClick={closeModify}
                            className="rounded-sm border border-[var(--color-line)] px-2 py-0.5 text-[11px] text-[var(--color-muted)] hover:text-[var(--color-text)]"
                          >
                            Отмена
                          </button>
                        </div>
                        {modifyPreview && (
                          <div
                            data-testid="modify-preview-result"
                            className="mt-1.5 flex flex-wrap items-center gap-2 font-mono text-[10px]"
                          >
                            {modifyPreview.ok ? (
                              <span className="text-[var(--color-bid)]">
                                Проверка OK
                                {modifyPreview.notional
                                  ? ` · сумма ${modifyPreview.notional} ${modifyPreview.currency ?? ""}`
                                  : ""}
                                {modifyPreview.priceStep
                                  ? ` · шаг ${modifyPreview.priceStep}`
                                  : ""}
                                {modifyPreview.lot ? ` · лот ${modifyPreview.lot}` : ""}
                                {!orderLive ? " · live выключен (только проверка)" : ""}
                              </span>
                            ) : (
                              <span className="text-[var(--color-ask)]">
                                {(modifyPreview.issues ?? [])
                                  .map((issue) => issue.message)
                                  .join(" ") || "Проверка не пройдена."}
                              </span>
                            )}
                          </div>
                        )}
                      </td>
                    </tr>
                  )}
                  </Fragment>
                );
              })}
            </tbody>
          </table>
        )}
      </div>
    </div>
  );
}
