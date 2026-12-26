/**
 * Symbol linking channels (V2-2). Pure functions, unit-tested with node:test.
 *
 * A panel is either unlinked ("none") and keeps its own instrument, or joined
 * to a colour channel. Selecting a ticker in any panel of channel X updates
 * every panel on channel X; panels on "none" or on another channel do not move.
 */
import type { WatchlistRow } from "../lib/watchlist.ts";

export const LINK_CHANNELS = ["none", "blue", "green", "amber"] as const;
export type LinkChannel = (typeof LINK_CHANNELS)[number];
export type ColorChannel = Exclude<LinkChannel, "none">;

export const LINK_CHANNEL_LABELS: Record<LinkChannel, string> = {
  none: "Без связи",
  blue: "Синий",
  green: "Зелёный",
  amber: "Янтарный",
};

export const LINK_CHANNEL_COLORS: Record<LinkChannel, string> = {
  none: "transparent",
  blue: "#3d9cf0",
  green: "#3ecf8e",
  amber: "#f0b43d",
};

export function isLinkChannel(value: unknown): value is LinkChannel {
  return (
    typeof value === "string" &&
    (LINK_CHANNELS as readonly string[]).includes(value)
  );
}

export type InstrumentRef = WatchlistRow;

export type LinkState = {
  /** Current instrument of each colour channel. */
  channels: Record<ColorChannel, InstrumentRef>;
  /** Own instrument of each unlinked panel, by panel id. */
  local: Record<string, InstrumentRef>;
};

export function isInstrumentRef(value: unknown): value is InstrumentRef {
  if (!value || typeof value !== "object") return false;
  const v = value as Record<string, unknown>;
  return (
    typeof v.ticker === "string" &&
    v.ticker.length > 0 &&
    v.ticker.length <= 64 &&
    typeof v.venue === "string" &&
    v.venue.length > 0 &&
    v.venue.length <= 32 &&
    typeof v.name === "string" &&
    v.name.length <= 256
  );
}

export function sameInstrument(a: InstrumentRef, b: InstrumentRef): boolean {
  return a.ticker === b.ticker && a.venue === b.venue;
}

export function createLinkState(initial: InstrumentRef): LinkState {
  return {
    channels: { blue: initial, green: initial, amber: initial },
    local: {},
  };
}

export type PanelLink = { panelId: string; link: LinkChannel };

/** Instrument a panel shows right now. */
export function resolveInstrument(
  state: LinkState,
  panel: PanelLink,
  fallback: InstrumentRef,
): InstrumentRef {
  if (panel.link === "none") {
    return state.local[panel.panelId] ?? fallback;
  }
  return state.channels[panel.link];
}

/**
 * User picked an instrument in `panel`. Returns the next link state.
 * Linked panel: the channel changes (all panels on it follow).
 * Unlinked panel: only its own instrument changes.
 */
export function selectInstrument(
  state: LinkState,
  panel: PanelLink,
  instrument: InstrumentRef,
): LinkState {
  if (panel.link === "none") {
    return {
      channels: state.channels,
      local: { ...state.local, [panel.panelId]: instrument },
    };
  }
  return {
    channels: { ...state.channels, [panel.link]: instrument },
    local: state.local,
  };
}

/**
 * Panel changes its channel. Joining a colour channel adopts that channel's
 * instrument. Leaving to "none" keeps the instrument the panel was showing,
 * so the view does not jump.
 */
export function changePanelChannel(
  state: LinkState,
  panel: PanelLink,
  next: LinkChannel,
  fallback: InstrumentRef,
): LinkState {
  if (next === "none") {
    const shown = resolveInstrument(state, panel, fallback);
    return {
      channels: state.channels,
      local: { ...state.local, [panel.panelId]: shown },
    };
  }
  return state;
}

/** Drop local instruments of panels that no longer exist. */
export function pruneLocal(state: LinkState, livePanelIds: Set<string>): LinkState {
  const local: Record<string, InstrumentRef> = {};
  for (const [id, value] of Object.entries(state.local)) {
    if (livePanelIds.has(id)) local[id] = value;
  }
  return { channels: state.channels, local };
}
