# Локальный HTTP-feed (`quote_feed`) — справочник API и модель безопасности

**Версия:** 0.6.0  
**Дата:** 24 декабря 2026 (Europe/Moscow)  
**Процесс:** `cargo run -p desk-adapter-tinvest --example quote_feed`  
**Адрес:** `http://127.0.0.1:3921` (только loopback)

Локальный feed связывает веб-оболочку (`ui/`, Vite проксирует `/api/*` на `127.0.0.1:3921`) и gRPC-клиент песочницы T-Invest (`crates/adapter-tinvest`).

---

## 1. Модель безопасности

1. **Только loopback.** Сервер слушает строго `127.0.0.1:3921`. Внешние интерфейсы не открываются.
2. **Защита от cross-site запросов.** Любой запрос с заголовком `Sec-Fetch-Site`, отличным от `same-origin` и `none`, получает `403 Forbidden` (`{"error":"forbidden"}`).
3. **Только песочница.** Адаптер подключается исключительно к `https://sandbox-invest-public-api.tbank.ru:443`. Боевой хост и боевой токен отклоняются в коде до открытия сокета.
4. **Dry-run по умолчанию.** Без явной переменной `TINVEST_SANDBOX_LIVE=1` (в окружении или в локальном gitignored `.env`) оба мутирующих маршрута — `POST /api/place` и `POST /api/cancel` — возвращают `{"code":"LiveDisabled","dryRun":true}` и не обращаются к брокеру.
5. **Повторная проверка на сервере.** Перед `PostSandboxOrder` сервер сам повторяет локальную проверку лота и шага цены (`preview_limit_order_with_side`). Даже при ручном вызове `POST /api/place` некорректная заявка не уйдёт в песочницу.
6. **Явные маршруты.** `POST /api/order`, `POST /api/orders`, `DELETE /api/orders` и `POST /api/preview/place` не существуют и всегда возвращают `404`.
7. **Секреты не печатаются.** Токен `TINVEST_SANDBOX_TOKEN` не попадает в логи, ответы API и git.

---

## 1.1. Единый конверт ошибок (§5.4 и §6)

Все маршруты локального feed при ошибке возвращают единый JSON-конверт `ApiError` с соответствующим HTTP-статусом (`400`, `401`, `403`, `404`, `409`, `503`, `504`, `500`):

```json
{
  "isError": true,
  "code": "Unauthenticated",
  "message": "Токен песочницы не задан или отклонён брокером. Проверьте TINVEST_SANDBOX_TOKEN в локальном .env.",
  "details": {
    "operation": "get_instrument",
    "ticker": "SBER"
  },
  "retryable": false
}
```

- `isError`: всегда `true`.
- `code`: машинный код из §6 (`NotFound`, `InvalidArgument`, `InvalidFilter`, `Timeout`, `Unavailable`, `Unauthenticated`, `PermissionDenied`, `LiveDisabled`, `Rejected`, `Internal` и др.).
- `message`: человекочитаемый текст на русском языке без токенов, секретов и стектрейсов.
- `details`: опциональный словарь уточнений (`operation`, `ticker`, `orderId`).
- `retryable`: `true` только для `Timeout`, `Unavailable`, `Internal`.

---

## 2. Таблица маршрутов

| Метод | Путь | Назначение | Требует `TINVEST_SANDBOX_LIVE=1` |
| --- | --- | --- | --- |
| `GET` | `/api/status` | Текущий режим (`liveTrading`, `brokerEnv`, `product`) | Нет |
| `GET` | `/api/quotes` | Снимок последних котировок BBO вочлиста | Нет |
| `GET` | `/api/stream` | Поток SSE с обновлениями BBO (глубина 1, не стакан) | Нет |
| `GET` | `/api/candles?ticker=…&interval=…` | Исторические свечи (`1m`, `5m`, `1h`, `D`) | Нет |
| `GET` | `/api/instrument?ticker=…` | Карточка акции `TQBR` (`lot`, `priceStep`, `ticker`, `venue`) | Нет |
| `GET` | `/api/accounts` | Список счетов песочницы (`GetSandboxAccounts`) | Нет |
| `GET` | `/api/portfolio?accountId=…` | Сводка портфеля, денежные балансы и позиции (`accountId` опционален) | Нет |
| `GET` | `/api/orders` | Список активных/недавних заявок песочницы для блоттера | Нет |
| `POST` | `/api/preview` | Локальная проверка лимитной заявки (Buy/Sell) без записи в книгу | Нет |
| `POST` | `/api/place` | Выставление лимитной заявки (Buy/Sell) в песочницу | **Да** |
| `POST` | `/api/orders/modify/preview` | Проверка изменения цены и/или лотов активной лимитной заявки (dry-run) | Нет |
| `POST` | `/api/orders/modify` | Изменение цены и/или лотов активной лимитной заявки по `accountKey` | **Да** |
| `POST` | `/api/cancel` | Снятие активной заявки в песочнице по `orderId` | **Да** |
| `GET` | `/api/brokers` | Каталог адаптеров: `brokerId`, имя, `available`, причина недоступности | Нет |
| `GET` | `/api/robots` | Список роботов: имя, `running`/`stopped`, счёт, `lossCheck`. Перед ответом проверяется `maxLoss` | Нет |
| `POST` | `/api/robots/start` | Запуск sidecar на обязательном `accountKey` | Нет |
| `POST` | `/api/robots/stop` | Остановка sidecar | Нет |
| `POST` | `/api/robots/config` | Белый список, `maxQtyLots`, `maxLoss`, `robotEnabled`. Ошибка не меняет прежний конфиг. Конфиг живёт в памяти процесса | Нет |
| `POST` | `/api/robots/kill` | Останавливает всех роботов. Снятие их заявок только при live счёта | Нет |
| `GET` | `/api/robots/log` | Последние события робота. Пусто, пока робот не запускался. Журнал в памяти процесса, до 200 записей, пропадает при перезапуске feed | Нет |

