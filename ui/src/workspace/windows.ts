/**
 * Multi-window context and transport (V2-4). Pure helpers are unit-tested with
 * node:test; Tauri calls are dynamic imports so the browser preview keeps working.
 *
 * C2: secondary windows are native Tauri windows created by Rust
 * (WebviewWindowBuilder, labels desk-win-*). The UI never calls window.open.
 */
import type { InstrumentRef, LinkState } from "./linking.ts";
import { isInstrumentRef } from "./linking.ts";
import {
  DEFAULT_PRESET_ID,
  buildPresetLayout,
  isPresetId,
  PRESETS,
  type PresetId,
} from "./presets.ts";
import { WIDGET_REGISTRY, isWidgetId, type WidgetId } from "./registry.ts";

export const MAIN_WINDOW_LABEL = "main";
export const SECONDARY_PREFIX = "desk-win-";
export const RECOMMENDED_MAX_WINDOWS = 4;
export const LINK_EVENT = "desk-link-channel";
export const WINDOWS_EVENT = "desk-windows-changed";

export type WindowRole = "main" | "workspace" | "widget";

export type DetachedSpec = {
  kind: "workspace" | "widget";
  widget?: WidgetId;
  panelId?: string;
  link?: string;
  presetId?: PresetId;
  interval?: string;
  instrument?: InstrumentRef;
};

export type WindowContext = {
  native: boolean;
  label: string;
  role: WindowRole;
  detached: DetachedSpec | null;
};

export function isSecondaryLabel(label: unknown): label is string {
  return (
    typeof label === "string" &&
    label.startsWith(SECONDARY_PREFIX) &&
    label.length > SECONDARY_PREFIX.length &&
    label.length <= SECONDARY_PREFIX.length + 32 &&
    /^[A-Za-z0-9_-]+$/.test(label.slice(SECONDARY_PREFIX.length))
  );
}

export function parseDetached(value: unknown): DetachedSpec | null {
  let raw: unknown = value;
  if (typeof raw === "string") {
    try {
      raw = JSON.parse(raw);
    } catch {
      return null;
    }
  }
  if (!raw || typeof raw !== "object") return null;
  const v = raw as Record<string, unknown>;
  const kind = v.kind === "widget" ? "widget" : "workspace";
  const spec: DetachedSpec = { kind };
  if (isWidgetId(v.widget)) spec.widget = v.widget;
  if (typeof v.panelId === "string" && v.panelId.length <= 128) spec.panelId = v.panelId;
  if (typeof v.link === "string") spec.link = v.link;
  if (isPresetId(v.presetId)) spec.presetId = v.presetId;
  if (typeof v.interval === "string") spec.interval = v.interval;
  if (isInstrumentRef(v.instrument)) spec.instrument = v.instrument;
  if (kind === "widget" && !spec.widget) spec.kind = "workspace";
  return spec;
}

/** Window identity from the URL query (?deskWindow=desk-win-1&deskRole=widget). */
export function contextFromSearch(search: string): WindowContext {
  const params = new URLSearchParams(search.startsWith("?") ? search.slice(1) : search);
  const label = params.get("deskWindow");
  if (!isSecondaryLabel(label)) {
    return { native: false, label: MAIN_WINDOW_LABEL, role: "main", detached: null };
  }
  const detached = parseDetached(params.get("deskDetached"));
  const roleParam = params.get("deskRole");
  const role: WindowRole =
    roleParam === "widget" || detached?.kind === "widget" ? "widget" : "workspace";
  return { native: false, label, role, detached };
}

