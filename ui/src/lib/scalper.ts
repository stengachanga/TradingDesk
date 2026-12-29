/**
 * Scalper DOM actions (phase 3, after W-dom exists).
 * Qty click copies lots into the ticket. Cancel-all lists working orders
 * of the current account and never places a new order.
 */

import type { CancellableOrder } from "./hotkeys.ts";

export type ScalperHotkeyAction = "cancelAll";

export type ScalperHotkey = {
  action: ScalperHotkeyAction;
  keys: string;
  label: string;
  description: string;
};

export const SCALPER_HOTKEYS: readonly ScalperHotkey[] = [
  {
    action: "cancelAll",
    keys: "Ctrl+Alt+Backspace",
    label: "Снять все",
    description:
      "Снять все снимаемые заявки текущего счёта. Тот же live opt-in, что у кнопки «Отменить». Заявку не выставляет.",
  },
];

export type KeyEventLike = {
  key: string;
  ctrlKey: boolean;
  metaKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  repeat?: boolean;
};

/**
 * Map a keydown on the focused DOM ladder to a scalper action.
 * Ctrl+Shift+Backspace stays ticket cancel-last; this chord is distinct.
 */
export function matchScalperHotkey(event: KeyEventLike): ScalperHotkeyAction | null {
  if (event.repeat) return null;
  if (event.shiftKey) return null;
  const mod = event.ctrlKey || event.metaKey;
  if (mod && event.altKey && (event.key === "Backspace" || event.key === "Delete")) {
    return "cancelAll";
  }
  return null;
}

/** Lots copied from a book level. Rejects empty, zero, and non-numeric qty. */
export function parseLevelQtyLots(qty: string | null | undefined): string | null {
  if (qty == null) return null;
  const text = qty.trim();
  if (!/^\d+(\.\d+)?$/.test(text)) return null;
  const value = Number(text);
  if (!Number.isFinite(value) || value <= 0) return null;
  return text;
}

/** All cancellable orders of the current list, newest first. */
export function listCancellableOrders(orders: CancellableOrder[]): CancellableOrder[] {
  return orders
    .filter((order) => order.cancellable && order.orderId)
    .sort((a, b) => {
      const at = a.createdAt ?? "";
      const bt = b.createdAt ?? "";
      if (at !== bt) return bt.localeCompare(at);
      return b.orderId.localeCompare(a.orderId);
    });
}
