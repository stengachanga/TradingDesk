/**
 * Versioned workspace persistence (V2-2, P2-1, NFR-PERS-1).
 *
 * Document shape (localStorage key `tradingdesk.workspace.v1`):
 * {
 *   schemaVersion: 1,
 *   presetId: "terminal-mvp" | "scalping" | "portfolio" | null,
 *   links: { channels: { blue, green, amber }, local: { [panelId]: instrument } },
 *   layout: SerializedDockview   // grid only; no floating / popout groups
 * }
 *
 * Any parse or validation failure falls back to the default preset. The stored
 * value is never deleted by loading, so a layout from a newer version survives
 * until the user changes the layout. Export strips anything that looks like a
 * secret; the UI never stores tokens in the first place.
 */
import type { SerializedDockview } from "dockview-react";
import { isChartInterval, isWidgetId } from "./registry.ts";
import {
  createLinkState,
  isInstrumentRef,
  isLinkChannel,
  type InstrumentRef,
  type LinkState,
} from "./linking.ts";
import {
  DEFAULT_PRESET_ID,
  PRESETS,
  buildPresetLayout,
  isPresetId,
  type PresetId,
} from "./presets.ts";

export const WORKSPACE_SCHEMA_VERSION = 1;
export const WORKSPACE_STORAGE_KEY = "tradingdesk.workspace.v1";
export const MAX_WORKSPACE_PANELS = 64;

export type WorkspaceDocument = {
  schemaVersion: typeof WORKSPACE_SCHEMA_VERSION;
  presetId: PresetId | null;
  links: LinkState;
  layout: SerializedDockview;
};

export type LoadResult = {
  document: WorkspaceDocument;
  source: "stored" | "default";
  reason?: string;
};

