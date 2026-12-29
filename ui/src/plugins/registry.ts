/**
 * In-memory plugin registry. No store, no remote install. A module that
 * imports this file and calls registerPlugin is "loaded"; unregisterPlugin
 * returns the slot to empty.
 */
import type { DeskPlugin } from "./api.ts";

const plugins = new Map<string, DeskPlugin>();
const listeners = new Set<() => void>();
/** Cached snapshot so useSyncExternalStore does not loop on a new array. */
let snapshot: DeskPlugin[] = [];

function notify(): void {
  snapshot = [...plugins.values()];
  for (const listener of listeners) listener();
}

export function registerPlugin(plugin: DeskPlugin): void {
  if (typeof plugin.id !== "string" || plugin.id.trim().length === 0) {
    throw new Error("plugin id is required");
  }
  if (typeof plugin.title !== "string" || plugin.title.trim().length === 0) {
    throw new Error("plugin title is required");
  }
  if (typeof plugin.mount !== "function") {
    throw new Error("plugin mount is required");
  }
  plugins.set(plugin.id, plugin);
  notify();
}

export function unregisterPlugin(id: string): void {
  if (plugins.delete(id)) notify();
}

export function getPlugin(id: string): DeskPlugin | undefined {
  return plugins.get(id);
}

export function listPlugins(): DeskPlugin[] {
  return snapshot;
}

export function subscribePlugins(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Test helper: drop every registered module. */
export function resetPlugins(): void {
  if (plugins.size === 0) return;
  plugins.clear();
  notify();
}
