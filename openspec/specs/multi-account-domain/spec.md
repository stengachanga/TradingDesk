# multi-account-domain Specification

## Purpose

Доменный фундамент мультиаккаунта и мультиброкера (V2-1): подключения, ключи счетов, двухуровневая идентичность инструмента, граница адаптера брокера, поаккаунтный предохранитель live и OMS по `AccountKey`. Внешние контракты HTTP и MCP MVP этот фундамент не меняет.

## Requirements

### Requirement: Account key identifies connection, broker and account

Система SHALL идентифицировать счёт ключом `AccountKey` (`connectionId`, `brokerId`, `accountId`). JSON-форма SHALL быть объектом, каноническая строка — `connectionId:brokerId:accountId`. `connectionId` и `brokerId` SHALL состоять из 1–128 символов `[A-Za-z0-9._-]`; `accountId` SHALL состоять из 1–128 символов `[A-Za-z0-9._:-]`, то есть MAY содержать `:` (идентификаторы счетов Финама вида `TRQD05:123456`). Профили подключений и сводки счетов SHALL NOT содержать токенов.

#### Scenario: Canonical string round trip

- **WHEN** ключ `conn-1` / `tinvest` / `2000123` сериализуется в строку и разбирается обратно
- **THEN** строка равна `conn-1:tinvest:2000123`, а результат равен исходному ключу

#### Scenario: Colon inside accountId

- **WHEN** разбирается строка `finam-live:finam:TRQD05:123456`
- **THEN** каноническая строка разобрана по первым двум двоеточиям, `connectionId` равен `finam-live`, `brokerId` равен `finam`, `accountId` равен `TRQD05:123456`, а обратная сериализация даёт ту же строку

#### Scenario: Malformed key is rejected

- **WHEN** строка не содержит `brokerId`, содержит неизвестный `brokerId`, пустую часть или символ вне разрешённого набора
- **THEN** разбор возвращает `InvalidArgument`

### Requirement: Canonical instrument key is separate from broker instrument reference

`CanonicalInstrumentKey` SHALL быть `isin` + MIC/venue, а без валидного ISIN — `ticker` + `venue`. `BrokerInstrumentRef` SHALL хранить идентификаторы и торговые правила инструмента у конкретного брокера. Лот и шаг цены SHALL NOT переноситься между брокерами. Публичный ключ торговых вызовов SHALL оставаться `ticker` + `venue`.

#### Scenario: ISIN preferred, ticker fallback

- **WHEN** инструмент SBER на MOEX имеет ISIN `RU0009029540`
- **THEN** канонический ключ равен `isin:RU0009029540@MOEX`
- **WHEN** у инструмента нет валидного ISIN
- **THEN** канонический ключ равен `tv:SBER@MOEX`

### Requirement: Broker adapter boundary is object-safe

Система SHALL определять object-safe трейты `MarketDataProvider`, `AccountProvider`, `TradingProvider`, `OperationsProvider` и `BrokerAdapter` с `AdapterCapabilities`. Методы по счёту SHALL принимать явный `AccountKey`. `adapter-tinvest` SHALL реализовывать `BrokerAdapter` и SHALL отклонять чужой `AccountKey` ошибкой `AccountMismatch`.

#### Scenario: Foreign account key

- **WHEN** адаптер подключения `tinvest-2` получает `AccountKey` подключения `tinvest-sandbox-default` или брокера `finam`
- **THEN** вызов возвращает `AccountMismatch` до обращения к сети

### Requirement: Live opt-in is per connection and per account

`AccountSafetyGuard` SHALL хранить режим (`sandbox` | `live`) и opt-in live отдельно для каждого подключения и счёта. Каждое новое подключение и каждый новый счёт SHALL начинаться с opt-in `false`. `require_live_allowed` SHALL возвращать `InvalidArgument`, если `accountKey` отсутствует, и SHALL NOT выбирать первый счёт. Opt-in одного счёта SHALL NOT разрешать place/cancel на другом счёте.

#### Scenario: Missing account key

- **WHEN** торговая проверка вызвана без `accountKey`
- **THEN** результат — `InvalidArgument`

#### Scenario: Opt-in of one account

- **WHEN** opt-in включён для счёта A подключения по умолчанию
- **THEN** place/cancel разрешены на счёте A и запрещены `LiveDisabled` на счёте B того же подключения

### Requirement: Legacy sandbox live flag is limited to the default T-Invest sandbox connection

`TINVEST_SANDBOX_LIVE=1` SHALL оставаться совместимым opt-in только для sandbox-счетов единственного подключения T-Invest по умолчанию и SHALL NOT распространяться на другие подключения, других брокеров и режим `live`.

#### Scenario: Legacy flag with several connections

- **WHEN** `TINVEST_SANDBOX_LIVE=1` применён при наличии второго подключения T-Invest, подключения Finam и боевого подключения
- **THEN** разрешены только sandbox-счета подключения по умолчанию

### Requirement: Preview is bound to account, broker and mode

Preview SHALL фиксировать `accountKey`, `brokerId` и режим. Place SHALL сверять их с preview, и любое расхождение SHALL отклоняться ошибкой `AccountMismatch`.

#### Scenario: Account switched after preview

- **WHEN** preview сделан для счёта A, а place запрошен для счёта B
- **THEN** проверка возвращает `AccountMismatch`

### Requirement: OMS store scopes orders by account key

`OmsStore` SHALL хранить заявки по паре (`AccountKey`, `order_id`). Сверка снимка одного `AccountKey` SHALL NOT вставлять, обновлять или удалять заявки другого `AccountKey`, включая тот же `accountId` на другом подключении или у другого брокера. Прежнее поведение однопользовательских методов OMS SHALL сохраняться.

#### Scenario: Same order id on two connections

- **WHEN** заявка `ord-1` есть на счетах двух подключений с одинаковым `accountId`
- **THEN** отметка pending cancel или пустой снимок одного счёта не меняет заявку другого
