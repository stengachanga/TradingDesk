import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { formatTapeTime, MAX_TAPE_ROWS, parseTapePrint, pushTapeRow, type TapePrint } from "./tape.ts";

describe("W-tape helpers (R-5)", () => {
  it("parses valid trade print with default venue and side", () => {
    const row = parseTapePrint({ ticker: "DEMO", price: "100.50", qty: "5" });
    assert.deepEqual(row, {
      ticker: "DEMO",
      venue: "MOEX",
      price: "100.50",
      qty: "5",
      side: "buy",
      at: null,
    });
  });

  it("preserves explicit venue, side and timestamp", () => {
    const row = parseTapePrint({
      ticker: "DEMO",
      venue: "SPBX",
      price: "100.00",
      qty: "2",
      side: "sell",
      at: "2027-01-01T10:15:30Z",
    });
    assert.equal(row?.venue, "SPBX");
    assert.equal(row?.side, "sell");
    assert.equal(row?.at, "2027-01-01T10:15:30Z");
  });

  it("rejects malformed or incomplete payloads", () => {
    assert.equal(parseTapePrint(null), null);
    assert.equal(parseTapePrint("bad"), null);
    assert.equal(parseTapePrint({ ticker: "DEMO", price: 100, qty: "1" }), null);
    assert.equal(parseTapePrint({ ticker: "DEMO", qty: "1" }), null);
  });

  it("prepends newest print and caps rows at MAX_TAPE_ROWS", () => {
    let rows: TapePrint[] = Array.from({ length: MAX_TAPE_ROWS }, (_, i) => ({
      ticker: "DEMO",
      venue: "MOEX",
      price: "100.00",
      qty: String(i),
      side: "buy",
      at: null,
    }));
    const newest = { ticker: "DEMO", venue: "MOEX", price: "101.00", qty: "99", side: "sell", at: null };
    rows = pushTapeRow(rows, newest);
    assert.equal(rows.length, MAX_TAPE_ROWS);
    assert.equal(rows[0].price, "101.00");
    assert.equal(rows[rows.length - 1].qty, String(MAX_TAPE_ROWS - 2));
  });

  it("formats missing, invalid and valid timestamps", () => {
    assert.equal(formatTapeTime(null), "—");
    assert.equal(formatTapeTime(undefined), "—");
    assert.equal(formatTapeTime("not-a-date"), "not-a-date");
    assert.match(formatTapeTime("2027-01-01T10:15:30Z"), /^[0-9]{2}:[0-9]{2}:[0-9]{2}$/);
  });
});
