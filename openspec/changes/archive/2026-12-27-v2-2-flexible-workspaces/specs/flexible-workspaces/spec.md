# Spec Delta

## ADDED Requirements


### Requirement: Docking layout hosts MVP widgets

UI SHALL показывать рабочий стол на `dockview-react` вместо фиксированной сетки. Пользователь SHALL мочь перемещать панели, группировать их во вкладки, делить области по горизонтали и вертикали, менять размер и закрывать панели. Реестр виджетов SHALL содержать `W-watch`, `W-search`, `W-card`, `W-chart`, `W-ticket`, `W-blotter` и `W-portfolio` с русскими заголовками. Меню «+ Виджет» SHALL добавлять любой виджет реестра, включая несколько экземпляров `W-chart` с собственным интервалом.

#### Scenario: Add a second chart

- **WHEN** пользователь выбирает «График» в меню «+ Виджет»
- **THEN** открывается ещё одна панель `W-chart`, а выбранный пресет становится «Своя раскладка»

### Requirement: Browser pop-out is disabled

Docking SHALL NOT открывать браузерные окна через `window.open` и SHALL NOT создавать плавающие группы. Контекстное меню вкладки SHALL NOT содержать пункты `float` и `popout`. Раскладка с `floatingGroups` или `popoutGroups` SHALL отклоняться при загрузке. Вынос на другой монитор остаётся задачей V2-4 через нативные окна Tauri.

#### Scenario: Stored layout with a popout group

- **WHEN** сохранённый документ содержит непустой `popoutGroups`
- **THEN** проверка схемы не проходит и открывается пресет «Терминал MVP»

### Requirement: Symbol link channels are per panel

Панель SHALL иметь канал связи `none`, `blue`, `green` или `amber`. Выбор инструмента в панели цветового канала SHALL обновить все панели этого канала и SHALL NOT менять панели канала `none` или другого цвета. Панель `none` SHALL хранить собственный инструмент. Переход панели из цветового канала в `none` SHALL сохранить инструмент, который панель показывала.

#### Scenario: Watchlist selection on the blue channel

- **WHEN** котировки и график на канале `blue`, второй график на `none`, и в котировках выбран GAZP
- **THEN** график `blue` показывает GAZP, а график `none` сохраняет свой тикер

### Requirement: Workspace presets

TopBar SHALL предлагать пресеты «Терминал MVP» (по умолчанию, повторяет экран v1.0.1), «Скальпинг» и «Портфель и аналитика», а также команду «Сбросить раскладку», которая возвращает «Терминал MVP».

#### Scenario: Reset layout

- **WHEN** пользователь нажимает «Сбросить раскладку»
- **THEN** открывается пресет «Терминал MVP» со всеми семью виджетами MVP

### Requirement: Versioned layout persistence falls back safely

Раскладка SHALL сохраняться как JSON с `schemaVersion: 1` и проходить строгую проверку при загрузке. Повреждённый или неизвестный документ SHALL открывать пресет «Терминал MVP», не удаляя сохранённое значение. Экспорт SHALL NOT содержать токенов и секретов.

#### Scenario: Corrupt stored JSON

- **WHEN** в `localStorage` лежит строка, которая не является JSON
- **THEN** UI открывает «Терминал MVP», показывает уведомление и не падает

### Requirement: Order ticket safety is preserved

Виджет `W-ticket` SHALL сохранять инварианты §17.5: «Выставить» доступно только при включённом live песочницы и после успешной проверки текущих стороны, лотов, цены и бумаги. Смена тикера, в том числе через канал связи, SHALL сбрасывать результат проверки.

#### Scenario: Linked symbol changes after preview

- **WHEN** пользователь проверил заявку по SBER, затем канал связи тикета переключился на GAZP
- **THEN** прежняя проверка сброшена и «Выставить» недоступно до новой проверки