---

## 3. Описание маршрутов

### `GET /api/status`

Возвращает состояние флага live-торговли песочницы. UI опрашивает этот маршрут каждые 2 секунды.

```json
{
  "liveTrading": false,
  "brokerEnv": "sandbox",
  "product": "Desk Terminal"
}
```

### `GET /api/quotes` и `GET /api/stream`

- `GET /api/quotes` возвращает JSON-снимок доски BBO.
- `GET /api/stream` держит `text/event-stream` (SSE) и шлёт тот же JSON в событиях `data: ...\n\n` при каждом обновлении из `MarketDataServerSideStream` (глубина стакана = 1, лестница не строится).

```json
{
  "connected": true,
  "error": null,
  "items": [
    {
      "ticker": "SBER",
      "venue": "MOEX",
      "last": "273.97",
      "bid": "273.95",
      "ask": "273.98"
    }
  ]
}
```

### `GET /api/candles?ticker=SBER&interval=D`

Допустимые интервалы: `1m`, `5m`, `1h`, `D` (принимается также алиас `1d`; по умолчанию `D`). Неизвестный интервал или пустой `ticker` возвращают `400` с `{"code":"InvalidArgument","items":[]}`.

```json
{
  "items": [
    {
      "time": 1765324800,
      "open": "272.1",
      "high": "275.4",
      "low": "271.8",
      "close": "273.97",
      "volume": 123456,
      "complete": true
    }
  ]
}
```

### `GET /api/instrument?ticker=SBER`

Возвращает параметры инструмента с основной доски `TQBR` (публичная площадка `MOEX`).

```json
{
  "ticker": "SBER",
  "venue": "MOEX",
  "classCode": "TQBR",
  "lot": 10,
  "priceStep": "0.01"
}
```

### `GET /api/accounts`

Возвращает список счетов песочницы через `SandboxService/GetSandboxAccounts`. Не-GET запросы (`POST`, `DELETE`) возвращают `404`.

```json
{
  "items": [
    {
      "accountId": "a1b2c3d4-...",
      "name": "Песочница",
      "kind": "brokerage",
      "brokerEnv": "sandbox",
      "status": "active",
      "access": "full"
    }
  ]
}
```

### `GET /api/portfolio` (опционально `?accountId=…`)

Возвращает сводку портфеля, денежные балансы (`available`, `blocked`, `total`, по валютам с `RUB` на первом месте) и список позиций через `GetSandboxPortfolio` + `GetSandboxPositions`. Если `accountId` не передан, используется первый счёт песочницы. Если счетов песочницы нет, возвращается пустой снимок (`valuation: "0"`, `balances: []`, `positions: []`). Все суммы и цены передаются десятичными строками (`DecimalString`), `class_code` `TQBR` преобразуется в `MOEX`.

```json
{
  "accountId": "a1b2c3d4-...",
  "valuation": "125430.5",
  "valuationCurrency": "RUB",
  "totalShares": "27397",
  "totalBonds": "0",
  "totalEtf": "0",
  "totalCurrencies": "98033.5",
  "totalFutures": "0",
  "expectedYieldPct": "-1.25",
  "dailyYield": "-340.1",
  "dailyYieldPct": "-0.27",
  "balances": [
    {
      "currency": "RUB",
      "available": "95533",
      "blocked": "2500.5",
      "total": "98033.5"
    }
  ],
  "positions": [
    {
      "accountId": "a1b2c3d4-...",
      "ticker": "SBER",
      "venue": "MOEX",
      "kind": "share",
      "qty": "100",
      "avgPrice": "275",
      "currentPrice": "273.97",
      "currency": "RUB",
      "expectedYield": "-103",
      "dailyYield": "-50.5",
      "blocked": false
    }
  ]
}
```

### `GET /api/orders`

Читает заявки первого счёта песочницы через `SandboxService/GetSandboxOrders`, преобразует цены из `MoneyValue` в десятичную строку и `class_code` в `venue` (`TQBR` → `MOEX`), сортирует от новых к старым. Пустой список — успех (`200`, `{"items": []}`).

```json
{
  "items": [
    {
      "orderId": "1234567890",
      "clientOrderId": "550e8400-e29b-41d4-a716-446655440000",
      "accountId": "a1b2c3d4-...",
      "ticker": "SBER",
      "venue": "MOEX",
      "side": "buy",
      "orderType": "limit",
      "qtyLots": 1,
      "filledQtyLots": 0,
      "price": "273.97",
      "currency": "rub",
      "status": "new",
      "cancellable": true,
      "createdAt": "2026-12-23T20:40:00Z"
    }
  ]
}
```

