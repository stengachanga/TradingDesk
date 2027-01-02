# План регресса и модель поведения трейдера

**Дата:** 1 января 2027 (JST). **База:** `main` на коммите `2222b39` (влит P5-2, TRANSAQ на Windows). Учтены P4-1…P4-5 (роботы), P5-1 (выбор адаптера, `W-broker`), A0 (уведомление о рыночных данных, PR #46) и подключения нескольких брокеров (W-connections).

Документ описывает, как трейдер проходит путь от первого запуска до завершённой сделки и аналитики портфеля, и как этот путь проверяется регрессом. Подключение брокера рассматривается как универсальное: любой адаптер через интерфейс (`W-connections`, `W-broker`), через локальный HTTP API и через MCP. Документ ничего не меняет в коде: недостающие проверки перечислены как предлагаемые задачи в разделе 14.

## 1. Что есть в `main` сейчас

| Область | Факт |
| --- | --- |
| Адаптеры | T-Invest (песочница), Финам, Алор, TRANSAQ (только Windows, `TXmlConnector.dll` с машины пользователя). QUIK есть в каталоге `GET /api/brokers`, но не подключается |
| Виджеты | `W-watch` Котировки, `W-search` Поиск инструментов, `W-card` Карточка инструмента, `W-chart` График, `W-indicators` Индикаторы, `W-plugin` Плагин, `W-ticket` Заявка, `W-dom` Стакан, `W-tape` Лента сделок, `W-hotkeys` Горячие клавиши, `W-blotter` Заявки, `W-connections` Подключения, `W-broker` Брокеры, `W-portfolio` Портфель, `W-analytics-summary`, `W-allocation`, `W-equity-curve`, `W-pnl-attribution`, `W-risk`, `W-robots` Роботы, `W-robot-config` Настройка робота, `W-kill` Стоп роботов, `W-robot-log` Журнал робота |
| Локальный API | `GET /api/status`, `/api/brokers`, `/api/connections`, `/api/quotes`, `/api/stream`, `/api/hub/stream`, `/api/quote-hub`, `/api/windows/links`, `/api/instruments/search`, `/api/instrument`, `/api/candles`, `/api/orderbook`, `/api/accounts`, `/api/portfolio`, `/api/orders`, `/api/analytics/{summary,equity-curve,allocation,pnl,fx-rates}`, `/api/robots`, `/api/robots/log`; `POST /api/connections`, `/api/connections/live`, `/api/connections/delete`, `/api/preview`, `/api/place`, `/api/cancel`, `/api/analytics/sync`, `/api/robots/{start,stop,config,kill}` |
| MCP (stdio JSON-RPC) | 18 инструментов: `get_status`, `get_accounts`, `find_instruments`, `get_instrument`, `get_quote`, `get_orderbook`, `get_candles`, `get_balances`, `get_positions`, `get_portfolio`, `get_orders`, `preview_order`, `place_order`, `cancel_order`, `get_portfolio_analytics`, `get_allocation`, `get_equity_curve`, `get_operations_summary`. Инструментов для подключений и роботов в MCP нет |
| CI | `.github/workflows/ci.yml`: Licenses (no AGPL), Check на ubuntu, macos, windows (`cargo test --workspace --locked`, `npm run build`, `npm run test:ui`) |
| Живая проверка | `node scripts/live-check.mjs`: T-Invest sandbox и демо-счёт Финама, цикл «шлюз закрыт → live → preview → 1 лот → найти → снять → live выключить» |

## 2. Персоны

| Персона | Кто | Что важно | Основной путь |
| --- | --- | --- | --- |
| **П1. Новичок с одним брокером** | Первый запуск, один счёт T-Invest sandbox или демо Финама, один монитор | Понятные подсказки, невозможность случайно отправить заявку, понятные ошибки токена | Уведомление → `W-connections` → счёт → поиск → график → «Проверить» → «Выставить» → блоттер → портфель |
| **П2. Активный трейдер с несколькими брокерами и мониторами** | T-Invest + Финам + Алор, 2–3 монитора, стакан и лента, горячие клавиши | Быстрое переключение счетов, «Все счета», метки брокера, синхронизация окон, сводная аналитика | Несколько подключений → раскладка и окна → `W-dom`/`W-tape` → заявки на разных счетах → «Все счета» → аналитика по всем брокерам |
| **П3. Квант / автоматизатор** | Работает через локальный API, MCP и роботов (P4) | Стабильный контракт, `accountKey`, идемпотентность, dry-run по умолчанию, лимиты робота | Подключение через API → MCP-запросы → preview/place/cancel → аналитика через MCP → робот → стоп и журнал робота |

Все три персоны проходят одну машину состояний; различаются точки входа (UI, API, MCP) и глубина настройки.

## 3. Сквозной путь: машина состояний

```mermaid
flowchart TD
  S0([Установка и первый запуск]) --> S1[Уведомление «Рыночные данные»]
  S1 -->|«Понятно»| S2{Каталог брокеров W-broker}
  S2 -->|адаптер доступен| S3[Подключение: UI / локальный API / MCP]
  S2 -->|недоступен на ОС или не подключён| E1[Причина в W-broker, подключение не создаётся]
  S3 -->|успех| S4[Уведомление снова после добавления брокера]
  S3 -->|неверный токен| E2[Unauthenticated, токен не показан]
  S3 -->|нет сети или брокер недоступен| E3[Unavailable, retryable]
  S3 -->|mode live для T-Invest/Финама| E4[PermissionDenied]
  S4 --> S5{Выбор счёта или «Все счета»}
  S5 --> S6[Поиск инструмента W-search, карточка W-card]
  S6 --> S7[Рабочий стол, мониторы, виджеты]
  S7 --> S8[Наблюдение: W-chart, W-dom, W-tape]
  S8 --> S9[Preview: «Проверить» / preview_order / POST /api/preview]
  S9 -->|ошибка шага цены, лотов, счёта| E5[Код ошибки, заявка не уходит]
  S9 --> G1{Live подключения включён?}
  G1 -->|нет| E6[LiveDisabled, «Выставить» неактивна]
  G1 -->|да, Финам: только подтверждённый демо-счёт| S10[Place: лимит; рынок только Алор через API]
  S10 --> S11[Заявка в W-blotter: new]
  S11 -->|снять| S12[cancelled]
  S11 -->|частично| S13[partiallyFilled]
  S13 -->|снять остаток| S12
  S13 -->|доисполнена| S14[filled]
  S11 -->|исполнена| S14
  S14 --> S15[Позиция в W-portfolio]
  S15 --> S16[Закрытие позиции встречной заявкой]
  S16 --> S17[Заявки и операции: журнал сделок]
  S17 --> S18[Аналитика: P&L, распределение, кривая, риск]
  S18 --> S19[Выгрузка раскладки / запросы MCP аналитики]
  S19 --> S20([Робот P4: настройка, старт, журнал, стоп])
```

### 3.1. Шаги, решения и ожидания

| # | Шаг | Где | Что ожидает увидеть трейдер | Решения и альтернативы | Защитные барьеры |
| --- | --- | --- | --- | --- | --- |
| 1 | Установка и первый запуск | Приложение Tauri или `quote_feed` + `npm run dev` | Раскладка по умолчанию, бейджи режима и live в верхней панели | Нет токена → виджеты показывают `Unauthenticated` с кнопкой «Повторить» | Live выключен по умолчанию |
| 2 | Уведомление о рыночных данных | Главное окно | Русский текст: проект без рыночных данных, условия брокера и биржи, кнопка «Понятно» | Хранилище недоступно → уведомление снова; дополнительное окно → не показывается | Подтверждение в `localStorage` `tradingdesk.marketDataNotice.v1` |
| 3 | Каталог брокеров | `W-broker`, `GET /api/brokers` | T-Invest, Финам, Алор, TRANSAQ, QUIK; недоступные видны с причиной, без пустой кнопки | TRANSAQ/QUIK вне Windows → «недоступен на этой ОС»; на Windows без DLL → «нет DLL» | Недоступный адаптер не создаёт подключение (`AdapterUnavailable`); T-Invest, Финам и Алор остаются доступны |
| 4 | Подключение брокера | `W-connections`; `POST /api/connections`; MCP — только чтение уже созданных подключений через счета | Строка подключения: брокер, режим, источник токена, live выключен; токен не возвращается | Токен из формы → `SecretStore`; из окружения (`TINVEST_SANDBOX_TOKEN`, `DESK_TOKEN_<CONNECTION_ID>`, `ALOR_REFRESH_TOKEN`, `TRANSAQ_PASSWORD`) | `mode: live` для T-Invest и Финама отклоняется; у Алора боевой контур не включает торговлю |
| 4a | Ошибки подключения | Там же | Неверный токен → `Unauthenticated`; нет прав → `PermissionDenied`; нет сети или брокер лежит → `Unavailable` с повтором; отказ одного брокера не скрывает другие | Повтор после исправления токена | Токен не попадает в ответ, логи и Debug |
| 5 | Уведомление после подключения | Главное окно | Уведомление снова, даже если уже подтверждено; открывается вручную кнопкой «Рыночные данные» в `W-connections` | — | — |
| 6 | Выбор счёта | Селектор счетов, `GET /api/accounts`, MCP `get_accounts` | Счета с `accountKey` `connectionId:brokerId:accountId` и меткой брокера; пункт «Все счета» | Без `accountKey` торговые вызовы → `InvalidArgument`, а не первый счёт | Preview привязан к счёту: смена счёта сбрасывает проверку |
| 7 | Поиск инструмента | `W-search`, `W-card`, `/api/instruments/search`, `find_instruments` | Строки `ticker` + `venue`, карточка: лот, шаг цены, валюта, ISIN, статус торгов | Неверный ISIN → `InvalidFilter`; пусто → пустой список | — |
| 8 | Рабочий стол и мониторы | Пресеты, дополнительные окна `desk-win-*`, цветовые каналы | Раскладка сохраняется; окна на отключённом мониторе возвращаются на основной; канал синхронизирует инструмент между окнами | Битая раскладка → пресет по умолчанию | Выгрузка раскладки без токенов |
| 9 | Наблюдение | `W-chart`, `W-dom`, `W-tape`, `/api/hub/stream` | Свечи 1m/5m/1h/D, лестница стакана, лента сделок; клик по цене стакана подставляет цену в тикет | Нет потока → последнее состояние и ошибка | Один upstream-поток к брокеру на все окна |
| 10 | Preview | `W-ticket` «Проверить» (Enter), `POST /api/preview`, MCP `preview_order` | Сумма, лот, шаг цены, `dryRun: true` | Цена вне шага → `PriceStep`; 0 лотов → ошибка; чужой счёт → `AccountMismatch` | Preview ничего не отправляет |
| 11 | Включение live | `W-connections`, `POST /api/connections/live` | Бейдж live только у этого подключения | Финам → форма «Номер демо-счёта»: live только для введённого счёта, если он есть среди счетов подключения | Live по подключению; opt-in одного не открывает другое |
| 12 | Place | «Выставить покупку/продажу» (Ctrl/Cmd+Enter), `POST /api/place`, MCP `place_order` с `dryRun: false` | Заявка с `orderId`, статус `new` | Live выключен → `LiveDisabled`; поля изменены после проверки → «Проверить» ещё раз; рыночная заявка — только Алор через `orderType: "market"` | «Выставить» активна только после успешной проверки тех же полей |
| 13 | Изменение заявки | Инлайн «Изменить» в блоттере («Проверить» → «Применить», `F2`) | `POST /api/orders/modify/preview`, `POST /api/orders/modify`, MCP `modify_order` | T-Invest (`ReplaceSandboxOrder`), Алор (`PUT .../limit/{id}`), TRANSAQ (`moveorder`); Финам → явный `Unsupported` | `conformance`, `order_lifecycle_backend`, `local_api_contract`, `multi_broker_contract`, `order-modify.test.ts`, `ui-e2e.test.mjs` |
| 14 | Отмена | `W-blotter` «Отменить», Ctrl+Shift+Backspace (последняя), Ctrl/Cmd+Alt+Backspace (все), `POST /api/cancel`, MCP `cancel_order` | Статус `cancelled`, заявка в фильтре «Снятые» и сохраняется после перезапуска | Live выключен → отмена заблокирована | Отмена идёт по счёту самой заявки |
| 15 | Частичное и полное исполнение | `W-blotter` | `filledQtyLots/qtyLots`, статусы `partiallyFilled`, `filled` | Остаток частично исполненной заявки можно снять | — |
| 16 | Позиция | `W-portfolio`, `GET /api/portfolio`, MCP `get_positions` | Позиция, средняя цена, деньги | — | — |
| 17 | Закрытие позиции | `W-portfolio` («Закрыть») и `W-ticket` | Встречная заявка через `preview → place` у того же брокера; позиция уменьшается или исчезает | Рыночная заявка только у Алора, у остальных явный отказ | Те же барьеры preview, live, allowlist Финама |
| 18 | Журнал сделок | `W-trade-journal`, `GET /api/trades`, MCP `get_trade_journal` | Исполненные сделки в SQLite с метками источника, фильтрами и FIFO P&L | TRANSAQ без отдельного API сделок — fallback `orders:snapshot` | Read-only |
| 19 | Аналитика портфеля | `W-analytics-summary`, `W-allocation`, `W-equity-curve`, `W-pnl-attribution`, `W-risk`; `/api/analytics/*` | TWR, MWR, XIRR, просадка, распределение, P&L FIFO; область: счёт, подключение, «Все счета» | Нет курса валют → сообщение, а не выдуманное значение; мало данных → `null` с причиной | Синхронизация не трогает заявки |
| 20 | Выгрузка и MCP | Выгрузка раскладки; MCP `get_portfolio_analytics`, `get_allocation`, `get_equity_curve`, `get_operations_summary` | Файл без секретов; ответы MCP совпадают с HTTP | Выгрузка отчётов аналитики — фаза 8, не начата | Токены не выгружаются |
| 21 | Робот (P4) | `W-robots`, `W-robot-config`, `W-kill`, `W-robot-log`; `/api/robots*`; `strategies/preview_once.py` | Робот остановлен до старта; журнал: старт, preview, place, отказ, остановка | Вне белого списка или больше `maxQty` → отказ; `maxLoss` → стоп и снятие заявок; падение sidecar не роняет хост | Робот ходит только через engine; live робота требует live счёта |

### 3.2. Универсальное подключение брокера

| Вход | Как подключить | Состояние сейчас |
| --- | --- | --- |
| UI | `W-broker` показывает каталог; `W-connections` — форма с выбором брокера (`BROKER_CHOICES`: T-Invest, Финам, Алор, TRANSAQ) и полями брокера (портфель и адреса Алора, логин, `host:port`, путь к DLL для TRANSAQ) | Есть |
| Локальный API | `POST /api/connections` с `brokerId`; `GET /api/connections` без токенов; `POST /api/connections/live`; `POST/DELETE /api/connections/delete` | Есть для T-Invest, Финама, Алора, TRANSAQ |
| MCP | Создание подключений через MCP не предусмотрено; MCP работает со счетами уже созданных подключений по `accountKey` | Пробел, если нужен полный путь через MCP |

## 4. Уровни тестирования

| Уровень | Что проверяет | Где сейчас |
| --- | --- | --- |
| L1. Модульные | Домен, OMS, preview, live-шлюз, ключи счетов, секреты, аналитика, раскладки | `cargo test --workspace --locked` |
| L2. Контракт адаптера | Маппинг, ошибки, авторизация, place/cancel на mock-сервере брокера | Отдельные наборы: `adapter-finam/tests/finam_adapter.rs`, `adapter-alor/tests/alor_adapter.rs`, `adapter-transaq/tests/transaq_adapter.rs`, модули `adapter-tinvest` |
| L3. Контракт локального API | Маршруты, коды, конверт `ApiError`, подключения, аналитика, роботы | `adapter-tinvest/src/route.rs`, `backend/tests/*_backend.rs`, `backend/src/lib.rs` |
| L4. Контракт MCP | `initialize`, `tools/list`, dry-run, live, `accountKey`, аналитика | `mcp/src/lib.rs`, `mcp/src/analytics_tests.rs` |
| L5. UI | Логика виджетов, раскладок, окон, уведомления, счетов | `npm run test:ui` (node --test, без рендеринга компонентов) |
| L6. UI e2e | Сквозной путь в браузере с mock-API | `npm run test:e2e` (`scripts/ui-e2e.test.mjs`, headless Chrome CDP) |
| L7. Живая песочница | T-Invest sandbox и демо-счёт Финама | `scripts/live-check.mjs` (+ `scripts/live-check.test.mjs` на mock) |

## 5. Матрица регресса

Обозначения: **P0** — smoke, **P1** — основной регресс, **P2** — расширенный. «Пробел» — проверки нет, см. раздел 14.

| # | Шаг пути | Существующие проверки | Уровень | Приоритет | Пробел |
| --- | --- | --- | --- | --- | --- |
| 1 | Первый запуск, live выключен | core `live_trading_is_off_by_default`; engine `connections::default_connection_exists_and_live_is_off`; `scripts/ui-e2e.test.mjs` | L1, L6 | P0 | — (закрыто R-4) |
| 2 | Уведомление о рыночных данных | `market-data-notice.test.ts`: первый запуск, скрыто после «Понятно», снова при подключении брокера, ручное открытие и дополнительные окна, недоступное хранилище, русский текст | L5 | P0 | — |
| 3 | Каталог брокеров | core `broker_catalog_marks_windows_only_adapters`; route `broker_catalog_route_is_read_only`; engine `transaq_connection_follows_the_os`; `widget-helpers.test.ts` (W-broker) | L1, L3, L5 | P1 | — (закрыто R-5) |
| 4 | Подключение через UI/API | backend `connections_response_has_no_token`; engine `views_never_contain_tokens`, `metadata_persists_without_tokens`; finam_backend/alor_backend/transaq_backend `*_without_token_in_response_or_metadata`; `accounts.test.ts`; `widget-helpers.test.ts` | L1, L3, L5 | P0 | — (закрыто R-5, R-6) |
| 4a | Неверный токен, нет прав, сеть | finam/alor `bad_secret_is_unauthenticated`, `bad_refresh_token_is_unauthenticated`, `connection_refused_is_unavailable`, `broker_errors_map_to_unavailable`; tinvest `errors`; finam_backend/alor_backend `*_outage_does_not_hide_other_connections`; `desk_core::conformance` (R-1) на Mock, T-Invest, Финам, Алор, TRANSAQ | L2 | P0 | — (закрыто R-1) |
| 4b | Боевой режим | engine `live_mode_connections_are_refused`; tinvest `production_token_does_not_open_a_channel`, `sandbox_token_is_refused_on_the_production_host`; alor `contours_follow_connection_mode` | L1, L2 | P0 | — |
| 6 | Выбор счёта, «Все счета» | core `missing_account_key_is_invalid_argument_not_first_account`, `account_key_allows_colon_inside_account_id`; backend `place_and_cancel_without_account_key_are_invalid_argument`; alor_backend `all_accounts_merge_covers_three_brokers`; transaq_backend `all_accounts_merge_includes_transaq_alongside_finam_and_alor`; `accounts.test.ts` | L1, L3, L5 | P0 | — (закрыто R-6) |
| 7 | Поиск и карточка | tinvest `instruments` (12 тестов); finam/alor `search_and_instrument_resolution`; route `instrument_search_and_card_routes_decode_queries` | L2, L3 | P1 | — |
| 8 | Раскладка, мониторы, окна | `workspace.test.ts` (реестр, пресеты, сохранение, экспорт без токенов, каналы); `windows.test.ts`; backend `window_layout` (16 тестов) | L1, L5 | P1 | e2e нескольких окон |
| 9 | График, стакан, лента | tinvest `market`, `bbo`; `orderbook.test.ts`; `chart-scale.test.ts`; `talib-align.test.ts`; `tape.test.ts` (W-tape); backend `quote_hub` | L1, L2, L5 | P1 | — (закрыто R-5) |
| 10 | Preview | core `preview` (8), `model::preview_does_not_submit`; backend `preview_binding_mismatch_is_account_mismatch`; core `preview_binding_rejects_account_broker_or_mode_switch`; finam_backend `finam_preview_accepts_decimal_price_when_finam_omits_price_step` | L1, L3 | P0 | — |
| 11 | Включение live, демо-счёт Финама | engine `finam_live_covers_only_the_confirmed_demo_account`, `live_opt_in_is_isolated_between_connections`; backend `live_disabled_is_per_connection`; core `opt_in_on_one_account_does_not_unlock_another`; `accounts.test.ts` «shows live only on the confirmed demo account of a Finam connection» | L1, L5 | P0 | — |
| 12 | Place лимит | tinvest `place_is_refused_before_network_when_live_off`; finam/alor `place_requires_opt_in…`; alor_backend `alor_market_order_succeeds_and_other_brokers_refuse_market_order`; mcp `place_order_with_dry_run_false_and_live_off_returns_mcp_is_error_live_disabled`; `hotkeys.test.ts` | L2, L3, L4, L5 | P0 | e2e тикета (рыночная заявка Алора закрыта R-7) |
| 13 | Изменение заявки | Да (PR feat/order-modify) | Да (T-Invest, Алор, TRANSAQ; Финам `Unsupported`) | P0 | Закрыто: conformance, backend, HTTP/MCP контракты, UI unit + headless E2E |
| 14 | Отмена | tinvest `cancel_is_refused_before_network_when_live_off`, `blotter` (снятые сохраняются); mcp `cancel_order_defaults_to_dry_run_and_blocks_live_when_disabled`; engine journal; `scalper.test.ts` (cancelAll) | L1, L2, L4, L5 | P0 | — |
| 15 | Частичное и полное исполнение | engine `oms_state_transitions_follow_spec_section_14`; tinvest `status_mapping_covers_blotter_statuses`; core `mock_partial_fill_cancel_remainder_and_close_position_lifecycle`; backend `order_lifecycle_backend` | L1, L2, L3 | P1 | — (закрыто R-8) |
| 16–17 | Позиция и закрытие | tinvest `portfolio`; finam/alor `portfolio_maps_positions_and_cash`; core `mock_partial_fill_cancel_remainder_and_close_position_lifecycle`; backend `order_lifecycle_backend` | L1, L2, L3 | P1 | — (закрыто R-8) |
| 18 | Журнал заявок | engine `journal::cancelled_orders_survive_reopen_and_are_scoped_by_account_key`; `accounts.test.ts` «merges blotter rows of both brokers and tags the broker» | L1, L5 | P1 | Журнал сделок как отдельная поверхность |
| 19 | Аналитика | analytics (24 теста, включая `colon_finam_account_id_is_stored_and_attributed_to_finam`); analytics_backend (6); `analytics.test.ts` | L1, L3, L5 | P1 | Свод по трём брокерам на mock end-to-end |
| 20 | Выгрузка и MCP аналитики | `workspace.test.ts` «export never contains tokens or secrets»; mcp `analytics_tests` (6) | L4, L5 | P1 | Выгрузка отчётов (фаза 8) |
| 21 | Робот | robots_backend (13); robots `host` (7); backend `robots` maxLoss (7); `robot-config.test.ts`; `widget-helpers.test.ts` (W-kill, W-robot-log) | L1, L3, L5 | P1 | — (закрыто R-5) |
| — | Безопасность токенов | engine `secrets` (6); finam/alor `secrets_are_masked_in_debug_and_display`, `adapter_debug_never_prints_secret`; transaq `password_debug_is_masked`; mcp `get_status_reflects_context_without_leaking_secrets`; robots_backend `robot_log_is_empty_until_start_and_hides_secrets` | L1–L4 | P0 | — |
| — | Живой цикл заявки | `live-check.test.mjs` (11, mock); `live-check.mjs` (живой, вручную) | L7 | P0 перед релизом | Алор dev и TRANSAQ в live-check |

## 6. Универсальный набор соответствия адаптера

Предлагается один набор тестов `adapter conformance suite`, который запускается для любого адаптера через общий трейт `BrokerAdapter` (он object-safe: core `broker_adapter_trait_is_object_safe`). Mock-брокер реализует тот же контракт и служит эталоном; каждый адаптер подключается к своему mock-серверу брокера.

| Группа | Проверка |
| --- | --- |
| Идентичность | Инструмент — `ticker` + `venue`; канонический ключ ISIN + venue; `accountKey` = `connectionId:brokerId:accountId`, двоеточие внутри `accountId` допустимо |
| Каталог | `GET /api/brokers`: `available` и `reason` соответствуют ОС и сборке |
| Авторизация | Неверный секрет → `Unauthenticated`; истёкший JWT обновляется один раз; нет сети → `Unavailable`, retryable |
| Чтение | Счета, портфель, заявки, котировки, стакан, свечи в общих типах; десятичные строки без float |
| Торговля | Без opt-in place и cancel → `LiveDisabled` до сети; шаг цены и лот проверяются; `clientOrderId` идемпотентен, если брокер поддерживает |
| Изоляция | Чужой `accountKey` отклоняется; live одного подключения не открывает другое |
| Возможности | Неподдерживаемая операция (например, история операций Алора) возвращает явный `unsupported`, а не пустой успех |
| Секреты | Debug, Display, ответы, логи и журнал не содержат токен |
| Отказоустойчивость | Отказ брокера не скрывает другие подключения; circuit breaker, если есть |

### 6.1. Чеклист добавления нового брокера

1. Адаптер реализует `BrokerAdapter` и проходит весь набор соответствия на своём mock-сервере.
2. Брокер добавлен в `GET /api/brokers` с корректными `available` и `reason` на трёх ОС.
3. `BROKER_CHOICES` и форма `W-connections` содержат брокера и его поля; подпись на русском.
4. `POST /api/connections` принимает `brokerId`; ответ `GET /api/connections` без токена, с `tokenSource`.
5. Токен хранится в `SecretStore`, fallback из окружения описан в `docs/local-feed-api-ru.md`.
6. Новое подключение стартует с live выключенным; включение live — только через `/api/connections/live`; для брокеров без признака демо задан список разрешённых счетов, как у Финама.
7. Счета получают `accountKey`; маршрутизация по `accountKey` работает в accounts, portfolio, orders, preview, place, cancel.
8. «Все счета» включает нового брокера; отказ брокера не скрывает остальные.
9. Маппинг площадок к публичному `venue` описан и покрыт тестом.
10. Ошибки брокера переведены в коды §6 спецификации.
11. MCP и локальный API возвращают одинаковые данные для счетов брокера.
12. Аналитика: синхронизация сохраняет снимки; неподдерживаемая история операций помечена.
13. Уведомление о рыночных данных появляется после добавления подключения.
14. Живая проверка на демо/sandbox-счёте, если он есть, в торговые часы; результат записан в `docs/plan-ru.md` без токенов и с маскировкой счёта.
15. Лицензии зависимостей адаптера проходят проверку (без GPL/AGPL/LGPL).

## 7. Приоритеты и периодичность

| Когда | Что запускать |
| --- | --- |
| Каждый PR (CI) | Licenses, `cargo test --workspace --locked`, `npm run build`, `npm run test:ui` на ubuntu, macos, windows — все P0–P2 автоматические |
| Nightly (`.github/workflows/nightly.yml`, 05:00 JST) | Полный набор (`--all-targets`), лицензии, OpenSpec strict, контрактные тесты API/MCP, UI unit + headless E2E |
| Перед релизом | Всё выше + `node scripts/live-check.mjs` на T-Invest sandbox и демо Финама + ручной проход пути П1–П3 по чеклисту |
| Вручную в торговые часы | Живые проверки: основная сессия MOEX 10:00–18:50 МСК = 16:00–00:50 JST; утренняя с 06:50 МСК = 12:50 JST. Вне сессии стакан и лента пусты, заявки могут отклоняться |

## 8. Критерии входа и выхода

**Вход:** ветка собрана на трёх ОС; зависимости установлены (`npm ci` в корне и в `ui`); секреты только в окружении; для живых проверок — торговые часы и подтверждённый демо-счёт.

**Выход:** все P0 зелёные; P1 зелёные или имеют записанную причину и задачу; нет новых пропусков без объяснения; в логах и артефактах нет токенов; OpenSpec `npx openspec validate --all --strict` проходит; лицензии без AGPL.

## 9. Тестовые данные

- В репозитории нет реальных рыночных данных (политика PR #46): mock-брокеры отдают вымышленные цены, объёмы и свечи.
- Живые котировки не сохраняются в репозиторий, скриншоты с текущими рыночными данными не коммитятся.
- Счета в отчётах маскируются: демо-счёт Финама — `TRQD…`.
- Аналитика проверяется на синтетических операциях и снимках.

## 10. Окружения

| Окружение | Назначение |
| --- | --- |
| CI ubuntu / macos / windows | Автоматический регресс без токенов |
| Локальная машина разработчика | `quote_feed` на `127.0.0.1:3921`, UI на `127.0.0.1:3847` |
| T-Invest sandbox | Живое чтение и цикл заявки |
| Демо-счёт Финама `TRQD…` | Живой цикл заявки только на подтверждённом счёте |
| Алор dev/test | Контур `apidev`; живой проверки в live-check пока нет |
| Windows + TRANSAQ | DLL пользователя; вне Windows — `AdapterUnavailable` |

## 11. Как запускать

```bash
cargo test --workspace --locked
npm ci && (cd ui && npm ci)
npm run build
npm run test:ui
npm run check:licenses
npx openspec validate --all --strict
node scripts/live-check.mjs   # только вручную, в торговые часы, quote_feed остановлен
```

## 12. Отчётность и нестабильные тесты

- Результат PR — статусы CI; живые проверки записываются в `docs/plan-ru.md` с датой JST, без токенов.
- Правило macOS: если задача Check (macos-latest) снята очередью GitHub до старта (cancelled, 0 шагов), это не падение; достаточно зелёных ubuntu, windows и Licenses. Если macOS стартовала и упала — разбирать.
- Нестабильный тест: перезапуск один раз; повторное падение — задача, тест не отключается молча.
- Тесты с сетью к брокеру в CI не запускаются.

## 13. Безопасность

- Токены никогда не печатаются, не логируются и не коммитятся; в отчётах только `tokenConfigured` и `tokenSource`.
- Live выключен по умолчанию; включается на подключение; после живой проверки live выключается.
- Финам: live только на подтверждённом демо-счёте `TRQD…`.
- Локальный API слушает только loopback; кросс-сайтовые запросы отклоняются.

## 14. Предлагаемые задачи (не начаты)

| ID | Задача | Закрывает |
| --- | --- | --- |
| R-1 | ~~Общий набор соответствия адаптеров на `BrokerAdapter` с mock-брокером; подключить T-Invest, Финам, Алор, TRANSAQ~~ — **сделано** (`desk_core::conformance`) | Закрыто |
| R-2 | ~~Контрактные тесты локального API с поднятым `quote_feed`: подключения, live, удаление, ошибки~~ — **сделано** (`crates/adapter-tinvest/tests/local_api_contract.rs`) | Закрыто |
| R-3 | ~~Контрактный тест MCP: все 18 инструментов, схемы, совпадение с HTTP для Финама, Алора, TRANSAQ~~ — **сделано** (`crates/mcp/tests/multi_broker_contract.rs`) | Закрыто |
| R-4 | ~~UI e2e (путь П1 целиком)~~ — **сделано** (`scripts/ui-e2e.test.mjs`, zero-dep headless Chrome CDP, в CI на Ubuntu) | Закрыто |
| R-5 | ~~Тесты `W-broker`, формы `W-connections`, `W-tape`, `W-kill`, `W-robot-log`~~ — **сделано** (`tape.test.ts`, `widget-helpers.test.ts`) | Закрыто |
| R-6 | ~~Backend-тесты TRANSAQ-подключения и его участия в «Все счета»~~ — **сделано** (`crates/backend/tests/transaq_backend.rs`) | Закрыто |
| R-7 | ~~Тест рыночной заявки Алора через `orderType: "market"` и явный отказ для остальных брокеров~~ — **сделано** (`alor_backend.rs`) | Закрыто |
| R-8 | ~~Сценарий частичного исполнения и закрытия позиции на mock~~ — **сделано** (`conformance.rs`, `order_lifecycle_backend.rs`) | Закрыто |
| R-9 | ~~Nightly workflow~~ — **сделано** (`.github/workflows/nightly.yml`) | Закрыто |
| R-10 | Решение: нужны ли MCP-инструменты управления подключениями для полного пути через MCP | Универсальность MCP |
| R-11 | ~~Журнал сделок (`W-trade-journal`, SQLite, API, MCP) и кнопка «Закрыть позицию» в `W-portfolio`~~ — **сделано** | Закрыто |

## 15. Противоречия и расхождения

1. MCP не умеет создавать подключения и управлять роботами: универсальное подключение есть в UI и локальном API, но не в MCP.
2. Рыночные заявки: `POST /api/place` принимает `orderType: "market"` только для Алора; тикет UI и MCP (`type` enum `["limit"]`) — только лимит.
3. Изменения заявки нет ни в API, ни в MCP, ни в UI.
4. ~~«Журнал сделок»~~ — реализован (`trade_journal` в SQLite, `W-trade-journal`, `GET /api/trades`, MCP `get_trade_journal`, кнопка «Закрыть» в `W-portfolio`).
5. ~~docs/local-feed-api-ru.md не описывал подключение TRANSAQ~~ — исправлено (раздел 10).
6. ~~Интервалы свечей в спецификации и API~~ — согласовано с кодом (`1m`, `5m`, `1h`, `D` / `1d`).
7. ~~docs/plan-ru.md: устаревший статус acd4105~~ — обновлено.
8. ~~README писал «14 tools» у MCP~~ — обновлено до 18 tools.
9. ~~docs/plan-ru.md §5 говорил «позже TRANSAQ»~~ — обновлено (P5-2 сделан).


### Срез P6-1 — адаптер `ccxt` (read-only криптоданные)

| Проверка | Где проверяется | Ожидаемый результат |
| --- | --- | --- |
| Conformance suite `desk-adapter-ccxt` | `crates/adapter-ccxt/tests/ccxt_adapter.rs` | `assert_adapter_conformance` зелёный на локальном mock-мосте (вымышленные цены) |
| Изоляция ключа `tv:BTC/USDT@BINANCE` от MOEX и других бирж | `desk-core`, `desk-adapter-ccxt`, `desk-backend`, `ui/src/lib/accounts.test.ts` | `tv:BTC/USDT@BINANCE != tv:BTC/USDT@MOEX`; `venue: "MOEX"` даёт `NotFound`; `clientId: "MOEX"` даёт `InvalidArgument` |
| Read-only безопасность P6-1 | `crates/adapter-ccxt`, `crates/backend/tests/ccxt_backend.rs` | `set_live(true)`, `place`, `cancel` дают `LiveDisabled`; `portfolio`, `orders` — `AdapterUnavailable` |
| Недоступный локальный мост | `crates/adapter-ccxt/tests/ccxt_adapter.rs` | Чёткий `AdapterUnavailable` с подсказкой запуска `scripts/ccxt-bridge.mjs` |
| UI `W-connections`, `W-search`, `W-watch` | `ui/src/lib/accounts.test.ts`, `widget-helpers.test.ts`, `npm run build:ui` | Выбор «Крипта (ccxt)», передача `accountKey` в поиск/график/стакан/карточку, отображение `BTC/USDT · BINANCE` |
| Ранжированный поиск моста ccxt | `scripts/ccxt-bridge.test.mjs` (`npm run test:ui`) | `BTC` с `limit=20` на Kraken-подобном списке рынков возвращает `BTC/USDT` первым; точный символ выше пар базового актива |
| Карточка по точному символу и чужой `venue` моста | `crates/adapter-ccxt/tests/ccxt_adapter.rs` | `get_instrument` находит `BTC/USDT` независимо от порядка поиска; строка с `venue: "MOEX"` отбрасывается |
| Изменение заявки на счёте ccxt | `crates/backend/tests/ccxt_backend.rs` | `preview_modify` → `AdapterUnavailable`, `modify` → `LiveDisabled`, без обращения к T-Invest |
| Bid/ask ccxt в `W-watch` и BBO графика | `ui/src/lib/ccxt-quotes.test.ts`, `GET /api/quote` | При активном счёте ccxt строки вочлиста и выбранный инструмент получают bid/ask опросом `/api/quote` раз в 3 с (не больше 20 инструментов), результат попадает в общую карту котировок |

### Срез P6-2 — крипто-ордера (`limit` + dry-run)

| Проверка | Где | Ожидание |
| --- | --- | --- |
| Правила рынка моста | `scripts/ccxt-bridge.test.mjs` | Шаг из точности (десятичные знаки или тик), лимиты и ставки maker/taker отдаются строками; significant digits дают `null` |
| Валидация и округление | `crates/adapter-ccxt/src/orders.rs` | Дробное количество округляется вниз до шага, цена покупки вниз, продажи вверх; сумма ниже `minCost` даёт непройденную проверку с русским текстом |
| Правила рынка адаптера | `crates/adapter-ccxt/tests/ccxt_adapter.rs` | `market_rules` читает `market.rules`; неизвестная пара и чужая площадка — `NotFound` |
| Dry-run backend | `crates/backend/tests/ccxt_backend.rs` | `preview` для ccxt: `dryRun: true`, округление, сумма, комиссия maker; `market` — `Unsupported` |
| Выставление и снятие | `crates/backend/tests/ccxt_backend.rs` | `place` и `cancel` для ccxt — `LiveDisabled` (testnet и mainnet выключены) |
| W-ticket, крипто-режим | `scripts/ui-e2e-p62.test.mjs` | Для счёта ccxt поле «Количество», кнопка «Проверить (dry-run)», результат с округлением, суммой, комиссией и проверками; «Выставить» недоступно |
| Поздние ответы рыночных данных и чужая площадка при активном ccxt | `ui/src/lib/latest-request.test.ts`, `scripts/ui-e2e-p62.test.mjs` | Карточка, график, стакан, поиск и проверка заявки применяют только последний ответ; для инструмента другой площадки запрос к счёту ccxt не отправляется |
| Видимость dry-run при высоте окна 900 px | `scripts/ui-e2e-p62.test.mjs` | Компактный результат сразу под кнопками, полностью виден в панели «Заявка» |

### Срез P6-2b — лимитные крипто-заявки только в тестовой сети (ccxt sandbox)

| Проверка | Где | Ожидание |
| --- | --- | --- |
| Защита моста (CSRF / DNS-rebinding / токен) | `scripts/ccxt-bridge.test.mjs` | Не-loopback `Host`, `Origin`/`Referer` на POST, отсутствие `X-TradingDesk-Bridge: 1` и неверный `CCXT_BRIDGE_TOKEN` дают HTTP 403 |
| Маскирование секретов и ключи только из env | `scripts/ccxt-bridge.test.mjs` | Ключи/секреты/пароли/токен (включая URL-encoded) заменяются на `[REDACTED]`; отсутствие ключей даёт HTTP 401 с русским текстом |
| Принудительный `setSandboxMode(true)` | `scripts/ccxt-bridge.test.mjs`, `crates/adapter-ccxt/tests/ccxt_adapter.rs` | Биржа без sandbox URL отклоняется с HTTP 501 (`Unsupported`); mainnet недоступен |
| Адаптер и backend: place / list / cancel / gate | `crates/adapter-ccxt/tests/ccxt_adapter.rs`, `crates/backend/tests/ccxt_backend.rs` | При live OFF → `LiveDisabled`; при live ON → dry-run округление, выставление на mock testnet, отображение в `orders()`, снятие `cancel()`; `market` → `Unsupported`; `mode: "live"` → `PermissionDenied` |
| UI: «ТЕСТОВАЯ СЕТЬ», W-ticket → блоттер → отмена | `scripts/ui-e2e-p62b.test.mjs`, `ui/src/lib/order-modify.test.ts` | Бейдж «ТЕСТОВАЯ СЕТЬ» в тикете и блоттере, дробное количество `0/0.0015`, `Изменить` честно недоступно, `Отменить` передаёт `ticker` |

### P6-2b — биржи без тестовой сети

| Проверка | Где | Ожидание |
| --- | --- | --- |
| Флаг `sandboxTrading` моста | `scripts/ccxt-bridge.test.mjs` | Без ключей: Binance, Bybit, OKX — `true`; Kraken — `false`; рыночные данные Kraken доступны |
| Счёт, dry-run и отказ выставления | `crates/backend/tests/ccxt_backend.rs` | Флаг передаётся в счета; dry-run Kraken успешен; выставление → `LiveDisabled` при live OFF и `Unsupported` при live ON |
| Уведомление в W-ticket и W-connections | `ui/src/lib/ccxt-sandbox.test.ts`, `scripts/ui-e2e-p62b.test.mjs` | Для Kraken заранее показывается «Тестовая сеть у этой биржи недоступна — только рыночные данные и dry-run»; выставление неактивно даже после успешного dry-run при live ON |

### Срез P6-3 — опциональный исторический бэктест (`desk-backtest` и `W-backtest`)

| Проверка | Где | Ожидание |
| --- | --- | --- |
| Детерминированность и zero look-ahead | `crates/backtest/src/lib.rs` | Изменение свечей после `cutoff` не меняет сделки и equity на `<= cutoff`; повторный прогон побитово идентичен |
| Модель исполнения, дробные лоты, CSV, robot IPC, отмена | `crates/backtest/src/lib.rs` | Лимиты исполняются только на `j >= i+1` при пересечении цены; дробное кол-во округляется к `lotSize`; `preview_once.py` работает без токенов; отмена останавливает расчёт |
| Бенчмарк 1 год `1m` (525 600 свечей) | `crates/backtest/src/lib.rs` | Release 21 мс / debug 91 мс, ограниченная память (`equityCurve <= 1005`, `trades <= 2000`) |
| Backend (CSV + адаптер ccxt) и MCP `run_backtest` | `crates/backend/tests/backtest.rs`, `crates/mcp/src/lib.rs` | Асинхронный статус/результат, свечи от адаптера, MCP read-only никогда не вызывает `place` |
| UI `W-backtest` (дисклеймер, CSV, график, метрики, сделки) | `ui/src/lib/backtest.test.ts`, `scripts/ui-e2e-p63.test.mjs` | Отображаются русское предупреждение, метрики, кривая капитала, таблица сделок и экспорт CSV/JSON |
