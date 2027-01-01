import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  buildClosePlacePayload,
  buildClosePreviewPayload,
  canSubmitCloseOrder,
  computeCloseLimitPrice,
  oppositeSide,
  positionLots,
  supportsMarketClose,
} from "./close-position.ts";

describe("W-portfolio close-position helpers (R-11)", () => {
  it("computes opposite side and whole lot counts", () => {
    assert.equal(oppositeSide("20"), "sell");
    assert.equal(oppositeSide("-5"), "buy");
    assert.equal(oppositeSide("0"), null);
    assert.equal(positionLots("20", 10), 2);
    assert.equal(positionLots("-3", 1), 3);
    assert.equal(positionLots("0", 10), 0);
  });

  it("allows market close only for Alor", () => {
    assert.equal(supportsMarketClose("alor"), true);
    assert.equal(supportsMarketClose("tinvest"), false);
    assert.equal(supportsMarketClose("finam"), false);
    assert.equal(supportsMarketClose("transaq"), false);
  });

  it("computes limit price from executing broker quote with configurable tick offset", () => {
    // Closing long (sell): uses bid 100.00, +2 ticks aggressive -> 99.80 (step 0.10)
    assert.equal(
      computeCloseLimitPrice({
        side: "sell",
        bid: "100.00",
        ask: "100.50",
        offsetTicks: 2,
        priceStep: "0.10",
      }),
      "99.80",
    );
    // Closing short (buy): uses ask 100.50, +1 tick aggressive -> 100.60 (step 0.10)
    assert.equal(
      computeCloseLimitPrice({
        side: "buy",
        bid: "100.00",
        ask: "100.50",
        offsetTicks: 1,
        priceStep: "0.10",
      }),
      "100.60",
    );
    // Falls back to position currentPrice when orderbook is empty
    assert.equal(
      computeCloseLimitPrice({
        side: "sell",
        fallbackPrice: "105.00",
        offsetTicks: 0,
        priceStep: "0.01",
      }),
      "105.00",
    );
  });

  it("enforces preview binding and liveTrading gate before submit", () => {
    const finamKey = "finam-1:finam:TRQD05:123";
    const alorKey = "alor-1:alor:MOEX:D12345";

    assert.equal(canSubmitCloseOrder(null, finamKey), false);
    assert.equal(
      canSubmitCloseOrder({ ok: true, liveTrading: false, accountKey: finamKey }, finamKey),
      false,
    );
    // Cross-broker preview mismatch must never enable submit
    assert.equal(
      canSubmitCloseOrder({ ok: true, liveTrading: true, accountKey: alorKey }, finamKey),
      false,
    );
    assert.equal(
      canSubmitCloseOrder({ ok: true, liveTrading: true, accountKey: finamKey }, finamKey),
      true,
    );

    const previewPayload = buildClosePreviewPayload({
      accountKey: finamKey,
      ticker: "DEMO",
      venue: "MOEX",
      side: "sell",
      qtyLots: 2,
      orderType: "limit",
      price: "100.00",
    });
    assert.equal(previewPayload.accountKey, finamKey);
    assert.equal(previewPayload.orderType, "limit");

    const placePayload = buildClosePlacePayload({
      preview: { ok: true, liveTrading: true, accountKey: finamKey, brokerId: "finam", mode: "sandbox" },
      accountKey: finamKey,
      brokerId: "finam",
      ticker: "DEMO",
      venue: "MOEX",
      side: "sell",
      qtyLots: 2,
      orderType: "limit",
      price: "100.00",
    });
    assert.equal(placePayload.previewAccountKey, finamKey);
    assert.equal(placePayload.previewBrokerId, "finam");
  });
});
