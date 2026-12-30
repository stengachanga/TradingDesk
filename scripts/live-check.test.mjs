import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { brokerMinimumPrice, checkOrderCycle, finamBookFromRows, parseEnvFile, priceBelowBid, rejectionText, restingBuyPrice } from "./live-check.mjs";

const KEY = "c:finam:demo";

/** In-memory feed. `quirks` breaks one behaviour at a time. */
function fakeFeed(quirks = {}) {
  const state = { live: false, orders: [{ orderId: "mine", ticker: "SBER", side: "buy", price: "250", cancellable: true, filledQtyLots: 0 }], cancelled: [] };
  const api = async (method, route, body) => {
    if (route.startsWith("/api/orders")) return { status: 200, body: { items: state.orders.map((o) => ({ ...o })) } };
    if (route === "/api/connections/live") {
      state.live = body.liveEnabled;
      return { status: 200, body: { connection: { liveTrading: state.live } } };
    }
    if (route === "/api/preview") return { status: 200, body: { ok: true, lot: 1, notional: "250", accountKey: KEY } };
    if (route === "/api/place") {
      if (!state.live) return { status: 403, body: { code: "LiveDisabled" } };
      state.placed = [...(state.placed ?? []), body.price];
      if (quirks.minimum && Number(body.price) < Number(quirks.minimum)) {
        // quote_feed keeps Finam's text in details.brokerMessage; message is the generic envelope.
        return { status: 400, body: { isError: true, code: "InvalidArgument", message: "Finam отклонил параметры запроса.", details: { brokerMessage: `цена должна быть не меньше ${quirks.minimum}` } } };
      }
      state.orders.push({ orderId: "new", ticker: "SBER", side: "buy", price: body.price, cancellable: true, filledQtyLots: quirks.filled ?? 0, status: "new" });
      return quirks.placeTimeout ? { status: 504, body: { code: "Timeout" } } : { status: 200, body: { orderId: "new", status: "new" } };
    }
    if (route === "/api/cancel") {
      if (quirks.cancelFails) return { status: 503, body: { code: "Unavailable" } };
      state.cancelled.push(body.orderId);
      state.orders.find((o) => o.orderId === body.orderId).cancellable = false;
      return { status: 200, body: { ok: true } };
    }
    throw new Error(`unexpected ${method} ${route}`);
  };
  return { state, api };
}

async function run(quirks) {
  const { state, api } = fakeFeed(quirks);
  const lines = [];
  const ok = await checkOrderCycle(api, {
    accountKey: KEY, connectionId: "c", price: "250", book: { bids: [{ price: "273.97" }] }, pause: async () => {}, log: (kind, text) => lines.push(`${kind}: ${text}`),
  });
  return { ok, state, log: lines.join("\n") };
}

describe("live-check", () => {
  it("places and cancels only its own order, then turns live off", async () => {
    const { ok, state } = await run();
    assert.equal(ok, true);
    assert.deepEqual(state.cancelled, ["new"]);
    assert.equal(state.live, false);
  });

  it("cancels an order that reached the broker despite a place timeout", async () => {
    const { ok, state } = await run({ placeTimeout: true });
    assert.equal(ok, false);
    assert.deepEqual(state.cancelled, ["new"]);
    assert.equal(state.live, false);
  });

  it("reports an order it could not cancel, and still turns live off", async () => {
    const { ok, state, log } = await run({ cancelFails: true });
    assert.equal(ok, false);
    assert.match(log, /ОСТАЛАСЬ АКТИВНАЯ ЗАЯВКА new/);
    assert.equal(state.live, false);
  });

  it("retries once at the minimum price the broker names", async () => {
    const { ok, state } = await run({ minimum: "269.12" });
    assert.equal(ok, true);
    assert.deepEqual(state.placed, ["250", "269.12"]);
    assert.deepEqual(state.cancelled, ["new"]);
  });

  it("does not retry at a minimum too close to the market", async () => {
    const { ok, state, log } = await run({ minimum: "272.50" });
    assert.equal(ok, false);
    assert.deepEqual(state.placed, ["250"]);
    assert.match(log, /слишком близок к рынку/);
  });

  it("does not retry when the book has no bid", async () => {
    const { state, api } = fakeFeed({ minimum: "269.12" });
    const lines = [];
    const ok = await checkOrderCycle(api, {
      accountKey: KEY, connectionId: "c", price: "250", book: { bids: [] }, pause: async () => {}, log: (kind, text) => lines.push(`${kind}: ${text}`),
    });
    assert.equal(ok, false);
    assert.deepEqual(state.placed, ["250"]);
    assert.match(lines.join("\n"), /стакан неизвестен/);
  });

  it("fails when the order was filled", async () => {
    const { ok, log } = await run({ filled: 1 });
    assert.equal(ok, false);
    assert.match(log, /исполнена/);
  });

  it("uses the lower session limit only when it is far from the best bid", () => {
    assert.equal(restingBuyPrice({ limitDown: "250.1", bids: [{ price: "273.97" }] }), "250.1");
    assert.equal(restingBuyPrice({ limitDown: "273", bids: [{ price: "273.97" }] }), null);
    assert.equal(restingBuyPrice({ limitDown: "250.1", bids: [] }), null);
    assert.equal(restingBuyPrice({ code: "Unavailable" }), null);
  });

  it("prices a Finam-only buy two percent under the best bid, down to kopecks", () => {
    assert.equal(priceBelowBid({ bids: [{ price: "274.53" }] }, 0.02), "269.03");
    assert.equal(priceBelowBid({ bids: [] }, 0.02), null);
    assert.equal(brokerMinimumPrice("цена должна быть не меньше 269.12"), "269.12");
    assert.equal(brokerMinimumPrice("Некорректные параметры запроса."), null);
    assert.equal(
      brokerMinimumPrice(rejectionText({ message: "Finam отклонил параметры запроса.", details: { brokerMessage: "цена должна быть не меньше 269.12" } })),
      "269.12",
    );
  });

  it("reads Finam book rows whether the price is a decimal object or a string", () => {
    const book = finamBookFromRows([
      { price: { value: "274.53" }, buy_size: { value: "100" } },
      { price: "274.54", sell_size: { value: "50" } },
      { price: { value: "274.10" }, buy_size: { value: "0" } },
    ]);
    assert.deepEqual(book.bids, [{ price: "274.53" }]);
    assert.deepEqual(book.asks, [{ price: "274.54" }]);
  });

  it("reads quoted values and skips comments in .env", () => {
    assert.deepEqual(parseEnvFile('# A=1\nTOKEN="x y"\r\nB=2\n'), { TOKEN: "x y", B: "2" });
  });
});
