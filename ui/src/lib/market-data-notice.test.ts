import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  MARKET_DATA_NOTICE_ACK,
  MARKET_DATA_NOTICE_KEY,
  MARKET_DATA_NOTICE_PARAGRAPHS,
  acknowledgeMarketDataNotice,
  isMarketDataNoticeAcknowledged,
  shouldShowMarketDataNotice,
} from "./market-data-notice.ts";

function memoryStorage(initial: Record<string, string> = {}) {
  const data = new Map(Object.entries(initial));
  return {
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => {
      data.set(key, value);
    },
    data,
  };
}

describe("A0 market-data notice", () => {
  it("is shown on the first launch in the main window", () => {
    const storage = memoryStorage();
    assert.equal(isMarketDataNoticeAcknowledged(storage), false);
    assert.equal(
      shouldShowMarketDataNotice({ reason: "first-run", acknowledged: false, mainWindow: true }),
      true,
    );
  });

  it("is hidden after acknowledgement, including on later launches", () => {
    const storage = memoryStorage();
    acknowledgeMarketDataNotice(storage);
    assert.equal(storage.data.get(MARKET_DATA_NOTICE_KEY), MARKET_DATA_NOTICE_ACK);
    const acknowledged = isMarketDataNoticeAcknowledged(storage);
    assert.equal(acknowledged, true);
    assert.equal(
      shouldShowMarketDataNotice({ reason: "first-run", acknowledged, mainWindow: true }),
      false,
    );
  });

  it("is shown again when a broker connection is added, even after acknowledgement", () => {
    assert.equal(
      shouldShowMarketDataNotice({ reason: "broker-connected", acknowledged: true, mainWindow: true }),
      true,
    );
  });

  it("can be reopened manually and does not open on first run in secondary windows", () => {
    assert.equal(
      shouldShowMarketDataNotice({ reason: "manual", acknowledged: true, mainWindow: false }),
      true,
    );
    assert.equal(
      shouldShowMarketDataNotice({ reason: "first-run", acknowledged: false, mainWindow: false }),
      false,
    );
    assert.equal(
      shouldShowMarketDataNotice({ reason: null, acknowledged: false, mainWindow: true }),
      false,
    );
  });

  it("treats unavailable storage as not acknowledged", () => {
    const broken = {
      getItem: () => {
        throw new Error("blocked");
      },
      setItem: () => {
        throw new Error("blocked");
      },
    };
    assert.equal(isMarketDataNoticeAcknowledged(broken), false);
    acknowledgeMarketDataNotice(broken);
  });

  it("states the key points in Russian", () => {
    const text = MARKET_DATA_NOTICE_PARAGRAPHS.join(" ");
    for (const phrase of [
      "без рыночных данных",
      "вашего брокер",
      "биржи",
      "личного участия в торгах",
      "третьим лицам",
      "скриншоты",
      "MCP",
      "ваша ответственность",
      "не является юридической консультацией",
    ]) {
      assert.ok(text.includes(phrase), phrase);
    }
  });
});
