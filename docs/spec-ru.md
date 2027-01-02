# TradingDesk — спецификация

**Версия документа:** 2.7.0  

**Дата:** 1 января 2027 (JST)  
**Продукт в UI:** Desk Terminal  
**Публичный репозиторий:** [github.com/stengachanga/TradingDesk](https://github.com/stengachanga/TradingDesk)  
**Лицензия:** Apache-2.0 (`LICENSE`, `NOTICE`)  
**Версия приложения:** `0.1.0` (`apps/desktop/tauri.conf.json`)

Это контракт домена, UI, MCP и адаптеров. Цель универсального агрегатора брокерских счетов и запланированная фаза 9 (не начата) описаны в [plan-ru.md](plan-ru.md#фаза-9--универсальный-агрегатор-брокерских-счетов-и-новые-брокеры--не-начато); Запланированные функции по исследованию торговых терминалов (T6-1…T10-6, включая фазу 10; не начаты) описаны в [plan-ru.md](plan-ru.md#функции-по-исследованию-торговых-терминалов). Контракты спецификации этим планом не меняются. Имена JSON-полей — **camelCase** (UI и MCP). В Rust те же поля в `snake_case` с `serde(rename_all = "camelCase")`.

---

## 0. Как читать

| Метка статуса | Значение |
| --- | --- |
| **bootstrap** | Уже есть в коде текущего среза (оболочка, stubs). |
| **MVP** | Обязательно для первого торгового цикла в песочнице T-Invest. |
| **фаза 2** | Раскладки, hotkeys, каркас плагинов. |
| **фаза 3** | Level 2 / DOM и лента сделок. |
| **фаза 4** | Роботы (изолированный процесс). |
| **фаза 5** | TRANSAQ (Windows), затем QUIK. |
| **фаза 6** | Крипта (ccxt), опционально Nautilus/LEAN. |
| **не входит** | Сознательно не делаем. |

Как резать работу на задачи: §25 (фичи и виджеты по фазам). Качество, которое проверяется на любой фазе: §26.

Колонки таблиц полей:

| Колонка | Смысл |
| --- | --- |
| Поле | Имя в JSON / MCP / UI. |
| Тип | `string`, `string (decimal)`, `integer`, `boolean`, `enum`, `datetime`, объект, массив. |
| Обяз. | Да — всегда присутствует в успешном ответе или во входном вызове. |
| Статус | См. таблицу выше. |
| Описание | Семантика, инварианты, чего поле **не** означает. |

**Деньги, цены, объёмы** передаются строкой десятичного числа (`"273.97"`), не IEEE-754 `number`. Так агент и UI не теряют шаг цены. Пустая котировка — `null`, не `"0"` и не `"—"`.

**Время** — ISO-8601 UTC с суффиксом `Z` (`2026-12-08T16:24:00.000Z`).

### 0.1. Текущее состояние (факт кода на 24 декабря 2026)

| Область | Что есть в коде | Где |
| --- | --- | --- |
| Оболочка | Tauri 2 и web preview, sample-вочлист, TopBar, StatusBar | `apps/desktop`, `ui` |
| Адаптер песочницы | Свой gRPC-клиент T-Invest sandbox: поиск инструментов (`FindInstrument`), полная карточка (`GetInstrumentBy`), последняя цена, свечи, один поток BBO глубины 1, счета, портфель/позиции, снимок заявок, выставление и снятие лимита в песочнице, единый конверт ошибок `ApiError` | `crates/adapter-tinvest` |
| Локальный feed | `quote_feed` на `127.0.0.1:3921`: `GET /api/status`, `/api/quotes`, `/api/stream`, `/api/hub/stream` (SSE `quotes`, `orderbook`, `trade`), `/api/instruments/search`, `/api/instrument`, `/api/orderbook`, `/api/candles`, `/api/accounts`, `/api/portfolio`, `/api/orders`, `POST /api/preview`, `/api/place`, `/api/cancel` с единым конвертом ошибок §5.4 (подробно: [docs/local-feed-api-ru.md](local-feed-api-ru.md)) | `crates/adapter-tinvest/examples/quote_feed.rs` |
| Экран | Статус подключения в TopBar, поиск инструментов (`InstrumentSearch`) с добавлением в вочлист, полная карточка бумаги (`InstrumentCard`), живые bid/ask/last, свечи, тикет Buy/Sell, вкладки «Заявки» (блоттер с фильтрами статусов, деталями и отменой) и «Портфель», единый `ErrorBanner` | `ui/src` |
| Sandbox-live | Выключен по умолчанию. Включается только `TINVEST_SANDBOX_LIVE=1` в окружении или локальном `.env`. Боевой хост закрыт | `session.rs`, `orders.rs` |
| MCP v1 | Stdio JSON-RPC 2.0 сервер `desk-mcp` (14 tools §16.1, dry-run по умолчанию, двойной замок для sandbox-live, `isError: true` + `ApiError`, гайд: [docs/mcp-ru.md](mcp-ru.md)) | `crates/mcp` |
| Статус MVP | Все 12 срезов MVP (M1–M12) реализованы и покрыты тестами | — |

Прогресс фич MVP — в §25.1, колонка «Состояние».

**Патч v1.0.1 (25 декабря 2026).** Исправления по итогам живого E2E-прогона песочницы: поиск инструментов ранжируется по релевантности до обрезки по `limit` (точное совпадение тикера → префикс тикера → точный ISIN/FIGI → подстрока; акции/ETF и доступные через API выше) одинаково в `GET /api/instruments/search` и MCP `find_instruments`; некорректный `isin` в HTTP-поиске даёт `400 InvalidFilter`, как в MCP; `GET /api/orders` сохраняет снятые в текущей сессии заявки со статусом `cancelled` (фильтр «Снятые»); `notional` в preview форматируется минимум с двумя знаками после запятой, ответ preview содержит `currency`, `commission` (`null`) и `commissionNote`.

**Версия 1.1.0 (25 декабря 2026).** Добавлен план развития v2 (V2-1…V2-8): несколько мониторов, гибкие рабочие столы, несколько аккаунтов и брокеров, аналитика портфеля. План, граф зависимостей и разбор противоречий с архитектурой MVP — [docs/roadmap-v2-ru.md](roadmap-v2-ru.md). Кратко план включён в §25.1a, требования к производительности и надёжности v2 — в §26.8. Код и контракты MVP эта версия не меняет.

**Версия 1.2.0 (27 декабря 2026).** Реализован этап V2-1 «Доменный фундамент мультиаккаунта»: в `desk-core` добавлены `BrokerId`, `ConnectionId`, `AccountKey` (`connectionId` + `brokerId` + `accountId`), `AccountMode`, `ConnectionProfile`, `AccountSummary`, `CanonicalInstrumentKey`, `BrokerInstrumentRef`, `AdapterCapabilities`, object-safe трейты `MarketDataProvider` / `AccountProvider` / `TradingProvider` / `OperationsProvider` / `BrokerAdapter` и поаккаунтный `AccountSafetyGuard` с `PreviewBinding`; `desk_engine::OmsStore` получил хранилище заявок по `AccountKey`; `desk-adapter-tinvest` реализует `BrokerAdapter` (`TInvestAdapter`). Внешние контракты HTTP и MCP не изменены; обязательный `accountKey` в торговых маршрутах — V2-3. Подробности — [docs/roadmap-v2-ru.md](roadmap-v2-ru.md), раздел V2-1.

**Версия 1.3.0 (27 декабря 2026).** Реализован этап V2-2 «Гибкие рабочие столы в одном окне» (P2-1, P2-2): фиксированная сетка `App.tsx` заменена docking-раскладкой `dockview-react` (MIT). Типизированный реестр `ui/src/workspace/registry.ts` содержит виджеты MVP `W-watch`, `W-search`, `W-card`, `W-chart`, `W-ticket`, `W-blotter`, `W-portfolio`; любой из них добавляется через «+ Виджет», переносится, группируется во вкладку, меняет размер и закрывается. Цветовые каналы связи инструмента (`none`, `blue`, `green`, `amber`) задаются на панель; несколько графиков могут показывать разные тикеры и интервалы. Пресеты «Терминал MVP», «Скальпинг», «Портфель и аналитика» и «Сбросить раскладку». Раскладка хранится в `localStorage` как JSON `schemaVersion: 1` с отложенной записью и строгой проверкой; битый или неизвестный документ открывает «Терминал MVP», не удаляя сохранённое значение. Экспорт и импорт JSON не содержат токенов. Браузерный pop-out и плавающие группы `dockview` выключены (C2). Инварианты тикета §17.5 не изменены. Подробности — [docs/roadmap-v2-ru.md](roadmap-v2-ru.md), раздел V2-2.

**Версия 1.4.0 (27 декабря 2026).** Реализован этап V2-3 «Единый бэкенд, подключения и мультиаккаунт»: общий крейт `desk-backend` для `quote_feed` и `desk-mcp`; менеджер именованных подключений (`connections.json` без токенов) и `SecretStore` (память, env, OS keychain через `keyring` с нативными хранилищами без D-Bus); `GET/POST /api/connections`, `POST /api/connections/live`, удаление подключения; `accountKey` в читающих маршрутах и обязательный `accountKey` в `POST /api/place`, `POST /api/cancel` и MCP `place_order`/`cancel_order` (`InvalidArgument` без ключа, первый счёт не выбирается); preview возвращает `accountKey`, `brokerId`, `mode`, place сверяет preview binding (`AccountMismatch`); live opt-in по подключению; снятые заявки хранятся в SQLite (WAL) по `(accountKey, orderId)` и видны после перезапуска и в `desk-mcp`. UI: виджет `W-connections`, селектор счёта в верхней панели с бейджем `SANDBOX`/`LIVE`, строка брокера, счёта и режима в `OrderTicket`, сброс preview при смене счёта. Подробности — [docs/roadmap-v2-ru.md](roadmap-v2-ru.md), раздел V2-3.

**Версия 1.5.0 (27 декабря 2026).** Реализован этап V2-4 «Мультимонитор Tauri 2 и общий хаб котировок». Нативные дополнительные окна `desk-win-*` создаются Rust-командой через `WebviewWindowBuilder` (браузерный pop-out и `window.open` не используются, C2); в браузерном режиме команда показывает пояснение. Геометрия главного и дополнительных окон хранится в `window-layout.json` (`schemaVersion: 1`) в каталоге конфигурации приложения: `label`, `title`, `role`, `bounds` (логические пиксели `x`, `y`, `width`, `height`), `monitorId`, `scaleFactor`, `maximized`, `workspacePreset`, `detached`. Запись атомарная (temp + rename) с резервной копией `.bak`; битый файл или неизвестная версия открывают раскладку по умолчанию. Окно, сохранённое на отключённом мониторе или вне видимой области, переносится на основной монитор. Все окна — подписчики одного хаба котировок `QuoteHub` в `desk-backend`: число upstream-потоков не растёт с числом окон (NFR-PERF-1), очереди подписчиков ограничены, кадры котировок склеиваются (NFR-PERF-2). Цветовые каналы `blue`, `green`, `amber` синхронизируются между окнами через Tauri-события, `BroadcastChannel` и шину `/api/windows/links` без петель обратной связи. Закрытие главного окна закрывает дополнительные окна и сохраняет их для следующего запуска; закрытие дополнительного окна не останавливает остальные (NFR-REL-9). Подробности — [docs/roadmap-v2-ru.md](roadmap-v2-ru.md), раздел V2-4.


**Версия 1.6.0 (27 декабря 2026).** Реализован этап V2-5 «Второй брокер — адаптер Finam Trade API». Новый крейт `desk-adapter-finam` реализует `BrokerAdapter` через REST-шлюз Finam Trade API (`https://api.finam.ru`, зеркало gRPC-сервисов; без `protoc`). Авторизация двухэтапная: секретный токен подключения обменивается на JWT (`POST /v1/sessions`), JWT передаётся в заголовке `Authorization` и обновляется до истечения и при `401`; секрет хранится в `SecretStore` (`DESK_TOKEN_<CONNECTION_ID>` или `FINAM_API_TOKEN` для подключений Финама), маскируется в `Debug`/`Display` и не попадает в `connections.json`, ответы и логи. `POST /api/connections` принимает `brokerId: "finam"` и необязательные `clientId` (подсказка счёта) и `endpoint` (только `https://` или локальный mock). Инструмент Финама `ticker@mic` (например `SBER@MISX`) отображается в `CanonicalInstrumentKey` по ISIN и публичной площадке (MIC `MISX` → `MOEX`), а `BrokerInstrumentRef` хранит символ Финама, его лот, шаг цены и валюту; preview и place на счёте Финама проверяются по правилам Финама. Capabilities: котировки, стакан, свечи, счета, портфель, заявки и демо-режим (`sandbox`) поддерживаются; `live_trading` и история операций — нет. Ошибки Финама нормализуются в `ApiError` (401 → `Unauthenticated`, 404 → `NotFound`, 429 → `Unavailable` с `reason=rateLimited`, 5xx → `Unavailable`); circuit breaker на подключение открывается после трёх подряд транспортных ошибок на 15 с, отказ Финама не скрывает счета и заявки других подключений. C1 действует для Финама: `accountKey` обязателен для place/cancel в HTTP и MCP, live выключен по умолчанию на каждом подключении, несовпадение preview → `AccountMismatch`, журнал заявок по `(accountKey, orderId)`. `accountKey=all` возвращает сводный портфель и блоттер всех счетов с `brokerId`. UI: выбор брокера в `W-connections`, бейджи «T-Invest» / «Финам» в верхней панели, тикете, блоттере и сводном портфеле. Подробности — [docs/roadmap-v2-ru.md](roadmap-v2-ru.md), раздел V2-5.

**Версия 1.7.0 (27 декабря 2026).** Реализован этап V2-6 «Локальное хранилище SQLite WAL и движок аналитики портфеля». Новый крейт `desk-analytics` хранит историю в общем файле `desk.sqlite` (WAL, `busy_timeout` 5 с, `foreign_keys=ON`) в таблицах `operations_ledger` (ключ `(account_key, operation_id)`), `daily_nav_snapshots`, `position_snapshots`, `cash_snapshots`, `fx_rates`, `benchmark_series`, `sync_state`; миграции нумеруются в `analytics_migrations`, база более новой версии не открывается на запись. История операций песочницы T-Invest загружается через `GetSandboxOperationsByCursor` с курсорной пагинацией и инкрементальной догрузкой (перекрытие 7 дней, дедупликация по ключу). Движок считает TWR, MWR/XIRR, реализованный P&L по FIFO и нереализованный P&L, дивиденды, купоны, комиссии и налоги, кривую капитала и максимальную просадку, волатильность, Sharpe и Sortino, аллокацию по классу, сектору, валюте, счёту, брокеру и тикеру, HHI и вес top-N, сравнение с бенчмарком. Read-only маршруты `GET /api/analytics/summary`, `/api/analytics/equity-curve`, `/api/analytics/allocation`, `/api/analytics/pnl`; `POST /api/analytics/sync` и `POST /api/analytics/fx-rates` пишут только в локальную историю. Определения и контракт — раздел «Аналитика портфеля (V2-6)» ниже и [local-feed-api-ru.md](local-feed-api-ru.md) §8.

**Версия 1.8.0 (27 декабря 2026).** Реализован этап V2-7 «Виджеты аналитики портфеля и read-only инструменты MCP». В реестр рабочих столов добавлены пять виджетов: `W-analytics-summary` («Сводка аналитики»), `W-allocation` («Аллокация»), `W-equity-curve` («Кривая капитала»), `W-pnl-attribution` («Атрибуция P&L») и `W-risk` («Риск»). Они читают `/api/analytics/summary`, `/equity-curve`, `/allocation` и `/pnl`, следуют активному `accountKey` или «Все счета», общему периоду `1М`/`3М`/`6М`/`YTD`/`1Г`/`Всё` и базовой валюте; «Синхронизировать» вызывает `POST /api/analytics/sync` и обновляет все виджеты аналитики. Недоступные метрики показываются как «—» с причиной, отсутствующий курс — уведомлением `missingFx`, пустая история — предложением синхронизации; числа не подставляются. Кривая капитала и просадка рисуются на `lightweight-charts`, аллокация — собственным SVG. Пресет «Портфель и аналитика» содержит все пять виджетов и портфель. `desk-mcp` получил четыре read-only инструмента: `get_portfolio_analytics`, `get_allocation`, `get_equity_curve`, `get_operations_summary` (подробности — §27.4 и [mcp-ru.md](mcp-ru.md) §8).

**Версия 2.7.0 (1 января 2027).** Сделан P5-4. Сборка без `TXmlConnector.dll` или `TRANS2QUIK.DLL` возвращает `AdapterUnavailable`. Каталог `W-broker` показывает причину «нет DLL» на Windows и «недоступен на этой ОС» вне Windows. `W-status` показывает тот же отказ. T-Invest, Финам и Алор остаются доступны. Подключение без файла DLL отклоняется тем же кодом. Live по умолчанию выключен.

**Версия 2.6.0 (1 января 2027).** Сделан P5-3. Крейт `desk-adapter-quik` на Windows подключается к уже запущенному QUIK через `TRANS2QUIK.DLL` из установки пользователя. DLL в репозиторий не входит. Заявки уходят транзакциями `NEW_ORDER` и `KILL_ORDER`. Статусы Trans2QUIK отображаются в состояния OMS §14.1: активна, частично исполнена, снята, исполнена. Публичный ключ — `ticker`+`venue` (`TQBR` → `MOEX`). На macOS и Linux — `AdapterUnavailable`. Live по умолчанию выключен. Котировки Trans2QUIK не отдаёт: этот канал для заявок.

**Версия 2.5.0 (31 декабря 2026).** Сделан P5-2. Крейт `desk-adapter-transaq` на Windows грузит `TXmlConnector.dll` с машины пользователя; библиотека в репозиторий и дистрибутив исходников не входит. Публичный ключ инструмента — `ticker`+`venue`: `seccode` становится ticker, режим `TQBR` — venue `MOEX`, другой board остаётся своим venue. На Windows каталог `W-broker` показывает TRANSAQ доступным; котировки, свечи, стакан и лимитная заявка идут через подключение `brokerId: "transaq"` (`clientId` — логин, токен — пароль, `endpoint` — `host:port`, `dllPath` — путь к DLL). На macOS и Linux адаптер не подключается: `AdapterUnavailable`, причина «недоступен на этой ОС». Если DLL нет, код тот же. Live по умолчанию выключен.

**Версия 2.4.0 (31 декабря 2026).** Сделан P5-1. `GET /api/brokers` отдаёт каталог адаптеров: T-Invest, Финам, Алор, TRANSAQ, QUIK. TRANSAQ и QUIK вне Windows помечены «недоступен на этой ОС» и не подключаются. На Windows до появления адаптера причина — «адаптер ещё не подключён». Попытка создать такое подключение даёт `AdapterUnavailable`. Виджет `W-broker` показывает список и причину, без кнопки, которая ничего не делает.

**Версия 2.3.7 (31 декабря 2026).** Сделан этап A0 фазы 8: оговорки о рыночных данных на русском в `README.md` и `NOTICE`; уведомление «Рыночные данные» при первом запуске и после добавления подключения брокера, повторное открытие из `W-connections` (§28).

**Версия 2.3.6 (31 декабря 2026).** Сделан P4-5. Пример `strategies/preview_once.py` — процесс IPC v1: `get_status`, затем при белом списке и `DESK_STRATEGY_PRICE` один `preview` и, только при `result.ok`, `place` с `dryRun: true`. Сокета к брокеру нет. `DESK_ROBOT_BIN` может указать на `.py`.

**Версия 2.3.5 (31 декабря 2026).** `maxLoss` больше не опирается только на `positions[].expectedYield`. Если поле пустое, берётся `expectedYieldFifo`, затем для акций и прочих видов кроме облигаций и фьючерсов — `(currentPrice − avgPrice) × qty` (`avgPriceFifo`, если средней нет). Валютная позиция в валюте оценки без доходности даёт 0. Пустой список позиций — убыток 0 и `lossCheck` = `ok`. Если нет ни доходности, ни цен, средняя восстанавливается из исполненных buy/sell счёта. Если часть позиций посчитать нельзя, но уже известный убыток не меньше `maxLoss`, робот останавливается. Иначе робот не останавливается и `lossCheck` = `unavailable`.

**Версия 2.3.4 (31 декабря 2026).** Журнал P4-4 пишет остановку только если робот был `running`. У записи есть время UTC и поля `method`, `code`, `ticker`, `qtyLots`, `dryRun`, `reason`. Пишутся успешный `cancel` и падение sidecar. Повторный stop и kill уже остановленного робота новую запись `stop` не добавляют. Произвольный текст запроса в журнал не попадает.

**Версия 2.3.3 (31 декабря 2026).** Сделан P4-4. Журнал робота пишет старт, preview, place, отказ и остановку. Пока робот ни разу не запускался, `GET /api/robots/log` возвращает пустой `items`. В тексте журнала нет токена. Виджет `W-robot-log` (`RobotLog`) показывает последние события.

**Версия 2.3.2 (30 декабря 2026).** Сделан P4-3. Убыток счёта — сумма `positions[].expectedYield`, пустые значения пропускаются. Если сумма отрицательная и её модуль не меньше `maxLoss`, робот останавливается и `robotEnabled` выключается. Проверка идёт при вызове engine, при `GET /api/robots` и фоном раз в 2 секунды, пока feed запущен. Если портфель прочитать нельзя или ни у одной позиции нет `expectedYield`, робот не останавливается, а в списке `lossCheck` равен `unavailable`. Рабочие заявки, которые выставил этот робот, снимаются только при live счёта; иначе id остаются в списке, а снятие dry-run. Успешный `cancel` робота убирает id. `POST /api/robots/kill` делает то же для всех роботов. После kill робота можно запустить снова, `robotEnabled` остаётся выключенным. Виджет `W-kill` (`KillSwitch`) — одна кнопка «Остановить роботов».

**Версия 2.3.1 (30 декабря 2026).** Сделан P4-2. Конфиг робота: `allowedTickers` (`ticker`+`venue`), `maxQtyLots`, сохранённый `maxLoss`, тумблер `robotEnabled`. `POST /api/robots/config` пишет конфиг. Preview и place робота вне списка или с `qtyLots` больше потолка получают `Rejected`. Пустой список отклоняет любую заявку. У заявки робота обязателен `venue`; `TQBR` и `MISX` сравниваются как `MOEX`. `qtyLots` принимается числом или строкой. Конфиг хранится в памяти процесса. Виджет `W-robot-config` (`RobotConfig`) правит эти поля. Срабатывание `maxLoss` — P4-3.

**Версия 2.3.0 (30 декабря 2026).** Сделан P4-1. Робот — отдельный процесс `desk-robot` (`crates/robots`). Хост и sidecar обмениваются JSON-строками IPC версии 1 по stdin/stdout: `hello`, `ready`, `call`, `result`, `shutdown`. Sidecar не линкует адаптеры брокеров и стартует без токенов в окружении. Методы engine для робота: `get_status`, `preview`, `place`, `cancel`. `place` и `cancel` по умолчанию dry-run; `dryRun: false` при выключенном `robotEnabled` даёт `DryRunRequired`. Падение sidecar переводит робота в `stopped` и не завершает feed. Виджет `W-robots` (`RobotList`) показывает имя, статус `running`/`stopped` и счёт. Маршруты: `GET /api/robots`, `POST /api/robots/start`, `POST /api/robots/stop`. Белый список, `maxLoss`, журнал и пример стратегии — следующие срезы фазы 4.

**Версия 2.2.1 (30 декабря 2026).** Исправления стакана `W-dom`. Уровни сортируются по числовой цене до обрезки по глубине (раньше цены сравнивались как строки, и на границе разрядов `99.99` вставала выше `100.01`). Кадр потока не уменьшает выбранную глубину: при глубине больше потоковой (10) лестница перечитывает снимок `GET /api/orderbook` не чаще раза в 2 с. При смене бумаги прежняя лестница очищается сразу, опоздавший ответ отбрасывается. «Снять все» доступно и при недоступном стакане; ошибка по одной заявке не останавливает снятие остальных, в сообщении указано, сколько снято.

**Версия 2.2.0 (29 декабря 2026).** Реализованы скальперские действия стакана (`W-dom`, `W-ticket`, `W-hotkeys`): клик по Bid qty / Ask qty пишет лоты уровня в связанный тикет и заявку не отправляет; клик по цене по-прежнему пишет только цену. При фокусе на лестнице Ctrl/⌘+Alt+Backspace и кнопка «Снять все» снимают все снимаемые заявки текущего счёта. Снятие подчиняется тому же live-замку, что `POST /api/cancel`: без opt-in вызов не уходит. Роботы и TRANSAQ в этот срез не входят.

**Версия 2.1.1 (29 декабря 2026).** Реализован P2-4 «Индикаторы TA-Lib»: SMA на свечах и RSI на отдельной шкале через WASM-порт `talib-web` (BSD-3-Clause). Свой RSI не пишется. Легенда `IndicatorLegend` (`W-indicators`) включает и выключает серии и задаёт период (минимум 2).

**Версия 2.1.0 (29 декабря 2026).** Реализован P2-3 «Хоткеи тикета» (`W-hotkeys`, `W-ticket`). При фокусе в заявке Enter запускает preview, Ctrl/⌘+Enter подтверждает place, Ctrl+Shift+Backspace снимает последнюю снимаемую заявку текущего счёта. Place и снятие с клавиатуры подчиняются тому же live/preview-замку, что кнопки: без успешной проверки и без opt-in live вызов не уходит. Список сочетаний виден в тикете и в виджете `HotkeySheet`; системные аккорды (копировать/вставить, Alt+Tab, F5, Cmd+Q) не перехватываются. Скальперские хоткеи стакана не входят в этот срез.

**Версия 2.0.1 (28 декабря 2026).** Исправления по итогам живого E2E-теста v2.0.0 на T-Invest Sandbox и Финам Trade API. `accountId` теперь MAY содержать `:` (счета Финама вида `TRQD05:123456`): `connectionId` и `brokerId` по-прежнему состоят из `[A-Za-z0-9._-]`, а каноническая строка `connectionId:brokerId:accountId` разбирается по первым двум двоеточиям в Rust (`splitn(3, ':')`) и в UI; `:` в `accountId` кодируется как `%3A` в путях REST Финама. Раньше такие счета отклонялись с `InvalidArgument`, и Финам не попадал в `/api/accounts`, «Все счета», журнал и снимки аналитики. `GET /api/connections` учитывает fallback `FINAM_API_TOKEN` / `ALOR_REFRESH_TOKEN`: подключение с токеном из окружения возвращает `tokenConfigured: true`, `tokenSource: "env"`, `status: "ok"`, и `W-connections` показывает «задан · env». Бейджи `LIVE OFF` / `Sandbox live` в верхней панели и строке состояния отражают live-статус подключения выбранного счёта (для «Все счета» — включён ли live хотя бы у одного подключения). На 1280×800 колонка «Действие» блоттера закреплена справа и видна целиком, а панель периода аналитики в узких виджетах переносится на вторую строку без обрезания.

**Версия 2.0.0 (27 декабря 2026).** Реализован этап V2-8 «Третий брокер — адаптер Alor OpenAPI и выпуск v2.0»; все этапы плана v2 (V2-1…V2-8) завершены. Новый крейт `desk-adapter-alor` реализует `BrokerAdapter` поверх REST Alor OpenAPI на hyper + rustls (ring), без `reqwest`. Контур dev/test (`https://apidev.alor.ru` + `https://oauthdev.alor.ru`) соответствует `mode: "sandbox"`, боевой контур (`https://api.alor.ru` + `https://oauth.alor.ru`) — `mode: "live"`; оба адреса переопределяются `endpoint` / `authEndpoint` (или `ALOR_API_BASE_URL` / `ALOR_AUTH_BASE_URL`) для локального mock. Refresh-токен обменивается на JWT (`POST /refresh?token=...`), JWT кэшируется в памяти до `exp` с запасом 60 с и обновляется один раз при `401`; refresh-токен и JWT маскируются в `Debug`/`Display`, хранятся только в `SecretStore` (`DESK_TOKEN_<CONNECTION_ID>` или `ALOR_REFRESH_TOKEN` для подключений Алора) и не попадают в `connections.json`, ответы и логи. Портфель Алора на бирже получает `accountId` вида `EXCHANGE.PORTFOLIO` (например `MOEX.D12345`), `accountKey` — `connectionId:alor:EXCHANGE.PORTFOLIO`; портфели берутся из claim `portfolios` JWT и проверяются запросом сводки на `MOEX` и `SPBX`. Инструмент `EXCHANGE:SYMBOL` отображается в `CanonicalInstrumentKey` по ISIN и бирже, `BrokerInstrumentRef` хранит символ Алора, лот, шаг цены и валюту. Лимитные и рыночные заявки отправляются с ключом идемпотентности `X-REQID` и `X-ALOR-REQHEADER` (`portfolio;clientOrderId`), количество — в лотах. C1 действует для Алора в HTTP и MCP: `accountKey` обязателен для place/cancel, live opt-in подключения выключен по умолчанию (в том числе для `mode: "live"`), несовпадение preview даёт `AccountMismatch`, снятые заявки пишутся в SQLite-журнал. «Все счета» объединяет T-Invest, Финам и Алор в портфеле, блоттере и снимках аналитики; история операций Алора пока `unsupported`, снимки портфеля сохраняются. UI: Алор в `W-connections` (контур dev/test или боевой, портфель, endpoint, oauth endpoint), бейдж «Алор»; в узкой панели портфеля колонка «Тип» скрывается, чтобы таблица помещалась без горизонтальной прокрутки. WebSocket-подписки Алора не используются: котировки, стакан и свечи читаются REST. Возможности v2.0.0: мультимонитор на нативных окнах Tauri 2, гибкие рабочие столы, несколько аккаунтов трёх брокеров, аналитика портфеля в SQLite WAL и read-only инструменты MCP.

**Пустой список — успех.** `{ "items": [] }` не является ошибкой. Ошибка — отдельный конверт с `isError: true`.

---

## 1. Продукт

TradingDesk — открытый десктоп-терминал для Windows, macOS и Linux.

Делаем **свою** оболочку: вочлист, график, тикет, блоттер, портфель, MCP, позже DOM и роботы. Не клонируем QUIK, TWS, MetaTrader. Не форкаем StockSharp (проприетарный EULA с 16.07.2026). Не берём AGPL (OpenTerm, OpenAlgo) ни как лицензию проекта, ни как зависимость ядра.

Готовые компоненты, которые **встраиваем**, а не пишем:

- график: Lightweight Charts (Apache-2.0, attribution в `NOTICE`);
- брокер MVP: Tinkoff Invest API (Apache-2.0, sandbox);
- позже: TRANSAQ DLL на машине пользователя, ccxt, при необходимости Nautilus (LGPL, только опциональный backend).

Lock-in остаётся на брокерском сервере, не в exe.

### 1.1. Что умеет bootstrap (сейчас)

- Тёмная оболочка: шапка, вочлист, пустая панель графика, статус-бар.
- Идентичность инструмента: `ticker` + `venue` (не FIGI, не числовой id брокера).
- Live-торговля **выключена** константой `LIVE_TRADING_DEFAULT = false`.
- Web-превью UI без нативного окна (`ui/`, порт 3847).
- Сборка Tauri 2 на трёх ОС в CI; `cargo-deny` + npm-скрипт режут AGPL.

### 1.2. Что умеет MVP (следующий торговый срез)

Одно окно. Один брокер. Sandbox. Трейдер и агент по одному контракту:

1. Подключить sandbox-токен (не в git).
2. Найти бумагу по тикеру (`SBER`), а не по внутреннему id.
3. Увидеть свечной график и **BBO** (не выдавать BBO за стакан).
4. Собрать лимитную заявку → **dryRun** (лот, деньги, площадка) → по явному opt-in выставить в sandbox.
5. Увидеть позиции и блоттер.
6. Сделать то же через MCP. Live по умолчанию выключен.

### 1.3. Чего нет и не будет в этом продукте

- Полный клон QUIK / TWS / MT5.
- Прямой коннект к Мосбирже в обход брокера.
- Свой canvas-график «как TradingView Advanced Charts».
- Рынок плагинов.
- Живые заявки без dry-run и без opt-in live.
- Секреты, токены, ключи в репозитории.

---

## 2. Принципы контракта

Эти правила обязательны для UI, engine и MCP. Они закрывают дыры, найденные на PRO-Terminal MCP.

| Правило | Как у нас |
| --- | --- |
| Тикер, не внутренний id | Все операции принимают `ticker` + опционально `venue` / `isin`. Числовой id брокера и FIGI — атрибуты и деталь адаптера, в UI/MCP как ключ не используются. |
| Ошибки | `isError: true` + код из §6. Запрещён HTTP 200 с текстом `An error occurred invoking…`. |
| Пусто ≠ падение | Нет бумаги → `{ items: [] }`, не exception. |
| BBO ≠ стакан | `getQuote` — last/bid/ask. `getOrderbook(depth)` — лестница. Имена не путать. |
| Заявки | `dryRun: true` по умолчанию. Live только при `dryRun: false` **и** включённом live-режиме приложения. |
| Счета | `accountId` опционален. Фильтр по id из `getAccounts` возвращает ту же строку, что «все счета». |
| Справочник | В info всегда `ticker`, `isin`, `figi` (если есть), `venue`. Фьючерсы по умолчанию только живые; `includeExpired` — явный флаг. |
| Конверт списков | `{ items: [...] }`. Не отдавать `instrumentId: 0`. |
| Латентность | Без искусственного пола ~2 с на loopback. Мёртвый контракт — быстрый `NotFound`, не таймаут 17 с. |

---

## 3. Архитектура

```
[биржа / брокерский сервер]          ← lock-in здесь
        ↑
[адаптеры: T-Invest → позже TRANSAQ DLL / QUIK / ccxt]
        ↑
[engine Rust: MD bus, OMS, позиции, реконсиляция, локальный риск]
        ↑
[роботы: отдельный процесс / WASM, только через engine]
        ↑
[MCP stdio / loopback HTTP]     [Tauri 2 WebView: workspace, chart, DOM, ticket]
```

| Слой | Крейт / пакет | Пишем | Не пишем |
| --- | --- | --- | --- |
| Оболочка | `apps/desktop`, `ui` | Tauri 2, React, раскладки | Electron «как TV Desktop» |
| Домен | `crates/core` | Типы, ошибки, `InstrumentId` | Брокерные numeric id как ключ |
| Engine | `crates/engine` | OMS, шина MD, реконсиляция | Институциональный бэктестер в MVP |
| Адаптер T-Invest | `crates/adapter-tinvest` | Sandbox gRPC | Live по умолчанию |
| Адаптер TRANSAQ | `crates/adapter-transaq` | Обёртка DLL, `cfg(windows)` | Форк комплекса TRANSAQ |
| MCP | `crates/mcp` | Тот же контракт, что UI | Отдельная «агентская» семантика заявок |
| Роботы | `crates/robots` | Runtime + API поверх engine | Прямой сокет к брокеру из стратегии |

NautilusTrader (LGPL-3.0) и LEAN (Apache-2.0, C#) **не входят в MVP**. vn.py — только образец event engine, не drop-in.

### 3.1. Раскладка репозитория

```
/
  LICENSE, NOTICE, README.md
  docs/spec-ru.md          # этот документ
  crates/core/             # типы, ошибки, InstrumentId
  crates/engine/           # OMS, MD bus, реконсиляция
  crates/adapter-tinvest/  # MVP, есть: sandbox gRPC, feed quote_feed
  crates/adapter-transaq/  # фаза 5, cfg(windows)
  crates/mcp/              # MVP
  crates/robots/           # фаза 4
  apps/desktop/            # Tauri 2
  ui/                      # React + TypeScript + Tailwind
  strategies/              # примеры, не ядро
  .github/workflows/ci.yml
```

**Стек:** Rust 2021 (MSRV 1.92, CI 1.100.1), tokio, Tauri 2, React + TS, Tailwind, serde JSON между UI и engine. Идентификатор бандла: `com.deskterminal.app`. Окно: 1440×900, минимум 960×640.

---

## 4. Режимы исполнения

Три независимых переключателя. Путать их нельзя.

| Режим | Поле | По умолчанию | Кто включает | Что означает |
| --- | --- | --- | --- | --- |
| Среда брокера | `brokerEnv` | `sandbox` | Пользователь, токен | `sandbox` или `prod`. Токен sandbox не ходит в prod. |
| Live приложения | `liveTrading` | `false` | Явный opt-in в настройках | Engine **вообще** имеет право слать ордера на брокер. |
| Dry-run операции | `dryRun` | `true` | Каждый `preview` / `place` / `cancel` | Проверка лота/денег/площадки **без** книги. |

Инварианты:

1. `LIVE_TRADING_DEFAULT = false` в `crates/core`. Тумблера live в UI нет. Сейчас единственный opt-in — `TINVEST_SANDBOX_LIVE=1` в окружении или локальном `.env` процесса `quote_feed`; он действует только для песочницы.
2. `placeOrder({ dryRun: false })` при `liveTrading = false` → ошибка `LiveDisabled`.
3. MCP не вызывает live place/cancel, пока оба тумблера не включены.
4. Робот (фаза 4) требует **двух** тумблеров: «робот разрешён» и «live». Одного мало.
5. Токен брокера — секрет машины пользователя. В git, CI и чат его не кладут. Имя переменной — `TINVEST_SANDBOX_TOKEN` в `.env.example`, значение пустое.
6. Sandbox-токен ходит только на `https://sandbox-invest-public-api.tbank.ru:443`. Тот же токен на боевой адрес `https://invest-public-api.tbank.ru:443` даёт отказ до создания поручения. Имена `*.tinkoff.ru` указывают на те же адреса; в коде константа — `tbank.ru`.
7. Боевой токен в MVP не подключается: `grpc_endpoint` для него возвращает отказ.
8. Проверка заявки (`preview`) считает лот, шаг цены и сумму локально и не вызывает `PostSandboxOrder` / `PostOrder`. Метод чтения предварительной стоимости вызывать можно: он не пишет книгу.
9. Если виртуального счёта песочницы нет, адаптер создаёт его (`OpenSandboxAccount`) и пополняет только рублями (`SandboxPayIn`). Пополнение в другой валюте отклоняется до отправки.
10. Неисполненная заявка песочницы после конца сессии, когда брокер её больше не возвращает, показывается как `cancelled` или `expired`.
11. `classCode` `TQBR` отображается как venue `MOEX`. Любой другой код остаётся собственным venue и не подписывается как `MOEX`.
12. Цена из `units` и `nano` собирается в `DecimalString`. Цена не кратная `priceStep` получает `PriceStep` до отправки.
13. Котировка выбранной бумаги идёт потоком. Цикл отдельных запросов котировки экран не кормит. Исчерпание квоты — ошибка с `retryable`, повтор сразу не запускается.
14. Сертификат `*.tbank.ru` выпущен от Russian Trusted Root CA (Минцифры). Адаптер доверяет этому корню только своему каналу к T-Invest, не всей операционной системе.
15. Live включается отдельно для каждого подключения. API Финама не сообщает, демо это счёт или реальный, поэтому `POST /api/connections/live` для Финама требует `demoAccountId` — счёт, который пользователь подтвердил как демо; `place` и `cancel` разрешены только на нём. Сохранённый live без такого подтверждения загружается выключенным. Удаление подключения сбрасывает его live.

| Поле | Тип | Обяз. | Статус | Описание |
| --- | --- | --- | --- | --- |
| `liveTrading` | boolean | да | bootstrap | Маршрутизация живых заявок. `GET /api/status` feed отдаёт `true` только при `TINVEST_SANDBOX_LIVE=1`. Tauri-команда `app_status` по-прежнему отдаёт `false`. |
| `brokerEnv` | enum `sandbox` \| `prod` | да | MVP | Среда API. Bootstrap визуально показывает Badge «Sandbox», поля в engine ещё нет. |
| `dryRun` | boolean | да на place/cancel | MVP | По умолчанию `true`. |
| `connected` | boolean | да | MVP | Есть ли сессия адаптера. Bootstrap: всегда disconnected. |
| `engine` | string | да | bootstrap | Человекочитаемая метка сборки (`engine stub`, `web preview`, …). |
| `product` | string | да | bootstrap | Имя продукта, сейчас `"Desk Terminal"`. |

---

## 5. Общие типы

### 5.1. DecimalString

Строка нормализованного десятичного числа. Примеры: `"0"`, `"273.97"`, `"-12.5"`. Запрещены: `NaN`, `Infinity`, экспонента (`1e-2`), запятая как разделитель. Количество знаков после точки не больше шага цены инструмента (`priceStep`).

### 5.2. InstrumentId — публичный ключ инструмента

Единственный ключ, который видят UI, MCP, роботы и OMS.

| Поле | Тип | Обяз. | Статус | Описание |
| --- | --- | --- | --- | --- |
| `ticker` | string | да | bootstrap | Биржевой тикер, как на площадке. `SBER`, `YDEX`, `MXZ6`, для ОФЗ — тот же код, что на площадке и в ISIN-доке (не «OFZ-PD 26244» вместо `SU26244RMFS5`). Регистр сохраняем как у площадки. |
| `venue` | string | да | bootstrap | Площадка листинга. Для MOEX-акций MVP: `MOEX` (режим TQBR / МБ ЦК). Не склеивать MOEX и SPB в один ключ. |

Составной ключ в UI и логах: `ticker + ":" + venue` (`SBER:MOEX`). Подпись: `SBER · MOEX`.

**Не является ключом:** FIGI, ISIN, UID T-Invest, числовой id PRO-Terminal, `classCode` в одиночку. Это атрибуты `Instrument` (§7).

Реализация bootstrap: `crates/core/src/lib.rs`, структура `InstrumentId { ticker, venue }`.

### 5.3. Конверт списка

| Поле | Тип | Обяз. | Статус | Описание |
| --- | --- | --- | --- | --- |
| `items` | T[] | да | MVP | Массив сущностей. Пустой массив — валидный успех. |
| `nextCursor` | string \| null | нет | MVP | Курсор следующей страницы. Нет поля или `null` — страниц больше нет. |

Запрещено возвращать голый JSON-массив и запрещено разные имена корня (`stocks`, `bonds`, …). Один конверт на все списки.

### 5.4. Ошибка (MCP и IPC)

| Поле | Тип | Обяз. | Статус | Описание |
| --- | --- | --- | --- | --- |
| `isError` | boolean | да | MVP | Всегда `true` в этом конверте. |
| `code` | enum §6 | да | MVP | Машинный код. Клиент ветвится по нему, не по тексту. |
| `message` | string | да | MVP | Человекочитаемо, без секретов и без стека. |
| `details` | object | нет | MVP | Уточнения: `ticker`, `venue`, `accountId`, `retryAfterMs`. |
| `retryable` | boolean | да | MVP | Можно ли повторить запрос без смены аргументов. |

MCP tool с ошибкой обязан выставить MCP `isError` (не 200 + строка). Таймаут и «не найдено» — разные коды.

---

## 6. Коды ошибок

| Код | retryable | Когда |
| --- | --- | --- |
| `NotFound` | нет | Инструмент, заявка, счёт не найдены. Просроченный фьючерс без `includeExpired`. |
| `InvalidArgument` | нет | Невалидный ticker, decimal, interval, отрицательный lot. |
| `InvalidFilter` | нет | Противоречивый фильтр (regex не компилируется, venue+isin не стыкуются). Пустой результат фильтра — **не** этот код, а пустой `items`. |
| `Timeout` | да | Брокер/сеть не ответили вовремя. Не маскировать им `NotFound`. |
| `Unavailable` | да | Адаптер или брокер недоступны, реконнект. |
| `AdapterUnavailable` | нет | Адаптер нет в этой сборке (TRANSAQ на macOS) или нет DLL пользователя. |
| `Unauthenticated` | нет | Нет токена / токен отклонён. |
| `PermissionDenied` | нет | Токен есть, операции нет (read-only, нет квал. статуса). |
| `LiveDisabled` | нет | `dryRun: false`, а `liveTrading` выключен. |
| `DryRunRequired` | нет | Агент/робот пытается live без права. |
| `Rejected` | нет | Брокер отклонил заявку (торговый статус, площадка, риск). |
| `InsufficientFunds` | нет | Не хватает денег/маржи на preview или place. |
| `LotSize` | нет | Количество не кратно лоту или меньше минимума. |
| `PriceStep` | нет | Цена не кратна `priceStep`. |
| `DuplicateClientOrderId` | нет | Повтор `clientOrderId`. |
| `AlreadyFilled` | нет | Cancel по полностью исполненной заявке. |
| `AccountMismatch` | нет | `accountId` не из `getAccounts` или чужой счёт. |
| `Internal` | да | Баг нашей стороны. Текст без внутренних id брокера, если их можно не светить. |

---

## 7. Инструмент (`Instrument`)

Карточка бумаги. Ключ — `InstrumentId`. Остальное — атрибуты.

| Поле | Тип | Обяз. | Статус | Описание |
| --- | --- | --- | --- | --- |
| `ticker` | string | да | bootstrap | См. §5.2. |
| `venue` | string | да | bootstrap | См. §5.2. |
| `name` | string | да | bootstrap | Короткое отображаемое имя. `"Sberbank"`, `"T-Technologies"`. |
| `isin` | string \| null | да (ключ есть, значение может быть null) | MVP | ISO 6166. Для фьючерсов часто `null`. Поиск по ISIN не должен падать: нет совпадений → `items: []`. |
| `figi` | string \| null | да | MVP | FIGI как атрибут. UI не показывает его как основной id. |
| `brokerInstrumentId` | string \| null | нет | MVP | Внутренний id брокера / UID. Только логи адаптера, в MCP можно вернуть в info, но **не принимать как единственный ключ** операций. |
| `classCode` | string \| null | нет | MVP | Режим торгов. `TQBR` → venue `MOEX`. Код вне таблицы сам становится venue и не превращается в `MOEX`. |
| `kind` | enum | да | MVP | `share` \| `bond` \| `etf` \| `future` \| `option` \| `currency` \| `metal` \| `index` \| `other`. |
| `currency` | string | да | MVP | ISO 4217 номинала цены: `RUB`, `USD`, `EUR`. |
| `lot` | integer | да | MVP | Размер лота в штуках актива. Заявка в **лотах**, не в штуках. |
| `priceStep` | DecimalString | да | MVP | Минимальный шаг цены. |
| `minPrice` / `maxPrice` | DecimalString \| null | нет | MVP | Лимиты сессии, если брокер отдаёт. |
| `tradingStatus` | enum | да | MVP | `trading` \| `openingAuction` \| `closingAuction` \| `break` \| `halted` \| `closed` \| `unknown`. |
| `apiTradeAvailable` | boolean | да | MVP | Можно ли выставлять заявки через API. |
| `forQualInvestor` | boolean | нет | MVP | Нужен статус квал. инвестора. |
| `expirationDate` | datetime \| null | нет | MVP | Экспирация дериватива. `null` для спота. |
| `includeExpired` | boolean (только вход) | нет | MVP | Поиск фьючерсов: по умолчанию `false` — только живые, сортировка по ближайшей экспирации. |
| `firstCandleAt` | datetime \| null | нет | фаза 2 | Первая доступная дневная свеча (для шкалы графика). |

### 7.1. Поиск (`findInstruments`)

Вход:

| Поле | Тип | Обяз. | Статус | Описание |
| --- | --- | --- | --- | --- |
| `query` | string | нет | MVP | Подстрока тикера или имени. Не regex, пока не понадобится. |
| `ticker` | string | нет | MVP | Точное совпадение тикера, если задан. |
| `isin` | string | нет | MVP | Точное совпадение. Пусто → `items: []`, не `InvalidFilter`. |
| `venue` | string | нет | MVP | Сужает листинги (MOEX vs SPB). |
| `kind` | enum | нет | MVP | Фильтр класса. |
| `includeExpired` | boolean | нет | MVP | Дефолт `false`. |
| `limit` | integer | нет | MVP | Максимум записей, дефолт 50, потолок 200. |

Выход: `{ items: Instrument[] }`. Несколько листингов одного ISIN — **несколько строк** (SBER MOEX и SBER SPB не сливаются).

### 7.2. Sample watchlist bootstrap

Не котировки, а заглушка идентичности. Bid/Ask в UI — `null` (рисуется «—»).

| ticker | venue | name |
| --- | --- | --- |
| SBER | MOEX | Sberbank |
| GAZP | MOEX | Gazprom |
| LKOH | MOEX | Lukoil |
| GMKN | MOEX | Nornickel |
| YDEX | MOEX | Yandex |
| T | MOEX | T-Technologies |

---

## 8. Котировка BBO (`Quote`)

Лучшие цены и последняя сделка. **Это не стакан.** Tool/метод называется `getQuote`, не `getOrderbook`.

| Поле | Тип | Обяз. | Статус | Описание |
| --- | --- | --- | --- | --- |
| `ticker` | string | да | MVP | Повтор ключа. |
| `venue` | string | да | MVP | Повтор ключа. |
| `last` | DecimalString \| null | да | MVP | Цена последней сделки. `null`, если сделок не было / нет данных. |
| `lastQty` | DecimalString \| null | нет | MVP | Объём последней сделки (в лотах или штуках — см. `qtyUnit`). |
| `lastAt` | datetime \| null | нет | MVP | Время последней сделки. |
| `bid` | DecimalString \| null | да | MVP | Лучшая цена покупки. |
| `bidQty` | DecimalString \| null | нет | MVP | Объём на лучшем bid. |
| `ask` | DecimalString \| null | да | MVP | Лучшая цена продажи. |
| `askQty` | DecimalString \| null | нет | MVP | Объём на лучшем ask. |
| `open` / `high` / `low` / `close` | DecimalString \| null | нет | MVP | OHLC текущей сессии, если брокер отдаёт. Для индекса обязательны value/last; индекс без last — дыра, её не копируем. |
| `change` | DecimalString \| null | нет | MVP | `last - prevClose`. |
| `changePct` | DecimalString \| null | нет | MVP | Относительное изменение, доля (`"-0.0123"` = −1.23%). |
| `tradingStatus` | enum | да | MVP | Как у инструмента. |
| `asOf` | datetime | да | MVP | Момент снимка. |
| `qtyUnit` | enum `lot` \| `unit` | да | MVP | В каких единицах qty. Для MOEX-акций MVP: `lot`. |

Вход `getQuote`: `ticker` обязательно, `venue` рекомендуется. Без venue при нескольких листингах — `InvalidArgument` с подсказкой выбрать площадку. Молча брать первый листинг нельзя.

Пока строка выбрана и поток жив, bid и ask этой строки приходят сообщениями потока. Отдельный unary-запрос на каждый тик для выбранной бумаги не используется. В ответе котировки есть last, bid и ask и нет массивов уровней стакана.

Bootstrap UI рисует `bid — / ask —` и не подписывает это DOM.

---

## 9. Стакан (`OrderBook`) — фаза 3, поля фиксируем заранее

Не подменять DOM котировкой BBO. Метод `getOrderbook`.

| Поле | Тип | Обяз. | Статус | Описание |
| --- | --- | --- | --- | --- |
| `ticker` | string | да | фаза 3 / MVP read | Ключ. |
| `venue` | string | да | фаза 3 / MVP read | Ключ. |
| `depth` | integer | да | MVP read | Запрошенная глубина (1…50, дефолт 10). |
| `bids` | `BookLevel[]` | да | MVP read | Покупка, цена по убыванию. |
| `asks` | `BookLevel[]` | да | MVP read | Продажа, цена по возрастанию. |
| `last` | DecimalString \| null | нет | MVP | Last из снимка, если брокер кладёт в стакан. |
| `limitUp` / `limitDown` | DecimalString \| null | нет | фаза 3 | Лимиты. |
| `asOf` | datetime | да | MVP | Снимок. |

`BookLevel`:

| Поле | Тип | Обяз. | Описание |
| --- | --- | --- | --- |
| `price` | DecimalString | да | Цена уровня. |
| `qty` | DecimalString | да | Совокупный объём на цене. |
| `orders` | integer \| null | нет | Число заявок на уровне, если брокер отдаёт. |

Вход: `ticker`, `venue?`, `depth?`. Если адаптер не умеет глубину — `Unavailable` с сообщением «orderbook not supported», UI не рисует фейковую лестницу из BBO.

Лента сделок (`TimeAndSales`, фаза 3): `price`, `qty`, `side` (`buy`\|`sell`\|`unknown`), `at`.

---

## 10. Свечи (`Candle`)

График MVP: Lightweight Charts, серия candlestick. Свой canvas не пишем.

| Поле | Тип | Обяз. | Статус | Описание |
| --- | --- | --- | --- | --- |
| `ticker` | string | да | MVP | Ключ. |
| `venue` | string | да | MVP | Ключ. |
| `interval` | enum | да | MVP | Поддерживаются `1m` \| `5m` \| `1h` \| `D` (алиас `1d`). Значения `15m` и `1w` зарезервированы и сейчас возвращают `InvalidArgument`. В UI подписи `1m 5m 1h D`; по умолчанию `D`. |
| `open` | DecimalString | да | MVP | Open. |
| `high` | DecimalString | да | MVP | High. |
| `low` | DecimalString | да | MVP | Low. |
| `close` | DecimalString | да | MVP | Close. |
| `volume` | DecimalString | да | MVP | Объём за интервал. Единица — `qtyUnit` инструмента. |
| `time` | datetime | да | MVP | Начало бара (UTC). Для `1d` — 00:00 UTC даты сессии либо open площадки; адаптер документирует маппинг. |
| `isComplete` | boolean | да | MVP | `false` — формирующийся бар. |

Вход `getCandles`:

| Поле | Тип | Обяз. | Статус | Описание |
| --- | --- | --- | --- | --- |
| `ticker` | string | да | MVP | Ключ. |
| `venue` | string | нет | MVP | Рекомендуется. |
| `interval` | enum | да | MVP | См. выше. |
| `from` | datetime | нет | MVP | Начало окна. |
| `to` | datetime | нет | MVP | Конец окна. |
| `limit` | integer | нет | MVP | Дефолт 300, потолок 2500. |

Выход: `{ items: Candle[] }` по возрастанию `time`. Нет истории → пустой массив, UI показывает состояние «No candles yet».

Индикаторы (P2-4, сделано): TA-Lib (BSD) через официальный npm-пакет `ta-lib`, не свой RSI. SMA на свечах, RSI отдельной шкалой, период в легенде. Линейки/больше объектов на канве — KLineChart, фаза 2+, не два движка сразу.

---

## 11. Счёт (`Account`)

| Поле | Тип | Обяз. | Статус | Описание |
| --- | --- | --- | --- | --- |
| `accountId` | string | да | MVP | Стабильный id **нашего** слоя. Строка, даже если брокер даёт число. Тот же id обязан работать как фильтр. |
| `name` | string | да | MVP | Подпись: «Брокерский», «ИИС». |
| `kind` | enum | да | MVP | `brokerage` \| `iia` \| `other`. |
| `brokerEnv` | enum | да | MVP | `sandbox` \| `prod`. |
| `status` | enum | да | MVP | `active` \| `closed` \| `blocked` \| `unknown`. |
| `access` | enum | да | MVP | `full` \| `readOnly` \| `unknown`. |

Вход `getAccounts`: без обязательных полей.

Инвариант (урок PT): вызов `getBalances({ accountId: X })`, где `X` пришёл из `getAccounts`, возвращает **те же** деньги, что эта строка в выдаче «все счета». `accountId` во входных схемах **опционален**. Вызов `{}` = все счета, не ошибка.

---

## 12. Деньги (`Balance`) и сводка портфеля (`Portfolio`)

### 12.1. Balance

| Поле | Тип | Обяз. | Статус | Описание |
| --- | --- | --- | --- | --- |
| `accountId` | string | да | MVP | Счёт. |
| `currency` | string | да | MVP | ISO 4217. |
| `available` | DecimalString | да | MVP | Доступно к выводу/новым заявкам. |
| `blocked` | DecimalString | да | MVP | Заблокировано под заявки. |
| `total` | DecimalString | да | MVP | `available + blocked` (+ прочие блокировки, если брокер разделяет). |

### 12.2. Portfolio (сводка)

| Поле | Тип | Обяз. | Статус | Описание |
| --- | --- | --- | --- | --- |
| `accountId` | string | да | MVP | Счёт. |
| `valuation` | DecimalString | да | MVP | Оценка портфеля в `valuationCurrency`. |
| `valuationCurrency` | string | да | MVP | Обычно `RUB`. |
| `expectedYield` | DecimalString \| null | нет | MVP | Нереализованный результат в валюте оценки. |
| `expectedYieldPct` | DecimalString \| null | нет | MVP | Доля. |
| `asOf` | datetime | да | MVP | Снимок. |

Позиции не кладём внутрь сводки обязательным массивом: их отдаёт `getPositions`. UI может склеить два вызова.

Валютная позиция с `instrumentId: 0` **запрещена**. Валюта — `kind: currency`, ключ например `RUB:MOEX` или отдельный `currency` без фейкового id.

---

## 13. Позиция (`Position`)

| Поле | Тип | Обяз. | Статус | Описание |
| --- | --- | --- | --- | --- |
| `accountId` | string | да | MVP | Счёт. |
| `ticker` | string | да | MVP | Ключ. |
| `venue` | string | да | MVP | Ключ. |
| `kind` | enum | да | MVP | Как у `Instrument.kind`. |
| `qty` | DecimalString | да | MVP | Позиция в штуках актива (не в лотах). Знак: `>`0 длинная, `<`0 короткая. |
| `qtyLots` | DecimalString | да | MVP | Позиция в лотах. |
| `avgPrice` | DecimalString \| null | да | MVP | Средняя цена входа. |
| `avgPriceFifo` | DecimalString \| null | нет | MVP | FIFO, если брокер отдаёт. |
| `currentPrice` | DecimalString \| null | нет | MVP | Текущая оценка. |
| `expectedYield` | DecimalString \| null | нет | MVP | Нереализованный результат. |
| `blockedQty` | DecimalString | нет | MVP | Заблокировано под заявки. |
| `currency` | string | да | MVP | Валюта цены. |

Нет позиций → `{ items: [] }`.

---

## 14. Заявка (`Order`) — OMS

MVP принимает **лимит**. Рынок/стопы — позже, поля резервируем.

### 14.1. Состояния

| `status` | Смысл |
| --- | --- |
| `pendingNew` | Отправили, брокер ещё не ack. |
| `new` | На книге, исполнений нет. |
| `partiallyFilled` | Частичное исполнение. |
| `filled` | Исполнена полностью. |
| `pendingCancel` | Запрос снятия ушёл. |
| `cancelled` | Снята (возможно с частичным fill). |
| `rejected` | Отклонена брокером или нашим preview. |
| `expired` | Снята по времени (конец дня и т.п.). |

После реконнекта OMS **перечитывает** заявки и позиции с сервера, не из RAM UI.

### 14.2. Поля заявки

| Поле | Тип | Обяз. | Статус | Описание |
| --- | --- | --- | --- | --- |
| `orderId` | string | да после ack | MVP | Id брокера/OMS. До ack может отсутствовать, тогда ключ — `clientOrderId`. |
| `clientOrderId` | string | да на place | MVP | Идемпотентность клиента. UUID. Повтор с тем же id и тем же телом — та же заявка, не вторая. |
| `accountId` | string | да | MVP | Счёт. |
| `ticker` | string | да | MVP | Ключ. |
| `venue` | string | да | MVP | Ключ. Без venue place не принимается, если листингов > 1. |
| `side` | enum `buy` \| `sell` | да | MVP | Направление. |
| `type` | enum | да | MVP | `limit` (MVP). Далее: `market`, `stop`, `stopLimit`. |
| `qtyLots` | integer | да | MVP | Количество **лотов**, ≥ 1, кратно 1. Не штуки. |
| `price` | DecimalString \| null | да для limit | MVP | Лимитная цена. Для market — `null`. |
| `stopPrice` | DecimalString \| null | нет | позже | Для stop / stopLimit. |
| `timeInForce` | enum | да | MVP | MVP: `day`. Резерв: `gtc`, `ioc`, `fok`. |
| `status` | enum §14.1 | да | MVP | Состояние. |
| `rejectReason` | string \| null | нет | MVP | Текст/код отказа. |
| `filledQtyLots` | integer | да | MVP | Исполнено лотов. |
| `avgFillPrice` | DecimalString \| null | нет | MVP | Средняя цена исполнения. |
| `commission` | DecimalString \| null | нет | MVP | Комиссия. |
| `dryRun` | boolean | да в ответе place | MVP | Была ли это проверка без книги. |
| `createdAt` | datetime | да | MVP | Создание у нас. |
| `updatedAt` | datetime | да | MVP | Последнее изменение. |
| `brokerOrderId` | string \| null | нет | MVP | Сырой id брокера, для реконсиляции. |

Трейлинг, bracket, OCO — **не MVP**. Не копируем 10 PT-ордерных tools без preview.

---

## 15. Preview / Dry-run

Отдельный шаг до книги. Кнопка «Проверить» считает лот, шаг цены и сумму локально и не создаёт поручение: `PostSandboxOrder` и `PostOrder` из preview не вызываются. Чтение предварительной стоимости и доступных лотов допустимо. «Выставить» активно только после успешного preview и включённого live.

Факт кода: тикет запоминает тикер, сторону (`buy`/`sell`), лоты и цену проверенной заявки. Если что-то из этого изменилось, прошлая проверка больше не открывает «Выставить». После ответа на выставление проверка сбрасывается и блоттер автоматически обновляется. Под кнопками всегда видна причина: live песочницы выключен, нужна успешная проверка, либо лимит на покупку/продажу уйдёт в песочницу. Feed перед `PostSandboxOrder` сам повторяет проверку лота и шага цены.

Локальный feed, факт кода (полный справочник схем и примеров: [docs/local-feed-api-ru.md](local-feed-api-ru.md)):

| Маршрут | Что делает | Условие записи |
| --- | --- | --- |
| `GET /api/accounts` | Список счетов песочницы (`GetSandboxAccounts`) | Только чтение |
| `GET /api/portfolio` | Сводка портфеля, денежные балансы и позиции (`GetSandboxPortfolio` + `GetSandboxPositions`, опц. `?accountId=…`) | Только чтение |
| `GET /api/orders` | Чтение заявок песочницы для блоттера (`GetSandboxOrders`) | Только чтение |
| `POST /api/preview` | Локальная проверка лота, шага цены и суммы для `side` (`buy`/`sell`) | Не пишет книгу |
| `POST /api/place` | Лимитная заявка в песочницу (`buy` или `sell`, `day`) | Только `TINVEST_SANDBOX_LIVE=1`, иначе `LiveDisabled` |
| `POST /api/cancel` | Снятие активной заявки песочницы по `orderId` (вызывается из блоттера) | Только `TINVEST_SANDBOX_LIVE=1`, иначе `LiveDisabled` |

Вход `previewOrder` / `placeOrder` — одно тело:

| Поле | Тип | Обяз. | Статус | Описание |
| --- | --- | --- | --- | --- |
| `accountId` | string | да | MVP | Счёт. |
| `ticker` | string | да | MVP | Ключ. |
| `venue` | string | да | MVP | Ключ. |
| `side` | enum | да | MVP | buy/sell. |
| `type` | enum | да | MVP | `limit` в MVP. |
| `qtyLots` | integer | да | MVP | Лоты. |
| `price` | DecimalString | да для limit | MVP | Цена. |
| `timeInForce` | enum | нет | MVP | Дефолт `day`. |
| `clientOrderId` | string | да на place | MVP | На preview можно не слать — сервер сгенерирует. |
| `dryRun` | boolean | нет | MVP | Дефолт `true`. `placeOrder` без поля = dry-run. |

Выход preview:

| Поле | Тип | Обяз. | Описание |
| --- | --- | --- | --- |
| `ok` | boolean | да | Проверки прошли. |
| `dryRun` | boolean | да | Всегда `true` для preview. |
| `notional` | DecimalString | да | Оценка суммы сделки (цена × лот × qtyLots). |
| `commissionEst` | DecimalString \| null | нет | Оценка комиссии. |
| `buyingPowerAfter` | DecimalString \| null | нет | Доступно после сделки. |
| `issues` | `PreviewIssue[]` | да | Пусто, если `ok`. Иначе список причин (`LotSize`, `PriceStep`, `InsufficientFunds`, `Rejected`, `LiveDisabled`, …). |

`PreviewIssue`: `code` (§6), `message`, `field?` (какое поле входа).

`placeOrder({ dryRun: true })` семантически равен preview, но возвращает **виртуальный** `Order` со `status: new` (или `rejected`) без `brokerOrderId`. Книга брокера не меняется.

`cancelOrder`:

| Поле | Тип | Обяз. | Описание |
| --- | --- | --- | --- |
| `orderId` или `clientOrderId` | string | да один из | Что снимать. |
| `accountId` | string | нет | Уточнение счёта. |
| `dryRun` | boolean | нет | Дефолт `true`. |

Описание cancel **не** копипаста «ответ на выставление заявки».

---

## 16. MCP

Терминал сам поднимает MCP: stdio (основной) и опционально loopback HTTP. Tools = те же операции, что UI. Агент не получает «особую» семантику ордеров.

Транспорт не добавляет пол ~2 с. Имена tools — глагол + сущность, **без** класса бумаги в имени (`getQuote`, не `get_stock_quote`). Класс — поле `kind`.

### 16.1. Каталог tools

| Tool | Статус | Назначение |
| --- | --- | --- |
| `get_status` | bootstrap (IPC), MCP в MVP | `liveTrading`, `engine`, `product`, `connected`, `brokerEnv`. |
| `get_accounts` | MVP | Список счетов. |
| `find_instruments` | MVP | Поиск. Пусто → `items: []`. |
| `get_instrument` | MVP | Карточка по ticker+venue (или isin). |
| `get_quote` | MVP | BBO. Не стакан. |
| `get_orderbook` | MVP read / UI фаза 3 | Лестница. |
| `get_candles` | MVP | Свечи. |
| `get_balances` | MVP | Деньги. `accountId` опционален. |
| `get_positions` | MVP | Позиции. |
| `get_portfolio` | MVP | Сводка. |
| `get_orders` | MVP | Блоттер. Фильтры: account, status, ticker. |
| `preview_order` | MVP | Проверка без книги. |
| `place_order` | MVP | Дефолт dry-run. |
| `cancel_order` | MVP | Дефолт dry-run. |

Нет отдельных `limit_order` / `market_order` / `trailing_*` как 10 разных tools. Тип заявки — поле `type`.

### 16.2. Примеры

Успех, пустой поиск:

```json
{ "items": [] }
```

Ошибка фильтра:

```json
{
  "isError": true,
  "code": "InvalidFilter",
  "message": "isin is not a valid ISO 6166 value",
  "retryable": false,
  "details": { "field": "isin" }
}
```

Quote (BBO):

```json
{
  "ticker": "SBER",
  "venue": "MOEX",
  "last": "273.97",
  "bid": "273.97",
  "ask": "273.98",
  "bidQty": "120",
  "askQty": "80",
  "tradingStatus": "trading",
  "qtyUnit": "lot",
  "asOf": "2026-12-08T16:24:00.000Z"
}
```

Place без live:

```json
{
  "isError": true,
  "code": "LiveDisabled",
  "message": "live trading is off; retry with dryRun true or enable live in the app",
  "retryable": false,
  "details": { "dryRun": false, "liveTrading": false }
}
```

---

## 17. UI — поверхности и поля

Тема: тёмная. Кроссхейр и синхрон тикера между панелями — наша оболочка, не библиотека графика.

### 17.1. TopBar (bootstrap)

| Элемент | Источник | Статус | Поведение |
| --- | --- | --- | --- |
| Имя продукта | `status.product` | bootstrap | `"Desk Terminal"`. |
| Подпись | константа | bootstrap | `ticker + venue · not a broker id`. |
| Badge Sandbox | константа | bootstrap | Среда. В MVP читает `brokerEnv`. |
| Badge Live off / Sandbox live | `liveTrading` | bootstrap | «Live off», пока live выключен. При `TINVEST_SANDBOX_LIVE=1` — «Sandbox live». UI перечитывает `/api/status` каждые 2 с. |
| Badge Disconnected | нет сессии | bootstrap | В MVP: Connected / Reconnecting / Disconnected. |

### 17.2. Watchlist (bootstrap)

Колонки:

| Колонка | Поле | Статус | Сейчас |
| --- | --- | --- | --- |
| Ticker | `row.ticker` | bootstrap | Моноширинный. |
| Name | `row.name` | bootstrap | Вторая строка, truncate (длинные имена вроде T-Technologies). |
| Venue | `row.venue` | bootstrap | `MOEX`. |
| Bid | `quote.bid` | колонка есть, данные MVP | Из потока feed; без feed «—». |
| Ask | `quote.ask` | колонка есть, данные MVP | Из потока feed; без feed «—». |

Выбор строки задаёт `InstrumentId` для графика. Ключ списка: `ticker:venue`. Ширина сайдбара desktop: 300px. Метка `sample` в шапке, пока данные не живые.

Пустой вочлист (MVP, если пользователь всё снял): текст «Нет инструментов. Найдите тикер.» + поле поиска. Состояние загрузки: скелетон строк, не пустой экран как ошибка. Ошибка адаптера: баннер с `code` + `message`, список sample не подменять молча.

### 17.3. Chart pane (bootstrap)

| Элемент | Поле | Статус | Сейчас |
| --- | --- | --- | --- |
| Заголовок | `ticker · venue` | bootstrap | `instrumentLabel`. |
| Имя | `name` | bootstrap | Скрыто на узком экране. |
| Таймфреймы | `interval` | визуал bootstrap, данные MVP | `1m`, `5m`, `1h`, `D`; выделен `D`. |
| Свечи | `Candle[]` | MVP | Реализовано: `GET /api/candles`, Lightweight Charts. Пустой ответ и ошибка — отдельные состояния. |
| Ось цены | last/high/low | MVP | Bootstrap: четыре «—». |
| Полоса BBO | `bid` / `ask` | визуал bootstrap | `BBO · bid — / ask —`. Явная подпись: «Not a DOM. Level 2 is a later slice.» |

Пустой график — **намеренное** состояние bootstrap, не баг.

### 17.4. StatusBar (bootstrap)

| Элемент | Поле | Статус |
| --- | --- | --- |
| `LIVE OFF` / `SANDBOX LIVE` | `liveTrading` | bootstrap |
| `dry-run default` | политика | bootstrap |
| метка engine | `status.engine` | bootstrap: `engine stub` (Tauri) или `web preview` |
| `no broker · no secrets in repo` | политика | bootstrap |

### 17.5. Тикет заявки (MVP, реализовано кроме выбора счёта M6)

Реализовано: переключатель стороны «Купить» / «Продать» (`buy`/`sell`), лоты, цена (подсказка ask для покупки и bid для продажи), «Проверить», «Выставить покупку» / «Выставить продажу» с gating по §15, текстовая причина выключенной кнопки, сообщения результата и номер принятой заявки. Выбор `accountId` появится вместе с M6.

Поля формы = вход `placeOrder` (§15). Кнопки: «Проверить» (`previewOrder`), «Выставить» (активна после ok preview и opt-in). Чекбокс/тумблер live **не** стоит на тикете по умолчанию — только в настройках.

Состояния: idle, validating, preview-ok, preview-fail (`issues[]`), submitting, ack, reject.

**Хоткеи (P2-3).** При фокусе внутри тикета: Enter — preview, Ctrl/⌘+Enter — place (только если кнопка «Выставить» была бы активна), Ctrl+Shift+Backspace — снять последнюю снимаемую заявку счёта. Список сочетаний показан под формой. Обработчик не вызывает `preventDefault` на системных аккордах.

### 17.6. Блоттер (MVP, реализовано в `ui/src/components/Blotter.tsx`)

Колонки: время, инструмент (`ticker` + `venue`), сторона (`Купить` / `Продать`), тип (`limit`), лоты (`filledQtyLots/qtyLots`), цена, статус, `orderId`, действие («Отменить» для активных и частично исполненных заявок). Кнопка «Отменить» заблокирована при выключенном live (`TINVEST_SANDBOX_LIVE=1`), показывает состояние загрузки, ошибку или подтверждение и сразу обновляет список. Есть ручная кнопка «Обновить», автообновление раз в 5 с при живом потоке и немедленное обновление после выставления заявки из тикета. Пусто: «Нет заявок за сессию».

### 17.7. Портфель (MVP, реализовано в `ui/src/components/Portfolio.tsx`)

Вкладка «Портфель» в нижней панели рядом с «Заявки». Показывает счёт (переключатель, если счетов больше одного), общую оценку портфеля, относительную доходность, денежные остатки по валютам (`available` / `blocked`) и таблицу позиций (`ticker · venue`, `kind`, `qty`, `avgPrice`, `currentPrice`, `expectedYield` в зелёном/красном цвете). Есть кнопка «Обновить» и опрос раз в 10 с при живом потоке. Пусто: «Позиций нет».

### 17.8. Адаптив

Desktop: сайдбар 300px + график. Mobile/web preview: вочлист сверху (max-height 40vh), график снизу. Те же поля, без потери `venue`.

### 17.9. Раскладки и hotkeys (фаза 2)

Сохраняемые панели — сделано в V2-2. Хоткеи тикета (P2-3) — сделано: `W-hotkeys` (`HotkeySheet`) и компактный список в `W-ticket`. Скальперские действия стакана — фаза 3 (P3-6, P3-7). Каркас плагинов (P2-5) — сделано: `W-plugin` (`PluginSlot`), локальный модуль через `registerPlugin`, сеть и брокер недоступны. Магазина нет.

### 17.10. DOM (фаза 3)

Лестница bid/ask из `OrderBook`, клик по цене уровня ставит цену в тикет, клик по объёму уровня ставит лоты в тикет. Оба клика заявку не отправляют. При фокусе на лестнице Ctrl/⌘+Alt+Backspace и кнопка «Снять все» снимают все снимаемые заявки текущего счёта при включённом live. Запрещено строить DOM из одного уровня BBO.

---

## 18. Шина событий engine

Внутренний поток (не MCP). UI подписывается через Tauri events / websocket loopback.

| Событие | Payload | Статус | Когда |
| --- | --- | --- | --- |
| `status` | §4 AppStatus | bootstrap (`app_status` по запросу) | Старт, смена live/connection. |
| `quote` | Quote | MVP | Обновление BBO. |
| `candle` | Candle | MVP | Новый/обновлённый бар (`isComplete`). |
| `orderbook` | OrderBook | фаза 3 (UI) | Снимок или дифф; не строить из BBO. |
| `trade` | TimeAndSales row | фаза 3 (UI) | `price`, `qty`, `side`, `at`. |
| `order` | Order | MVP | Смена статуса заявки. |
| `position` | Position | MVP | Смена позиции. |
| `balance` | Balance | MVP | Смена денег. |
| `error` | Error envelope | MVP | Транспорт/адаптер. |
| `reconnect` | `{ attempt, connected }` | MVP | Реконнект; после него OMS тянет snapshot ордеров и позиций. |

---

## 19. Адаптеры брокеров

Один набор трейтов: `MarketData`, `Execution`, `Accounts`. UI и MCP **не** знают FIGI как ключ.

| Адаптер | ОС | Статус | Заметки |
| --- | --- | --- | --- |
| T-Invest sandbox | все | MVP | gRPC на `sandbox-invest-public-api.tbank.ru:443`. Proto зафиксированы в `crates/adapter-tinvest/proto` (снимок контрактов, commit `4a4490fd2991043b41a9a07520e8d6428a1de91a`). Заголовок `x-app-name`: `deskterminal.TradingDesk`. |
| Finam Trade API | все | V2-5 | REST-шлюз `https://api.finam.ru`; секрет → JWT; символ `ticker@mic`; демо-счёт как `sandbox`. |
| T-Invest prod | все | после MVP | Отдельный `brokerEnv`, live всё ещё opt-in. |
| TRANSAQ | только Windows | фаза 5 | `TXmlConnector.dll` с машины пользователя, не в нашем source distro. На macOS/Linux: `AdapterUnavailable`. |
| QUIK | Windows (клиент) | фаза 5 | Trans2QUIK / Lua `sendTransaction` / DDE к **уже установленному** QUIK. Не замена workstation. |
| ccxt | все | фаза 6 | Крипта. |

Прямого MOEX-коннекта нет: стакан Мосбиржи не открытые данные.

Токен: переменная окружения / OS keychain / локальный config вне git. README описывает куда вписать, репозиторий не содержит значений.

Маппинг T-Invest → наш домен (адаптер, не UI):

| Наше поле | T-Invest |
| --- | --- |
| `ticker` | `ticker` |
| `venue` | из `classCode` / `exchange` (TQBR → `MOEX`) |
| `figi` | `figi` |
| `brokerInstrumentId` | `uid` |
| `lot` | `lot` |
| `priceStep` | `min_price_increment` |
| `qtyLots` | `lots` |
| `price` | quotation `units`+`nano` → DecimalString |

---

## 20. Роботы (фаза 4)

P4-1…P4-5 сделаны: отдельный процесс, IPC v1, белый список, потолок размера, остановка по `maxLoss`, журнал и пример стратегии. Если брокер не отдал `expectedYield`, убыток считается из цен позиции или из операций счёта.

API стратегии видит только engine: бар/тик/стакан, свои заявки и позиции, `preview` / `place` / `cancel`. Прямого сокета к брокеру нет.

Изоляция: отдельный процесс (или WASM). Падение робота не роняет терминал.

Лимиты (поля конфига робота):

| Поле | Тип | Описание |
| --- | --- | --- |
| `allowedTickers` | `{ticker, venue}[]` | Белый список. |
| `maxQtyLots` | integer | Потолок размера. |
| `maxLoss` | DecimalString | Kill switch по убытку. |
| `robotEnabled` | boolean | Тумблер 1. |
| `liveTrading` | boolean | Тумблер 2, тот же глобальный. |

Язык первой волны: Rust-плагин или Python sidecar по стабильному IPC. Не QLua внутри чужого окна. Каталог `strategies/` — примеры, не ядро.

---

## 21. Сборка, CI, лицензии

| Что | Как |
| --- | --- |
| Лицензия проекта | Apache-2.0 |
| NOTICE | Attribution Lightweight Charts + Tauri |
| Зависимости ядра | Apache-2.0 / MIT / BSD. AGPL — стоп в CI (`deny.toml`, `scripts/check-npm-licenses.mjs`) |
| StockSharp | Не копировать, не форкать |
| Nautilus | Только опциональный backend, не default feature |
| CI | GitHub Actions: `ubuntu-latest`, `windows-latest`, `macos-latest`; `cargo test --workspace --locked`; `npm run build` в `ui/` |
| Секреты в CI | Не класть. e2e заявок — sandbox-токен только в opt-in job |
| Релизы (фаза «три ОС») | MSI/NSIS, DMG arm64+x64, AppImage или .deb. Подпись. Песочница по умолчанию |

---

## 22. IPC bootstrap (факт кода)

Единственная Tauri-команда сейчас:

`app_status` →

```json
{
  "liveTrading": false,
  "engine": "engine stub",
  "product": "Desk Terminal"
}
```

Web preview без Tauri подставляет `engine: "web preview"`, тот же `liveTrading: false`.

Загрузка: UI стартует с `engine: "loading"`, затем читает статус.

---

## 23. Критерий готовности MVP

- Сборка на трёх ОС без TRANSAQ.
- Sandbox T-Invest: поиск по тикеру, свечи, BBO, dryRun, opt-in заявка, портфель.
- MCP: те же операции; намеренная ошибка — `isError` + код, не 200+текст; `get_quote` не называется стаканом.
- README: как запустить, куда вписать токен, почему live выключен.
- В репозитории нет StockSharp, нет AGPL-ядра, нет обещания «замена QUIK».

Порядок работ: не начинать DOM / роботов / TRANSAQ, пока этот цикл не закрыт.

---

## 24. Индекс полей (алфавит)

`access`, `accountId`, `adapter`/`AdapterUnavailable`, `allowedTickers`, `apiTradeAvailable`, `asOf`, `ask`, `askQty`, `avgFillPrice`, `avgPrice`, `avgPriceFifo`, `bid`, `bidQty`, `blocked`, `blockedQty`, `brokerEnv`, `brokerInstrumentId`, `brokerOrderId`, `buyingPowerAfter`, `change`, `changePct`, `classCode`, `clientOrderId`, `close`, `code`, `commission`, `commissionEst`, `connected`, `createdAt`, `currency`, `currentPrice`, `depth`, `details`, `dryRun`, `engine`, `expectedYield`, `expectedYieldPct`, `expirationDate`, `figi`, `filledQtyLots`, `firstCandleAt`, `forQualInvestor`, `from`, `high`, `includeExpired`, `interval`, `isComplete`, `isError`, `isin`, `issues`, `items`, `kind` (инструмент / счёт), `last`, `lastAt`, `lastQty`, `limit`, `limitDown`, `limitUp`, `liveTrading`, `lot`, `low`, `maxLoss`, `maxPrice`, `maxQtyLots`, `message`, `minPrice`, `name`, `nextCursor`, `notional`, `ok`, `open`, `orderId`, `orders` (счётчик на уровне стакана), `price`, `priceStep`, `product`, `qty`, `qtyLots`, `qtyUnit`, `query`, `rejectReason`, `retryable`, `retryAfterMs`, `robotEnabled`, `side`, `status` (заявка / счёт / торги), `stopPrice`, `ticker`, `time`, `timeInForce`, `to`, `total`, `tradingStatus`, `type`, `updatedAt`, `valuation`, `valuationCurrency`, `venue`, `volume`.

---

## 25. Декомпозиция: фичи и виджеты по фазам

Фазы идут по порядку. Фазу N+1 начинаем после критерия выхода фазы N.

**Фича** — вертикальный срез, который сдаётся отдельной задачей: тип или метод в `core`/`engine`/`adapter`, tool MCP, если операция видна человеку или агенту, и состояния виджета. Одна фича — один pull request.

**Виджет** — панель на экране. У каждого виджета с данными четыре состояния: пусто, загрузка, ошибка (`code` + `message`), данные. Виджет можно собирать по частям: в таблице указана фича, вместе с которой появляется очередное поведение.

Общая раскладка окна на всех фазах: `TopBar` сверху, рабочая область в центре, `StatusBar` снизу. В рабочей области слева список, справа график; нижние панели (тикет, блоттер, портфель, DOM) добавляются в своей фазе и в bootstrap отсутствуют.

### 25.0. Bootstrap — оболочка без брокера

Уже в репозитории. Новые фичи сюда не добавляем.

**Выход:** тёмное окно, sample-вочлист, пустой график, `liveTrading = false`, CI на трёх ОС, AGPL режется.

| ID | Фича | Сдано, когда |
| --- | --- | --- |
| B1 | Каркас Tauri 2 + web preview на порту 3847 | Окно и браузер показывают одну оболочку |
| B2 | `InstrumentId` = `ticker` + `venue` | Тест в `crates/core`; FIGI не ключ |
| B3 | Live выключен константой | `LIVE_TRADING_DEFAULT = false`, тумблера нет |
| B4 | Sample watchlist из шести бумаг MOEX | Выбор строки меняет заголовок графика |
| B5 | Лицензии и CI | Apache-2.0, `NOTICE`, `cargo-deny`, npm-проверка, три ОС |

| ID | Виджет | Что на экране в этой фазе |
| --- | --- | --- |
| W-top | `TopBar` | Имя продукта, бейджи Sandbox / Live off / Disconnected |
| W-watch | `Watchlist` | Колонки Ticker, Name, Venue, Bid, Ask. Bid/Ask — прочерк. Метка sample |
| W-chart | `ChartPane` | Заголовок `ticker · venue`, таймфреймы `1m 5m 1h D` (выделен D), пустые свечи, полоса `BBO · bid — / ask —`, подпись что это не DOM |
| W-status | `StatusBar` | `LIVE OFF`, dry-run default, метка engine |

### 25.1. MVP — песочница T-Invest

Одно окно, один брокер, sandbox, лимитная заявка. Цикл: тикер → свечи и BBO → dry-run → opt-in заявка в sandbox → позиция и блоттер → те же операции в MCP.

**Выход:** критерий §23. DOM, роботы, TRANSAQ, QUIK, скальперские хоткеи и магазин плагинов в эту фазу не входят.

Порядок сдачи сверху вниз.

| ID | Фича | Сдано, когда | Виджет | Состояние |
| --- | --- | --- | --- | --- |
| M1 | Подключение sandbox-токена | Токен в keychain или локальном файле вне git. Статус `connected`. Ошибка `Unauthenticated` с кодом | `W-top`, `W-settings` | сделано: токен из локального `.env`/окружения, `/api/status` отдаёт `tokenConfigured`, в `TopBar` показаны `Connected`/`Connecting`/`Disconnected` и бейдж `No token`, ошибка маппится в `Unauthenticated` |
| M2 | Поиск инструмента | `find_instruments` по ticker / isin / venue / kind. Пусто → `{ items: [] }`. Несколько листингов — несколько строк | `W-search`, `W-watch` | сделано: `search_instruments` + `GET /api/instruments/search`, виджет `InstrumentSearch` добавляет бумаги в вочлист по `ticker:venue` |
| M3 | Карточка инструмента | `get_instrument` отдаёт lot, priceStep, isin, figi, tradingStatus | `W-card` | сделано: `load_instrument_card` (`GetInstrumentBy`) + `GET /api/instrument?ticker=…&venue=…`, панель `InstrumentCard` с lot, priceStep, currency, classCode, ISIN, tradingStatus и вторичным FIGI |
| M4 | Свечи | `get_candles`, интервалы §10, график Lightweight Charts, пустое окно остаётся пустым состоянием | `W-chart` | сделано |
| M5 | BBO | `get_quote` заполняет bid/ask/last. В ответе нет лестницы `bids`/`asks` | `W-watch`, `W-chart` | сделано: один поток глубины 1, лестницы нет |
| M6 | Счета | `get_accounts`. Выбранный `accountId` фильтрует деньги и позиции той же строкой, что «все счета» | `W-account` | сделано: `GET /api/accounts`, маппинг `map_account` и выбор счёта во вкладке «Портфель» |
| M7 | Портфель | `get_balances`, `get_portfolio`, `get_positions`. Пустой счёт — пустые таблицы | `W-portfolio` | сделано: `GET /api/portfolio` (опц. `?accountId=…`), мапперы `map_balances`/`map_portfolio`/`map_position`, вкладка «Портфель» в UI |
| M8 | OMS лимитной заявки | Состояния §14.1. После реконнекта снимок с брокера, не из памяти UI | `W-blotter`, `crates/engine` | сделано: `OmsStore` в `crates/engine` с машиной состояний §14.1 и `reconcile_snapshot`, `GET /api/orders?accountId=…`, в `Blotter` — бейджи статусов, фильтры и панель деталей заявки |
| M9 | Проверка заявки | `preview_order` / `place_order` с `dryRun: true` считает лот, шаг цены, деньги и площадку. Книга не меняется | `W-ticket` | сделано: `POST /api/preview` и кнопка «Проверить» |
| M10 | Заявка в sandbox | `place_order` с `dryRun: false` проходит только при `liveTrading`. Иначе `LiveDisabled`. Снятие — `cancel_order`, тоже dry-run по умолчанию | `W-ticket`, `W-blotter`, `W-settings` | сделано: Buy/Sell в тикете и API, `POST /api/place`, `GET /api/orders`, `POST /api/cancel` за `TINVEST_SANDBOX_LIVE=1`, блоттер с кнопкой «Отменить» (`W-settings` остаётся в M1) |
| M11 | MCP v1 | Tools §16.1 с теми же полями, что UI. Ошибка — `isError` и код §6 | `crates/mcp` (`desk-mcp`, stdio) | сделано: 14 tools §16.1, JSON-RPC 2.0 stdio, `dryRun` по умолчанию, `LiveDisabled` при выкл. live, `isError: true` + `ApiError`, гайд `docs/mcp-ru.md` |
| M12 | Конверт ошибок в UI | Баннер виджета показывает `code` и `message`, sample-список при ошибке сети не подменяется | все виджеты MVP (`ErrorBanner`) | сделано: `ApiError` / `ErrorCode` в `crates/core`, маппинг на всех `/api/*` маршрутах, общий `ErrorBanner` во всех виджетах UI без подмены sample-вочлиста |

| ID | Виджет | Поведение, которое появляется в MVP |
| --- | --- | --- |
| W-settings | `SettingsDialog` | Поле токена (значение маскируется), `brokerEnv` = sandbox, тумблер live выключен, кнопка «Подключить» |
| W-search | `InstrumentSearch` | Строка поиска, результаты ticker + venue + name, выбор добавляет бумагу в вочлист |
| W-watch | `Watchlist` | Живые bid/ask, состояния пусто / загрузка / ошибка. Ключ строки `ticker:venue` |
| W-card | `InstrumentCard` | lot, priceStep, isin, tradingStatus выбранной бумаги. FIGI вторичным текстом |
| W-chart | `ChartPane` | Серия свечей, смена интервала, кроссхейр, полоса BBO с числами |
| W-account | `AccountSwitcher` | Список счетов, один выбранный `accountId` на тикет, блоттер и портфель |
| W-ticket | `OrderTicket` | side, type=limit, qtyLots, price, кнопки «Проверить» и «Выставить». «Выставить» активна после успешного preview и включённого live. При фокусе: Enter / Ctrl+Enter / Ctrl+Shift+Backspace (P2-3) |
| W-blotter | `Blotter` | Колонки §17.6, детали заявки, снятие. Пусто: «Нет заявок за сессию» |
| W-portfolio | `Portfolio` | Сводка и таблица позиций §17.7. Пусто: «Позиций нет» |
| W-toast | `ErrorBanner` | `code` + `message` у виджета, который запросил данные |

Раскладка MVP: сверху `W-top` и `W-account`, слева `W-search` + `W-watch`, центр `W-chart`, под графиком `W-ticket`, справа или снизу вкладки `W-blotter` и `W-portfolio`. На ширине < 768 px вочлист над графиком, `venue` остаётся видимым.


### 25.1a. План развития v2 (V2-1 … V2-8)

Продолжение MVP после M1–M12. Подробно: [docs/roadmap-v2-ru.md](roadmap-v2-ru.md) — состав PR, критерии приёмки, граф зависимостей (§3), противоречия C1–C10 (§4), бюджеты производительности и надёжности (§5).

Номер **25.1a** выбран потому, что §25.2–§25.7 уже заняты фазами 2–6 и сводкой. v2 поглощает P2-1 и P2-2 и задаёт общий контракт подключений, к которому позже подключаются адаптеры фаз 5 и 6. Фазы 3, 4 и оставшаяся часть фаз 5–6 не отменяются.

Четыре требования: работа на нескольких мониторах; гибкие рабочие столы с разным набором виджетов и их размером; несколько аккаунтов, в том числе от разных брокеров; аналитика портфеля.

| ID | Этап | Требование | Сдано, когда | Зависит от | Состояние |
| --- | --- | --- | --- | --- | --- |
| V2-1 | Доменный фундамент мультиаккаунта | 3 | `BrokerId`, `ConnectionId`, `AccountKey`, `CanonicalInstrumentKey` + `BrokerInstrumentRef`, трейты `BrokerAdapter`, `AccountSafetyGuard`; текущие тесты без изменения контрактов | M1–M12 | реализовано |
| V2-2 | Гибкие рабочие столы в одном окне (P2-1, P2-2) | 2 | `dockview-react` (MIT), `WidgetRegistry` виджетов MVP, цветовые группы, пресеты, `schemaVersion` и откат битого файла; браузерный pop-out выключен (C2) | M1–M12, параллельно с V2-1 | реализовано |
| V2-3 | Единый бэкенд, подключения, Keychain, `accountKey` | 3 | Оркестрация вынесена из example `quote_feed.rs`; `/api/connections`; `place`/`cancel` без `accountKey` дают `InvalidArgument`, а не первый счёт; два подключения не смешивают OMS; снятые заявки видны после перезапуска и в `desk-mcp` | V2-1 | реализовано |
| V2-4 | Мультимонитор Tauri 2 | 1 | Нативные окна `desk-win-*`, один брокерский поток на все окна, синхронизация цветовых групп, окно с отключённого монитора возвращается на основной | V2-2, мягко V2-3 | реализовано |
| V2-5 | Второй брокер: Finam Trade API (gRPC) | 3 | Счета T-Invest и Finam в одном столе и блоттере; заявка проверяется по правилам целевого брокера; отказ Finam не останавливает T-Invest | V2-1, V2-3 | реализовано |
| V2-6 | SQLite и движок аналитики | 4 | `GetOperationsByCursor` с идемпотентной записью; NAV, P&L, TWR, XIRR, аллокация, HHI, просадка, Sharpe/Sortino, бенчмарки; расчёт в фоне | V2-1, мягко V2-3 | реализовано |
| V2-7 | Виджеты аналитики и read-only MCP | 4 | `W-analytics-summary`, `W-allocation`, `W-equity-curve`, `W-pnl-attribution`, `W-risk`; `get_portfolio_analytics`, `get_allocation`, `get_equity_curve`, `get_operations_summary` | V2-2, V2-6 | реализовано |
| V2-8 | Третий брокер Alor OpenAPI и выпуск v2.0 | 1–4 | gRPC- и REST+WS-адаптеры работают одновременно; экспорт раскладок без секретов; E2E на трёх ОС | V2-4, V2-5, V2-7 | реализовано (v2.0.0) |

Критический путь: V2-1 → V2-3 → V2-5 → V2-8 и V2-1 → V2-6 → V2-7 → V2-8. Рекомендуемый старт: V2-1 и V2-2 параллельно, затем V2-3 не позже V2-4.

Главные противоречия, которые этапы обязаны закрыть (полный список C1–C10 в roadmap):

- **C1.** Один `TINVEST_SANDBOX_LIVE` на процесс и выбор первого счёта в `place`/`cancel` несовместимы с несколькими счетами. Закрывает V2-1 и V2-3 через `AccountSafetyGuard` и обязательный `accountKey` в торговых вызовах.
- **C3.** Окна не открывают свои подписки к брокеру: единый бэкенд, дедупликация подписок, объединение обновлений. Закрывает V2-3 и V2-4.
- **C4.** Сессионный блоттер в памяти `quote_feed` не виден `desk-mcp` и не хранит историю. Закрывает V2-3 и V2-6 через SQLite (WAL).
- **C6.** Маршруты `/api/*` внутри example адаптера T-Invest не подходят для нескольких брокеров. Закрывает V2-3.
- **C8.** Новые зависимости только MIT / Apache-2.0 / BSD; проверка `cargo deny check licenses` и `npm run check:licenses`.

Требования к производительности и надёжности v2 — §26.8.

### 25.2. Фаза 2 — раскладки, хоткеи, каркас плагинов

После того как MVP торгует в sandbox.

**Выход:** пользователь сохраняет расположение панелей, шлёт и снимает лимит с клавиатуры, вешает локальный индикатор на график. Магазина плагинов нет. Скальперские хоткеи стакана — фаза 3.

| ID | Фича | Сдано, когда | Виджет |
| --- | --- | --- | --- |
| P2-1 | Раскладка окон | Позиции панелей пишутся в файл в каталоге приложения. Битый файл открывает раскладку по умолчанию | `W-layout` |
| P2-2 | Несколько графиков одного тикера | Две панели делят `ticker`+`venue`. Смена бумаги в вочлисте обновляет обе | `W-chart` |
| P2-3 | Хоткеи тикета | Сделано: фокус в тикете — preview (Enter), подтверждение place (Ctrl+Enter), снятие последней заявки (Ctrl+Shift+Backspace). Список клавиш виден в тикете и в `W-hotkeys` | `W-hotkeys`, `W-ticket` |
| P2-4 | Индикаторы TA-Lib | Сделано: SMA и RSI через TA-Lib (`ta-lib`). Свой RSI не пишем. Вкл/выкл и период в легенде | `W-indicators` |
| P2-5 | Каркас плагина | Сделано: локальный модуль регистрирует панель через `registerPlugin`. Сеть и брокер недоступны, только engine. Пустой слот, пока не загружен | `W-plugin` |
| P2-6 | Шкала истории | Сделано: `firstCandleAt` на карточке инструмента; график не прокручивается левее первой дневной свечи | `W-chart` |

| ID | Виджет | Поведение |
| --- | --- | --- |
| W-layout | `LayoutBar` | Сохранить / сбросить раскладку, имя пресета |
| W-hotkeys | `HotkeySheet` | Таблица действий и сочетаний, без захвата системных клавиш |
| W-indicators | `IndicatorLegend` | Вкл/выкл SMA и RSI, параметры период |
| W-plugin | `PluginSlot` | Пустое место панели, если модуль не загружен; имя модуля, если загружен |

KLineChart подключаем только если на канве нужны линейки, и тогда один виджет графика, не два движка сразу.

### 25.3. Фаза 3 — стакан и лента

Только когда адаптер отдаёт глубину. Один уровень BBO лестницей не рисуем.

**Выход:** `get_orderbook(depth)` и лента сделок на экране, клик по цене стакана подставляет её в тикет.

| ID | Фича | Сдано, когда | Виджет |
| --- | --- | --- | --- |
| P3-1 | Снимок стакана | `get_orderbook`, depth 1…50, дефолт 10. bids по убыванию, asks по возрастанию числовой цены | `W-dom` |
| P3-2 | Поток стакана | Событие `orderbook`: снимок или дифф, `asOf` на каждом кадре. Кадр не уменьшает выбранную глубину | `W-dom` |
| P3-3 | Лента сделок | `price`, `qty`, `side`, `at`. В UI не больше 500 последних строк | `W-tape` |
| P3-4 | Цена из стакана в тикет | Клик по уровню пишет `price` в `W-ticket`, заявку сам не отправляет | `W-dom`, `W-ticket` |
| P3-5 | Лимиты сессии | `limitUp` / `limitDown` на лестнице, если брокер их отдал | `W-dom` |
| P3-6 | Объём с уровня | Клик по Bid qty / Ask qty пишет лоты в `W-ticket`, заявку сам не отправляет | `W-dom`, `W-ticket` |
| P3-7 | Снятие всех | Ctrl/⌘+Alt+Backspace и «Снять все» снимают рабочие заявки счёта при live opt-in. Ошибка по одной заявке не останавливает остальные | `W-dom` |

| ID | Виджет | Поведение |
| --- | --- | --- |
| W-dom | `DomLadder` | Две колонки bid/ask, объём, спред, выбор глубины. Пусто, если адаптер не умеет глубину: сообщение `Unavailable`, без нарисованного BBO |
| W-tape | `TimeAndSales` | Последние сделки сверху, сторона buy/sell цветом |

Скальперские действия стакана (P3-6, P3-7) сделаны: объём с уровня и снятие всех.

### 25.4. Фаза 4 — роботы

**Выход:** стратегия в отдельном процессе ходит в engine методами preview / place / cancel. Падение процесса робота оставляет терминал живым. Live робота включается двумя тумблерами: `robotEnabled` и `liveTrading`.

| ID | Фича | Сдано, когда | Виджет |
| --- | --- | --- | --- |
| P4-1 | Процесс робота | Сделано: процесс `desk-robot`, IPC v1, без сокета к брокеру | `W-robots` |
| P4-2 | Белый список и размер | Сделано: `allowedTickers`, `maxQtyLots`. Заявка вне списка или больше потолка — `Rejected` | `W-robot-config` |
| P4-3 | Ограничение убытка | Сделано: `maxLoss` гасит робота и снимает его рабочие заявки. Без live снятие dry-run. Пустой `expectedYield` не отключает проверку | `W-kill` |
| P4-4 | Журнал | Сделано: старт, preview, place, cancel, отказ, остановка. Поля события и время. Без токена в тексте | `W-robot-log` |
| P4-5 | Пример стратегии | Сделано: `strategies/preview_once.py` вызывает только engine, заявки dry-run | — |

| ID | Виджет | Поведение |
| --- | --- | --- |
| W-robots | `RobotList` | Имя, статус running/stopped, счёт |
| W-robot-config | `RobotConfig` | Тикеры, maxQtyLots, maxLoss, тумблер `robotEnabled` |
| W-kill | `KillSwitch` | Одна кнопка «Остановить роботов» |
| W-robot-log | `RobotLog` | Последние события с временем и полями вызова, пусто если робот не запускался |

### 25.5. Фаза 5 — TRANSAQ, затем QUIK

Тот же UI и тот же MCP. Меняется адаптер. Прямого коннекта к Мосбирже нет.

**Выход 5a:** на Windows котировки, свечи и лимит идут через `TXmlConnector.dll` с машины пользователя. На macOS и Linux адаптер отсутствует, UI показывает `AdapterUnavailable`.

**Выход 5b:** тот же цикл через уже установленный QUIK (Trans2QUIK / Lua `sendTransaction` / DDE). QUIK остаётся программой брокера, мы её не подменяем.

| ID | Фича | Сдано, когда | Виджет |
| --- | --- | --- | --- |
| P5-1 | Выбор адаптера | Сделано: каталог `tinvest`, `finam`, `alor`, `transaq`, `quik`. Недоступный на этой ОС не выбирается | `W-broker` |
| P5-2 | TRANSAQ Windows | Сделано: `cfg(windows)`, DLL не в исходниках репозитория. Маппинг `seccode`+`board` в `ticker`+`venue` | `W-broker` |
| P5-3 | QUIK-клиент | Сделано: заявки уходят в установленный QUIK. OMS хранит состояния §14.1 | `W-broker` |
| P5-4 | Честный отказ | Сделано: сборка без DLL даёт `AdapterUnavailable`, остальные адаптеры работают; отказ виден в `W-broker` и `W-status` | `W-broker`, `W-status` |

| ID | Виджет | Поведение |
| --- | --- | --- |
| W-broker | `BrokerPicker` | Список адаптеров, подпись «недоступен на этой ОС» или «нет DLL», без серой кнопки которая молча ничего не делает |
| W-status | `StatusBar` | `LIVE OFF`, dry-run default, метка engine; при отказе адаптера — `AdapterUnavailable` и причина |

Новых торговых панелей фаза не добавляет: `W-watch`, `W-chart`, `W-ticket`, `W-blotter`, `W-portfolio` работают с тем же контрактом.

### 25.6. Фаза 6 — крипта и опциональный engine

**Выход:** вочлист показывает криптопару с отдельным `venue`, свечи и BBO идут через ccxt. Nautilus и LEAN в процесс терминала не вшиваются. Nautilus — только опциональный backend вне default feature. LEAN — кандидат на офлайн-бэктест, не на десктоп.

| ID | Фича | Сдано, когда | Виджет |
| --- | --- | --- | --- |
| P6-1 | Адаптер ccxt | Пара `BTC/USDT` как `ticker` + `venue` биржи (`tv:BTC/USDT@BINANCE`, `BrokerId::Ccxt`, `InstrumentKind::Crypto`, `desk-adapter-ccxt` + локальный read-only мост `scripts/ccxt-bridge.mjs` на `127.0.0.1:3931`). Ключ не склеивается с MOEX (`venue=MOEX` -> `NotFound`); ордера и портфель выключены до P6-2 | `W-watch`, `W-search`, `W-connections` |
| P6-2 | Те же заявки | limit + dry-run на криптосчете, если биржа это умеет. Иначе `Rejected` с понятным code | `W-ticket` |
| P6-3 | Опциональный бэктест | Отдельная команда вне `tauri dev`. Результат не смешивается с live-блоттером | `W-backtest` |

| ID | Виджет | Поведение |
| --- | --- | --- |
| W-backtest | `BacktestPanel` | Файл стратегии, интервал, текст результата. Появляется только если опциональный backend включён сборкой |

### 25.7. Сводка для нарезки задач

| Фаза | Фичи | Новые виджеты | Не брать в работу |
| --- | --- | --- | --- |
| Bootstrap | B1–B5 | W-top, W-watch, W-chart, W-status | Адаптер, MCP, тикет |
| MVP | M1–M12 | W-settings, W-search, W-card, W-account, W-ticket, W-blotter, W-portfolio, W-toast | DOM, роботы, TRANSAQ |
| 2 | P2-1–P2-6 | W-layout, W-hotkeys, W-indicators, W-plugin | Скальперские хоткеи, магазин |
| 3 | P3-1–P3-7 | W-dom, W-tape | Лестница из одного BBO |
| 4 | P4-1–P4-5 | W-robots, W-robot-config, W-kill, W-robot-log | Сокет стратегии к брокеру |
| 5 | P5-1–P5-4 | W-broker | Форк сервера QUIK/TRANSAQ |
| 6 | P6-1–P6-3 | W-backtest | Nautilus внутри default-сборки |
| 7 | S1–S9 (план, раздел «Фаза 7») | W-source-compare | Начинать без явного запроса владельца |

---

## 26. Нефункциональные требования

Действуют на каждой фазе, начиная с той, где появляется соответствующий код. Проверка указана так, чтобы её можно было положить в тест или в чеклист PR.

### 26.1. Задержка

| ID | Требование | Проверка |
| --- | --- | --- |
| NFR-LAT-1 | Локальный вызов без брокера (`get_status`, разбор команды UI) не имеет искусственной паузы. p95 на машине разработчика < 50 мс | Замер loopback, 100 вызовов |
| NFR-LAT-2 | Таймаут адаптера по умолчанию 8 с, жёсткий потолок 15 с. Истёкший инструмент возвращает `NotFound` быстрее 1 с | Фикстура просроченного контракта |
| NFR-LAT-3 | Пачка до 300 свечей после прихода данных рисуется, пока интерфейс принимает клик по вочлисту | Ручной прогон MVP на sandbox |

### 26.2. Надёжность

| ID | Требование | Проверка |
| --- | --- | --- |
| NFR-REL-1 | После обрыва UI показывает повторное подключение. OMS заново читает заявки и позиции у брокера | Тест: оборвать сокет, сверить блоттер со снимком |
| NFR-REL-2 | Падение процесса робота не завершает процесс терминала | Фаза 4: убить sidecar, окно живо, `W-robots` показывает stopped |
| NFR-REL-3 | Повтор `place_order` с тем же `clientOrderId` и тем же телом возвращает ту же заявку | Юнит OMS |

### 26.3. Безопасность

| ID | Требование | Проверка |
| --- | --- | --- |
| NFR-SEC-1 | `dryRun` по умолчанию `true`. `dryRun: false` при выключенном `liveTrading` даёт `LiveDisabled` и не шлёт заявку | Тест engine и MCP |
| NFR-SEC-2 | Токен хранится в keychain ОС или в файле вне репозитория. Лог, ошибка и MCP-ответ токен не содержат | Поиск по логу фикстуры; секрет-скан CI |
| NFR-SEC-3 | В git и в обычном CI нет секретов. Заявки в sandbox — отдельный opt-in job | Репозиторий и workflow |
| NFR-SEC-4 | Тумблер live стоит в `W-settings`, не на тикете. Робот (фаза 4) требует ещё `robotEnabled` | Обзор экрана |

### 26.4. Корректность данных

| ID | Требование | Проверка |
| --- | --- | --- |
| NFR-COR-1 | Цены, деньги и объёмы — `DecimalString` (§5.1). `NaN`, экспонента и запятая-разделитель отвергаются `InvalidArgument` | Юнит парсера |
| NFR-COR-2 | Публичный ключ — `ticker` + `venue`. Два листинга одного ISIN — две строки | Фикстура SBER на двух площадках |
| NFR-COR-3 | `get_quote` содержит last/bid/ask. Лестница есть только у `get_orderbook` | Схема ответа и тест |
| NFR-COR-4 | Пустой поиск — `{ items: [] }` и `isError: false`. Слом фильтра — код `InvalidFilter` | Контракт MCP |
| NFR-COR-5 | Фильтр `accountId` из `get_accounts` возвращает ту же строку баланса, что выдача «все счета» | Фикстура двух счетов |

### 26.5. Интерфейс

| ID | Требование | Проверка |
| --- | --- | --- |
| NFR-UX-1 | Виджет с данными имеет пустое состояние, загрузку и ошибку с `code` и `message` | Чеклист виджетов фазы |
| NFR-UX-2 | Выбор строки вочлиста ставит тот же `ticker`+`venue` в график, карточку и тикет | Сценарий UI |
| NFR-UX-3 | Тёмная тема. Bid и ask различимы. На ширине < 768 px колонка Venue не пропадает | Прогон web preview 1280 и 390 |
| NFR-UX-4 | Новые пустые состояния и тексты ошибок — на русском. Служебные бейджи bootstrap можно оставить как в текущей оболочке | Ревью копирайта |
| NFR-A11Y-1 | Вочлист, тикет и блоттер проходятся с клавиатуры: стрелки и Enter выбирают строку, Esc закрывает диалог | Сценарий без мыши |

### 26.6. Платформа, лицензии, наблюдаемость

| ID | Требование | Проверка |
| --- | --- | --- |
| NFR-OS-1 | `cargo test --workspace` и `npm run build` проходят на Windows, macOS и Linux | CI |
| NFR-OS-2 | Сборка без TRANSAQ на macOS и Linux запускается. Выбор TRANSAQ даёт `AdapterUnavailable` | Фаза 5, матрица ОС |
| NFR-LIC-1 | Зависимости ядра — Apache-2.0, MIT или BSD. AGPL роняет CI. StockSharp в дереве отсутствует. `NOTICE` содержит Lightweight Charts | `cargo deny`, `scripts/check-npm-licenses.mjs` |
| NFR-OBS-1 | Ошибка адаптера пишется с `code`, именем операции, `ticker`, `venue` и длительностью. В UI нет стека | Просмотр лога фикстуры |
| NFR-RES-1 | Глубина стакана ≤ 50. Лента на экране ≤ 500 строк. Буфер событий не растёт без верхней границы | Тест ленты и DOM, фаза 3 |
| NFR-DATA-1 | Стакан и лента кэшируются только на машине пользователя и не выкладываются как открытый набор данных | Ревью адаптера и README |
| NFR-PRIV-1 | Телеметрия заявок и портфеля выключена, пока пользователь её явно не включил | Настройки по умолчанию |
| NFR-TEST-1 | Домен и OMS тестируются без сети. Контракт адаптера — на записанных ответах. Живой sandbox — opt-in | Набор тестов CI и отдельный job |
| NFR-PERS-1 | Раскладка фазы 2 хранится локально, с номером версии схемы. Повреждённый файл заменяется раскладкой по умолчанию | Юнит загрузчика |

### 26.7. Что этими требованиями не обещаем

Институциональный бэктестер, гарантию задержки до биржи, подпись MSI/DMG (это отдельный релизный срез §21) и замену QUIK. Задержка до брокера зависит от его API; мы ограничиваем свой потолок и не добавляем паузу поверх неё.

### 26.8. Производительность и надёжность v2

Действуют с этапа, где появляется соответствующий код (V2-1…V2-8, §25.1a). Не отменяют NFR-LAT-*, NFR-REL-*, NFR-SEC-* и NFR-PERS-1. Числовые бюджеты — цели приёмки; их уточняют замером в первом PR этапа. Подробности и обоснование — [docs/roadmap-v2-ru.md](roadmap-v2-ru.md) §5.

| ID | Требование | Проверка |
| --- | --- | --- |
| NFR-PERF-1 | Все окна получают котировки от одного бэкенда. Число брокерских подписок на инструмент не растёт с числом окон | Счётчик подписок бэкенда при 1 и 3 окнах, V2-4 |
| NFR-PERF-2 | Обновления котировок объединяются в кадры 50–100 мс на инструмент. Каналы к окнам ограничены; при переполнении отбрасываются промежуточные котировки, но не события заявок и ошибок | Юнит coalescing и bounded-канала |
| NFR-PERF-3 | Рекомендуется до 4 окон WebView; скрытые вкладки не держат активных подписок. Прирост памяти на окно измеряется и записан в PR | Замер памяти, V2-4 |
| NFR-PERF-4 | Расчёт аналитики идёт в фоновом пуле и не задерживает preview, place, cancel и доставку котировок. Повторный запрос читает материализованные дневные снимки NAV | Замер NFR-LAT-1 во время пересчёта истории, V2-6 |
| NFR-PERF-5 | Изменение размера панели не пересоздаёт график Lightweight Charts | Ручной прогон V2-2 |
| NFR-REL-4 | Отказ одного подключения (обрыв, таймаут, `Unauthenticated`) не останавливает другие подключения. Ошибка показана с `brokerId` и `connectionId` | Тест с имитацией отказа второго брокера, V2-5 |
| NFR-REL-5 | На подключение действуют ограничитель частоты, повтор с экспоненциальной задержкой и circuit breaker; после серии ошибок подключение переходит в `degraded` и пробует восстановление | Юнит состояния подключения |
| NFR-REL-6 | SQLite в режиме WAL с `busy_timeout`; миграции нумеруются и выполняются в транзакции; база более новой версии не открывается на запись | Тест миграций и двух процессов (бэкенд и `desk-mcp`) |
| NFR-REL-7 | Файлы раскладок и `window-layout.json` пишутся через временный файл и rename с резервной копией. Окно с отключённого монитора открывается на основном | Тест загрузчика; отключить монитор и перезапустить |
| NFR-REL-8 | Инкрементальная синхронизация операций идемпотентна по ключу `(connectionId, accountId, operationId)` | Повторная синхронизация фикстуры без дублей |
| NFR-REL-9 | Закрытие или падение дополнительного окна не завершает бэкенд и другие окна | Закрыть окно `desk-win-*`, проверить поток котировок |
| NFR-SEC-5 | Live включается отдельно на каждом подключении и выключен по умолчанию. `TINVEST_SANDBOX_LIVE=1` действует только на sandbox-подключение T-Invest по умолчанию | Тест `AccountSafetyGuard` на двух подключениях |
| NFR-SEC-6 | `place` и `cancel` без `accountKey` при нескольких подключениях отклоняются `InvalidArgument` и не уходят на первый счёт. Preview содержит `accountKey`; смена счёта или брокера сбрасывает preview | Тест HTTP и MCP; сценарий UI |
| NFR-SEC-7 | Токены хранятся в OS Keychain или вне репозитория и не попадают в файлы раскладок, экспорт рабочих столов, логи и ответы | Поиск по файлам и логам фикстуры |

## 27. Аналитика портфеля (V2-6)

Крейт `desk-analytics`, маршруты в `desk-backend`. Все денежные и относительные значения в ответах — строки decimal. Недоступная метрика — `{ "value": null, "reason": "..." }`.

### 27.1. Схема SQLite

| Таблица | Ключ | Содержимое |
| --- | --- | --- |
| `operations_ledger` | `(account_key, operation_id)` | Нормализованные операции: `kind` (`deposit`, `withdrawal`, `buy`, `sell`, `dividend`, `coupon`, `redemption`, `fee`, `tax`, `securitiesIn`, `securitiesOut`, `other`), `time`, `date`, `broker_type`, `currency`, знаковая сумма `amount`, `quantity`, `price`, `fee`, `ticker`, `venue`, `instrument_type`, `figi` |
| `daily_nav_snapshots` | `(account_key, date)` | NAV счёта за день и валюта оценки; повторный снимок за день заменяет прежний |
| `position_snapshots` | `(account_key, date, ticker, venue)` | Позиции снимка: количество, цена, средняя цена, валюта, рыночная стоимость, сектор |
| `cash_snapshots` | `(account_key, date, currency)` | Денежные остатки снимка |
| `fx_rates` | `(date, base, quote)` | Курс: единиц `quote` за одну `base` |
| `benchmark_series` | `(series_id, date)` | Значения IMOEX / MCFTR / RGBI, если загружены |
| `sync_state` | `account_key` | Время последней операции, время синхронизации, статус истории операций |
| `analytics_migrations` | `version` | Журнал миграций аналитики (текущая версия 1) |

### 27.2. Определения

- **Внешние потоки** — `deposit`, `withdrawal`, `securitiesIn`, `securitiesOut`. Знак со стороны портфеля: ввод положителен.
- **TWR.** Подпериоды — между соседними снимками NAV. Потоки в `(d_prev, d_cur]` считаются произошедшими в конце подпериода: `r = (NAV_cur − CF) / NAV_prev − 1`; `TWR = Π(1 + r) − 1`. Если `NAV_prev = 0` и был ввод, `r = (NAV_cur − CF) / CF`. Годовой TWR считается при периоде ≥ 365 дней.
- **MWR / XIRR.** Потоки инвестора: `−NAV_start` в дату первого снимка, `−CF` для внешних потоков, `+NAV_end` в дату последнего снимка; actual/365. Решение — Ньютон–Рафсон в непрерывно начисляемой ставке, затем деление пополам. Нет двух снимков, период меньше суток, нет смены знака, неполные данные или нет сходимости → `null` с `reason` (`insufficientHistory`, `periodTooShort`, `noSignChange`, `incompleteData`, `didNotConverge`).
- **Реализованный P&L** — FIFO по `(accountKey, инструмент)`. Стоимость лота — уплаченные деньги; выручка продажи — полученная сумма. Продажа без лотов в истории учитывается в `unmatchedSellQuantity` и не входит в P&L. Погашение облигации считается продажей.
- **Нереализованный P&L** — рыночная стоимость позиции последнего снимка минус стоимость оставшихся лотов FIFO (`fifo`); если количество FIFO не совпадает со снимком, используется средняя цена брокера (`brokerAverage`).
- **Разбивка** по валютам: реализованный, нереализованный, дивиденды, купоны, комиссии, налоги, прочий доход, чистый итог. Комиссии T-Invest хранятся отдельными операциями; встроенная в сделку комиссия повторно не учитывается.
- **Просадка** считается по индексу TWR (без влияния вводов и выводов): максимум падения от пика, даты пика и дна, дата восстановления, `recovered`, длительность в днях от пика до восстановления или до последней точки, текущая просадка.
- **Риск.** Дневные доходности индекса TWR, выборочное стандартное отклонение, annualized × √252, безрисковая ставка 0. Sortino — по отклонению вниз относительно 0. Меньше 20 доходностей → `null`, `reason: "insufficientData"`.
- **Аллокация** по последнему снимку каждого счёта: класс актива, сектор (нет метаданных → «Прочее»), валюта, счёт, брокер, тикер; денежные средства — отдельный класс. Веса округляются до 4 знаков, остаток округления добавляется к крупнейшей доле, сумма = 100. HHI — сумма квадратов долей инструментов без денежных средств (0..1); top-N — сумма крупнейших N долей.
- **Область.** Один `accountKey`, список через запятую или все счета с историей. Суммы пересчитываются в `baseCurrency` (по умолчанию RUB) по последнему курсу на дату не позже нужной, включая обратный курс и кросс через RUB/USD. Нет курса → он не подставляется: `fxComplete: false`, `missingFx`, пересчитанные итоги `null` или `incompleteData`.
- **Период.** `from`/`to` (`YYYY-MM-DD`) или `period` = `1m`, `3m`, `6m`, `ytd`, `1y`, `all` от `to` или последнего снимка. Начальная точка — последний снимок до `from`, если он есть.

### 27.3. HTTP

`GET /api/analytics/summary`, `GET /api/analytics/equity-curve`, `GET /api/analytics/allocation`, `GET /api/analytics/pnl` — только чтение. `POST /api/analytics/sync` читает операции и портфель брокеров и пишет локальную историю. `POST /api/analytics/fx-rates` сохраняет курсы. Торговое состояние не меняется. Расчёт выполняется в `spawn_blocking`. Подробно — [local-feed-api-ru.md](local-feed-api-ru.md) §8.

### 27.4. Виджеты аналитики и MCP (V2-7)

| Виджет | Источник | Содержимое |
| --- | --- | --- |
| `W-analytics-summary` | `GET /api/analytics/summary` | Стоимость на начало и конец периода, абсолютный P&L, внешние потоки, TWR, TWR годовых, MWR/XIRR, максимальная просадка |
| `W-equity-curve` | `GET /api/analytics/equity-curve` | NAV или индекс TWR и гистограмма просадки на `lightweight-charts`, подсказка при наведении (дата, NAV, индекс, доходность, поток, просадка) |
| `W-allocation` | `GET /api/analytics/allocation` | Кольцевая диаграмма SVG по классу, сектору, валюте, тикеру, счёту или брокеру, подсветка доли при наведении, HHI и вес top-N |
| `W-pnl-attribution` | `GET /api/analytics/pnl` | Разбивка FIFO P&L по валютам (реализованный, нереализованный, дивиденды, купоны, прочий доход, комиссии, налоги) и по инструментам |
| `W-risk` | `GET /api/analytics/summary` | Годовая волатильность, Шарп, Сортино, число наблюдений, детали просадки (пик, дно, восстановление, длительность) |

Все виджеты аналитики доступны в меню «+ Виджет» и собраны в пресете «Портфель и аналитика». Период и базовая валюта общие для всех виджетов аналитики и сохраняются локально без секретов. Область — активный счёт из верхней панели или «Все счета». Кнопка «Синхронизировать» отправляет `POST /api/analytics/sync` для текущей области и увеличивает общий счётчик обновления, поэтому все виджеты перечитывают данные. Если метрика `null`, показывается «—» и причина (`insufficientData`, `insufficientHistory`, `incompleteData`, `periodShorterThanYear` и т. п.). При `fxComplete: false` виджеты показывают уведомление с парами из `missingFx`.

Read-only инструменты MCP (аннотация `readOnlyHint: true`): `get_portfolio_analytics` (= `summary`), `get_allocation`, `get_equity_curve`, `get_operations_summary`. Общие аргументы: `accountKey` (один, список через запятую или `all`; без него — все счета с историей), `accountKeys`, `from`, `to`, `period`, `baseCurrency`; `get_allocation` дополнительно принимает `topN`, `get_equity_curve` — `benchmark`. Проверка фильтров та же, что у HTTP: неверные значения → `InvalidArgument`, неизвестный счёт → `NotFound`. `get_operations_summary` считает по локальному журналу операций в окне периода: `operationsCount`, `byKind`, `byCurrency` (число, знаковая сумма, поступления, списания, комиссии), `byAccount`, состояние синхронизации `sync`. Инструменты не выставляют и не снимают заявки и не запускают синхронизацию.

## 28. Уведомление о рыночных данных (фаза 8, A0)

TradingDesk поставляется без рыночных данных. Чтобы пользователь знал условия использования данных своего брокера и биржи, приложение показывает уведомление «Рыночные данные».

| Где | Когда |
| --- | --- |
| Главное окно, поверх раскладки | При первом запуске, пока пользователь не нажал «Понятно» |
| Главное окно, поверх раскладки | После успешного добавления подключения брокера в `W-connections`, даже если уведомление уже было подтверждено |
| Кнопка «Рыночные данные» в заголовке `W-connections` | По запросу пользователя |

- Подтверждение хранится в `localStorage` по ключу `tradingdesk.marketDataNotice.v1` со значением `acknowledged`. Если хранилище недоступно, уведомление показывается снова.
- В дополнительных окнах уведомление при первом запуске не показывается.
- Текст на русском: проект поставляется без рыночных данных; данные приходят от брокера пользователя на условиях его договоров с брокером и правил биржи; использовать только для личного участия в торгах; не передавать третьим лицам, не публиковать скриншоты с текущими рыночными данными и не открывать локальный API и MCP другим, если условия этого не разрешают; соблюдение условий — ответственность пользователя; текст не является юридической консультацией.
- Раздел «Рыночные данные» есть в `README.md`, короткий абзац — в `NOTICE`. Пока тексты только на русском.
- Код: `ui/src/lib/market-data-notice.ts`, `ui/src/components/MarketDataNotice.tsx`; тесты — `ui/src/lib/market-data-notice.test.ts`.

---

## Изменение выставленной заявки (`modify_order`)

### Контракт адаптера и флаг возможностей

- В `AdapterCapabilities` добавлен флаг `modify_orders: bool`.
- В `TradingProvider` добавлен метод `modify_limit_order(ModifyOrderRequest) -> ModifiedOrderRef` с реализацией по умолчанию `ErrorCode::Unsupported` (HTTP 501, `retryable: false`).

### Поддержка по брокерам

| Брокер | `modify_orders` | Механизм | Примечания и риски |
| --- | --- | --- | --- |
| T-Invest | `true` | Нативный `SandboxService/ReplaceSandboxOrder` (`OrdersService/ReplaceOrder`) | Возвращает новый `order_id`; ключ идемпотентности до 36 символов; цена проверяется по шагу инструмента. |
| Алор | `true` | Нативный `PUT /commandapi/warptrans/TRADE/v2/client/orders/actions/limit/{orderId}` | Сервер Алора снимает старую заявку и создаёт новую (`orderNumber`), заголовок идемпотентности `X-REQID`. |
| TRANSAQ | `true` | Нативная XML-команда `<command id="moveorder">` (`transactionid`, `price`, `moveflag`, `quantity`) | `moveflag=0` при изменении только цены, `moveflag=1` при изменении количества; при отказе площадки возвращается `Rejected`. |
| Финам | `false` | Не поддерживается (`Unsupported`) | В `OrdersService` Finam Trade API v1 нет нативного метода замены/изменения. Неатомарный cancel+replace по умолчанию не используется из-за риска гонки частичного исполнения и потери места в очереди — пользователь явно снимает заявку и выставляет новую. |

### Правила безопасности и UI

- Тот же контур безопасности, что у выставления: обязательный `accountKey`, проверка по шагу цены и лоту брокера-исполнителя (`POST /api/orders/modify/preview`), привязка preview (`previewAccountKey`/`previewBrokerId`/`previewMode`), live-замок (`LiveDisabled`), защита от уменьшения количества ниже уже исполненного (`qtyLots >= filledQtyLots`) и от гонок (`AlreadyFilled`, `Rejected`).
- В виджете «Блоттер» (строка активной лимитной заявки) добавлена кнопка **«Изменить»** (и горячая клавиша `F2` для выбранной заявки) с инлайн-редактированием цены/лотов и двухшаговой схемой **«Проверить»** (`Enter`) → **«Применить»** (`Ctrl/⌘+Enter`), `Esc` закрывает редактирование.


### R-11: Журнал сделок и кнопка «Закрыть позицию»

- **Журнал сделок (`W-trade-journal`):** локальная таблица `trade_journal` в `desk.sqlite` (WAL), дедупликация по `(account_key, trade_id)`, сбор исполнений из T-Invest (операции), Финама (`/v1/accounts/{id}/trades`), Алора (`/md/v2/clients/{exchange}/{portfolio}/trades`), fallback `orders:snapshot` для адаптеров без истории сделок, расчёт FIFO реализованного P&L по закрытым циклам, локальный API `GET /api/trades` и `POST /api/trades/sync`, read-only MCP-инструмент `get_trade_journal` (19 инструментов MCP).
- **Закрытие позиции (`W-portfolio`):** кнопка «Закрыть» в строке каждой открытой неблокированной позиции (один счёт и «Все счета») открывает панель закрытия, привязанную строго к `accountKey` брокера позиции; по умолчанию лимитная заявка по котировке исполняющего брокера с настраиваемым смещением в шагах цены, рыночная заявка доступна только у Алора (для остальных — явный отказ `InvalidArgument`); все барьеры (`preview → confirm → place`, `liveTrading`, allowlist демо-счёта Финама) сохраняются.
