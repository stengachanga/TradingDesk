import { registerPlugin, unregisterPlugin } from "./registry.ts";

export const EXAMPLE_PLUGIN_ID = "desk.example";
export const EXAMPLE_PLUGIN_TITLE = "Пример: снимок engine";

export function registerExamplePlugin(): void {
  registerPlugin({
    id: EXAMPLE_PLUGIN_ID,
    title: EXAMPLE_PLUGIN_TITLE,
    version: "0.1.0",
    mount(host, ctx) {
      host.replaceChildren();
      const title = document.createElement("div");
      title.className = "font-mono text-[13px] text-[var(--color-text)]";
      title.setAttribute("data-testid", "plugin-engine-symbol");
      title.textContent = `${ctx.engine.ticker} · ${ctx.engine.venue}`;
      const last = document.createElement("div");
      last.className = "mt-1 font-mono text-[12px] text-[var(--color-muted)]";
      last.textContent = `last ${ctx.engine.last ?? "—"}`;
      const note = document.createElement("p");
      note.className = "mt-3 text-[11px] leading-snug text-[var(--color-muted)]";
      note.textContent =
        "Только engine. Сеть и брокер этому модулю недоступны.";
      host.append(title, last, note);
    },
  });
}

export function unregisterExamplePlugin(): void {
  unregisterPlugin(EXAMPLE_PLUGIN_ID);
}