export function defaultDocument(
  presetId: PresetId = DEFAULT_PRESET_ID,
  initial: InstrumentRef = { ticker: "SBER", venue: "MOEX", name: "Sberbank" },
): WorkspaceDocument {
  return {
    schemaVersion: WORKSPACE_SCHEMA_VERSION,
    presetId,
    links: createLinkState(initial),
    layout: buildPresetLayout(PRESETS[presetId]),
  };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function validateGridNode(
  node: unknown,
  depth: number,
  leafGroups: Set<string>,
  views: string[],
): string | null {
  if (depth > 16) return "layout tree too deep";
  if (!isRecord(node)) return "layout node is not an object";
  if (node.type === "leaf") {
    if (!isRecord(node.data)) return "leaf without data";
    const data = node.data;
    if (typeof data.id !== "string" && typeof data.id !== "number") {
      return "group without id";
    }
    leafGroups.add(String(data.id));
    if (!Array.isArray(data.views) || data.views.length === 0) {
      return "group without views";
    }
    for (const view of data.views) {
      if (typeof view !== "string") return "view id is not a string";
      views.push(view);
    }
    if (
      data.activeView !== undefined &&
      (typeof data.activeView !== "string" ||
        !data.views.includes(data.activeView))
    ) {
      return "activeView is not in views";
    }
    return null;
  }
  if (node.type === "branch") {
    if (!Array.isArray(node.data) || node.data.length === 0) {
      return "branch without children";
    }
    for (const child of node.data) {
      const err = validateGridNode(child, depth + 1, leafGroups, views);
      if (err) return err;
    }
    return null;
  }
  return "unknown layout node type";
}

/** Returns null when valid, otherwise a short reason. */
export function validateLayout(layout: unknown): string | null {
  if (!isRecord(layout)) return "layout is not an object";
  if (!isRecord(layout.grid)) return "layout.grid missing";
  const grid = layout.grid;
  if (grid.orientation !== "HORIZONTAL" && grid.orientation !== "VERTICAL") {
    return "layout.grid.orientation invalid";
  }
  if (
    typeof grid.width !== "number" ||
    typeof grid.height !== "number" ||
    !Number.isFinite(grid.width) ||
    !Number.isFinite(grid.height)
  ) {
    return "layout.grid size invalid";
  }
  if (
    (Array.isArray(layout.floatingGroups) && layout.floatingGroups.length > 0) ||
    (Array.isArray(layout.popoutGroups) && layout.popoutGroups.length > 0)
  ) {
    return "floating or popout groups are not allowed";
  }
  if (!isRecord(layout.panels)) return "layout.panels missing";
  const panelIds = Object.keys(layout.panels);
  if (panelIds.length === 0) return "layout has no panels";
  if (panelIds.length > MAX_WORKSPACE_PANELS) return "too many panels";
  for (const id of panelIds) {
    const panel = layout.panels[id];
    if (!isRecord(panel)) return `panel ${id} is not an object`;
    if (panel.id !== id) return `panel ${id} id mismatch`;
    if (!isWidgetId(panel.contentComponent)) {
      return `panel ${id} has unknown widget`;
    }
    if (panel.params !== undefined) {
      if (!isRecord(panel.params)) return `panel ${id} params invalid`;
      const p = panel.params;
      if (p.link !== undefined && !isLinkChannel(p.link)) {
        return `panel ${id} link channel invalid`;
      }
      if (p.interval !== undefined && !isChartInterval(p.interval)) {
        return `panel ${id} interval invalid`;
      }
      if (p.instrument !== undefined && !isInstrumentRef(p.instrument)) {
        return `panel ${id} instrument invalid`;
      }
    }
  }
  const groups = new Set<string>();
  const views: string[] = [];
  const err = validateGridNode(grid.root, 0, groups, views);
  if (err) return err;
  const seen = new Set<string>();
  for (const view of views) {
    if (!panelIds.includes(view)) return `view ${view} has no panel`;
    if (seen.has(view)) return `view ${view} appears twice`;
    seen.add(view);
  }
  if (seen.size !== panelIds.length) return "panel missing from grid";
  if (
    layout.activeGroup !== undefined &&
    !groups.has(String(layout.activeGroup))
  ) {
    return "activeGroup unknown";
  }
  return null;
}

function validateLinks(links: unknown): string | null {
  if (!isRecord(links)) return "links missing";
  if (!isRecord(links.channels)) return "links.channels missing";
  for (const color of ["blue", "green", "amber"]) {
    if (!isInstrumentRef(links.channels[color])) {
      return `links.channels.${color} invalid`;
    }
  }
  if (!isRecord(links.local)) return "links.local missing";
  for (const [id, value] of Object.entries(links.local)) {
    if (!isInstrumentRef(value)) return `links.local.${id} invalid`;
  }
  return null;
}

export function validateDocument(
  value: unknown,
): { ok: true; document: WorkspaceDocument } | { ok: false; reason: string } {
  if (!isRecord(value)) return { ok: false, reason: "document is not an object" };
  if (value.schemaVersion !== WORKSPACE_SCHEMA_VERSION) {
    return {
      ok: false,
      reason: `unsupported schemaVersion ${String(value.schemaVersion)}`,
    };
  }
  if (
    value.presetId !== undefined &&
    value.presetId !== null &&
    !isPresetId(value.presetId)
  ) {
    return { ok: false, reason: "unknown presetId" };
  }
  const linkErr = validateLinks(value.links);
  if (linkErr) return { ok: false, reason: linkErr };
  const layoutErr = validateLayout(value.layout);
  if (layoutErr) return { ok: false, reason: layoutErr };
  return {
    ok: true,
    document: {
      schemaVersion: WORKSPACE_SCHEMA_VERSION,
      presetId: (value.presetId as PresetId | null | undefined) ?? null,
      links: value.links as LinkState,
      layout: value.layout as SerializedDockview,
    },
  };
}

export function parseWorkspace(
  raw: string | null | undefined,
  initial?: InstrumentRef,
): LoadResult {
  if (raw === null || raw === undefined || raw === "") {
    return { document: defaultDocument(DEFAULT_PRESET_ID, initial), source: "default" };
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return {
      document: defaultDocument(DEFAULT_PRESET_ID, initial),
      source: "default",
      reason: "stored workspace is not valid JSON",
    };
  }
  const result = validateDocument(parsed);
  if (!result.ok) {
    return {
      document: defaultDocument(DEFAULT_PRESET_ID, initial),
      source: "default",
      reason: result.reason,
    };
  }
  return { document: result.document, source: "stored" };
}

const SECRET_KEY = /token|secret|password|passwd|credential|authorization|api[-_]?key|private[-_]?key/i;
const SECRET_VALUE = /\bt\.[A-Za-z0-9_-]{20,}/;

/** Deep copy without keys or string values that look like secrets. */
export function stripSecrets<T>(value: T): T {
  if (Array.isArray(value)) {
    return value.map((item) => stripSecrets(item)) as unknown as T;
  }
  if (isRecord(value)) {
    const out: Record<string, unknown> = {};
    for (const [key, item] of Object.entries(value)) {
      if (SECRET_KEY.test(key)) continue;
      out[key] = stripSecrets(item);
    }
    return out as T;
  }
  if (typeof value === "string" && SECRET_VALUE.test(value)) {
    return "" as unknown as T;
  }
  return value;
}

export function serializeWorkspace(doc: WorkspaceDocument): string {
  return JSON.stringify(stripSecrets(doc), null, 2);
}

export type StorageLike = {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
};

export function loadWorkspace(
  storage: StorageLike | null,
  initial?: InstrumentRef,
  storageKey: string = WORKSPACE_STORAGE_KEY,
): LoadResult {
  if (!storage) {
    return { document: defaultDocument(DEFAULT_PRESET_ID, initial), source: "default" };
  }
  let raw: string | null = null;
  try {
    raw = storage.getItem(storageKey);
  } catch {
    raw = null;
  }
  return parseWorkspace(raw, initial);
}

export function saveWorkspace(
  storage: StorageLike | null,
  doc: WorkspaceDocument,
  storageKey: string = WORKSPACE_STORAGE_KEY,
): boolean {
  if (!storage) return false;
  try {
    storage.setItem(storageKey, serializeWorkspace(doc));
    return true;
  } catch {
    return false;
  }
}
