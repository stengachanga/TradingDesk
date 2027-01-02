# TradingDesk — MCP v1 сервер (`desk-mcp`)

**Версия:** 1.0.0 (MVP M11)  
**Транспорт:** stdio (JSON-RPC 2.0, MCP protocol `2024-11-05`)  
**Крейт / бинарник:** `crates/mcp` (`desk-mcp`)  
**Спецификация контракта:** [docs/spec-ru.md](spec-ru.md) (§5.4, §6, §16)

---

## 1. Архитектура и модель безопасности

`desk-mcp` поднимает локальный MCP-сервер поверх `stdin`/`stdout` (строковый JSON-RPC 2.0). Вся диагностика пишется строго в `stderr`, поэтому `stdout` остаётся чистым протокольным каналом.

Сервер использует те же доменные типы и адаптер, что UI и `quote_feed` (`desk-core`, `desk-engine`, `desk-adapter-tinvest`). Агент не получает «особой» семантики заявок:

- **Идентичность инструмента:** `ticker` + `venue` (`TQBR` → `MOEX`), не FIGI и не числовой ID брокера.
- **Деньги и цены:** десятичные строки (`"273.97"`), не IEEE-754 float.
- **Только песочница:** боевой хост T-Invest закрыт на уровне адаптера.
- **Dry-run по умолчанию:** `place_order`, `modify_order` и `cancel_order` по умолчанию работают с `dryRun: true` и не трогают книгу заявок.
- **Двойной замок для sandbox-live:** реальная заявка или отмена в песочнице проходит только когда одновременно передано `dryRun: false` **и** процесс запущен с `TINVEST_SANDBOX_LIVE=1`. Иначе возвращается MCP-ошибка `isError: true` с кодом `LiveDisabled`.
- **Единый конверт ошибок (§5.4 и §6):** при любой ошибке tool возвращает MCP `isError: true` и JSON `ApiError` (`{ isError: true, code, message, retryable, details? }`) без токенов и стектрейсов.

---

## 2. Переменные окружения и запуск

Сервер читает настройки из окружения процесса или локального gitignored-файла `.env` в корне репозитория:

| Переменная | Обязательность | Назначение |
| --- | --- | --- |
| `TINVEST_SANDBOX_TOKEN` | Для вызовов брокера | Токен **песочницы** T-Invest. Никогда не логируется и не возвращается в ответах. |
| `TINVEST_SANDBOX_LIVE` | Опционально (по умолчанию выкл.) | Установите `1`, только если хотите разрешить `place_order`/`modify_order`/`cancel_order` с `dryRun: false` в песочнице. |

Сборка и запуск вручную:

```bash
cargo build --release -p desk-mcp
./target/release/desk-mcp
```

Быстрая проверка протокола через pipe (без токена):

```bash
printf '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"get_status","arguments":{}}}
' | cargo run --quiet -p desk-mcp
```

---

## 3. Подключение в MCP-клиентах

### Claude Desktop (`claude_desktop_config.json`)

```json
{
  "mcpServers": {
    "tradingdesk": {
      "command": "/path/to/TradingDesk/target/release/desk-mcp",
      "args": [],
      "env": {
        "TINVEST_SANDBOX_TOKEN": "your-sandbox-token",
        "TINVEST_SANDBOX_LIVE": ""
      }
    }
  }
}
```

### Cursor (`.cursor/mcp.json`)

```json
{
  "mcpServers": {
    "tradingdesk": {
      "command": "cargo",
      "args": ["run", "--quiet", "-p", "desk-mcp"],
      "cwd": "/path/to/TradingDesk",
      "env": {
        "TINVEST_SANDBOX_LIVE": ""
      }
    }
  }
}
```

---

## 4. Каталог MCP tools (§16.1)

Поддерживаются методы JSON-RPC 2.0: `initialize`, `notifications/initialized`, `ping`, `tools/list`, `tools/call`.

