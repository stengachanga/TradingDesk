import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  TICKET_HOTKEYS,
  formatHotkeyKeys,
  isOsReservedShortcut,
  matchTicketHotkey,
  pickLastCancellableOrder,
  type KeyEventLike,
} from "./hotkeys.ts";

function key(
  partial: Partial<KeyEventLike> & Pick<KeyEventLike, "key">,
): KeyEventLike {
  return {
    ctrlKey: false,
    metaKey: false,
    altKey: false,
    shiftKey: false,
    repeat: false,
    ...partial,
  };
}

describe("ticket hotkey table", () => {
  it("lists preview, place and cancelLast with visible chords", () => {
    assert.deepEqual(
      TICKET_HOTKEYS.map((row) => row.action),
      ["preview", "place", "cancelLast"],
    );
    for (const row of TICKET_HOTKEYS) {
      assert.ok(row.keys.length > 0);
      assert.match(row.label, /[А-Яа-яЁё]/);
      assert.match(row.description, /[А-Яа-яЁё]/);
    }
    assert.equal(formatHotkeyKeys("Ctrl+Enter"), "Ctrl/⌘+Enter");
  });
});

describe("matchTicketHotkey", () => {
  it("maps Enter to preview and Ctrl/Cmd+Enter to place", () => {
    assert.equal(matchTicketHotkey(key({ key: "Enter" })), "preview");
    assert.equal(matchTicketHotkey(key({ key: "Enter", ctrlKey: true })), "place");
    assert.equal(matchTicketHotkey(key({ key: "Enter", metaKey: true })), "place");
  });

  it("maps Ctrl+Shift+Backspace (or Delete) to cancelLast", () => {
    assert.equal(
      matchTicketHotkey(key({ key: "Backspace", ctrlKey: true, shiftKey: true })),
      "cancelLast",
    );
    assert.equal(
      matchTicketHotkey(key({ key: "Delete", metaKey: true, shiftKey: true })),
      "cancelLast",
    );
  });

  it("ignores key repeat so holding a chord cannot double-submit", () => {
    assert.equal(matchTicketHotkey(key({ key: "Enter", repeat: true })), null);
    assert.equal(
      matchTicketHotkey(key({ key: "Enter", ctrlKey: true, repeat: true })),
      null,
    );
  });

  it("does not steal OS or browser chords", () => {
    const reserved: KeyEventLike[] = [
      key({ key: "c", ctrlKey: true }),
      key({ key: "v", metaKey: true }),
      key({ key: "x", ctrlKey: true }),
      key({ key: "a", ctrlKey: true }),
      key({ key: "z", ctrlKey: true }),
      key({ key: "z", ctrlKey: true, shiftKey: true }),
      key({ key: "s", ctrlKey: true }),
      key({ key: "r", ctrlKey: true }),
      key({ key: "t", ctrlKey: true }),
      key({ key: "w", metaKey: true }),
      key({ key: "q", metaKey: true }),
      key({ key: "l", ctrlKey: true }),
      key({ key: "p", ctrlKey: true }),
      key({ key: "n", ctrlKey: true }),
      key({ key: "Tab", altKey: true }),
      key({ key: "Tab", ctrlKey: true }),
      key({ key: "F4", altKey: true }),
      key({ key: "F5" }),
      key({ key: "F12" }),
    ];
    for (const event of reserved) {
      assert.equal(isOsReservedShortcut(event), true, JSON.stringify(event));
      assert.equal(matchTicketHotkey(event), null, JSON.stringify(event));
    }
  });

  it("does not treat Alt+Enter as place or preview", () => {
    assert.equal(matchTicketHotkey(key({ key: "Enter", altKey: true })), null);
    assert.equal(
      matchTicketHotkey(key({ key: "Enter", ctrlKey: true, altKey: true })),
      null,
    );
  });
});

describe("pickLastCancellableOrder", () => {
  const older = {
    orderId: "a",
    cancellable: true,
    createdAt: "2026-12-29T00:00:00.000Z",
  };
  const newer = {
    orderId: "b",
    cancellable: true,
    createdAt: "2026-12-29T01:00:00.000Z",
  };
  const filled = {
    orderId: "c",
    cancellable: false,
    createdAt: "2026-12-29T02:00:00.000Z",
  };

  it("returns null when nothing is cancellable", () => {
    assert.equal(pickLastCancellableOrder([]), null);
    assert.equal(pickLastCancellableOrder([filled]), null);
  });

  it("prefers the last placed id when that order is still cancellable", () => {
    assert.equal(pickLastCancellableOrder([older, newer, filled], "a")?.orderId, "a");
  });

  it("falls back to the newest cancellable order", () => {
    assert.equal(pickLastCancellableOrder([older, newer, filled])?.orderId, "b");
    assert.equal(
      pickLastCancellableOrder([older, newer, filled], "missing")?.orderId,
      "b",
    );
  });
});
