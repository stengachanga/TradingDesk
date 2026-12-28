# ticket-hotkeys Specification

## Purpose

Хоткеи тикета (P2-3, `W-hotkeys`): при фокусе в заявке с клавиатуры запускаются preview, подтверждение place и снятие последней заявки. Список сочетаний виден в окне. Системные клавиши не захватываются. Скальперские хоткеи стакана не входят в этот срез.

## Requirements

### Requirement: Ticket keyboard actions require ticket focus

Сочетания тикета SHALL срабатывать только когда фокус находится внутри `W-ticket` / `OrderTicket`. Глобальный перехват на окне SHALL NOT использоваться. Повтор удерживаемой клавиши SHALL NOT запускать действие повторно.

#### Scenario: Focus outside the ticket

- **WHEN** фокус в вочлисте или в поле поиска и пользователь нажимает Ctrl+Enter
- **THEN** заявка не отправляется и preview не запускается

#### Scenario: Focus inside the ticket

- **WHEN** фокус в поле лотов или цены тикета и пользователь нажимает Enter
- **THEN** выполняется локальный preview, как по кнопке «Проверить»

### Requirement: Preview, place and cancel last from the keyboard

При фокусе в тикете Enter SHALL запускать preview, Ctrl+Enter (или ⌘+Enter) SHALL подтверждать place, Ctrl+Shift+Backspace SHALL снимать последнюю снимаемую заявку текущего счёта. Place с клавиатуры SHALL подчиняться тому же gating, что кнопка «Выставить»: live opt-in и успешный preview текущих стороны, лотов, цены и бумаги. Снятие с клавиатуры SHALL подчиняться тому же live opt-in, что кнопка «Отменить» в блоттере. Live-замок SHALL NOT ослабляться.

#### Scenario: Place without a successful preview

- **WHEN** live включён, preview не проходил для текущих параметров, фокус в тикете и пользователь нажимает Ctrl+Enter
- **THEN** `POST /api/place` не вызывается

#### Scenario: Place with live off

- **WHEN** `liveTrading` равен `false` и пользователь нажимает Ctrl+Enter в тикете
- **THEN** заявка не создаётся

#### Scenario: Cancel last with live on

- **WHEN** live включён, на счёте есть снимаемая заявка и пользователь нажимает Ctrl+Shift+Backspace в тикете
- **THEN** система вызывает `POST /api/cancel` для последней снимаемой заявки (предпочтительно только что выставленной, иначе самой новой по `createdAt`)

### Requirement: Shortcut list is visible

Виджет `W-hotkeys` (`HotkeySheet`) SHALL показывать таблицу действий и сочетаний. Компактный список тех же сочетаний SHALL быть виден в самом тикете. Реестр рабочих столов SHALL содержать `W-hotkeys` с русским заголовком «Горячие клавиши». Пресет «Терминал MVP» SHALL держать панель горячих клавиш вкладкой рядом с блоттером и портфелем.

#### Scenario: Open the hotkeys widget

- **WHEN** пользователь выбирает «Горячие клавиши» в меню «+ Виджет» или открывает вкладку в пресете «Терминал MVP»
- **THEN** видна таблица с действиями «Проверить», «Выставить» и «Снять последнюю» и их сочетаниями

### Requirement: OS and browser shortcuts are not captured

Тикет SHALL NOT вызывать `preventDefault` на системных и браузерных сочетаниях: копирование и вставка (Ctrl/Cmd+C/V/X/A/Z), закрытие вкладки, перезагрузка, Alt+Tab, Ctrl+Tab, Alt+F4, F5, Cmd+Q. Скальперские хоткеи стакана (объём с уровня, снятие всех) SHALL NOT входить в этот срез.

#### Scenario: Copy from the price field

- **WHEN** фокус в поле цены тикета и пользователь нажимает Ctrl+C
- **THEN** обработчик тикета не перехватывает событие и не запускает preview, place или cancel