| Tool | Режим | Входные аргументы | Назначение |
| --- | --- | --- | --- |
| `get_status` | read | `{}` | Статус терминала: `liveTrading`, `brokerEnv`, `engine`, `product`, `connected`, `tokenConfigured`, `adapterNotice`. |
| `get_accounts` | read | `{}` | Список счетов песочницы `{ items: Account[] }`. |
| `find_instruments` | read | `{ query?, ticker?, isin?, venue?, kind?, limit? }` | Поиск бумаг. Пустой результат → `{ items: [] }`. Невалидный ISIN → `InvalidFilter`. |
| `get_instrument` | read | `{ ticker, venue? }` | Полная карточка инструмента (lot, priceStep, currency, ISIN, tradingStatus, вторичный FIGI, `firstCandleAt`). |
| `get_quote` | read | `{ ticker, venue? }` | Котировка BBO (`last`, `bid`, `ask`, `bidQty`, `askQty`). **Не стакан** (без массивов `bids`/`asks`). |
| `get_orderbook` | read | `{ ticker, venue?, depth? }` | Лестница стакана (`bids`/`asks`), глубина ограничена `1..=50`. |
| `get_candles` | read | `{ ticker, interval? }` | Исторические свечи OHLCV (`1m`, `5m`, `1h`, `D`, `1d`). |
| `get_balances` | read | `{ accountId? }` | Денежные балансы (`available`, `blocked`, `total`) по валютам. |
| `get_positions` | read | `{ accountId? }` | Открытые позиции счёта песочницы. |
| `get_portfolio` | read | `{ accountId? }` | Сводка портфеля: оценка, доходность, деньги и позиции. |
| `get_orders` | read | `{ accountId?, status?, ticker? }` | Снимок заявок блоттера с фильтрами по счёту, статусу и тикеру. |
| `preview_order` | read | `{ ticker, side?, type?, qtyLots?, qty?, venue?, accountKey?, price }` | Локальная проверка лимитной заявки (лот, шаг цены, сумма) без отправки брокеру. Для счёта ccxt — dry-run дробной лимитной заявки по правилам рынка (P6-2). |
| `place_order` | dry-run / opt-in live | `{ ticker, side?, type?, qtyLots, price, dryRun? }` | По умолчанию `dryRun: true` (preview). При `dryRun: false` требует `TINVEST_SANDBOX_LIVE=1`. |
| `cancel_order` | dry-run / opt-in live | `{ orderId, dryRun? }` | По умолчанию `dryRun: true`. При `dryRun: false` требует `TINVEST_SANDBOX_LIVE=1`. |

---

## 5. Примеры вызовов и ошибок

### Успешный `get_quote` (BBO, без стакана)

Запрос:

```json
{ "name": "get_quote", "arguments": { "ticker": "SBER", "venue": "MOEX" } }
```

Ответ (`isError: false`, `content[0].text`):

```json
{
  "ticker": "SBER",
  "venue": "MOEX",
  "last": "273.97",
  "bid": "273.97",
  "ask": "273.98",
  "bidQty": "120",
  "askQty": "80",
  "tradingStatus": "unknown",
  "qtyUnit": "lot",
  "asOf": "2026-12-24T10:00:00Z"
}
```

### Отказ `place_order` при выключенном `liveTrading`

Запрос:

```json
{
  "name": "place_order",
  "arguments": { "ticker": "SBER", "side": "buy", "qtyLots": 1, "price": "270.00", "dryRun": false }
}
```

Ответ (`isError: true`, `content[0].text`):

```json
{
  "isError": true,
  "code": "LiveDisabled",
  "message": "live trading is off; retry with dryRun true or enable TINVEST_SANDBOX_LIVE=1",
  "details": { "dryRun": "false", "liveTrading": "false" },
  "retryable": false
}
```

### Некорректный фильтр ISIN в `find_instruments`

Ответ (`isError: true`):

```json
{
  "isError": true,
  "code": "InvalidFilter",
  "message": "isin is not a valid ISO 6166 value",
  "details": { "field": "isin" },
  "retryable": false
}
```


## 6. Мультиаккаунт и `accountKey` (V2-3)

`desk-mcp` использует общий бэкенд `desk-backend` и тот же SQLite-журнал, что и локальный HTTP feed, поэтому видит заявки, снятые из UI, в том числе после перезапуска.

- `get_accounts` возвращает счета всех подключений с `accountKey`, `connectionId`, `brokerId`, `mode`.
- `get_balances`, `get_positions`, `get_portfolio`, `get_orders`, `preview_order` принимают необязательный `accountKey`.
- `place_order` и `cancel_order` требуют `accountKey` даже при `dryRun: true`. Нет ключа → `InvalidArgument`. Live проверяется для подключения этого счёта.
- `place_order` с `dryRun: false` может передать `previewAccountKey`, `previewBrokerId`, `previewMode`; несовпадение с `accountKey` → `AccountMismatch`.
- Dry-run `place_order` возвращает preview с `accountKey`, `brokerId`, `mode`.

## 7. Второй брокер Финам (V2-5)

