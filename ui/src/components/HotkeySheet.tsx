import { TICKET_HOTKEYS, formatHotkeyKeys } from "@/lib/hotkeys";
import { BLOTTER_MODIFY_HOTKEYS } from "@/lib/order-modify";
import { SCALPER_HOTKEYS } from "@/lib/scalper";

export function HotkeySheet() {
  return (
    <div className="flex min-h-0 flex-1 flex-col" data-testid="hotkey-sheet">
      <div className="flex h-8 shrink-0 items-center justify-between gap-2 border-b border-[var(--color-line)] px-3 text-[11px]">
        <span className="font-medium uppercase tracking-wider text-[var(--color-muted)]">
          Горячие клавиши
        </span>
        <span className="text-[10px] text-[var(--color-muted)]">
          Тикет и стакан — только при фокусе
        </span>
      </div>
      <div className="min-h-0 flex-1 overflow-auto">
        <p className="px-3 py-2 text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
          Тикет
        </p>
        <table className="w-full border-collapse text-left text-[12px]">
          <thead className="sticky top-0 bg-[var(--color-panel)] text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
            <tr className="border-b border-[var(--color-line)]">
              <th className="px-3 py-1.5 font-normal">Действие</th>
              <th className="px-3 py-1.5 font-normal">Сочетание</th>
              <th className="px-3 py-1.5 font-normal">Что делает</th>
            </tr>
          </thead>
          <tbody>
            {TICKET_HOTKEYS.map((row) => (
              <tr
                key={row.action}
                data-hotkey-action={row.action}
                className="border-b border-[var(--color-line)]/60"
              >
                <td className="px-3 py-2 text-[var(--color-text)]">{row.label}</td>
                <td className="px-3 py-2">
                  <kbd className="rounded-sm border border-[var(--color-line)] bg-[var(--color-panel-2)] px-1.5 py-0.5 font-mono text-[11px]">
                    {formatHotkeyKeys(row.keys)}
                  </kbd>
                </td>
                <td className="px-3 py-2 text-[11px] leading-snug text-[var(--color-muted)]">
                  {row.description}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
        <p className="px-3 py-2 text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
          Стакан
        </p>
        <table className="w-full border-collapse text-left text-[12px]">
          <tbody>
            <tr className="border-b border-[var(--color-line)]/60" data-hotkey-action="qtyFromLevel">
              <td className="px-3 py-2 text-[var(--color-text)]">Объём с уровня</td>
              <td className="px-3 py-2">
                <kbd className="rounded-sm border border-[var(--color-line)] bg-[var(--color-panel-2)] px-1.5 py-0.5 font-mono text-[11px]">
                  клик Bid qty / Ask qty
                </kbd>
              </td>
              <td className="px-3 py-2 text-[11px] leading-snug text-[var(--color-muted)]">
                Пишет лоты уровня в связанный тикет. Заявку не отправляет.
              </td>
            </tr>
            {BLOTTER_MODIFY_HOTKEYS.map((row) => (
              <tr
                key={row.action}
                data-hotkey-action={row.action}
                className="border-b border-[var(--color-line)]/60"
              >
                <td className="px-3 py-2 text-[var(--color-text)]">{row.label}</td>
                <td className="px-3 py-2">
                  <kbd className="rounded-sm border border-[var(--color-line)] bg-[var(--color-panel-2)] px-1.5 py-0.5 font-mono text-[11px]">
                    {formatHotkeyKeys(row.keys)}
                  </kbd>
                </td>
                <td className="px-3 py-2 text-[11px] leading-snug text-[var(--color-muted)]">
                  {row.description}
                </td>
              </tr>
            ))}
            {SCALPER_HOTKEYS.map((row) => (
              <tr
                key={row.action}
                data-hotkey-action={row.action}
                className="border-b border-[var(--color-line)]/60"
              >
                <td className="px-3 py-2 text-[var(--color-text)]">{row.label}</td>
                <td className="px-3 py-2">
                  <kbd className="rounded-sm border border-[var(--color-line)] bg-[var(--color-panel-2)] px-1.5 py-0.5 font-mono text-[11px]">
                    {formatHotkeyKeys(row.keys)}
                  </kbd>
                </td>
                <td className="px-3 py-2 text-[11px] leading-snug text-[var(--color-muted)]">
                  {row.description}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
        <p className="px-3 py-2 text-[11px] leading-snug text-[var(--color-muted)]">
          Системные сочетания (копировать, вставить, закрыть вкладку, Alt+Tab, F5)
          не перехватываются. Live-замок не ослабляется: снятие всех заявок
          требует тот же opt-in, что кнопка «Отменить». Клик по цене стакана
          по-прежнему пишет только цену.
        </p>
      </div>
    </div>
  );
}