- `cancellable` равен `true` только для статусов `"new"` и `"partiallyFilled"`.
- Возможные значения `status`: `"new"`, `"partiallyFilled"`, `"filled"`, `"cancelled"`, `"rejected"`, `"unknown"`.
- Возможные значения `side`: `"buy"`, `"sell"`, `"unknown"`.
- **Снятые заявки сохраняются в рамках сессии (v1.0.1).** `GetSandboxOrders` возвращает только активные заявки, поэтому сразу после снятия заявка исчезала из ответа. Теперь `quote_feed` сверяет активный снимок брокера через сессионный `desk_engine::OmsStore` (потокобезопасный, общий для всех соединений). После успешного `POST /api/cancel` заявка получает терминальный статус `"cancelled"` (`cancellable: false`) и остаётся в `GET /api/orders` до перезапуска feed, поэтому фильтр блоттера «Снятые» показывает недавно снятые заявки. Если заявка была помечена как снимаемая и пропала из снимка брокера, она тоже сохраняется как `"cancelled"`. Активная заявка, пропавшая без запроса на снятие (например, исполненная), по-прежнему удаляется. Порядок детерминирован: от новых к старым, затем по `orderId`.

### `POST /api/preview`

Локально проверяет лимитную заявку (лот, кратность шагу цены, расчёт суммы `price × lot × qtyLots`). **Никогда** не создаёт поручение у брокера.

**Запрос:**
```json
{
  "ticker": "SBER",
  "side": "buy",
  "qtyLots": 2,
  "price": "273.97"
}
```
Поле `side` принимает `"buy"` или `"sell"` (если не передано — по умолчанию `"buy"`; неизвестное значение даёт `400 InvalidArgument`).

**Ответ (успех):**
```json
{
  "ok": true,
  "dryRun": true,
  "side": "buy",
  "notional": "5479.40",
  "currency": "RUB",
  "commission": null,
  "commissionNote": "Комиссия песочницы: не возвращается pre-check API",
  "issues": [],
  "lot": 10,
  "priceStep": "0.01"
}
```

Поле `notional` форматируется как денежная сумма минимум с двумя знаками после запятой (копейки): `"255.00"`, `"278.05"`, `"10.50"`; более точные значения сохраняются как есть. Локальная проверка не обращается к брокеру, поэтому `commission` всегда `null`, а `commissionNote` содержит явное пояснение «Комиссия песочницы: не возвращается pre-check API» — число комиссии не выдумывается. Тикет заявки показывает сумму с валютой и строку комиссии.

**Ответ (ошибка валидации):**
```json
{
  "ok": false,
  "dryRun": true,
  "side": "sell",
  "notional": null,
  "issues": [
    {
      "code": "PriceStep",
      "message": "Цена 273.971 не кратна шагу 0.01."
    }
  ],
  "lot": 10,
  "priceStep": "0.01"
}
```

### `POST /api/place`

Выставляет лимитную заявку (`OrderType::Limit`, `TimeInForce::Day`) на основной доске `TQBR` в песочнице.

**Запрос:** тот же формат, что у `POST /api/preview` (`ticker`, `side`, `qtyLots`, `price`).

**Ответ (принято песочницей, `TINVEST_SANDBOX_LIVE=1`):**
```json
{
  "dryRun": false,
  "orderId": "1234567890",
  "side": "sell",
  "status": "new",
  "lotsRequested": 1,
  "lotsExecuted": 0
}
```

**Ответ (live выключен):**
```json
{
  "ok": false,
  "dryRun": true,
  "notional": null,
  "issues": [
    {
      "code": "LiveDisabled",
      "message": "Live песочницы выключен. Заявка не отправлена."
    }
  ]
}
```

### `POST /api/cancel`

Снимает активную заявку в песочнице через `SandboxService/CancelSandboxOrder`.

**Запрос:**
```json
{
  "orderId": "1234567890"
}
```

**Ответ (успех, `TINVEST_SANDBOX_LIVE=1`):**
```json
{
  "ok": true,
  "dryRun": false
}
```

**Ответ (live выключен):**
```json
{
  "code": "LiveDisabled",
  "dryRun": true
}
```

**Ответ (пустой `orderId` или битый JSON, HTTP 400):**
```json
{
  "code": "InvalidArgument",
  "dryRun": true
}
```

---

## 4. Коды ошибок

| Код | HTTP | Когда возникает |
| --- | --- | --- |
| `InvalidArgument` | 400 / 200 (issue) | Некорректный JSON, неизвестный `interval` или `side`, пустой `ticker`/`orderId`, некорректный формат цены |
| `LotSize` | 200 (issue) | `qtyLots == 0` или нулевой лот инструмента |
| `PriceStep` | 200 (issue) | Цена не кратна `priceStep` инструмента |
| `LiveDisabled` | 200 | Попытка `place` или `cancel` без `TINVEST_SANDBOX_LIVE=1` |
| `ProductionDisabled` | 200 | Попытка обращения к боевому контуру |
| `Rejected` | 200 (issue) | Песочница отклонила заявку (например, цена вне допустимого диапазона, код 30099) |
| `Unavailable` | 502 | Нет токена, нет сети или gRPC-вызов песочницы завершился ошибкой |

---

## 5. Примеры проверки через `curl`