- `get_accounts` возвращает и счета подключений Финама (`brokerId: "finam"`).
- `get_balances`, `get_positions`, `get_portfolio`, `get_orders`, `preview_order`, `place_order` и `cancel_order` с `accountKey` вида `connectionId:finam:accountId` выполняются адаптером Финама. Preview считает лот, шаг цены и валюту по данным Финама и возвращает `brokerSymbol` и `canonicalKey`.
- `accountKey: "all"` в `get_portfolio` и `get_orders` возвращает сводку `{ scope: "all", items, errors }` по всем счетам всех брокеров (только чтение).
- C1 без изменений: `place_order` и `cancel_order` без `accountKey` → `InvalidArgument` даже при `dryRun: true`; live выключен по умолчанию на каждом подключении Финама; несовпадение preview binding → `AccountMismatch`.
- Токен Финама (`DESK_TOKEN_<CONNECTION_ID>` или `FINAM_API_TOKEN`) не возвращается инструментами.

## 8. Аналитика портфеля (V2-7)

Четыре инструмента только читают локальную историю SQLite через `desk-backend`; торговые действия и синхронизация ими не запускаются. Фильтры проверяются так же, как в HTTP API аналитики ([local-feed-api-ru.md](local-feed-api-ru.md) §8).

| Tool | Результат | Дополнительные аргументы |
| --- | --- | --- |
| `get_portfolio_analytics` | То же, что `GET /api/analytics/summary`: `scope`, `navStart`, `navEnd`, `absolutePnl`, `twrPct`, `mwrPct`, `drawdown`, `risk`, `pnl`, `allocation`, `fxComplete`, `missingFx` | — |
| `get_allocation` | То же, что `GET /api/analytics/allocation` | `topN` (1–100) |
| `get_equity_curve` | То же, что `GET /api/analytics/equity-curve`: `points`, `drawdown`, `twrPct`, `benchmark` | `benchmark` |
| `get_operations_summary` | `operationsCount`, `firstOperationDate`, `lastOperationDate`, `byKind`, `byCurrency`, `byAccount`, `sync`, `period`, `missingFx`, `readOnly: true` | — |
| `get_trade_journal` | `items` (с `source`, `executedAt`, `canonicalInstrument`, `fee`, `orderId`, `realizedPnl`), `summary` (`totalTrades`, `closedRoundTrips`, `realizedPnlByCurrency`, `totalFeesByCurrency`), `journalBackend` | — (read-only) |

Общие аргументы: `accountKey` (`connectionId:brokerId:accountId`, список через запятую или `all`), `accountKeys`, `from`, `to` (`YYYY-MM-DD`), `period` (`1m`, `3m`, `6m`, `ytd`, `1y`, `all`), `baseCurrency` (по умолчанию `RUB`). Без `accountKey` — все счета с локальной историей.

```json
{ "jsonrpc": "2.0", "id": 21, "method": "tools/call",
  "params": { "name": "get_portfolio_analytics", "arguments": { "accountKey": "all", "period": "1y", "baseCurrency": "RUB" } } }
```

```json
{ "jsonrpc": "2.0", "id": 22, "method": "tools/call",
  "params": { "name": "get_operations_summary", "arguments": { "accountKey": "tinvest-sandbox-default:tinvest:acc-a", "from": "2026-01-01", "to": "2026-12-31" } } }
```

Недоступная метрика возвращается как `{ "value": null, "reason": "insufficientData" }` (или другая причина), отсутствующий курс — в `missingFx` с `fxComplete: false`. Ошибки: неизвестный `period`, неверная дата, `from` позже `to`, неверный `baseCurrency`, нестроковый аргумент, неизвестное поле, `topN` вне `get_allocation`, `benchmark` вне `get_equity_curve` → `InvalidArgument`; неизвестный `accountKey` → `NotFound`.

## 9. Третий брокер Алор (V2-8)

`desk-mcp` использует тот же `desk-backend`, что и HTTP feed, поэтому подключения Алора (`brokerId: "alor"`) видны в `get_accounts`, `get_portfolio`, `get_orders` и инструментах аналитики. `accountKey` счёта Алора имеет вид `connectionId:alor:EXCHANGE.PORTFOLIO` (например `alor-dev:alor:MOEX.D12345`). `accountKey: "all"` объединяет T-Invest, Финам и Алор. Для `place_order` и `cancel_order` на счёте Алора действуют те же правила C1: `accountKey` обязателен (включая dry-run), live opt-in подключения выключен по умолчанию, preview другого счёта даёт `AccountMismatch`. Refresh-токен Алора не возвращается ни одним инструментом.

---

## Изменение выставленной заявки (`modify_order`)

Инструмент `modify_order` (20-й инструмент MCP) изменяет цену и/или общее количество лотов активной лимитной заявки.

