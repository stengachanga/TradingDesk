import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  buildTradesQueryUrl,
  formatCurrencyMap,
  formatTradeSource,
  formatTradeTime,
  pnlTone,
  tradeSideLabel,
} from "./trade-journal.ts";

describe("W-trade-journal helpers (R-11)", () => {
  it("builds /api/trades query URLs for all-accounts and filtered scopes", () => {
    assert.equal(
      buildTradesQueryUrl({ accountKey: "all", instrument: "", from: "", to: "", side: "" }),
      "/api/trades",
    );
    assert.equal(
      buildTradesQueryUrl(
        {
          accountKey: "finam-1:finam:A12345",
          instrument: "DEMO",
          from: "2027-01-01",
          to: "2027-01-02",
          side: "sell",
        },
        true,
      ),
      "/api/trades?accountKey=finam-1%3Afinam%3AA12345&instrument=DEMO&from=2027-01-01&to=2027-01-02&side=sell&sync=true",
    );
  });

  it("formats side, source tags, UTC timestamps and currency summaries", () => {
    assert.equal(tradeSideLabel("buy"), "Покупка");
    assert.equal(tradeSideLabel("sell"), "Продажа");
    assert.equal(formatTradeSource("finam:trades"), "Финам (сделки)");
    assert.equal(formatTradeSource("tinvest:operations"), "T-Invest (операции)");
    assert.equal(formatTradeSource("orders:snapshot"), "Снимок заявок");
    assert.equal(formatTradeTime("2027-01-01T10:30:00Z"), "2027-01-01 10:30:00Z");
    assert.equal(formatCurrencyMap({ RUB: "49.40", USD: "-12.00" }, true), "+49.40 RUB · -12.00 USD");
    assert.equal(formatCurrencyMap({}, true), "—");
    assert.equal(pnlTone("49.40"), "positive");
    assert.equal(pnlTone("-3.20"), "negative");
    assert.equal(pnlTone("0.00"), "neutral");
    assert.equal(pnlTone(null), "neutral");
  });
});