```bash
# 1. Статус feed и флага sandbox live
curl -s http://127.0.0.1:3921/api/status

# 2. Локальная проверка лимита на продажу (книгу не трогает)
curl -s -X POST http://127.0.0.1:3921/api/preview \
  -H 'content-type: application/json' \
  -d '{"ticker":"SBER","side":"sell","qtyLots":1,"price":"273.97"}'

# 3. Выставление лимита в песочницу (работает только при TINVEST_SANDBOX_LIVE=1)
curl -s -X POST http://127.0.0.1:3921/api/place \
  -H 'content-type: application/json' \
  -d '{"ticker":"SBER","side":"buy","qtyLots":1,"price":"250.00"}'

# 4. Список счетов и портфель песочницы
curl -s http://127.0.0.1:3921/api/accounts
curl -s http://127.0.0.1:3921/api/portfolio

# 5. Список заявок песочницы (блоттер)
curl -s http://127.0.0.1:3921/api/orders

# 6. Снятие заявки в песочнице (работает только при TINVEST_SANDBOX_LIVE=1)
curl -s -X POST http://127.0.0.1:3921/api/cancel \
  -H 'content-type: application/json' \
  -d '{"orderId":"<ID_ИЗ_ОТВЕТА>"}'
```


### `GET /api/instruments/search` (M2)

Поиск инструментов в песочнице T-Invest через `FindInstrument`. Поддерживает параметры запроса: `q` (или `query`), `ticker`, `isin`, `venue`, `kind` (`share`, `bond`, `etf`, `future`, `option`, `currency`, `metal`, `index`, `other`), `limit` (по умолчанию 50, максимум 200). Несколько листингов одного ISIN не сливаются. Отсутствие совпадений возвращает `200` с `{"items": []}`.

**Ранжирование по релевантности (v1.0.1).** `FindInstrument` отдаёт совпадения в произвольном порядке, поэтому до обрезки по `limit` результаты сортируются детерминированно (общая логика `filter_instruments` для HTTP и MCP `find_instruments`):

1. точное совпадение тикера (без учёта регистра);
2. тикер начинается с запроса (например, `SBERP` для `SBER`);
3. точное совпадение ISIN или FIGI;
4. подстрока в тикере, названии или ISIN.

Внутри каждой группы акции и ETF идут раньше облигаций, фьючерсов, опционов и прочих классов, а доступные через API инструменты — раньше недоступных; далее порядок задают тикер, площадка и FIGI. Поэтому `GET /api/instruments/search?q=SBER&limit=20` возвращает акцию `SBER · MOEX` первой.

**Некорректный ISIN.** Если передан непустой `isin`, не соответствующий ISO 6166 (12 символов: 2 буквы, 9 букв/цифр, контрольная цифра), возвращается `400` с конвертом `ApiError` и `code: "InvalidFilter"` — так же, как в MCP `find_instruments` (общий валидатор `desk_core::is_valid_isin`). Корректный ISIN без совпадений по-прежнему даёт `200` и `{"items": []}`.

```json
{
  "isError": true,
  "code": "InvalidFilter",
  "message": "isin is not a valid ISO 6166 value",
  "retryable": false,
  "details": { "field": "isin" }
}
```

```bash
curl -s "http://127.0.0.1:3921/api/instruments/search?q=SBER&kind=share&limit=10"
```

Пример ответа:

```json
{
  "items": [
    {
      "ticker": "SBER",
      "venue": "MOEX",
      "name": "Сбер Банк",
      "isin": "RU0009029540",
      "figi": "BBG004730N88",
      "brokerInstrumentId": "e6123145-9665-43e0-8413-cd61b8aa9b13",
      "classCode": "TQBR",
      "kind": "share",
      "currency": "",
      "lot": 10,
      "tradingStatus": "unknown",
      "apiTradeAvailable": true,
      "forQualInvestor": false
    }
  ]
}
```

### `GET /api/instrument?ticker=SBER&venue=MOEX` (M3)

Полная карточка инструмента через `GetInstrumentBy`. Параметр `venue` опционален (`MOEX` или отсутствие маппятся в `TQBR`; иные площадки передаются как `class_code` без подмены).

```bash
curl -s "http://127.0.0.1:3921/api/instrument?ticker=SBER&venue=MOEX"
```

Пример ответа:

```json
{
  "ticker": "SBER",
  "venue": "MOEX",
  "name": "Сбер Банк",
  "isin": "RU0009029540",
  "figi": "BBG004730N88",
  "brokerInstrumentId": "e6123145-9665-43e0-8413-cd61b8aa9b13",
  "classCode": "TQBR",
  "kind": "share",
  "currency": "RUB",
  "lot": 10,
  "priceStep": "0.01",
  "tradingStatus": "trading",
  "apiTradeAvailable": true,
  "forQualInvestor": false,
  "exchange": "MOEX_EVENING_WEEKEND"
}
```

### `GET /api/status` (обновлено в M1/M12)

Дополнительно возвращает булево поле `tokenConfigured` (`true`/`false`), никогда не раскрывая само значение токена, и `adapterNotice`: строка с `AdapterUnavailable` и причиной, если адаптер недоступен на этой ОС или нет DLL; иначе `null`. `W-status` показывает эту строку.

```json
{
  "liveTrading": false,
  "brokerEnv": "sandbox",
  "product": "Desk Terminal",
  "tokenConfigured": true,
  "adapterNotice": "AdapterUnavailable: TRANSAQ — недоступен на этой ОС; QUIK — недоступен на этой ОС"
}
```


## 6. Подключения и мультиаккаунт (V2-3)

Общий бэкенд `desk-backend` обслуживает `quote_feed` и `desk-mcp`. `accountKey` — строка `connectionId:brokerId:accountId` (или объект `{ connectionId, brokerId, accountId }`).

