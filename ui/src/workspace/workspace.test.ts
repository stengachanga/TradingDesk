import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  WIDGET_IDS,
  WIDGET_LIST,
  WIDGET_REGISTRY,
  isWidgetId,
} from "./registry.ts";
import {
  changePanelChannel,
  createLinkState,
  resolveInstrument,
  selectInstrument,
} from "./linking.ts";
import {
  DEFAULT_PRESET_ID,
  PRESET_IDS,
  PRESETS,
  buildPresetLayout,
} from "./presets.ts";
import {
  WORKSPACE_SCHEMA_VERSION,
  WORKSPACE_STORAGE_KEY,
  defaultDocument,
  loadWorkspace,
  parseWorkspace,
  saveWorkspace,
  serializeWorkspace,
  stripSecrets,
  validateLayout,
  type StorageLike,
} from "./persistence.ts";

const SBER = { ticker: "SBER", venue: "MOEX", name: "Sberbank" };
const GAZP = { ticker: "GAZP", venue: "MOEX", name: "Gazprom" };
const LKOH = { ticker: "LKOH", venue: "MOEX", name: "Lukoil" };

function memoryStorage(initial?: string): StorageLike & { data: Map<string, string> } {
  const data = new Map<string, string>();
  if (initial !== undefined) data.set(WORKSPACE_STORAGE_KEY, initial);
  return {
    data,
    getItem: (key) => data.get(key) ?? null,
    setItem: (key, value) => void data.set(key, value),
    removeItem: (key) => void data.delete(key),
  };
}

describe("widget registry", () => {
  it("registers all MVP and V2-3 widgets with Russian titles", () => {
    assert.deepEqual([...WIDGET_IDS], [
      "W-watch",
      "W-search",
      "W-card",
      "W-chart",
      "W-indicators",
      "W-plugin",
      "W-ticket",
      "W-dom",
      "W-tape",
      "W-hotkeys",
      "W-blotter",
      "W-trade-journal",
      "W-portfolio",
      "W-connections",
      "W-broker",
      "W-analytics-summary",
      "W-allocation",
      "W-equity-curve",
      "W-pnl-attribution",
      "W-risk",
      "W-robots",
      "W-robot-config",
      "W-kill",
      "W-robot-log",
      "W-backtest",
    ]);
    assert.equal(WIDGET_LIST.length, 25);
    for (const meta of WIDGET_LIST) {
      assert.equal(meta.id, WIDGET_REGISTRY[meta.id].id);
      assert.match(meta.title, /[А-Яа-яЁё]/);
      assert.ok(meta.minWidth > 0 && meta.minHeight > 0);
      assert.equal(meta.allowMultiple, true);
    }
    assert.equal(WIDGET_REGISTRY["W-chart"].symbolAware, true);
    assert.equal(WIDGET_REGISTRY["W-hotkeys"].symbolAware, false);
    assert.equal(WIDGET_REGISTRY["W-blotter"].symbolAware, false);
    assert.equal(isWidgetId("W-chart"), true);
    assert.equal(isWidgetId("W-unknown"), false);
  });
});

describe("presets", () => {
  it("builds a valid layout for every preset", () => {
    for (const id of PRESET_IDS) {
      const layout = buildPresetLayout(PRESETS[id]);
      assert.equal(validateLayout(layout), null, id);
      assert.equal(
        Object.keys(layout.panels).length,
        PRESETS[id].panels.length,
      );
      assert.equal(layout.floatingGroups, undefined);
      assert.equal(layout.popoutGroups, undefined);
    }
  });

  it("default preset contains every MVP widget and tabs blotter with portfolio and hotkeys", () => {
    const layout = buildPresetLayout(PRESETS[DEFAULT_PRESET_ID]);
    const widgets = Object.values(layout.panels).map((p) => p.contentComponent);
    for (const id of WIDGET_IDS.filter(
      (w) =>
        w !== "W-connections" &&
        w !== "W-broker" &&
        w !== "W-indicators" &&
        w !== "W-plugin" &&
        w !== "W-dom" &&
        w !== "W-tape" &&
        !w.startsWith("W-analytics") &&
        w !== "W-robots" &&
        w !== "W-robot-config" &&
        w !== "W-kill" &&
        w !== "W-robot-log" &&
        w !== "W-trade-journal" &&
        w !== "W-backtest" &&
        !["W-allocation", "W-equity-curve", "W-pnl-attribution", "W-risk"].includes(w),
    ))
      assert.ok(widgets.includes(id), id);
    assert.ok(widgets.includes("W-hotkeys"));
    const root = layout.grid.root as { type: string; data: unknown };
    assert.equal(root.type, "branch");
    const json = JSON.stringify(layout);
    assert.ok(json.includes('"views":["blotter","portfolio","hotkeys"]'));
  });

  it("scalping preset has two charts with different intervals and links", () => {
    const charts = PRESETS.scalping.panels.filter((p) => p.widget === "W-chart");
    assert.equal(charts.length, 2);
    assert.notEqual(charts[0].interval, charts[1].interval);
    assert.notEqual(charts[0].link, charts[1].link);
  });
});

