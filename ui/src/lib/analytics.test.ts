import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  ANALYTICS_PERIODS,
  analyticsNotices,
  analyticsUrl,
  buildAnalyticsQuery,
  buildSyncBody,
  describeSync,
  formatDecimal,
  formatMoney,
  formatPct,
  getAnalyticsView,
  metricReason,
  metricText,
  reasonLabel,
  setAnalyticsPeriod,
  syncAnalytics,
} from "./analytics.ts";
import { PRESETS, buildPresetLayout } from "../workspace/presets.ts";
import { WIDGET_IDS, WIDGET_REGISTRY } from "../workspace/registry.ts";

const ANALYTICS_WIDGETS = [
  "W-analytics-summary",
  "W-allocation",
  "W-equity-curve",
  "W-pnl-attribution",
  "W-risk",
] as const;

describe("V2-7 analytics widgets", () => {
  it("registers the five analytics widgets with Russian titles", () => {
    for (const id of ANALYTICS_WIDGETS) {
      assert.ok((WIDGET_IDS as readonly string[]).includes(id), id);
      const meta = WIDGET_REGISTRY[id];
      assert.equal(meta.id, id);
      assert.match(meta.title, /[А-Яа-яЁё]/);
      assert.equal(meta.symbolAware, false);
    }
    assert.equal(WIDGET_REGISTRY["W-analytics-summary"].title, "Сводка аналитики");
    assert.equal(WIDGET_REGISTRY["W-equity-curve"].title, "Кривая капитала");
  });

  it("portfolio preset lays out all five analytics widgets plus portfolio", () => {
    const preset = PRESETS.portfolio;
    assert.equal(preset.title, "Портфель и аналитика");
    const widgets = preset.panels.map((p) => p.widget);
    for (const id of ANALYTICS_WIDGETS) assert.ok(widgets.includes(id), id);
    assert.ok(widgets.includes("W-portfolio"));
    assert.equal(new Set(preset.panels.map((p) => p.id)).size, preset.panels.length);
    for (const [width, height] of [
      [1280, 800],
      [1440, 900],
    ]) {
      const layout = buildPresetLayout(preset, { width, height });
      assert.equal(Object.keys(layout.panels).length, preset.panels.length);
      const json = JSON.stringify(layout.grid.root);
      for (const panel of preset.panels) assert.ok(json.includes(`"${panel.id}"`), panel.id);
    }
  });
});

describe("V2-7 analytics queries", () => {
  it("builds scope, period and base currency query", () => {
    assert.deepEqual([...ANALYTICS_PERIODS], ["1m", "3m", "6m", "ytd", "1y", "all"]);
    const all = new URLSearchParams(
      buildAnalyticsQuery({ accountKey: null, period: "3m", baseCurrency: "usd" }),
    );
    assert.equal(all.get("accountKey"), "all");
    assert.equal(all.get("period"), "3m");
    assert.equal(all.get("baseCurrency"), "USD");
    const one = analyticsUrl("equity-curve", {
      accountKey: "tinvest-sandbox-default:tinvest:acc-a",
      period: "ytd",
      baseCurrency: "RUB",
    });
    assert.ok(one.startsWith("/api/analytics/equity-curve?"));
    const q = new URLSearchParams(one.split("?")[1]);
    assert.equal(q.get("accountKey"), "tinvest-sandbox-default:tinvest:acc-a");
    assert.equal(q.get("period"), "ytd");
    assert.equal(buildSyncBody(null), JSON.stringify({ accountKey: "all" }));
    assert.equal(
      buildSyncBody("c:tinvest:1"),
      JSON.stringify({ accountKey: "c:tinvest:1" }),
    );
  });
});

describe("V2-7 formatting and notices", () => {
  it("formats decimal strings exactly with Russian separators", () => {
    assert.equal(formatDecimal("1234567.50"), "1\u00a0234\u00a0567,50");
    assert.equal(formatDecimal("-20.00", { signed: true }), "\u221220,00");
    assert.equal(formatDecimal("21", { signed: true }), "+21");
    assert.equal(formatDecimal("0.00", { signed: true }), "0,00");
    assert.equal(formatDecimal(null), "—");
    assert.equal(formatMoney("1234.5", "RUB"), "1\u00a0234,5\u00a0₽");
    assert.equal(formatPct("21.123456"), "+21,12\u00a0%");
  });

  it("shows null metrics as a dash with a Russian reason", () => {
    assert.equal(metricText({ value: null, reason: "insufficientData" }), "—");
    assert.equal(metricReason({ value: null, reason: "insufficientData" }), "недостаточно данных");
    assert.equal(metricReason({ value: "21" }), null);
    assert.equal(reasonLabel("incompleteData"), "неполные данные");
    assert.equal(metricText({ value: "21" }), "+21\u00a0%");
  });

  it("reports missingFx and empty history without inventing numbers", () => {
    const fx = analyticsNotices({
      fxComplete: false,
      missingFx: [{ currency: "USD", baseCurrency: "RUB", date: "2026-01-03" }],
      accountKeys: ["a"],
    });
    assert.equal(fx.length, 1);
    assert.equal(fx[0].kind, "missingFx");
    assert.match(fx[0].text, /USD\/RUB/);
    const empty = analyticsNotices({ accountKeys: [], fxComplete: true, missingFx: [] });
    assert.equal(empty[0].kind, "empty");
    const curve = analyticsNotices({ points: [], fxComplete: true });
    assert.equal(curve[0].kind, "empty");
    assert.deepEqual(analyticsNotices({ accountKeys: ["a"], fxComplete: true, missingFx: [] }), []);
    assert.deepEqual(analyticsNotices(null), []);
  });
});

describe("V2-7 sync refresh", () => {
  it("posts sync for the scope and bumps the shared revision", async () => {
    setAnalyticsPeriod("6m");
    const before = getAnalyticsView().revision;
    const calls: Array<{ url: string; body: string }> = [];
    const fake = (async (url: string, init?: RequestInit) => {
      calls.push({ url, body: String(init?.body ?? "") });
      return new Response(
        JSON.stringify({
          accounts: [
            { accountKey: "a", operations: { status: "ok", inserted: 2 } },
            { accountKey: "f", operations: { status: "unsupported" } },
          ],
          errors: [],
        }),
        { status: 200 },
      );
    }) as unknown as typeof fetch;
    const ok = await syncAnalytics(null, fake);
    assert.equal(ok, true);
    assert.equal(calls[0].url, "/api/analytics/sync");
    assert.equal(calls[0].body, JSON.stringify({ accountKey: "all" }));
    const after = getAnalyticsView();
    assert.equal(after.revision, before + 1);
    assert.equal(after.period, "6m");
    assert.match(after.syncMessage ?? "", /новых операций: 2/);
    assert.match(after.syncMessage ?? "", /без истории операций: 1/);
    assert.equal(after.syncing, false);
  });

  it("describes sync errors", () => {
    assert.match(
      describeSync({ accounts: [], errors: [{ message: "нет токена" }] }),
      /ошибок: 1/,
    );
  });
});