| Метод | Путь | Назначение |
| --- | --- | --- |
| GET | `/api/connections` | Список подключений: `connectionId`, `brokerId`, `mode`, `label`, `isDefault`, `tokenConfigured`, `tokenSource`, `liveEnabled`, `liveTrading`, `status`. Токены не возвращаются |
| POST | `/api/connections` | Создать sandbox-подключение: `{ connectionId, brokerId?, mode?, label?, token?, clientId?, endpoint? }`. `brokerId`: `tinvest` (по умолчанию) или `finam` (V2-5); `clientId` и `endpoint` — необязательные подсказки для Финама. Токен уходит в `SecretStore` и не возвращается. `mode: live` → `PermissionDenied` |
| POST | `/api/connections/live` | `{ connectionId, liveEnabled, demoAccountId? }` — opt-in live только этого подключения. Для Финама при включении обязателен `demoAccountId`: live действует только на этот счёт, остальные счета токена отвечают `LiveDisabled` |
| POST / DELETE | `/api/connections/delete` | Удалить подключение (`connectionId` в query или теле). Подключение по умолчанию удалить нельзя |

- `GET /api/accounts` возвращает счета всех подключений; каждый элемент содержит `accountKey`, `connectionId`, `brokerId`, `mode`, `liveTrading`. Ошибка одного подключения попадает в `errors` и не скрывает остальные.
- `GET /api/portfolio?accountKey=…` и `GET /api/orders?accountKey=…`: без `accountKey` сохраняется прежнее поведение подключения по умолчанию (`accountId` опционален). Ответы содержат `accountKey`. `/api/orders` добавляет снятые заявки из SQLite-журнала.
- `POST /api/preview` принимает необязательный `accountKey` (без него — первый счёт подключения по умолчанию, preview ничего не выставляет) и возвращает `accountKey`, `brokerId`, `mode`, `liveTrading`.
- `POST /api/place` и `POST /api/cancel` требуют `accountKey`. Нет ключа → `400 InvalidArgument`. Live выключен для этого счёта → `LiveDisabled`. Неизвестное подключение → `NotFound`. `place` может передать `previewAccountKey`, `previewBrokerId`, `previewMode` из ответа preview; несовпадение → `AccountMismatch`.
- `TINVEST_SANDBOX_LIVE=1` остаётся opt-in только для подключения по умолчанию `tinvest-sandbox-default`.

V2-5: `/api/accounts` включает счета подключений Финама (`brokerId: "finam"`, `accountKey` = `connectionId:finam:accountId`). `/api/portfolio`, `/api/orders`, `/api/preview`, `/api/place` и `/api/cancel` с `accountKey` счёта Финама идут в адаптер Финама; preview возвращает `lot`, `priceStep`, `currency` Финама, а также `brokerSymbol`, `canonicalKey` и `instrumentRef`. `accountKey=all` в `/api/portfolio` и `/api/orders` возвращает `{ scope: "all", items, errors }` по всем счетам всех брокеров; строки заявок содержат `brokerId`. Ошибка подключения Финама попадает в `errors` и не скрывает другие подключения.

Хранение: `DESK_DATA_DIR` (иначе каталог данных пользователя) содержит `connections.json` и `desk.sqlite`. Токены дополнительных подключений можно задать через `DESK_TOKEN_<CONNECTION_ID>`.

## 7. Мультимонитор и общий хаб котировок (V2-4)

| Метод | Путь | Назначение |
| --- | --- | --- |
| GET | `/api/hub/stream?window=<label>` | SSE-подписка окна на общий хаб котировок. События `quotes` (снимок BBO, склейка кадров) и `links` (изменение цветовых каналов). Каждое окно — отдельный подписчик с ограниченной очередью; upstream-поток к брокеру один |
| GET | `/api/quote-hub` | Счётчики хаба: `upstreamStreams`, `upstreamSubscriptions`, `subscribers`, `windows`, `peakSubscribers`, `published`, параметры очередей и по каждому подписчику `delivered`, `droppedQuotes`, `coalesced` |
| GET | `/api/windows/links` | Текущие инструменты цветовых каналов: `{ revision, channels: { blue: { instrument, revision, origin } } }` |
| POST | `/api/windows/links` | `{ channel: "blue" \| "green" \| "amber", instrument: { ticker, venue, name }, origin }` — публикует смену инструмента канала из окна `origin`. Тот же инструмент не увеличивает `revision`. Некорректный `channel`, `origin` или `instrument` → `400 InvalidArgument` |

`GET /api/stream` сохранён для совместимости; его клиенты тоже учитываются в хабе как подписчики.

## 8. Аналитика портфеля (V2-6)

Все `GET` только читают локальную историю SQLite. Фильтры: `accountKey` (один, список через запятую или `all`; то же в `accountKeys`), `from`, `to` (`YYYY-MM-DD`), `period` (`1m`, `3m`, `6m`, `ytd`, `1y`, `all`), `baseCurrency` (по умолчанию `RUB`), `benchmark` (например `IMOEX`), `topN` (1–100, по умолчанию 5).