export function isTauriRuntime(): boolean {
  return (
    typeof window !== "undefined" &&
    Boolean((window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__)
  );
}

async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

export async function readWindowContext(): Promise<WindowContext> {
  const fromUrl =
    typeof window !== "undefined"
      ? contextFromSearch(window.location.search)
      : contextFromSearch("");
  if (!isTauriRuntime()) return fromUrl;
  try {
    const ctx = await invoke<{
      native: boolean;
      label: string;
      role: WindowRole;
      detached: unknown;
    }>("window_context");
    const label = ctx.label === MAIN_WINDOW_LABEL || isSecondaryLabel(ctx.label) ? ctx.label : fromUrl.label;
    return {
      native: true,
      label,
      role: label === MAIN_WINDOW_LABEL ? "main" : ctx.role === "widget" ? "widget" : "workspace",
      detached: parseDetached(ctx.detached) ?? fromUrl.detached,
    };
  } catch {
    return { ...fromUrl, native: true };
  }
}

export type WindowSummary = {
  label: string;
  title: string;
  role: WindowRole;
  open: boolean;
  monitorId?: string | null;
  detached?: DetachedSpec | null;
};

export type WindowsSnapshot = {
  windows: WindowSummary[];
  openCount: number;
  recommendedMax: number;
  monitors: { id: string; primary: boolean; width: number; height: number }[];
  loadNote?: string | null;
};

export type OpenDetachedRequest = DetachedSpec & {
  title?: string;
  monitorId?: string;
};

export async function listWindows(): Promise<WindowsSnapshot | null> {
  if (!isTauriRuntime()) return null;
  try {
    return await invoke<WindowsSnapshot>("windows_list");
  } catch {
    return null;
  }
}

export type OpenResult = { ok: boolean; message: string };

export const BROWSER_DETACH_NOTICE =
  "Отдельные окна доступны только в приложении Desk Terminal (Tauri); в браузере всплывающие окна отключены (C2). Цветовые каналы синхронизируются между вкладками через локальный бэкенд.";

export async function openDetachedWindow(request: OpenDetachedRequest): Promise<OpenResult> {
  if (!isTauriRuntime()) {
    return { ok: false, message: BROWSER_DETACH_NOTICE };
  }
  try {
    const snapshot = await invoke<WindowsSnapshot>("window_open_detached", { request });
    const opened = snapshot.windows.filter((w) => w.open && w.label !== MAIN_WINDOW_LABEL);
    const label = opened.length ? opened[opened.length - 1].label : "desk-win-*";
    const warn =
      snapshot.openCount > RECOMMENDED_MAX_WINDOWS
        ? ` Открыто окон: ${snapshot.openCount}; рекомендуется не больше ${RECOMMENDED_MAX_WINDOWS} (память WebView).`
        : "";
    return { ok: true, message: `Открыто нативное окно ${label}.${warn}` };
  } catch (err) {
    return { ok: false, message: `Не удалось открыть окно: ${String(err)}` };
  }
}

export async function focusWindow(label: string): Promise<void> {
  if (!isTauriRuntime()) return;
  try {
    await invoke("window_focus", { label });
  } catch {
    /* window may have closed */
  }
}

export async function closeWindow(label: string): Promise<void> {
  if (!isTauriRuntime() || !isSecondaryLabel(label)) return;
  try {
    await invoke("window_close", { label });
  } catch {
    /* ignore */
  }
}

export async function resetWindowLayout(): Promise<OpenResult> {
  if (!isTauriRuntime()) {
    return {
      ok: true,
      message: "В браузере нет нативных окон: раскладка окон хранится только в приложении Desk Terminal.",
    };
  }
  try {
    await invoke("windows_reset_layout");
    return { ok: true, message: "Дополнительные окна закрыты, раскладка окон сброшена." };
  } catch (err) {
    return { ok: false, message: `Сброс окон не выполнен: ${String(err)}` };
  }
}

/** localStorage key of the workspace document for this window. */
export function workspaceStorageKey(baseKey: string, ctx: Pick<WindowContext, "label">): string {
  return ctx.label === MAIN_WINDOW_LABEL ? baseKey : `${baseKey}.${ctx.label}`;
}

/** Initial single-widget layout for a detached widget window. */
export function detachedWidgetLayout(spec: DetachedSpec) {
  const widget = spec.widget && isWidgetId(spec.widget) ? spec.widget : "W-chart";
  const meta = WIDGET_REGISTRY[widget];
  const link =
    spec.link === "blue" || spec.link === "green" || spec.link === "amber"
      ? spec.link
      : meta.symbolAware
        ? "blue"
        : "none";
  const layout = buildPresetLayout({
    id: DEFAULT_PRESET_ID,
    title: meta.title,
    description: "",
    panels: [
      {
        id: spec.panelId ?? `${widget}-detached`,
        widget,
        link,
        ...(spec.interval === "1m" || spec.interval === "5m" || spec.interval === "1h" || spec.interval === "D"
          ? { interval: spec.interval }
          : {}),
        ...(spec.instrument ? { instrument: spec.instrument } : {}),
      },
    ],
  });
  // dockview expects a branch at the grid root; wrap the single leaf.
  const root = layout.grid.root as unknown as { type: string };
  if (root.type === "leaf") {
    layout.grid.root = {
      type: "branch",
      data: [layout.grid.root],
    } as unknown as typeof layout.grid.root;
  }
  return layout;
}

export function detachedPresetLayout(spec: DetachedSpec | null) {
  const preset = spec?.presetId && isPresetId(spec.presetId) ? spec.presetId : DEFAULT_PRESET_ID;
  return { presetId: preset, layout: buildPresetLayout(PRESETS[preset]) };
}

export type LinkMessage = {
  type: "link";
  origin: string;
  channel: "blue" | "green" | "amber";
  instrument: InstrumentRef;
  /** Sender clock, used only for ordering messages from the same origin. */
  seq: number;
};

export function isColorChannel(value: unknown): value is LinkMessage["channel"] {
  return value === "blue" || value === "green" || value === "amber";
}

export function parseLinkMessage(value: unknown): LinkMessage | null {
  if (!value || typeof value !== "object") return null;
  const v = value as Record<string, unknown>;
  if (v.type !== "link") return null;
  if (typeof v.origin !== "string" || !v.origin) return null;
  if (!isColorChannel(v.channel)) return null;
  if (!isInstrumentRef(v.instrument)) return null;
  const seq = typeof v.seq === "number" && Number.isFinite(v.seq) ? v.seq : 0;
  return { type: "link", origin: v.origin, channel: v.channel, instrument: v.instrument, seq };
}

/**
 * Apply a remote channel message. Returns the same state object when nothing
 * changes, so callers can skip re-broadcasting (no feedback loop).
 * Messages from this window are ignored.
 */
export function applyRemoteLink(
  state: LinkState,
  message: LinkMessage,
  selfId: string,
): LinkState {
  if (message.origin === selfId) return state;
  const current = state.channels[message.channel];
  if (
    current &&
    current.ticker === message.instrument.ticker &&
    current.venue === message.instrument.venue
  ) {
    return state;
  }
  return {
    channels: { ...state.channels, [message.channel]: message.instrument },
    local: state.local,
  };
}

/** Drop stale messages from the same origin (out-of-order delivery). */
export function createSeqTracker() {
  const seen = new Map<string, number>();
  return (message: LinkMessage): boolean => {
    // seq 0 marks backend snapshots, whose revision is not comparable with
    // per-sender counters; they are applied idempotently instead.
    if (message.seq === 0) return true;
    const last = seen.get(message.origin);
    if (last !== undefined && message.seq <= last) return false;
    seen.set(message.origin, message.seq);
    return true;
  };
}
