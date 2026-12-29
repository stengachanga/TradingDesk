import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { pluginContext, engineSnapshot } from "@/plugins/api";
import { registerExamplePlugin } from "@/plugins/example";
import {
  listPlugins,
  subscribePlugins,
  unregisterPlugin,
} from "@/plugins/registry";
import type { LiveQuote } from "@/lib/quotes";
import type { WatchlistRow } from "@/lib/watchlist";

type Props = {
  instrument: WatchlistRow;
  quote?: LiveQuote;
};

export function PluginSlot({ instrument, quote }: Props) {
  const plugins = useSyncExternalStore(
    subscribePlugins,
    listPlugins,
    listPlugins,
  );
  const plugin = plugins[0] ?? null;
  const hostRef = useRef<HTMLDivElement>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const host = hostRef.current;
    if (!host || !plugin) return;
    const ctx = pluginContext(engineSnapshot(instrument, quote));
    let unmount: void | (() => void);
    try {
      unmount = plugin.mount(host, ctx);
      setError(null);
    } catch (err) {
      host.replaceChildren();
      setError(err instanceof Error ? err.message : "Ошибка модуля");
    }
    return () => {
      try {
        unmount?.();
      } catch {
        /* plugin unmount is best-effort */
      }
      host.replaceChildren();
    };
  }, [plugin, instrument, quote]);

  function loadExample() {
    setBusy(true);
    setError(null);
    try {
      registerExamplePlugin();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Не удалось загрузить");
    } finally {
      setBusy(false);
    }
  }

  function unload() {
    if (plugin) unregisterPlugin(plugin.id);
  }

  return (
    <div className="flex h-full min-h-0 flex-col" data-testid="plugin-slot">
      <div className="flex h-7 shrink-0 items-center justify-between gap-2 border-b border-[var(--color-line)] bg-[var(--color-panel)] px-3 text-[11px]">
        <span className="font-semibold uppercase tracking-[0.14em] text-[var(--color-muted)]">
          Плагин
        </span>
        {plugin ? (
          <span className="truncate font-mono" data-testid="plugin-module-name">
            {plugin.title}
          </span>
        ) : (
          <span className="text-[var(--color-muted)]" data-testid="plugin-empty">
            Модуль не загружен
          </span>
        )}
      </div>
      <div className="min-h-0 flex-1 overflow-auto px-3 py-3">
        {plugin ? (
          <>
            <div
              ref={hostRef}
              data-testid="plugin-host"
              className="min-h-[4rem]"
            />
            {error && (
              <p className="mt-2 text-[11px] text-[var(--color-ask)]">{error}</p>
            )}
            <button
              type="button"
              data-testid="plugin-unload"
              onClick={unload}
              className="mt-3 rounded-sm border border-[var(--color-line)] px-2 py-0.5 text-[11px] text-[var(--color-text)] hover:bg-[var(--color-panel-2)]"
            >
              Выгрузить
            </button>
          </>
        ) : (
          <div className="flex flex-col gap-3">
            <p
              className="text-[12px] leading-snug text-[var(--color-muted)]"
              data-testid="plugin-empty-copy"
            >
              Модуль не загружен. Локальный пример регистрирует панель через
              API терминала. Магазина нет; сеть и брокер модулю недоступны.
            </p>
            {error && (
              <p className="text-[11px] text-[var(--color-ask)]">{error}</p>
            )}
            <button
              type="button"
              data-testid="plugin-load-example"
              disabled={busy}
              onClick={loadExample}
              className="w-fit rounded-sm border border-[var(--color-line)] px-2 py-0.5 text-[11px] text-[var(--color-text)] hover:bg-[var(--color-panel-2)] disabled:opacity-50"
            >
              Загрузить пример
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