| Метод | Путь | Назначение |
| --- | --- | --- |
| GET | `/api/analytics/summary` | `scope`, `accountKeys`, `baseCurrency`, `period`, `navStart`, `navEnd`, `netExternalFlow`, `absolutePnl`, `twrPct`, `twrAnnualizedPct`, `mwrPct`, `drawdown`, `risk`, `pnl`, `allocation`, `benchmark`, `fxComplete`, `missingFx`, `notes`, `storage`, `asOf` |
| GET | `/api/analytics/equity-curve` | `points` (`date`, `nav`, `externalFlow`, `periodReturn`, `twrIndex`, `drawdownPct`, `complete`), `drawdown`, `twrPct`, `benchmark` |
| GET | `/api/analytics/allocation` | `byAssetClass`, `bySector`, `byCurrency`, `byAccount`, `byBroker`, `byTicker` (`items`, `total`, `weightSumPct`, `complete`), `hhi`, `topN`, `topNWeightPct`, `asOf` снимка |
| GET | `/api/analytics/pnl` | `method: "fifo"`, `byCurrency`, `instruments`, `topWinners`, `topLosers`, `unmatchedSellQuantity`, `notes` |
| POST | `/api/analytics/sync` | Тело необязательно: `{ "accountKey": "..." \| "all" }`. Для выбранных счетов записывает снимок портфеля за текущий день UTC и догружает операции (T-Invest, инкрементально). Ответ: `accounts[]` со `snapshot` и `operations` (`received`, `inserted`, `updated`, `unchanged`; для Финама `status: "unsupported"`), `errors` |
| POST | `/api/analytics/fx-rates` | `{ "rates": [{ "date", "base", "quote", "rate", "source"? }] }` — сохранить курсы для пересчёта в базовую валюту |

Ошибки: некорректная дата, `from` позже `to`, неизвестный `period`, неверный `baseCurrency`, `topN` или формат `accountKey` → `400 InvalidArgument`; `accountKey` без известного подключения и без локальной истории → `404 NotFound`. Метрика, которую нельзя посчитать, возвращается как `{ "value": null, "reason": "..." }`, отсутствующий курс — в `missingFx`, без подстановки.

## 9. Третий брокер Алор (V2-8)

`POST /api/connections` принимает `brokerId: "alor"`:

```json
{
  "connectionId": "alor-dev",
  "brokerId": "alor",
  "mode": "sandbox",
  "label": "Алор dev",
  "token": "<refresh-токен Алора>",
  "portfolio": "D12345",
  "endpoint": "https://apidev.alor.ru",
  "authEndpoint": "https://oauthdev.alor.ru"
}
```

- `mode: "sandbox"` (по умолчанию) — контур dev/test `https://apidev.alor.ru` + `https://oauthdev.alor.ru`; `mode: "live"` — боевой контур `https://api.alor.ru` + `https://oauth.alor.ru`. Для T-Invest и Финама `mode: "live"` по-прежнему отклоняется. Выбор боевого контура не включает торговлю: `liveEnabled` остаётся `false` до `POST /api/connections/live`.
- `portfolio` (alias `clientId`) — необязательная подсказка портфеля (`D12345` или `SPBX.D12345`).
- `endpoint` и `authEndpoint` — необязательные адреса API и сервера авторизации; допустимы `https://` или `http://127.0.0.1` / `http://localhost` для mock.
- Refresh-токен хранится в `SecretStore`; fallback — `ALOR_REFRESH_TOKEN` только для подключений Алора. Ответ не содержит токен.
- Счёт Алора: `accountId` = `EXCHANGE.PORTFOLIO`, `accountKey` = `connectionId:alor:EXCHANGE.PORTFOLIO`.
- `GET /api/accounts`, `GET /api/portfolio`, `GET /api/orders`, `POST /api/preview`, `POST /api/place`, `POST /api/cancel` маршрутизируются по `accountKey`; ответы содержат `brokerId: "alor"`. `POST /api/place` принимает необязательные `orderType: "market"` и `clientOrderId` (ключ идемпотентности).
- `accountKey=all` объединяет T-Invest, Финам и Алор.
- `POST /api/analytics/sync` сохраняет снимки портфелей Алора; история операций Алора возвращает `operations.status: "unsupported"`.

## 10. Четвёртый брокер TRANSAQ на Windows (P5-2)

`POST /api/connections` принимает `brokerId: "transaq"` на Windows (на macOS и Linux возвращает `AdapterUnavailable`):

```json
{
  "connectionId": "transaq-win",
  "brokerId": "transaq",
  "mode": "sandbox",
  "label": "TRANSAQ",
  "clientId": "<логин TRANSAQ>",
  "token": "<пароль TRANSAQ>",
  "endpoint": "127.0.0.1:3900",
  "dllPath": "C:\\path\\to\\TXmlConnector.dll"
}
```

- `clientId` — логин TRANSAQ (fallback: `TRANSAQ_LOGIN`).
- `token` — пароль TRANSAQ, хранится в `SecretStore` и никогда не возвращается (fallback: `TRANSAQ_PASSWORD`).
- `endpoint` — адрес сервера `host:port` (fallback: `TRANSAQ_HOST` и `TRANSAQ_PORT`).
- `dllPath` — путь к `TXmlConnector.dll` на машине пользователя (fallback: `TRANSAQ_DLL_PATH`). Проприетарная DLL в репозиторий и дистрибутив не входит.
- На macOS и Linux, а также при отсутствии DLL, подключение и вызовы адаптера возвращают `AdapterUnavailable`. В `GET /api/brokers` статус и причина видны заранее: «недоступен на этой ОС» или «нет DLL». T-Invest, Финам и Алор при этом остаются доступны.
- Режим `mode: "live"` отклоняется (`PermissionDenied`); торговля по умолчанию выключена до `POST /api/connections/live`.