describe("workspace persistence", () => {
  it("round-trips a saved document", () => {
    const storage = memoryStorage();
    const doc = defaultDocument("scalping");
    assert.equal(doc.schemaVersion, WORKSPACE_SCHEMA_VERSION);
    assert.equal(saveWorkspace(storage, doc), true);
    const loaded = loadWorkspace(storage);
    assert.equal(loaded.source, "stored");
    assert.equal(loaded.document.presetId, "scalping");
    assert.deepEqual(loaded.document.layout, doc.layout);
  });

  it("opens the default preset when nothing is stored", () => {
    const loaded = loadWorkspace(memoryStorage());
    assert.equal(loaded.source, "default");
    assert.equal(loaded.document.presetId, DEFAULT_PRESET_ID);
  });

  it("falls back to the default preset on corrupt JSON", () => {
    const storage = memoryStorage("{not json");
    const loaded = loadWorkspace(storage);
    assert.equal(loaded.source, "default");
    assert.equal(loaded.document.presetId, DEFAULT_PRESET_ID);
    assert.ok(loaded.reason);
    // Loading never deletes the stored value.
    assert.equal(storage.getItem(WORKSPACE_STORAGE_KEY), "{not json");
  });

  it("falls back on unknown schemaVersion and broken layouts", () => {
    const future = { ...defaultDocument(), schemaVersion: 99 };
    assert.equal(parseWorkspace(JSON.stringify(future)).source, "default");

    const unknownWidget = defaultDocument();
    (unknownWidget.layout.panels.chart as { contentComponent?: string }).contentComponent =
      "W-evil";
    assert.equal(parseWorkspace(JSON.stringify(unknownWidget)).source, "default");

    const missingPanel = defaultDocument();
    delete missingPanel.layout.panels.chart;
    assert.equal(parseWorkspace(JSON.stringify(missingPanel)).source, "default");

    const popped = defaultDocument() as unknown as {
      layout: { popoutGroups?: unknown[] };
    };
    popped.layout.popoutGroups = [{ id: "x" }];
    assert.equal(parseWorkspace(JSON.stringify(popped)).source, "default");

    const badLink = defaultDocument();
    (badLink.layout.panels.chart.params as { link: string }).link = "purple";
    assert.equal(parseWorkspace(JSON.stringify(badLink)).source, "default");

    assert.equal(parseWorkspace("[]").source, "default");
    assert.equal(parseWorkspace("null").source, "default");
  });

  it("export never contains tokens or secrets", () => {
    const doc = defaultDocument() as unknown as Record<string, unknown>;
    doc.token = "t.should-not-leak";
    (doc.links as Record<string, unknown>).sandboxToken = "abc";
    const text = serializeWorkspace(doc as never);
    assert.equal(text.includes("should-not-leak"), false);
    assert.equal(text.includes("sandboxToken"), false);
    const cleaned = stripSecrets({
      note: "t.abcdefghijklmnopqrstuvwxyz0123456789",
      apiKey: "x",
      keep: "SBER",
    });
    assert.deepEqual(cleaned, { note: "", keep: "SBER" });
  });
});

describe("symbol link channels", () => {
  it("propagates a selection to panels on the same channel only", () => {
    let state = createLinkState(SBER);
    const watch = { panelId: "watch", link: "blue" as const };
    const chartBlue = { panelId: "chart-a", link: "blue" as const };
    const chartGreen = { panelId: "chart-b", link: "green" as const };
    const chartNone = { panelId: "chart-c", link: "none" as const };
    state = selectInstrument(state, watch, GAZP);
    assert.deepEqual(resolveInstrument(state, chartBlue, SBER), GAZP);
    assert.deepEqual(resolveInstrument(state, chartGreen, SBER), SBER);
    assert.deepEqual(resolveInstrument(state, chartNone, SBER), SBER);
  });

  it("keeps an unlinked panel independent", () => {
    let state = createLinkState(SBER);
    const chartNone = { panelId: "chart-c", link: "none" as const };
    const other = { panelId: "chart-d", link: "none" as const };
    state = selectInstrument(state, chartNone, LKOH);
    assert.deepEqual(resolveInstrument(state, chartNone, SBER), LKOH);
    assert.deepEqual(resolveInstrument(state, other, SBER), SBER);
    state = selectInstrument(state, { panelId: "watch", link: "blue" }, GAZP);
    assert.deepEqual(resolveInstrument(state, chartNone, SBER), LKOH);
  });

  it("leaving a channel keeps the instrument the panel showed", () => {
    let state = createLinkState(SBER);
    state = selectInstrument(state, { panelId: "watch", link: "green" }, GAZP);
    const panel = { panelId: "card", link: "green" as const };
    state = changePanelChannel(state, panel, "none", SBER);
    assert.deepEqual(
      resolveInstrument(state, { panelId: "card", link: "none" }, SBER),
      GAZP,
    );
    state = selectInstrument(state, { panelId: "watch", link: "green" }, LKOH);
    assert.deepEqual(
      resolveInstrument(state, { panelId: "card", link: "none" }, SBER),
      GAZP,
    );
  });
});
