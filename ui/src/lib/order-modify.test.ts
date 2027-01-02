import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  brokerSupportsModify,
  matchModifyEditorHotkey,
  modifyUnavailableReason,
  validateModifyDraft,
  type ModifiableOrderLike,
} from "./order-modify.ts";

const sampleOrder: ModifiableOrderLike = {
  orderId: "ORD-101",
  orderType: "limit",
  status: "partiallyFilled",
  cancellable: true,
  qtyLots: 5,
  filledQtyLots: 2,
  price: "100.00",
};

describe("order-modify helpers", () => {
  it("identifies native modify support per broker", () => {
    assert.equal(brokerSupportsModify("tinvest"), true);
    assert.equal(brokerSupportsModify("alor"), true);
    assert.equal(brokerSupportsModify("transaq"), true);
    assert.equal(brokerSupportsModify("finam"), false);
    assert.equal(brokerSupportsModify("quik"), false);
  });

  it("explains why non-modifiable orders cannot be edited", () => {
    assert.equal(modifyUnavailableReason(sampleOrder, "tinvest"), null);
    assert.equal(modifyUnavailableReason(sampleOrder, "alor"), null);
    assert.match(modifyUnavailableReason(sampleOrder, "finam") ?? "", /Финам Trade API v1/);
    assert.match(modifyUnavailableReason(sampleOrder, "ccxt") ?? "", /ccxt не поддерживается/);
    assert.match(
      modifyUnavailableReason({ ...sampleOrder, orderType: "market" }, "alor") ?? "",
      /лимитных/,
    );
    assert.match(
      modifyUnavailableReason({ ...sampleOrder, cancellable: false }, "tinvest") ?? "",
      /закрыта/,
    );
  });

  it("validates price, qty, partial-fill lower bound, and change detection", () => {
    const unchanged = validateModifyDraft(sampleOrder, "100.00", "5");
    assert.equal(unchanged.ok, false);
    assert.equal(unchanged.changed, false);

    const belowFilled = validateModifyDraft(sampleOrder, "101.00", "1");
    assert.equal(belowFilled.ok, false);
    assert.match(belowFilled.error ?? "", /меньше уже исполненного/);

    const badPrice = validateModifyDraft(sampleOrder, "-5", "3");
    assert.equal(badPrice.ok, false);

    const validPriceAndQty = validateModifyDraft(sampleOrder, "101.50", "3");
    assert.equal(validPriceAndQty.ok, true);
    assert.equal(validPriceAndQty.qtyLots, 3);
    assert.equal(validPriceAndQty.price, "101.50");

    const validEqualToFilled = validateModifyDraft(sampleOrder, "101.50", "2");
    assert.equal(validEqualToFilled.ok, true);
  });

  it("matches inline editor hotkeys safely", () => {
    const base = { ctrlKey: false, metaKey: false, altKey: false, shiftKey: false };
    assert.equal(matchModifyEditorHotkey({ ...base, key: "Enter" }), "preview");
    assert.equal(matchModifyEditorHotkey({ ...base, ctrlKey: true, key: "Enter" }), "apply");
    assert.equal(matchModifyEditorHotkey({ ...base, metaKey: true, key: "Enter" }), "apply");
    assert.equal(matchModifyEditorHotkey({ ...base, key: "Escape" }), "close");
    assert.equal(matchModifyEditorHotkey({ ...base, key: "Enter", repeat: true }), null);
    assert.equal(matchModifyEditorHotkey({ ...base, ctrlKey: true, key: "c" }), null);
  });
});
