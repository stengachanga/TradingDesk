/**
 * Ticket hotkeys (P2-3, W-hotkeys). Pure matchers so they can be unit-tested
 * with `node --test` and reused by OrderTicket + HotkeySheet.
 *
 * Bindings fire only while focus is inside the ticket. They never claim OS /
 * browser chords (copy/paste, tab switching, reload, quit). Scalper DOM
 * hotkeys live in `scalper.ts` and fire only while the ladder is focused.
 */

export type TicketHotkeyAction = "preview" | "place" | "cancelLast";

export type KeyEventLike = {
  key: string;
  ctrlKey: boolean;
  metaKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  repeat?: boolean;
};

export type TicketHotkey = {
  action: TicketHotkeyAction;
  /** Display chord, Russian UI. */
  keys: string;
  label: string;
  description: string;
};

export const TICKET_HOTKEYS: readonly TicketHotkey[] = [
  {
    action: "preview",
    keys: "Enter",
    label: "Проверить",
    description:
      "Локальный preview лимита (лот, шаг цены, сумма). Заявку не отправляет.",
  },
  {
    action: "place",
    keys: "Ctrl+Enter",
    label: "Выставить",
    description:
      "Подтвердить place только после успешного preview и при включённом live. Без live и без проверки не срабатывает.",
  },
  {
    action: "cancelLast",
    keys: "Ctrl+Shift+Backspace",
    label: "Снять последнюю",
    description:
      "Снять последнюю снимаемую заявку текущего счёта. Нужен тот же live opt-in, что у кнопки «Отменить».",
  },
];

/** Single-letter Ctrl/Cmd chords that belong to the OS or the browser. */
const RESERVED_MOD_LETTERS = new Set([
  "a", // select all
  "c", // copy
  "d", // bookmark / duplicate
  "f", // find
  "g", // find next
  "h", // history / hide
  "l", // focus URL
  "n", // new window
  "o", // open
  "p", // print
  "q", // quit
  "r", // reload
  "s", // save
  "t", // new tab
  "v", // paste
  "w", // close tab
  "x", // cut
  "y", // redo
  "z", // undo
]);

export function hasPrimaryModifier(event: KeyEventLike): boolean {
  return event.ctrlKey || event.metaKey;
}

/**
 * True for chords the ticket must not preventDefault on, even when focused.
 * Alt+Tab, Ctrl+C/V, Cmd+Q, F5, Ctrl+Tab, etc.
 */
export function isOsReservedShortcut(event: KeyEventLike): boolean {
  const key = event.key;
  const letter = key.length === 1 ? key.toLowerCase() : key.toLowerCase();
  const mod = hasPrimaryModifier(event);

  if (key === "Tab" && event.altKey) return true;
  if (key === "F4" && event.altKey) return true;
  if (key === "F5" || key === "F11" || key === "F12") return true;
  if (key === "Tab" && mod) return true;

  if (!mod) return false;

  if (!event.shiftKey && !event.altKey && RESERVED_MOD_LETTERS.has(letter)) {
    return true;
  }
  // Redo / reopen tab / new private window — still OS/browser.
  if (event.shiftKey && !event.altKey && (letter === "z" || letter === "t" || letter === "n" || letter === "p")) {
    return true;
  }
  return false;
}

/**
 * Map a keydown to a ticket action, or null if the event is not ours.
 * Repeat is ignored so holding Enter/Ctrl+Enter cannot double-submit.
 */
export function matchTicketHotkey(event: KeyEventLike): TicketHotkeyAction | null {
  if (event.repeat) return null;
  if (event.altKey) return null;
  if (isOsReservedShortcut(event)) return null;

  const mod = hasPrimaryModifier(event);

  if (mod && event.shiftKey && (event.key === "Backspace" || event.key === "Delete")) {
    return "cancelLast";
  }
  if (mod && !event.shiftKey && event.key === "Enter") {
    return "place";
  }
  if (!mod && !event.shiftKey && event.key === "Enter") {
    return "preview";
  }
  return null;
}

export type CancellableOrder = {
  orderId: string;
  cancellable: boolean;
  createdAt?: string | null;
};

/** Last cancellable order: preferred id if still open, else newest by createdAt. */
export function pickLastCancellableOrder(
  orders: CancellableOrder[],
  preferredId?: string | null,
): CancellableOrder | null {
  const open = orders.filter((order) => order.cancellable && order.orderId);
  if (open.length === 0) return null;
  if (preferredId) {
    const preferred = open.find((order) => order.orderId === preferredId);
    if (preferred) return preferred;
  }
  return [...open].sort((a, b) => {
    const at = a.createdAt ?? "";
    const bt = b.createdAt ?? "";
    if (at !== bt) return bt.localeCompare(at);
    return b.orderId.localeCompare(a.orderId);
  })[0] ?? null;
}

export function formatHotkeyKeys(keys: string): string {
  return keys.replace("Ctrl+", "Ctrl/⌘+");
}