## 11. Журнал сделок (R-11)

- `GET /api/trades` — чтение исполненных сделок из локальной SQLite (`trade_journal`) с расчётом реализованного P&L по закрытым циклам (FIFO). Параметры запроса: `accountKey` (или `all` / не указан — «Все счета»), `instrument` / `ticker`, `from`, `to`, `side` (`buy` | `sell`), `sync` (`true` | `false`).
- `POST /api/trades/sync` — загрузка исполненных сделок от подключённых брокеров (T-Invest из операций, Финам `GET /v1/accounts/{id}/trades`, Алор `GET /md/v2/clients/{exchange}/{portfolio}/trades`, для остальных — явный статус `unsupported` и fallback из снимка исполненных заявок `orders:snapshot`) с дедупликацией по `(accountKey, tradeId)`. Тело JSON: `{ "accountKey"?: "connectionId:brokerId:accountId" }`.

---

### `POST /api/orders/modify/preview` и `POST /api/orders/modify`

Проверка и применение изменения цены и/или общего количества лотов активной лимитной заявки.

- `POST /api/orders/modify/preview` — локальная проверка по правилам брокера-исполнителя (лот, шаг цены, `qtyLots >= filledQtyLots`, поддержка `modify_orders`). Ничего не отправляет на биржу; работает и при выключенном live. Для Финама возвращает `{ ok: false, modifySupported: false, issues: [{ code: "Unsupported", ... }] }`.
- `POST /api/orders/modify` — требует `accountKey`, `orderId`, `ticker`, `side`, `qtyLots`, `price`, проверяет привязку `previewAccountKey`/`previewBrokerId`/`previewMode`, live-замок (`LiveDisabled` при выключенном live), гонки состояния (`AlreadyFilled` / `Rejected`) и частичное исполнение (`qtyLots < filledQtyLots`). Возвращает `{ ok: true, dryRun: false, orderId, previousOrderId, accountKey, brokerId, status, lotsRequested, lotsExecuted }`. Для Финама возвращает HTTP 501 `Unsupported`.


## Подключение `ccxt` (P6-1, read-only)

- `POST /api/connections` принимает `brokerId: "ccxt"`, `mode: "sandbox"`, необязательный `clientId` (биржа ccxt: `binance`, `bybit`, `okx`, `kraken`, по умолчанию `binance`; `MOEX`/`SPBX` запрещены) и необязательный `endpoint` (URL локального моста, по умолчанию `http://127.0.0.1:3931`). Токен не требуется.
- `GET /api/accounts` возвращает счёт `<connectionId>:ccxt:<VENUE>` с флагом `sandboxTrading`; `liveTrading` включается отдельно для подключения (P6-2b). Если у биржи нет тестовой сети, `readOnly: true`.
- При передаче `accountKey=<connectionId>:ccxt:<VENUE>` маршруты `/api/instruments/search`, `/api/instrument`, `/api/orderbook`, `/api/candles` и `/api/quote` обслуживаются адаптером `desk-adapter-ccxt` через локальный мост `node scripts/ccxt-bridge.mjs` (использует публичные unauthenticated методы `ccxt` (MIT), установленного пользователем отдельно).
- Канонический ключ криптопары — `tv:BTC/USDT@BINANCE`; с `MOEX` он не склеивается (`venue=MOEX` возвращает `NotFound`).
- Поиск `/api/instruments/search` ранжирует выдачу моста: сначала точный символ, затем пары, у которых базовый актив равен запросу (`BTC` → `BTC/USDT`, `BTC/USD`, `BTC/USDC`, затем другие котируемые активы), затем остальные совпадения; обрезка по `limit` выполняется после ранжирования. Поэтому `BTC` с `limit=20` на Kraken возвращает `BTC/USDT`.
- Карточка `/api/instrument` берёт рынок по точному символу через `GET /v1/exchanges/<биржа>/market?symbol=...` моста и не зависит от порядка и лимита поиска.
- Площадка инструмента всегда берётся из подключения ccxt; строка моста с чужим `venue` (например `MOEX`) отбрасывается.
- `GET /api/quote?ticker=BTC/USDT&venue=BINANCE&accountKey=<connectionId>:ccxt:<VENUE>` — одиночный (unary) запрос BBO через `get_quote` ccxt. Без `accountKey` подключения ccxt возвращает `InvalidArgument`: котировки T-Invest по-прежнему идут потоком `/api/hub/stream`.
- Когда активен счёт ccxt, UI раз в 3 с опрашивает `/api/quote` для строк вочлиста на этой бирже и выбранных инструментов (не больше 20 за цикл, циклы не перекрываются) и подмешивает bid/ask в ту же карту котировок, которую читают `W-watch` и BBO графика. Опрос останавливается при смене активного счёта или закрытии окна.
- `/api/portfolio`, `/api/orders` и `/api/orders/modify/preview` возвращают `AdapterUnavailable`, а `/api/place`, `/api/cancel`, `/api/orders/modify` и `set_live(true)` — `LiveDisabled`. Запросы изменения заявки для счёта ccxt не уходят в T-Invest.
- **P6-2, dry-run лимитной крипто-заявки.** `POST /api/preview` с `accountKey` счёта ccxt больше не возвращает `AdapterUnavailable`. Тело: `ticker` (например `BTC/USDT`), необязательный `venue`, `side` (`buy`/`sell`), `price` (десятичная строка) и дробное количество в `qty` (строка или число; допускается и `qtyLots` как десятичная строка). `orderType` может быть только `limit`; `market` возвращает `Unsupported` с русским сообщением.
- Ответ dry-run: `ok`, `dryRun: true`, `orderType: "limit"`, `ticker`, `venue`, `canonicalKey`, `qty` и `qtyRounded` (количество, округлённое вниз до шага количества), `price` и `priceRounded` (цена, округлённая вниз для покупки и вверх для продажи до шага цены), `rounded`, `notional`, `estimatedFee`, `feeRate`, `feeRole` (`maker`, если ставка maker известна, иначе `taker`), `feeCurrency`, `amountStep`, `priceStep`, `minAmount`, `minCost`, `checks[]` (`code`, `ok`, `message`) и `issues[]` (непройденные проверки), `placementNote`, `liveTrading: false`. Проверки: формат количества и цены, активность рынка, шаг количества и цены, минимальное и максимальное количество, минимальная и максимальная цена, минимальная и максимальная сумма. Правила берутся из `market.rules` ответа моста `GET /v1/exchanges/<биржа>/market?symbol=...`.
- Неуспешная проверка не является ошибкой HTTP: ответ `200` с `ok: false` и русскими сообщениями в `issues`. Неизвестная пара — `NotFound`.
- **P6-2b, лимитные крипто-заявки только в тестовой сети (ccxt sandbox).**
  - Выставление (`POST /api/place`), снятие (`POST /api/cancel`) и список открытых заявок (`GET /api/orders`) работают для счетов `ccxt` (`mode: "sandbox"`) через POST-маршруты локального моста `/v1/exchanges/<биржа>/testnet/orders`, `/cancel`, `/list`, `/status`.
  - Мост всегда включает `exchange.setSandboxMode(true)` без флага отключения; биржа без sandbox URL отклоняется с `Unsupported` (HTTP 501). Подключение `ccxt` с `mode: "live"` (mainnet) запрещено (`PermissionDenied`).
  - `POST /api/place` и `POST /api/cancel` защищены стандартным per-connection live opt-in (`POST /api/connections/live`, по умолчанию выключен → `LiveDisabled`). Перед выставлением всегда выполняется dry-run P6-2 и на биржу уходят округлённые `qtyRounded` и `priceRounded`. Дробное количество передаётся в `qty` (или `qtyLots`). Рыночные заявки возвращают `Unsupported`, изменение заявок (`modify`) не поддерживается.
  - Ключи API тестовой сети задаются только переменными окружения процесса моста (`CCXT_TESTNET_<EXCHANGE>_API_KEY`, `CCXT_TESTNET_<EXCHANGE>_SECRET`, опционально `_PASSWORD`), не принимаются по HTTP, не логируются и маскируются как `[REDACTED]` в любых ошибках.
  - Защита моста (`127.0.0.1` only): проверка loopback `Host` (защита от DNS-rebinding), запрет браузерных `Origin`/`Referer` на POST (CSRF), обязательный заголовок `X-TradingDesk-Bridge: 1` и опциональный общий локальный секрет `CCXT_BRIDGE_TOKEN` (`X-TradingDesk-Bridge-Token`).

