import assert from "node:assert/strict";
import { afterEach, describe, it } from "node:test";
import {
  ALLOWED_CONTEXT_KEYS,
  ALLOWED_ENGINE_KEYS,
  contextKeys,
  engineKeys,
  engineSnapshot,
  pluginContext,
  type DeskPlugin,
} from "./api.ts";
import {
  getPlugin,
  listPlugins,
  registerPlugin,
  resetPlugins,
  unregisterPlugin,
} from "./registry.ts";

const stub: DeskPlugin = {
  id: "desk.test",
  title: "Тест",
  mount() {},
};

afterEach(() => {
  resetPlugins();
});

describe("plugin registry", () => {
  it("starts empty and shows a module after registerPlugin", () => {
    assert.deepEqual(listPlugins(), []);
    const empty = listPlugins();
    assert.equal(listPlugins(), empty);
    registerPlugin(stub);
    assert.equal(listPlugins().length, 1);
    assert.equal(listPlugins(), listPlugins());
    assert.equal(getPlugin("desk.test")?.title, "Тест");
    unregisterPlugin("desk.test");
    assert.deepEqual(listPlugins(), []);
  });

  it("rejects a module without id, title, or mount", () => {
    assert.throws(() => registerPlugin({ ...stub, id: "  " }), /id/);
    assert.throws(() => registerPlugin({ ...stub, title: "" }), /title/);
    assert.throws(
      () => registerPlugin({ ...stub, mount: undefined as never }),
      /mount/,
    );
    assert.equal(listPlugins().length, 0);
  });
});

describe("plugin context", () => {
  it("exposes only a frozen engine snapshot", () => {
    const engine = engineSnapshot(
      { ticker: "SBER", venue: "MOEX", name: "Sberbank" },
      { last: "273.14" },
    );
    const ctx = pluginContext(engine);
    assert.deepEqual(contextKeys(ctx), [...ALLOWED_CONTEXT_KEYS].sort());
    assert.deepEqual(engineKeys(ctx.engine), [...ALLOWED_ENGINE_KEYS].sort());
    assert.equal(ctx.engine.ticker, "SBER");
    assert.equal(ctx.engine.last, "273.14");
    assert.equal(
      Object.prototype.hasOwnProperty.call(ctx, "fetch"),
      false,
    );
    assert.equal("token" in ctx.engine, false);
    assert.equal("liveTrading" in ctx, false);
    assert.equal("accountKey" in ctx, false);
    assert.throws(() => {
      (ctx as { fetch?: unknown }).fetch = () => undefined;
    });
    assert.throws(() => {
      (ctx.engine as { token?: string }).token = "no";
    });
  });

  it("does not copy extra quote fields onto the engine snapshot", () => {
    const engine = engineSnapshot(
      { ticker: "GAZP", venue: "MOEX", name: "Gazprom" },
      { last: "130.5", bid: "1", token: "leak" } as never,
    );
    assert.deepEqual(engineKeys(engine), [...ALLOWED_ENGINE_KEYS].sort());
    assert.equal("bid" in engine, false);
    assert.equal("token" in engine, false);
  });
});
