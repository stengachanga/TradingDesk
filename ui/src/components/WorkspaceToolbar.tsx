import { useEffect, useRef, useState } from "react";
import { PRESET_LIST, type PresetId } from "@/workspace/presets";
import { WIDGET_LIST, type WidgetId } from "@/workspace/registry";
import type { WindowSummary } from "@/workspace/windows";

export type WindowControls = {
  label: string;
  secondary: boolean;
  native: boolean;
  windows: WindowSummary[];
  onNewWindow: () => void;
  onDetachPanel: () => void;
  onFocusWindow: (label: string) => void;
  onCloseWindow: (label: string) => void;
  onResetWindows: () => void;
};

type Props = {
  presetId: PresetId | null;
  onPreset: (id: PresetId) => void;
  onReset: () => void;
  onAddWidget: (id: WidgetId) => void;
  onExport: () => void;
  onImportFile: (file: File) => void;
  windowControls?: WindowControls;
};

export function WorkspaceToolbar({
  presetId,
  onPreset,
  onReset,
  onAddWidget,
  onExport,
  onImportFile,
  windowControls,
}: Props) {
  const [open, setOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);
  const [windowsOpen, setWindowsOpen] = useState(false);
  const windowsRef = useRef<HTMLDivElement>(null);
  const fileRef = useRef<HTMLInputElement>(null);
  const layoutRef = useRef<HTMLDivElement>(null);
  const [layoutOpen, setLayoutOpen] = useState(false);

  useEffect(() => {
    if (!layoutOpen) return;
    const close = (event: MouseEvent) => {
      if (!layoutRef.current?.contains(event.target as Node)) setLayoutOpen(false);
    };
    const esc = (event: KeyboardEvent) => {
      if (event.key === "Escape") setLayoutOpen(false);
    };
    window.addEventListener("mousedown", close);
    window.addEventListener("keydown", esc);
    return () => {
      window.removeEventListener("mousedown", close);
      window.removeEventListener("keydown", esc);
    };
  }, [layoutOpen]);

  useEffect(() => {
    if (!windowsOpen) return;
    const close = (event: MouseEvent) => {
      if (!windowsRef.current?.contains(event.target as Node)) setWindowsOpen(false);
    };
    const esc = (event: KeyboardEvent) => {
      if (event.key === "Escape") setWindowsOpen(false);
    };
    window.addEventListener("mousedown", close);
    window.addEventListener("keydown", esc);
    return () => {
      window.removeEventListener("mousedown", close);
      window.removeEventListener("keydown", esc);
    };
  }, [windowsOpen]);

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
        <span className="hidden whitespace-nowrap 2xl:inline">Рабочий стол</span>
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
      {windowControls && (
        <div className="relative flex items-center gap-1.5" ref={windowsRef}>
          {windowControls.secondary && (
            <span
              className="desk-window-badge"
              data-testid="window-label"
              title="Это дополнительное нативное окно"
            >
              Окно {windowControls.label}
            </span>
          )}
          <button
            type="button"
            className="desk-toolbar-button"
            data-testid="new-window"
            onClick={() => {
              setWindowsOpen(false);
              windowControls.onNewWindow();
            }}
            title="Открыть рабочий стол в новом нативном окне (Tauri)"
          >
            Новое окно
          </button>
          <button
            type="button"
            className="desk-toolbar-button"
            aria-haspopup="menu"
            aria-expanded={windowsOpen}
            data-testid="windows-menu-button"
            onClick={() => setWindowsOpen((v) => !v)}
            title="Окна и мониторы"
          >
            Окна
            {windowControls.windows.filter((w) => w.open).length > 1
              ? " · " + windowControls.windows.filter((w) => w.open).length
              : ""}
          </button>
          {windowsOpen && (
            <div className="desk-menu desk-windows-menu" role="menu" data-testid="windows-menu">
              <button
                type="button"
                role="menuitem"
                data-testid="detach-panel"
                onClick={() => {
                  windowControls.onDetachPanel();
                  setWindowsOpen(false);
                }}
              >
                <span className="text-[12px] text-[var(--color-text)]">
                  Вынести активную панель в окно
                </span>
                <span className="text-[10px] text-[var(--color-muted)]">
                  Нативное окно Tauri с этим виджетом
                </span>
              </button>
              <button
                type="button"
                role="menuitem"
                data-testid="new-workspace-window"
                onClick={() => {
                  windowControls.onNewWindow();
                  setWindowsOpen(false);
                }}
              >
                <span className="text-[12px] text-[var(--color-text)]">
                  Новый рабочий стол в окне
                </span>
                <span className="text-[10px] text-[var(--color-muted)]">
                  Отдельное окно для другого монитора
                </span>
              </button>
              {windowControls.native && windowControls.windows.length > 0 && (
                <div className="desk-windows-list" data-testid="windows-list">
                  {windowControls.windows.map((w) => (
                    <div key={w.label} className="desk-windows-row">
                      <button
                        type="button"
                        role="menuitem"
                        className="desk-windows-focus"
                        onClick={() => windowControls.onFocusWindow(w.label)}
                        title="Перейти к окну"
                      >
                        <span className="font-mono text-[11px]">{w.label}</span>
                        <span className="text-[10px] text-[var(--color-muted)]">
                          {w.open ? "открыто" : "закрыто"}
                          {w.monitorId ? " · " + w.monitorId : ""}
                        </span>
                      </button>
                      {w.label !== "main" && w.open && (
                        <button
                          type="button"
                          className="desk-windows-close"
                          aria-label={"Закрыть окно " + w.label}
                          onClick={() => windowControls.onCloseWindow(w.label)}
                        >
                          ×
                        </button>
                      )}
                    </div>
                  ))}
                </div>
              )}
              {!windowControls.native && (
                <p className="px-2 py-1 text-[10px] text-[var(--color-muted)]" data-testid="windows-browser-note">
                  Браузерный режим: нативные окна недоступны, каналы синхронизируются между вкладками.
                </p>
              )}
              <button
                type="button"
                role="menuitem"
                data-testid="reset-windows"
                onClick={() => {
                  windowControls.onResetWindows();
                  setWindowsOpen(false);
                }}
              >
                <span className="text-[12px] text-[var(--color-text)]">
                  Сбросить раскладку окон
                </span>
                <span className="text-[10px] text-[var(--color-muted)]">
                  Закрыть дополнительные окна и забыть их геометрию
                </span>
              </button>
            </div>
          )}
        </div>
      )}
      <button
        type="button"
        className="desk-toolbar-button"
        data-testid="reset-layout"
        onClick={onReset}
        title="Вернуть пресет «Терминал MVP»"
      >
        Сброс
      </button>
      <div className="relative 2xl:hidden" ref={layoutRef}>
        <button
          type="button"
          className="desk-toolbar-button"
          aria-haspopup="menu"
          aria-expanded={layoutOpen}
          aria-label="Экспорт и импорт раскладки"
          data-testid="layout-more"
          title="Экспорт и импорт раскладки"
          onClick={() => setLayoutOpen((v) => !v)}
        >
          ⋯
        </button>
        {layoutOpen && (
          <div className="desk-menu" role="menu" data-testid="layout-more-menu">
            <button
              type="button"
              role="menuitem"
              data-testid="export-layout-menu"
              onClick={() => {
                onExport();
                setLayoutOpen(false);
              }}
            >
              <span className="text-[12px] text-[var(--color-text)]">Экспорт</span>
            </button>
            <button
              type="button"
              role="menuitem"
              data-testid="import-layout-menu"
              onClick={() => {
                fileRef.current?.click();
                setLayoutOpen(false);
              }}
            >
              <span className="text-[12px] text-[var(--color-text)]">Импорт</span>
            </button>
          </div>
        )}
      </div>
      <button
        type="button"
        className="desk-toolbar-button hidden 2xl:inline-block"
        data-testid="export-layout"
        onClick={onExport}
        title="Скачать раскладку JSON без секретов"
      >
        Экспорт
      </button>
      <button
        type="button"
        className="desk-toolbar-button hidden 2xl:inline-block"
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