- **Параметры:** `accountKey` (обязателен), `orderId` (обязателен), `ticker` (обязателен), `qtyLots` (обязателен, ≥ `filledQtyLots`), `price` (обязателен, десятичная строка), `side` (`"buy"` / `"sell"`, по умолчанию `"buy"`), `filledQtyLots` (опц., по умолчанию `0`), `venue` (опц.), `clientOrderId` (опц., идемпотентность), `dryRun` (по умолчанию `true`), а также необязательные `previewAccountKey`, `previewBrokerId`, `previewMode`.
- **Поведение при `dryRun: true`:** вызывает `preview_modify` по правилам брокера-исполнителя (лот, шаг цены, проверка `qtyLots >= filledQtyLots`, проверка поддержки брокером). Ничего не отправляет на биржу.
- **Поведение при `dryRun: false`:** требует включённый live-замок для указанного `accountKey`. При выключенном live возвращает `LiveDisabled`.
- **Поддержка по брокерам:**
  - **T-Invest:** нативный `SandboxService/ReplaceSandboxOrder` (и `OrdersService/ReplaceOrder` в proto).
  - **Алор:** нативный `PUT /commandapi/warptrans/TRADE/v2/client/orders/actions/limit/{orderId}` (сервер снимает старую заявку и создаёт новую).
  - **TRANSAQ:** нативная XML-команда `<command id="moveorder">` (`transactionid`, `price`, `moveflag`, `quantity`).
  - **Финам:** в Finam Trade API v1 (`OrdersService`) нет нативного метода изменения заявки — возвращается явная ошибка `Unsupported` (HTTP 501) без неатомарного cancel+replace.


## Крипторыночные данные через `ccxt` (P6-1)

- При передаче `accountKey` подключения `ccxt` (например `ccxt-bin:ccxt:BINANCE`) инструменты `find_instruments`, `get_instrument`, `get_quote`, `get_orderbook` и `get_candles` маршрутизируются в `desk-adapter-ccxt` через локальный read-only мост `scripts/ccxt-bridge.mjs`.
- Пара `BTC/USDT` имеет `venue = "BINANCE"` (или другой биржи ccxt) и канонический ключ `tv:BTC/USDT@BINANCE` без склейки с MOEX.
- `get_portfolio` и `modify_order` для счёта `ccxt` остаются недоступными (`AdapterUnavailable` / `LiveDisabled`).
- **P6-2:** `preview_order` для счёта `ccxt` выполняет dry-run лимитной заявки. Дробное количество передаётся в `qty` (или в `qtyLots` как десятичная строка/число), например `{ "accountKey": "ccxt-bin:ccxt:BINANCE", "ticker": "BTC/USDT", "venue": "BINANCE", "side": "buy", "qty": "0.0015", "price": "10000.00" }`. Рыночная заявка (`type: "market"`) возвращает `Unsupported`.
- **P6-2b (тестовая сеть ccxt sandbox):** `place_order` (с `dryRun: false`, дробным `qty` и включённым per-connection live opt-in), `cancel_order` (принимает опциональный `ticker`/`symbol`) и `get_orders` работают против тестовой сети биржи через локальный мост (`setSandboxMode(true)`). Mainnet невозможен; при выключенном live opt-in возвращается `LiveDisabled`.
- MCP `get_accounts` и `preview_order` возвращают для счёта ccxt флаг `sandboxTrading`. В ccxt 4.6.0 тестовые заявки доступны для `binance`, `bybit`, `okx`; у `kraken` флаг `false`: `preview_order` работает, а `place_order` при включённом live opt-in возвращает `Unsupported`. Полный список бирж — в README.
- Поиск ранжирует результаты (точный символ, затем пары с базовым активом из запроса: `BTC/USDT`, `BTC/USD`, `BTC/USDC`), `get_instrument` ищет рынок по точному символу, площадка инструмента берётся из подключения.

## Бэктест (`run_backtest`, P6-3, read-only)

- Инструмент `run_backtest` (`readOnlyHint: true`) запускает детерминированный исторический бэктест встроенной стратегии или робота фазы 4 на свечах подключённого адаптера (`source: "adapter"`), CSV (`source: "csv"`) или явного массива свечей (`source: "bars"`).
- Возвращает метрики (`totalReturnPct`, `maxDrawdownPct`, `winRatePct`, `profitFactor`, `sharpeRatio` с формулой, `tradesCount`, `exposurePct`), кривую капитала, список сделок, CSV-экспорт и предупреждение на русском языке. Реальные заявки никогда не выставляются.
