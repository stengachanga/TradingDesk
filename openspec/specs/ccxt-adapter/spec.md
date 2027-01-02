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

### Requirement: Testnet-only limit order placement and cancellation for ccxt accounts

В срезе P6-2b выставление, снятие и список открытых заявок для счёта `ccxt` SHALL работать исключительно в тестовой сети биржи (`exchange.setSandboxMode(true)`) и SHALL быть защищены тем же per-connection live opt-in, что и остальные брокеры. Выставление и снятие на mainnet SHALL быть невозможны: код моста SHALL NOT иметь флага отключения sandbox, а биржи без sandbox URL SHALL отклоняться с `Unsupported` (HTTP 501). Перед выставлением SHALL выполняться dry-run проверка P6-2, и на мост SHALL отправляться округлённые количество и цена. Рыночные заявки SHALL возвращать `Unsupported`, изменение заявок (`modify`) SHALL оставаться неподдерживаемым.

#### Scenario: Testnet limit place, list and cancel with live opt-in

- **WHEN** у подключения `ccxt` (sandbox) включён live opt-in и клиент отправляет лимитную заявку с дробным количеством
- **THEN** адаптер выполняет dry-run округление, выставляет заявку через `POST /v1/exchanges/<биржа>/testnet/orders`, заявка появляется в `list_orders` и снимается через `cancel`

#### Scenario: Live opt-in is off for ccxt account

- **WHEN** live opt-in подключения `ccxt` выключен и клиент вызывает `place` или `cancel`
- **THEN** возвращается `LiveDisabled` без обращения к бирже

#### Scenario: Exchange without sandbox URL

- **WHEN** клиент пытается выставить заявку на бирже ccxt без объявленного sandbox URL
- **THEN** мост отклоняет запрос с HTTP 501 (`Unsupported`), не обращаясь к mainnet

### Requirement: Bridge testnet credentials and CSRF protection

Мост `scripts/ccxt-bridge.mjs` SHALL слушать только `127.0.0.1`, SHALL отклонять не-loopback заголовок `Host` (HTTP 403), и на POST-запросах SHALL отклонять браузерные `Origin`/`Referer`, требовать заголовок `X-TradingDesk-Bridge: 1` и при заданном `CCXT_BRIDGE_TOKEN` проверять `X-TradingDesk-Bridge-Token`. Ключи API тестовой сети SHALL читаться только из переменных окружения процесса моста (`CCXT_TESTNET_<EXCHANGE>_API_KEY`, `_SECRET`, опционально `_PASSWORD`), SHALL NOT приниматься по HTTP, SHALL NOT логироваться или возвращаться и SHALL маскироваться как `[REDACTED]` в любых текстах ошибок.

#### Scenario: Cross-origin POST or secret in error

- **WHEN** POST приходит с заголовком `Origin` или без `X-TradingDesk-Bridge: 1`, либо внутренняя ошибка содержит значение ключа из env
- **THEN** мост возвращает HTTP 403 в первом случае и заменяет секрет на `[REDACTED]` во втором

### Requirement: W-ticket, W-connections and Blotter testnet indicators

Для счёта `ccxt` интерфейс `W-connections`, `W-ticket` и блоттер SHALL явно показывать бейдж «ТЕСТОВАЯ СЕТЬ». В `W-ticket` при выключенном live opt-in кнопка выставления SHALL оставаться недоступной; при включённом live opt-in и пройденном dry-run кнопка SHALL выставлять лимитную заявку в тестовую сеть биржи, а заявка SHALL отображаться в блоттере с дробным количеством и кнопкой снятия.

#### Scenario: Testnet badge and dry-run before place

- **WHEN** активен счёт `ccxt` в `W-ticket`
- **THEN** отображается бейдж «ТЕСТОВАЯ СЕТЬ», кнопка «Проверить (dry-run)» показывает округление и проверки, а выставление доступно только после успешного dry-run при включённом live opt-in

### Requirement: Sandbox trading capability is shown before placing an order

Мост SHALL сообщать `sandboxTrading` (true/false) через `GET /v1/exchanges/<биржа>/capabilities`, а также в ответах markets и market, без использования ключей и без сетевых запросов для определения этой возможности. Backend SHALL передавать этот флаг в счёт ccxt и в ответ dry-run; если флаг определить нельзя, SHALL возвращаться `null` без удаления счёта. При `sandboxTrading: false` интерфейс `W-ticket` и `W-connections` SHALL сразу показывать «Тестовая сеть у этой биржи недоступна — только рыночные данные и dry-run», кнопка выставления SHALL быть неактивна, а рыночные данные и dry-run SHALL продолжать работать.

#### Scenario: Kraken account without a sandbox

- **WHEN** пользователь открывает подключение Kraken, у которого в установленной версии ccxt нет sandbox URL
- **THEN** счёт возвращает `sandboxTrading: false`, тикет и подключения сразу показывают уведомление, выставление отключено, а dry-run остаётся доступным