### Поддержка тестовой сети у биржи ccxt

`GET /v1/exchanges/<биржа>/capabilities` локального моста возвращает `{ "exchange": "kraken", "venue": "KRAKEN", "sandboxTrading": false }`. Мост не использует ключи и не обращается к бирже для этой проверки. Тот же флаг `sandboxTrading` (true/false) есть в ответах `/v1/exchanges/<биржа>/markets` и `/market` (а также внутри `market`), в счетах ccxt `GET /api/accounts` и в ответе dry-run `POST /api/preview`. Флаг не зависит от наличия ключей. Если мост недоступен или это старая версия моста, backend возвращает `sandboxTrading: null`, а список счетов остаётся доступным.

В ccxt 4.6.0 `sandboxTrading: true` у `binance`, `bybit` и `okx`, `false` у `kraken` (полный список — в README). При `false` в `W-ticket` и `W-connections` показывается «Тестовая сеть у этой биржи недоступна — только рыночные данные и dry-run», кнопка выставления неактивна, dry-run работает; backend отклоняет выставление с `Unsupported` (при выключенном live opt-in по-прежнему `LiveDisabled`).

## Бэктест стратегий (P6-3, read-only)

- `GET /api/backtest/strategies` — каталог встроенных стратегий (`sma_cross`, `rsi_reversion`, `buy_and_hold`, `limit_grid`, `robot_ipc`) и их параметров.
- `POST /api/backtest/run` — запускает детерминированный бэктест на фоновом потоке (`spawn_blocking`). Поддерживает источники `source: "adapter"` (свечи любого подключённого адаптера), `"csv"` (OHLCV CSV до 8 МиБ) и `"bars"`. При `sync: true` возвращает готовый результат сразу; иначе возвращает `{ jobId, status: "running", totalBars }`. Никогда не выставляет реальных заявок.
- `GET /api/backtest/status?jobId=<id>` — прогресс (`progressPct`, `barsProcessed`, `totalBars`) или итоговый результат (`metrics`, `equityCurve`, `trades`, `exports.tradesCsv`, `exports.equityCsv`, `disclaimer`).
- `POST /api/backtest/cancel` — кооперативно отменяет запущенный расчёт по `{ jobId }`.
