import { hasPrimaryModifier, isOsReservedShortcut, type KeyEventLike } from "./hotkeys";

export type ModifiableOrderLike = {
  orderId: string;
  orderType: string;
  status: string;
  cancellable: boolean;
  qtyLots: number;
  filledQtyLots: number;
  price?: string | null;
};

export type ModifyPreviewIssue = {
  code: string;
  message: string;
};

export type ModifyPreviewResponse = {
  ok: boolean;
  dryRun?: boolean;
  modifySupported?: boolean;
  orderId?: string;
  notional?: string | null;
  issues?: ModifyPreviewIssue[];
  lot?: number;
  priceStep?: string;
  currency?: string;
  accountKey?: string;
  brokerId?: string;
  mode?: string;
  liveTrading?: boolean;
};

export type ModifyEditorHotkeyAction = "preview" | "apply" | "close";

export const BLOTTER_MODIFY_HOTKEYS = [
  {
    action: "modifySelected",
    keys: "F2",
    label: "Изменить выбранную",
    description:
      "Открыть инлайн-редактирование цены и лотов для выбранной активной лимитной заявки в блоттере.",
  },
  {
    action: "modifyApply",
    keys: "Ctrl+Enter",
    label: "Применить изменение",
    description:
      "В строке изменения заявки: подтвердить замену только после успешной «Проверить» и при включённом live.",
  },
] as const;

/** Brokers with a native order modification / replace endpoint. */
export function brokerSupportsModify(brokerId: string): boolean {
  return brokerId === "tinvest" || brokerId === "alor" || brokerId === "transaq";
}

/**
 * Human-readable Russian reason why an order cannot be modified, or null when
 * inline editing can be opened (note: preview works even when live is OFF,
 * while «Применить» stays locked until live is ON).
 */
export function modifyUnavailableReason(
  order: ModifiableOrderLike,
  brokerId: string,
): string | null {
  if (!order.cancellable) {
    return "Заявка уже закрыта и не может быть изменена.";
  }
  if (order.orderType !== "limit") {
    return "Изменение поддерживается только для лимитных заявок.";
  }
  if (!brokerSupportsModify(brokerId)) {
    if (brokerId === "finam") {
      return "Финам Trade API v1 не поддерживает нативное изменение заявки — снимите и выставьте новую.";
    }
    if (brokerId === "ccxt") {
      return "Изменение заявок для счёта ccxt не поддерживается — снимите и выставьте новую в тестовой сети.";
    }
    return "Этот брокер не поддерживает нативное изменение заявки.";
  }
  return null;
}

export type DraftValidation = {
  ok: boolean;
  qtyLots: number | null;
  price: string;
  changed: boolean;
  error: string | null;
};

export function validateModifyDraft(
  order: ModifiableOrderLike,
  rawPrice: string,
  rawQty: string,
): DraftValidation {
  const price = rawPrice.trim().replace(",", ".");
  const qtyText = rawQty.trim();
  const qty = /^\d+$/.test(qtyText) ? Number.parseInt(qtyText, 10) : Number.NaN;
  const priceNum = /^\d+(\.\d+)?$/.test(price) ? Number.parseFloat(price) : Number.NaN;

  if (!Number.isFinite(priceNum) || priceNum <= 0) {
    return {
      ok: false,
      qtyLots: Number.isFinite(qty) ? qty : null,
      price,
      changed: false,
      error: "Укажите положительную цену (десятичное число).",
    };
  }
  if (!Number.isInteger(qty) || qty <= 0) {
    return {
      ok: false,
      qtyLots: null,
      price,
      changed: false,
      error: "Количество лотов должно быть целым числом больше нуля.",
    };
  }
  const filled = Math.max(0, order.filledQtyLots || 0);
  if (qty < filled) {
    return {
      ok: false,
      qtyLots: qty,
      price,
      changed: true,
      error: `Новое количество лотов (${qty}) меньше уже исполненного (${filled}).`,
    };
  }
  const origPrice = (order.price ?? "").trim();
  const origPriceNum = origPrice ? Number.parseFloat(origPrice) : Number.NaN;
  const priceChanged =
    !Number.isFinite(origPriceNum) || Math.abs(origPriceNum - priceNum) > 1e-12;
  const qtyChanged = qty !== order.qtyLots;
  const changed = priceChanged || qtyChanged;
  if (!changed) {
    return {
      ok: false,
      qtyLots: qty,
      price,
      changed: false,
      error: "Измените цену или количество лотов перед проверкой.",
    };
  }
  return {
    ok: true,
    qtyLots: qty,
    price,
    changed: true,
    error: null,
  };
}

export function matchModifyEditorHotkey(
  event: KeyEventLike,
): ModifyEditorHotkeyAction | null {
  if (event.repeat || event.altKey) return null;
  if (isOsReservedShortcut(event)) return null;
  const mod = hasPrimaryModifier(event);
  if (!mod && !event.shiftKey && event.key === "Escape") return "close";
  if (mod && !event.shiftKey && event.key === "Enter") return "apply";
  if (!mod && !event.shiftKey && event.key === "Enter") return "preview";
  return null;
}
