/**
 * Terminal plugin API (P2-5). A local module registers a panel. The context
 * is a frozen engine snapshot: ticker/venue/last. No broker, no tokens, no
 * fetch helpers. Isolation of in-process JS is later (robots); this skeleton
 * simply does not hand the plugin a network or order surface.
 */

export const PLUGIN_API_VERSION = "1";

export type EngineSnapshot = {
  ticker: string;
  venue: string;
  name: string;
  last: string | null;
};

export type PluginContext = {
  version: string;
  engine: EngineSnapshot;
};

export type DeskPlugin = {
  id: string;
  title: string;
  version?: string;
  /**
   * Mount into a host element. Return an unmount function. The plugin MUST
   * NOT call fetch or broker APIs; context has no such methods.
   */
  mount: (host: HTMLElement, ctx: PluginContext) => void | (() => void);
};

export type InstrumentLike = {
  ticker: string;
  venue: string;
  name: string;
};

export type QuoteLike = {
  last?: string | null;
};

const ENGINE_KEYS = ["ticker", "venue", "name", "last"] as const;
const CONTEXT_KEYS = ["version", "engine"] as const;

export function engineSnapshot(
  instrument: InstrumentLike,
  quote?: QuoteLike | null,
): EngineSnapshot {
  return Object.freeze({
    ticker: instrument.ticker,
    venue: instrument.venue,
    name: instrument.name,
    last: quote?.last ?? null,
  });
}

export function pluginContext(engine: EngineSnapshot): PluginContext {
  return Object.freeze({
    version: PLUGIN_API_VERSION,
    engine: Object.freeze({ ...engine }),
  });
}

export function contextKeys(ctx: PluginContext): string[] {
  return Object.keys(ctx).sort();
}

export function engineKeys(engine: EngineSnapshot): string[] {
  return Object.keys(engine).sort();
}

/** Keys the skeleton API is allowed to expose. Anything else is a leak. */
export const ALLOWED_CONTEXT_KEYS: readonly string[] = CONTEXT_KEYS;
export const ALLOWED_ENGINE_KEYS: readonly string[] = ENGINE_KEYS;
