import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  SCALPER_HOTKEYS,
  listCancellableOrders,
  matchScalperHotkey,
  parseLevelQtyLots,
  type KeyEventLike,
} from "./scalper.ts";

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

describe("scalper hotkey table", () => {
  it("lists cancelAll with a visible chord", () => {
    assert.deepEqual(
      SCALPER_HOTKEYS.map((row) => row.action),
      ["cancelAll"],
    );
    assert.equal(SCALPER_HOTKEYS[0]?.keys, "Ctrl+Alt+Backspace");
    assert.match(SCALPER_HOTKEYS[0]?.label ?? "", /[А-Яа-яЁё]/);
  });
});

describe("matchScalperHotkey", () => {
  it("maps Ctrl/Cmd+Alt+Backspace or Delete to cancelAll", () => {
    assert.equal(
      matchScalperHotkey(key({ key: "Backspace", ctrlKey: true, altKey: true })),
      "cancelAll",
    );
    assert.equal(
      matchScalperHotkey(key({ key: "Delete", metaKey: true, altKey: true })),
      "cancelAll",
    );
  });

  it("does not steal ticket cancel-last or OS chords", () => {
    assert.equal(
      matchScalperHotkey(key({ key: "Backspace", ctrlKey: true, shiftKey: true })),
      null,
    );
    assert.equal(matchScalperHotkey(key({ key: "c", ctrlKey: true })), null);
    assert.equal(matchScalperHotkey(key({ key: "Backspace", altKey: true })), null);
    assert.equal(
      matchScalperHotkey(
        key({ key: "Backspace", ctrlKey: true, altKey: true, repeat: true }),
      ),
      null,
    );
  });
});

describe("parseLevelQtyLots", () => {
  it("accepts a positive lot qty from a book level", () => {
    assert.equal(parseLevelQtyLots("12"), "12");
    assert.equal(parseLevelQtyLots(" 3 "), "3");
  });

  it("rejects empty, zero, and non-numeric qty", () => {
    assert.equal(parseLevelQtyLots(""), null);
    assert.equal(parseLevelQtyLots("0"), null);
    assert.equal(parseLevelQtyLots("—"), null);
    assert.equal(parseLevelQtyLots(null), null);
  });
});

describe("listCancellableOrders", () => {
  it("returns only cancellable orders, newest first", () => {
    const rows = listCancellableOrders([
      { orderId: "a", cancellable: true, createdAt: "2026-12-29T00:00:00.000Z" },
      { orderId: "c", cancellable: false, createdAt: "2026-12-29T02:00:00.000Z" },
      { orderId: "b", cancellable: true, createdAt: "2026-12-29T01:00:00.000Z" },
    ]);
    assert.deepEqual(
      rows.map((row) => row.orderId),
      ["b", "a"],
    );
  });
});
