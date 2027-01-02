import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  formatBrokerStatus,
  formatKillSummary,
  formatRobotEventDetail,
  formatRobotEventKind,
  validateFinamDemoConfirm,
} from "./widget-helpers.ts";
import { buildConnectionRequest, transaqAccountKey } from "./accounts.ts";

describe("W-broker helpers (R-5)", () => {
  it("labels available and unavailable adapters with reason", () => {
    assert.equal(formatBrokerStatus({ available: true, reason: null }), "доступен");
    assert.equal(
      formatBrokerStatus({ available: false, reason: "недоступен на этой ОС" }),
      "недоступен на этой ОС",
    );
    assert.equal(formatBrokerStatus({ available: false }), "недоступен");
    assert.equal(
      formatBrokerStatus({ available: false, reason: "нет DLL" }),
      "нет DLL",
    );
  });
});

describe("W-kill helpers (R-5)", () => {
  it("reports stopped count and notes dry-run cancels when live is off", () => {
    assert.equal(
      formatKillSummary([{ status: "stopped", dryRun: false }]),
      "Остановлено роботов: 1.",
    );
    assert.equal(
      formatKillSummary([
        { status: "stopped", dryRun: true },
        { status: "stopped", dryRun: false },
      ]),
      "Остановлено роботов: 2. Снятие заявок без live не ушло к брокеру.",
    );
    assert.equal(formatKillSummary([]), "Остановлено роботов: 0.");
  });
});

describe("W-robot-log helpers (R-5)", () => {
  it("maps known event kinds to Russian and preserves unknown kinds", () => {
    assert.equal(formatRobotEventKind("start"), "старт");
    assert.equal(formatRobotEventKind("reject"), "отказ");
    assert.equal(formatRobotEventKind("stop"), "остановка");
    assert.equal(formatRobotEventKind("custom"), "custom");
  });

  it("formats structured robot event details without leaking raw fields", () => {
    const detail = formatRobotEventDetail({
      robotId: "sidecar",
      kind: "reject",
      message: "Лимит",
      method: "place",
      code: "DryRunRequired",
      ticker: "DEMO",
      qtyLots: 2,
      dryRun: true,
      reason: "maxLoss",
    });
    assert.equal(detail, "place · DryRunRequired · DEMO · 2 лот. · dry-run · maxLoss");
  });
});

describe("W-connections form helpers (R-5)", () => {
  it("builds TRANSAQ connection payload with login, host:port and dllPath", () => {
    const body = buildConnectionRequest({
      connectionId: "tx-win",
      brokerId: "transaq",
      label: "TRANSAQ",
      token: "pw-placeholder",
      clientId: "trader1",
      hostPort: "127.0.0.1:3900",
      dllPath: "C:\\TXmlConnector.dll",
    });
    assert.equal(body.brokerId, "transaq");
    assert.equal(body.clientId, "trader1");
    assert.equal(body.endpoint, "127.0.0.1:3900");
    assert.equal(body.dllPath, "C:\\TXmlConnector.dll");
    assert.equal(transaqAccountKey("tx-win:transaq:CL01"), "tx-win:transaq:CL01");
    assert.equal(transaqAccountKey("ccxt-bin:ccxt:BINANCE"), "ccxt-bin:ccxt:BINANCE");
    assert.equal(transaqAccountKey("finam-1:finam:TRQD01"), null);
  });

  it("validates Finam demo account confirmation against known accounts of that connection", () => {
    const accounts = [
      { connectionId: "finam-1", accountId: "TRQD01" },
      { connectionId: "finam-2", accountId: "TRQD02" },
    ];
    assert.deepEqual(validateFinamDemoConfirm("finam-1", " TRQD01 ", accounts), {
      ok: true,
      accountId: "TRQD01",
    });
    const wrong = validateFinamDemoConfirm("finam-1", "TRQD02", accounts);
    assert.equal(wrong.ok, false);
    const empty = validateFinamDemoConfirm("finam-1", "   ", accounts);
    assert.equal(empty.ok, false);
  });
});
