import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { ccxtVenueMismatch, createLatestRequest } from "./latest-request.ts";

describe("latest market-data request", () => {
  it("aborts the previous request and applies only the latest one", async () => {
    const sequence = createLatestRequest();
    const applied: string[] = [];
    let releaseOld!: () => void;
    const oldGate = new Promise<void>((resolve) => { releaseOld = resolve; });

    const old = sequence.begin();
    const oldDone = (async () => {
      await oldGate; // a transport may still resolve after being aborted
      if (old.isCurrent()) applied.push("SBER");
    })();

    const latest = sequence.begin();
    assert.equal(old.signal.aborted, true);
    assert.equal(old.isCurrent(), false);
    assert.equal(latest.isCurrent(), true);
    if (latest.isCurrent()) applied.push("BTC/USDT");
    releaseOld();
    await oldDone;
    assert.deepEqual(applied, ["BTC/USDT"]);
  });

  it("invalidates a request on cleanup or clear", () => {
    const sequence = createLatestRequest();
    const request = sequence.begin();
    sequence.cancel();
    assert.equal(request.signal.aborted, true);
    assert.equal(request.isCurrent(), false);
    assert.equal(sequence.begin().isCurrent(), true);
  });

  it("detects instruments that do not belong to the active ccxt exchange", () => {
    const error = ccxtVenueMismatch("ccxt-kr:ccxt:KRAKEN", "SBER", "MOEX");
    assert.equal(error?.code, "NotFound");
    assert.equal(error?.retryable, false);
    assert.match(error?.message ?? "", /KRAKEN/);
    assert.equal(ccxtVenueMismatch("ccxt-kr:ccxt:KRAKEN", "BTC/USDT", "BINANCE")?.code, "NotFound");
    assert.equal(ccxtVenueMismatch("ccxt-kr:ccxt:KRAKEN", "BTC/USDT", "kraken"), null);
    assert.equal(ccxtVenueMismatch("ccxt-kr:ccxt:KRAKEN", "BTC/USDT", ""), null);
    assert.equal(ccxtVenueMismatch("tinvest-sandbox-default:tinvest:mock", "SBER", "MOEX"), null);
    assert.equal(ccxtVenueMismatch(null, "SBER", "MOEX"), null);
  });
});
