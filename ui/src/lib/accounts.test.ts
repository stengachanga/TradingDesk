import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  BROKER_CHOICES,
  brokerLabel,
  brokerOfAccountKey,
  buildConnectionRequest,
  canonicalInstrumentKey,
  finamSymbol,
  mergeByAccount,
} from "./accounts.ts";

describe("V2-5 Finam connections", () => {
  it("offers T-Invest and Finam and labels Finam in Russian", () => {
    assert.deepEqual(
      BROKER_CHOICES.map((b) => b.id),
      ["tinvest", "finam", "alor"],
    );
    assert.equal(brokerLabel("finam"), "Финам");
    assert.equal(brokerLabel("alor"), "Алор");
    assert.equal(brokerLabel("tinvest"), "T-Invest");
  });

  it("builds a Finam connection request with optional clientId and endpoint", () => {
    assert.deepEqual(
      buildConnectionRequest({
        connectionId: " finam-demo ",
        brokerId: "finam",
        label: "Финам демо",
        token: " secret ",
        clientId: "A12345",
        endpoint: "",
      }),
      {
        connectionId: "finam-demo",
        brokerId: "finam",
        mode: "sandbox",
        label: "Финам демо",
        token: "secret",
        clientId: "A12345",
      },
    );
  });

  it("does not send Finam-only hints for T-Invest", () => {
    const body = buildConnectionRequest({
      connectionId: "t2",
      brokerId: "tinvest",
      label: "",
      token: "",
      clientId: "ignored",
      endpoint: "https://example.invalid",
    });
    assert.deepEqual(body, { connectionId: "t2", brokerId: "tinvest", mode: "sandbox" });
  });
});

describe("V2-5 multi-broker accounts", () => {
  it("reads the broker from a canonical accountKey", () => {
    assert.equal(brokerOfAccountKey("finam-demo:finam:A12345"), "finam");
    assert.equal(brokerOfAccountKey("tinvest-sandbox-default:tinvest:2000"), "tinvest");
    assert.equal(brokerOfAccountKey(null), null);
  });

  it("merges blotter rows of both brokers and tags the broker", () => {
    const merged = mergeByAccount([
      [{ accountKey: "tinvest-sandbox-default:tinvest:2000" }],
      [{ accountKey: "finam-demo:finam:A12345" }, { accountKey: "x:finam:A777", brokerId: "finam" }],
    ]);
    assert.deepEqual(
      merged.map((r) => r.brokerId),
      ["tinvest", "finam", "finam"],
    );
  });
});

describe("V2-5 cross-broker symbol mapping", () => {
  it("maps Finam SBER@MISX and T-Invest SBER/MOEX to one canonical key", () => {
    const tinvest = canonicalInstrumentKey({ ticker: "SBER", venue: "MOEX", isin: "RU0009029540" });
    const finam = canonicalInstrumentKey({ ticker: "SBER", venue: "MISX", isin: "ru0009029540" });
    assert.equal(tinvest, "isin:RU0009029540@MOEX");
    assert.equal(finam, tinvest);
  });

  it("falls back to ticker + venue without a valid ISIN", () => {
    assert.equal(canonicalInstrumentKey({ ticker: "sber", venue: "MISX" }), "tv:SBER@MOEX");
  });

  it("builds the Finam broker symbol ticker@mic", () => {
    assert.equal(finamSymbol("SBER", "MOEX"), "SBER@MISX");
    assert.equal(finamSymbol("AAPL", "XNGS"), "AAPL@XNGS");
    assert.equal(finamSymbol("SBER@MISX"), "SBER@MISX");
  });
});

describe("V2-8 Alor connections", () => {
  it("builds an Alor dev connection request with portfolio and endpoints", () => {
    assert.deepEqual(
      buildConnectionRequest({
        connectionId: " alor-dev ",
        brokerId: "alor",
        label: "Алор dev",
        token: " refresh ",
        clientId: "D12345",
        endpoint: "http://127.0.0.1:18080",
        authEndpoint: "http://127.0.0.1:18080",
        mode: "sandbox",
      }),
      {
        connectionId: "alor-dev",
        brokerId: "alor",
        mode: "sandbox",
        label: "Алор dev",
        token: "refresh",
        portfolio: "D12345",
        endpoint: "http://127.0.0.1:18080",
        authEndpoint: "http://127.0.0.1:18080",
      },
    );
  });

  it("sends mode live only for the Alor production contour", () => {
    const body = buildConnectionRequest({
      connectionId: "alor-prod",
      brokerId: "alor",
      label: "",
      token: "",
      mode: "live",
    });
    assert.equal(body.mode, "live");
    assert.equal(body.portfolio, undefined);
    const finam = buildConnectionRequest({
      connectionId: "f",
      brokerId: "finam",
      label: "",
      token: "",
      mode: "live",
    });
    assert.equal(finam.mode, "sandbox");
  });

  it("reads the Alor broker from an accountKey with EXCHANGE.PORTFOLIO", () => {
    assert.equal(brokerOfAccountKey("alor-dev:alor:MOEX.D12345"), "alor");
    assert.deepEqual(
      mergeByAccount([[{ accountKey: "alor-dev:alor:SPBX.D12345" }]]).map((r) => r.brokerId),
      ["alor"],
    );
  });
});
