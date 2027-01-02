import assert from "node:assert/strict";
import { test } from "node:test";
import { CCXT_NO_SANDBOX_MESSAGE, isCcxtSandboxUnavailable } from "./ccxt-sandbox.ts";

test("ccxt ticket is disabled only when the exchange has no sandbox", () => {
  assert.equal(
    CCXT_NO_SANDBOX_MESSAGE,
    "Тестовая сеть у этой биржи недоступна — только рыночные данные и dry-run",
  );
  assert.equal(isCcxtSandboxUnavailable({ brokerId: "ccxt", sandboxTrading: false }), true);
  assert.equal(isCcxtSandboxUnavailable({ brokerId: "ccxt", sandboxTrading: true }), false);
  assert.equal(isCcxtSandboxUnavailable({ brokerId: "ccxt", sandboxTrading: null }, false), true);
  assert.equal(isCcxtSandboxUnavailable({ brokerId: "ccxt", sandboxTrading: null }), false);
  assert.equal(isCcxtSandboxUnavailable({ brokerId: "tinvest" }), false);
  assert.equal(isCcxtSandboxUnavailable(null), false);
});
