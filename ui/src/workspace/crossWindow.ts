/**
 * Cross-window colour-channel synchronisation (V2-4).
 *
 * Transports:
 * - desktop (Tauri): Rust relays `desk-link-channel` events to every window;
 * - browser / dev: BroadcastChannel between tabs of the same origin, plus the
 *   backend link bus (`GET/POST /api/windows/links`) which also covers windows
 *   that do not share a BroadcastChannel.
 *
 * Feedback loops are avoided because a window ignores messages with its own
 * origin, applies a remote change without re-publishing it, and the backend
 * does not bump the revision when the instrument is unchanged.
 */
import type { LinkMessage } from "./windows.ts";
import { LINK_EVENT, isTauriRuntime, parseLinkMessage } from "./windows.ts";
import { isInstrumentRef, type InstrumentRef } from "./linking.ts";

export const BROADCAST_CHANNEL_NAME = "tradingdesk.links.v1";
export const LINKS_ENDPOINT = "/api/windows/links";

export type LinkListener = (message: LinkMessage) => void;

export type LinkTransport = {
  publish: (message: LinkMessage) => void;
  close: () => void;
  /** Pull the backend snapshot (used on startup and as a fallback). */
  pull: () => Promise<BackendLinks | null>;
};

export type BackendLinks = {
  revision: number;
  channels: Partial<Record<LinkMessage["channel"], { instrument: InstrumentRef; revision: number; origin: string }>>;
};

export function parseBackendLinks(value: unknown): BackendLinks | null {
  if (!value || typeof value !== "object") return null;
  const v = value as Record<string, unknown>;
  if (typeof v.revision !== "number") return null;
  const channels: BackendLinks["channels"] = {};
  const raw = v.channels && typeof v.channels === "object" ? (v.channels as Record<string, unknown>) : {};
  for (const channel of ["blue", "green", "amber"] as const) {
    const entry = raw[channel];
    if (!entry || typeof entry !== "object") continue;
    const e = entry as Record<string, unknown>;
    if (!isInstrumentRef(e.instrument)) continue;
    channels[channel] = {
      instrument: e.instrument,
      revision: typeof e.revision === "number" ? e.revision : 0,
      origin: typeof e.origin === "string" ? e.origin : "",
    };
  }
  return { revision: v.revision, channels };
}

/** Convert backend channel entries that came from other windows into messages. */
export function backendLinksToMessages(links: BackendLinks, selfId: string): LinkMessage[] {
  const out: LinkMessage[] = [];
  for (const channel of ["blue", "green", "amber"] as const) {
    const entry = links.channels[channel];
    if (!entry || entry.origin === selfId) continue;
    out.push({
      type: "link",
      origin: entry.origin || "backend",
      channel,
      instrument: entry.instrument,
      seq: entry.revision,
    });
  }
  return out;
}

async function postBackend(message: LinkMessage): Promise<void> {
  try {
    await fetch(LINKS_ENDPOINT, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        channel: message.channel,
        instrument: message.instrument,
        origin: message.origin,
      }),
    });
  } catch {
    /* backend offline: BroadcastChannel / Tauri events still work */
  }
}

async function getBackend(): Promise<BackendLinks | null> {
  try {
    const response = await fetch(LINKS_ENDPOINT);
    if (!response.ok) return null;
    return parseBackendLinks(await response.json());
  } catch {
    return null;
  }
}

export function openLinkTransport(selfId: string, onMessage: LinkListener): LinkTransport {
  const cleanups: (() => void)[] = [];
  const deliver = (raw: unknown) => {
    const message = parseLinkMessage(raw);
    if (message && message.origin !== selfId) onMessage(message);
  };

  let channel: BroadcastChannel | null = null;
  if (typeof BroadcastChannel !== "undefined") {
    try {
      channel = new BroadcastChannel(BROADCAST_CHANNEL_NAME);
      channel.onmessage = (event: MessageEvent) => deliver(event.data);
      cleanups.push(() => channel?.close());
    } catch {
      channel = null;
    }
  }

  let tauriEmit: ((message: LinkMessage) => void) | null = null;
  if (isTauriRuntime()) {
    tauriEmit = (message) => {
      void import("@tauri-apps/api/core")
        .then(({ invoke }) => invoke("links_publish", { message }))
        .catch(() => undefined);
    };
    let unlisten: (() => void) | null = null;
    let closed = false;
    void import("@tauri-apps/api/event")
      .then(({ listen }) =>
        listen<unknown>(LINK_EVENT, (event) => deliver(event.payload)).then((fn) => {
          if (closed) fn();
          else unlisten = fn;
        }),
      )
      .catch(() => undefined);
    cleanups.push(() => {
      closed = true;
      unlisten?.();
    });
  }

  return {
    publish: (message) => {
      try {
        channel?.postMessage(message);
      } catch {
        /* ignore */
      }
      tauriEmit?.(message);
      void postBackend(message);
    },
    close: () => {
      for (const fn of cleanups) fn();
    },
    pull: getBackend,
  };
}
