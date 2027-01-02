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

### Requirement: ccxt search ranks matches before applying the limit

Мост `scripts/ccxt-bridge.mjs` SHALL собирать все совпадения поиска, ранжировать их (точный символ, затем пары с базовым активом, равным запросу, с приоритетом котируемых активов USDT, USD, USDC, затем остальные совпадения) и только после этого обрезать выдачу по `limit`. `get_instrument` SHALL получать рынок по точному символу через `GET /v1/exchanges/<биржа>/market?symbol=...` и SHALL NOT зависеть от порядка или лимита поиска.

#### Scenario: BTC on a Kraken-like market list with limit 20

- **WHEN** выполняется поиск `BTC` с `limit=20`, а пары `BTC/USDT` и `BTC/USD` стоят в списке рынков после более чем 20 пар, котируемых в BTC
- **THEN** выдача начинается с `BTC/USDT`, `BTC/USD`, `BTC/USDC`

#### Scenario: Instrument card does not depend on search order

- **WHEN** запрашивается карточка `BTC/USDT` на подключении ccxt
- **THEN** адаптер запрашивает рынок по точному символу и возвращает `BTC/USDT`, даже если поиск с лимитом не вернул бы эту пару

### Requirement: Instrument venue comes from the ccxt connection

Адаптер `desk-adapter-ccxt` SHALL брать `venue` инструмента из подключения и SHALL отбрасывать строки моста, у которых указан другой `venue` (включая `MOEX`).

#### Scenario: Bridge row claims MOEX

- **WHEN** мост возвращает рынок с `venue: "MOEX"` для подключения `binance`
- **THEN** строка не попадает в результаты поиска, а карточка такого символа возвращает `NotFound`

### Requirement: Order modification on a ccxt account is refused honestly

Для счёта `ccxt` `preview_modify` SHALL возвращать `AdapterUnavailable`, а `modify` SHALL возвращать `LiveDisabled`; оба вызова SHALL NOT обращаться к T-Invest.

#### Scenario: preview_modify for a ccxt account

- **WHEN** клиент вызывает предпросмотр изменения заявки с `accountKey` `<connectionId>:ccxt:<VENUE>`
- **THEN** ответ содержит `AdapterUnavailable` с `brokerId: "ccxt"`

### Requirement: Watchlist and chart BBO show ccxt quotes when a ccxt account is active

Когда активен счёт `ccxt`, UI SHALL периодически (интервал 2–5 с) запрашивать `GET /api/quote` с `accountKey` этого счёта для строк вочлиста на его бирже и выбранных инструментов (не более 20 за цикл, без перекрытия циклов), SHALL объединять полученные bid/ask с общей картой котировок `W-watch` и BBO графика и SHALL останавливать опрос, когда активный счёт больше не ccxt или окно закрыто. `GET /api/quote` без `accountKey` подключения `ccxt` SHALL возвращать `InvalidArgument`.

#### Scenario: BTC/USDT in the watchlist with an active ccxt account

- **WHEN** активен счёт `ccxt-bin:ccxt:BINANCE` и в вочлист добавлена пара `BTC/USDT · BINANCE`
- **THEN** строка вочлиста и BBO графика показывают bid/ask, полученные через `get_quote` ccxt

### Requirement: Crypto limit-order dry-run for ccxt accounts

Для счёта `ccxt` `preview_order` (`POST /api/preview` и MCP `preview_order`) SHALL выполнять dry-run лимитной заявки и SHALL NOT отправлять заявку на биржу. Количество MAY быть дробным (`qty` или `qtyLots`). Адаптер SHALL проверять количество и цену по правилам рынка ccxt: шаг количества, шаг цены, минимальное и максимальное количество, минимальную и максимальную цену, минимальную и максимальную сумму, активность рынка. Количество SHALL округляться вниз до шага количества; цена покупки SHALL округляться вниз, цена продажи — вверх до шага цены. Ответ SHALL содержать округлённые значения, сумму, оценку комиссии по ставке maker (или taker, если maker неизвестна) и список проверок с русскими сообщениями. Рыночная заявка для счёта `ccxt` SHALL возвращать `Unsupported`.

#### Scenario: Fractional limit dry-run

- **WHEN** для счёта `ccxt-bin:ccxt:BINANCE` вызывается preview с `qty: "0.00155"` и `price: "10000.005"` по рынку с шагом количества `0.0001` и шагом цены `0.01`
- **THEN** ответ содержит `dryRun: true`, `qtyRounded: "0.0015"`, `priceRounded: "10000"`, сумму и оценку комиссии, и заявка никуда не отправляется

#### Scenario: Market order on a ccxt account

- **WHEN** preview или place для счёта ccxt указывает `orderType: "market"`
- **THEN** возвращается `Unsupported` с сообщением, что доступны только лимитные заявки

### Requirement: Crypto order placement stays disabled in P6-2

В срезе P6-2 выставление и снятие заявок для счёта `ccxt` SHALL возвращать `LiveDisabled`, включая testnet и mainnet. Мост `scripts/ccxt-bridge.mjs` SHALL принимать только GET и SHALL слушать только `127.0.0.1`. Ключи API бирж SHALL NOT использоваться.

#### Scenario: Place on a ccxt account

- **WHEN** клиент вызывает place или cancel с `accountKey` счёта ccxt
- **THEN** возвращается `LiveDisabled` с пояснением, что доступен только dry-run лимитной заявки

### Requirement: W-ticket crypto mode

Когда активен счёт `ccxt`, `W-ticket` SHALL показывать пару и площадку, поле «Количество» с дробным вводом и кнопку «Проверить (dry-run)», SHALL показывать результат dry-run (округление, сумма, оценка комиссии, проверки) и SHALL оставлять кнопку выставления недоступной.

#### Scenario: Dry-run button on a ccxt account

- **WHEN** активен счёт ccxt и пользователь нажимает «Проверить (dry-run)»
- **THEN** тикет показывает результат проверки, а заявка не выставляется
