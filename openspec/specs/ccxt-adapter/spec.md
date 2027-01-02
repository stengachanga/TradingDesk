# ccxt crypto adapter (P6-1)

## Purpose

Адаптер рыночных данных криптобирж через локальный HTTP-мост `ccxt` (P6-1, read-only): пары `BTC/USDT` на площадке биржи (`BINANCE`, `BYBIT`, `OKX`, `KRAKEN`) без склейки канонического ключа с MOEX/SPBX.

## Requirements

### Requirement: ccxt connections are configured as read-only market-data sources

`POST /api/connections` SHALL принимать `brokerId: "ccxt"` в режиме `sandbox` без токена, с необязательными `clientId` (биржа ccxt, по умолчанию `binance`; `MOEX`, `SPBX`, `TQBR` запрещены) и `endpoint` (loopback `http://` или `https://`). Включение `live` в P6-1 SHALL отклоняться с `LiveDisabled`.

#### Scenario: Add a ccxt Binance connection without token

- **WHEN** клиент отправляет `POST /api/connections` с `brokerId: "ccxt"` и `clientId: "binance"` без токена
- **THEN** подключение создаётся с `liveEnabled: false`, а `GET /api/accounts` возвращает счёт `<connectionId>:ccxt:BINANCE`

#### Scenario: MOEX is rejected as a ccxt exchange id

- **WHEN** клиент отправляет `POST /api/connections` с `brokerId: "ccxt"` и `clientId: "MOEX"`
- **THEN** запрос отклоняется с `InvalidArgument`

#### Scenario: Live opt-in stays blocked in P6-1

- **WHEN** клиент пытается включить `live` на подключении `ccxt`
- **THEN** запрос отклоняется с `LiveDisabled`

### Requirement: Crypto pair canonical key never merges with MOEX or other exchanges

Криптопара SHALL представляться как `ticker = "BTC/USDT"` и `venue = "<EXCHANGE>"` с классом `kind = "crypto"` и каноническим ключом `tv:BTC/USDT@<EXCHANGE>`. Запрос к адаптеру `ccxt` с чужой площадкой (включая `venue: "MOEX"`) SHALL отклоняться с `NotFound`.

#### Scenario: BTC/USDT on Binance is distinct from Bybit and MOEX

- **WHEN** запрашивается карточка `BTC/USDT` на подключении `binance`
- **THEN** канонический ключ равен `tv:BTC/USDT@BINANCE`, отличается от `tv:BTC/USDT@BYBIT` и `tv:BTC/USDT@MOEX`, а запрос с `venue: "MOEX"` возвращает `NotFound`

### Requirement: Read-only market data routes through ccxt adapter

При передаче `accountKey` подключения `ccxt` поиск, карточка, BBO-котировка, стакан и свечи в HTTP API и MCP SHALL обслуживаться `desk-adapter-ccxt`. При недоступном мосте адаптер SHALL возвращать `AdapterUnavailable`.

#### Scenario: Unreachable ccxt bridge

- **WHEN** локальный мост `scripts/ccxt-bridge.mjs` не запущен
- **THEN** запрос поиска или котировки через `accountKey` подключения `ccxt` возвращает `AdapterUnavailable`

### Requirement: Portfolio and trading calls stay disabled until P6-2

Для счёта `ccxt` вызовы `get_portfolio`, `list_orders` и `list_operations` SHALL возвращать `AdapterUnavailable`, а `place_limit_order` и `cancel_order` SHALL возвращать `LiveDisabled` после проверки `AccountMismatch` для чужого `accountKey`.

#### Scenario: Portfolio and orders are deferred to P6-2

- **WHEN** клиент вызывает `get_portfolio` или `list_orders` для счёта `ccxt`
- **THEN** ответ содержит ошибку `AdapterUnavailable`
