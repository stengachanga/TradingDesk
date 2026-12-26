import { useEffect, useRef, useState } from "react";
import { PRESET_LIST, type PresetId } from "@/workspace/presets";
import { WIDGET_LIST, type WidgetId } from "@/workspace/registry";

type Props = {
  presetId: PresetId | null;
  onPreset: (id: PresetId) => void;
  onReset: () => void;
  onAddWidget: (id: WidgetId) => void;
  onExport: () => void;
  onImportFile: (file: File) => void;
};

export function WorkspaceToolbar({
  presetId,
  onPreset,
  onReset,
  onAddWidget,
  onExport,
  onImportFile,
}: Props) {
  const [open, setOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);
  const fileRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!open) return;
    const close = (event: MouseEvent) => {
      if (!menuRef.current?.contains(event.target as Node)) setOpen(false);
    };
    const esc = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };
    window.addEventListener("mousedown", close);
    window.addEventListener("keydown", esc);
    return () => {
      window.removeEventListener("mousedown", close);
      window.removeEventListener("keydown", esc);
    };
  }, [open]);

  return (
    <div className="flex items-center gap-1.5" data-testid="workspace-toolbar">
      <label className="flex items-center gap-1 text-[11px] text-[var(--color-muted)]">
        <span className="hidden whitespace-nowrap lg:inline">Рабочий стол</span>
        <select
          aria-label="Пресет рабочего стола"
          data-testid="preset-select"
          className="desk-toolbar-button"
          value={presetId ?? "custom"}
          onChange={(event) => {
            const value = event.target.value;
            const preset = PRESET_LIST.find((item) => item.id === value);
            if (preset) onPreset(preset.id);
          }}
        >
          {presetId === null && <option value="custom">Своя раскладка</option>}
          {PRESET_LIST.map((preset) => (
            <option key={preset.id} value={preset.id} title={preset.description}>
              {preset.title}
            </option>
          ))}
        </select>
      </label>
      <div className="relative" ref={menuRef}>
        <button
          type="button"
          className="desk-toolbar-button"
          aria-haspopup="menu"
          aria-expanded={open}
          data-testid="add-widget"
          onClick={() => setOpen((v) => !v)}
        >
          + Виджет
        </button>
        {open && (
          <div className="desk-menu" role="menu" data-testid="widget-menu">
            {WIDGET_LIST.map((widget) => (
              <button
                key={widget.id}
                type="button"
                role="menuitem"
                data-widget-id={widget.id}
                onClick={() => {
                  onAddWidget(widget.id);
                  setOpen(false);
                }}
              >
                <span className="text-[12px] text-[var(--color-text)]">
                  {widget.title}
                </span>
                <span className="text-[10px] text-[var(--color-muted)]">
                  {widget.id} · {widget.description}
                </span>
              </button>
            ))}
          </div>
        )}
      </div>
      <button
        type="button"
        className="desk-toolbar-button"
        data-testid="reset-layout"
        onClick={onReset}
        title="Вернуть пресет «Терминал MVP»"
      >
        Сбросить раскладку
      </button>
      <button
        type="button"
        className="desk-toolbar-button hidden md:inline-block"
        data-testid="export-layout"
        onClick={onExport}
        title="Скачать раскладку JSON без секретов"
      >
        Экспорт
      </button>
      <button
        type="button"
        className="desk-toolbar-button hidden md:inline-block"
        data-testid="import-layout"
        onClick={() => fileRef.current?.click()}
      >
        Импорт
      </button>
      <input
        ref={fileRef}
        type="file"
        accept="application/json,.json"
        className="hidden"
        data-testid="import-file"
        onChange={(event) => {
          const file = event.target.files?.[0];
          if (file) onImportFile(file);
          event.target.value = "";
        }}
      />
    </div>
  );
}
