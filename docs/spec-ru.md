# TradingDesk — спецификация

**Версия документа:** 0.1.0  
**Дата:** 8 декабря 2026 (Europe/Moscow)  
**Продукт в UI:** Desk Terminal  
**Публичный репозиторий:** [github.com/stengachanga/TradingDesk](https://github.com/stengachanga/TradingDesk)  
**Лицензия:** Apache-2.0 (`LICENSE`, `NOTICE`)  
**Версия приложения:** `0.1.0` (`apps/desktop/tauri.conf.json`)

Это контракт домена, UI, MCP и адаптеров. Имена JSON-полей — **camelCase** (UI и MCP). В Rust те же поля в `snake_case` с `serde(rename_all = "camelCase")`.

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
  crates/adapter-tinvest/  # MVP, ещё нет в bootstrap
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

1. `LIVE_TRADING_DEFAULT = false` в `crates/core`. Bootstrap не читает env и не даёт UI-тумблер.
2. `placeOrder({ dryRun: false })` при `liveTrading = false` → ошибка `LiveDisabled`.
3. MCP не вызывает live place/cancel, пока оба тумблера не включены.
4. Робот (фаза 4) требует **двух** тумблеров: «робот разрешён» и «live». Одного мало.
5. Токен брокера — секрет машины пользователя. В git, CI и README — никогда.

| Поле | Тип | Обяз. | Статус | Описание |
| --- | --- | --- | --- | --- |
| `liveTrading` | boolean | да | bootstrap | Маршрутизация живых заявок. Сейчас всегда `false`. |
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
| `AdapterUnavailable` | нет | Адаптер нет в этой сборке (TRANSAQ на macOS). |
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
| `classCode` | string \| null | нет | MVP | Режим/класс: `TQBR`, `SPBFUT`, … Адаптер мапит в `venue`. |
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

Вход `getQuote`: `ticker` обязательно, `venue` рекомендуется. Без venue при нескольких листингах — `InvalidArgument` с подсказкой выбрать площадку, **не** молча первый попавшийся.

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
| `interval` | enum | да | MVP | `1m` \| `5m` \| `15m` \| `1h` \| `1d` \| `1w`. В UI bootstrap подписи `1m 5m 1h D`; активен визуально `D`. |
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

Индикаторы (не MVP): TA-Lib (BSD), не свой RSI. Линейки/больше объектов на канве — KLineChart, фаза 2+, не два виджета сразу.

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

Отдельный шаг **до** книги. UI: кнопка «Проверить» по умолчанию, «Выставить» активна только после успешного preview **и** включённого live (для sandbox-live — после opt-in).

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
| Badge Live off | `liveTrading` | bootstrap | Пока live выключен. Текст не «Live on», пока константа false. |
| Badge Disconnected | нет сессии | bootstrap | В MVP: Connected / Reconnecting / Disconnected. |

### 17.2. Watchlist (bootstrap)

Колонки:

| Колонка | Поле | Статус | Сейчас |
| --- | --- | --- | --- |
| Ticker | `row.ticker` | bootstrap | Моноширинный. |
| Name | `row.name` | bootstrap | Вторая строка, truncate (длинные имена вроде T-Technologies). |
| Venue | `row.venue` | bootstrap | `MOEX`. |
| Bid | `quote.bid` | колонка есть, данные MVP | Bootstrap: «—». |
| Ask | `quote.ask` | колонка есть, данные MVP | Bootstrap: «—». |

Выбор строки задаёт `InstrumentId` для графика. Ключ списка: `ticker:venue`. Ширина сайдбара desktop: 300px. Метка `sample` в шапке, пока данные не живые.

Пустой вочлист (MVP, если пользователь всё снял): текст «Нет инструментов. Найдите тикер.» + поле поиска. Состояние загрузки: скелетон строк, не пустой экран как ошибка. Ошибка адаптера: баннер с `code` + `message`, список sample не подменять молча.

### 17.3. Chart pane (bootstrap)

| Элемент | Поле | Статус | Сейчас |
| --- | --- | --- | --- |
| Заголовок | `ticker · venue` | bootstrap | `instrumentLabel`. |
| Имя | `name` | bootstrap | Скрыто на узком экране. |
| Таймфреймы | `interval` | визуал bootstrap, данные MVP | `1m`, `5m`, `1h`, `D`; выделен `D`. |
| Свечи | `Candle[]` | MVP | Пусто: «No candles yet» + пояснение про Lightweight Charts. |
| Ось цены | last/high/low | MVP | Bootstrap: четыре «—». |
| Полоса BBO | `bid` / `ask` | визуал bootstrap | `BBO · bid — / ask —`. Явная подпись: «Not a DOM. Level 2 is a later slice.» |

Пустой график — **намеренное** состояние bootstrap, не баг.

### 17.4. StatusBar (bootstrap)

| Элемент | Поле | Статус |
| --- | --- | --- |
| `LIVE OFF` | `liveTrading === false` | bootstrap |
| `dry-run default` | политика | bootstrap |
| метка engine | `status.engine` | bootstrap: `engine stub` (Tauri) или `web preview` |
| `no broker · no secrets in repo` | политика | bootstrap |

### 17.5. Тикет заявки (MVP, ещё нет в коде)

Поля формы = вход `placeOrder` (§15). Кнопки: «Проверить» (`previewOrder`), «Выставить» (активна после ok preview и opt-in). Чекбокс/тумблер live **не** стоит на тикете по умолчанию — только в настройках.

Состояния: idle, validating, preview-ok, preview-fail (`issues[]`), submitting, ack, reject.

### 17.6. Блоттер (MVP)

Колонки: время, ticker, venue, side, type, qtyLots, price, filledQtyLots, status, account. Клик — детали + cancel (dry-run default). Пусто: «Нет заявок за сессию».

### 17.7. Портфель (MVP)

Сводка `Portfolio` + таблица `Position`: ticker, venue, qty, avgPrice, currentPrice, expectedYield. Пусто: «Позиций нет».

### 17.8. Адаптив

Desktop: сайдбар 300px + график. Mobile/web preview: вочлист сверху (max-height 40vh), график снизу. Те же поля, без потери `venue`.

### 17.9. Раскладки и hotkeys (фаза 2)

Сохраняемые панели, фокус тикера, горячие клавиши на тикет/отмена. Скальперский DOM-hotkeys — не фаза 2. Каркас плагинов — загрузка локального модуля, не магазин.

### 17.10. DOM (фаза 3)

Лестница bid/ask из `OrderBook`, клик по уровню ставит цену в тикет. Запрещено строить DOM из одного уровня BBO.

---

## 18. Шина событий engine

Внутренний поток (не MCP). UI подписывается через Tauri events / websocket loopback.

| Событие | Payload | Статус | Когда |
| --- | --- | --- | --- |
| `status` | §4 AppStatus | bootstrap (`app_status` по запросу) | Старт, смена live/connection. |
| `quote` | Quote | MVP | Обновление BBO. |
| `candle` | Candle | MVP | Новый/обновлённый бар (`isComplete`). |
| `orderbook` | OrderBook | фаза 3 | Снимок или дифф. |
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
| T-Invest sandbox | все | MVP | gRPC, публичный API Apache-2.0. Первый брокер. |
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

Не в MVP. Когда дойдём:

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
