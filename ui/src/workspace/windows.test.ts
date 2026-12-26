import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { createLinkState, selectInstrument } from "./linking.ts";
import {
  MAIN_WINDOW_LABEL,
  applyRemoteLink,
  contextFromSearch,
  createSeqTracker,
  detachedWidgetLayout,
  isSecondaryLabel,
  parseDetached,
  parseLinkMessage,
  workspaceStorageKey,
} from "./windows.ts";
import { backendLinksToMessages, parseBackendLinks } from "./crossWindow.ts";
import { loadWorkspace, saveWorkspace, WORKSPACE_STORAGE_KEY } from "./persistence.ts";

const SBER = { ticker: "SBER", venue: "MOEX", name: "Sberbank" };
const GAZP = { ticker: "GAZP", venue: "MOEX", name: "Gazprom" };
const SECONDARY_KEY = WORKSPACE_STORAGE_KEY + ".desk-win-1";

describe("multi-window context (V2-4)", () => {
  it("recognises secondary labels desk-win-*", () => {
    assert.equal(isSecondaryLabel("desk-win-1"), true);
    assert.equal(isSecondaryLabel("desk-win-"), false);
    assert.equal(isSecondaryLabel("main"), false);
    assert.equal(isSecondaryLabel("desk-win-<x>"), false);
  });

  it("reads the window label and detached widget from the query", () => {
    const spec = encodeURIComponent(
      JSON.stringify({ kind: "widget", widget: "W-chart", link: "green", panelId: "chart-2" }),
    );
    const ctx = contextFromSearch(
      "?deskWindow=desk-win-2&deskRole=widget&deskDetached=" + spec,
    );
    assert.equal(ctx.label, "desk-win-2");
    assert.equal(ctx.role, "widget");
    assert.equal(ctx.detached?.widget, "W-chart");
    assert.equal(ctx.detached?.link, "green");
  });

  it("falls back to the main window for missing or invalid labels", () => {
    assert.equal(contextFromSearch("").label, MAIN_WINDOW_LABEL);
    assert.equal(contextFromSearch("?deskWindow=evil").role, "main");
  });

  it("treats a widget spec without a known widget as a workspace", () => {
    const spec = parseDetached({ kind: "widget", widget: "W-unknown" });
    assert.equal(spec?.kind, "workspace");
    assert.equal(parseDetached("{bad"), null);
  });

  it("stores secondary layouts under a per-window key", () => {
    assert.equal(workspaceStorageKey(WORKSPACE_STORAGE_KEY, { label: "main" }), WORKSPACE_STORAGE_KEY);
    assert.equal(workspaceStorageKey(WORKSPACE_STORAGE_KEY, { label: "desk-win-1" }), SECONDARY_KEY);
    const data = new Map<string, string>();
    const storage = {
      getItem: (k: string) => data.get(k) ?? null,
      setItem: (k: string, v: string) => void data.set(k, v),
      removeItem: (k: string) => void data.delete(k),
    };
    const doc = loadWorkspace(storage, SBER).document;
    saveWorkspace(storage, doc, SECONDARY_KEY);
    assert.equal(storage.getItem(WORKSPACE_STORAGE_KEY), null);
    assert.equal(loadWorkspace(storage, SBER, SECONDARY_KEY).source, "stored");
  });

  it("builds a single-panel layout for a detached widget", () => {
    const layout = detachedWidgetLayout({ kind: "widget", widget: "W-chart", link: "amber", panelId: "c1" });
    assert.deepEqual(Object.keys(layout.panels), ["c1"]);
    assert.equal(layout.panels.c1.contentComponent, "W-chart");
    assert.equal((layout.panels.c1.params as { link: string }).link, "amber");
    assert.equal(layout.popoutGroups?.length ?? 0, 0);
  });
});

describe("cross-window channel sync (V2-4)", () => {
  it("applies a remote channel change and ignores its own echo", () => {
    const state = createLinkState(SBER);
    const remote = parseLinkMessage({ type: "link", origin: "desk-win-1.a", channel: "blue", instrument: GAZP, seq: 1 });
    assert.ok(remote);
    const next = applyRemoteLink(state, remote, "main.b");
    assert.equal(next.channels.blue.ticker, "GAZP");
    const echo = { ...remote, origin: "main.b" };
    assert.equal(applyRemoteLink(state, echo, "main.b"), state);
  });

  it("returns the same state when the channel already shows the instrument", () => {
    const state = selectInstrument(createLinkState(SBER), { panelId: "p", link: "green" }, GAZP);
    const message = parseLinkMessage({ type: "link", origin: "other", channel: "green", instrument: GAZP, seq: 3 });
    assert.ok(message);
    assert.equal(applyRemoteLink(state, message, "me"), state);
  });

  it("does not touch other channels or unlinked panels", () => {
    const state = createLinkState(SBER);
    const message = parseLinkMessage({ type: "link", origin: "other", channel: "amber", instrument: GAZP, seq: 1 });
    assert.ok(message);
    const next = applyRemoteLink(state, message, "me");
    assert.equal(next.channels.blue.ticker, "SBER");
    assert.equal(next.channels.amber.ticker, "GAZP");
    assert.equal(next.local, state.local);
  });

  it("rejects malformed messages and stale sequences", () => {
    assert.equal(parseLinkMessage({ type: "link", origin: "a", channel: "none", instrument: SBER }), null);
    assert.equal(parseLinkMessage({ type: "other", origin: "a", channel: "blue", instrument: SBER }), null);
    const accept = createSeqTracker();
    const m = (seq: number) => ({ type: "link" as const, origin: "a", channel: "blue" as const, instrument: SBER, seq });
    assert.equal(accept(m(2)), true);
    assert.equal(accept(m(1)), false);
    assert.equal(accept(m(2)), false);
    assert.equal(accept(m(3)), true);
  });

  it("maps backend link snapshots to messages from other windows", () => {
    const links = parseBackendLinks({
      revision: 4,
      channels: {
        blue: { instrument: GAZP, revision: 4, origin: "desk-win-1.x" },
        green: { instrument: SBER, revision: 2, origin: "main.y" },
        amber: { instrument: { ticker: 1 }, revision: 1, origin: "z" },
      },
    });
    assert.ok(links);
    const messages = backendLinksToMessages(links, "main.y");
    assert.equal(messages.length, 1);
    assert.equal(messages[0].channel, "blue");
    assert.equal(messages[0].instrument.ticker, "GAZP");
    assert.equal(parseBackendLinks({}), null);
  });
});
