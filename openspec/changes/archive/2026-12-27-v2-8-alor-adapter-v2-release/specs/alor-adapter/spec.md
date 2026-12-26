# Alor adapter
## Purpose
Третий брокер (V2-8): адаптер Alor OpenAPI и работа трёх брокеров одновременно.
## ADDED Requirements

### Requirement: Alor connections are configured without exposing secrets

`POST /api/connections` SHALL принимать `brokerId: "alor"` с `mode` (`sandbox` — контур dev/test, `live` — боевой контур), `label`, `token` (refresh-токен) и необязательными `portfolio`, `endpoint` и `authEndpoint`. Refresh-токен SHALL храниться только в `SecretStore` (`DESK_TOKEN_<CONNECTION_ID>` или `ALOR_REFRESH_TOKEN`) и SHALL NOT попадать в `connections.json`, ответы HTTP/MCP и логи. Новое подключение SHALL создаваться с `liveEnabled: false`.

#### Scenario: Add an Alor connection

- **WHEN** клиент отправляет `POST /api/connections` с `brokerId: "alor"` и refresh-токеном
- **THEN** подключение создаётся с `liveEnabled: false`, ответ содержит `tokenConfigured: true` и не содержит токен

#### Scenario: Production contour does not enable trading

- **WHEN** подключение Алора создаётся с `mode: "live"`
- **THEN** подключение использует боевой контур, но `liveEnabled` и `liveTrading` равны `false` до явного opt-in

### Requirement: Refresh token is exchanged for a cached JWT

Адаптер SHALL обменивать refresh-токен на JWT через `POST {oauth}/refresh?token=...`, SHALL кэшировать JWT в памяти до `exp` с запасом и SHALL обновлять его один раз при ответе `401`. Refresh-токен и JWT SHALL маскироваться в `Debug` и `Display`.

#### Scenario: JWT is reused

- **WHEN** выполняются два запроса подряд с действующим JWT
- **THEN** сервер авторизации вызывается один раз

### Requirement: Alor accounts and instruments map to Desk identity

Портфель Алора на бирже SHALL отображаться в `accountId` вида `EXCHANGE.PORTFOLIO`, а `accountKey` SHALL иметь вид `connectionId:alor:EXCHANGE.PORTFOLIO`. Инструмент Алора SHALL отображаться в `CanonicalInstrumentKey` по ISIN и бирже, а `BrokerInstrumentRef` SHALL хранить символ `EXCHANGE:SYMBOL`, лот, шаг цены и валюту Алора.

#### Scenario: SBER at Alor shares the canonical key

- **WHEN** инструмент `MOEX:SBER` с ISIN `RU0009029540` разрешается на счёте Алора
- **THEN** канонический ключ равен `isin:RU0009029540@MOEX`

### Requirement: C1 guards apply to Alor trading

`place` и `cancel` на счёте Алора SHALL требовать `accountKey`, SHALL отклоняться с `LiveDisabled`, пока live opt-in подключения выключен, и SHALL отклоняться с `AccountMismatch`, если preview был сделан для другого счёта. Лимитные и рыночные заявки SHALL передавать ключ идемпотентности в `X-REQID` и `X-ALOR-REQHEADER`. Снятые заявки SHALL записываться в SQLite-журнал по `(accountKey, orderId)`.

#### Scenario: Place without accountKey

- **WHEN** `POST /api/place` отправлен без `accountKey`
- **THEN** ответ — ошибка `InvalidArgument`

### Requirement: Three brokers merge in all-accounts views

Режим «Все счета» SHALL объединять счета, портфели, заявки и снимки аналитики T-Invest, Финама и Алора; сбой одного подключения SHALL попадать в `errors` и SHALL NOT скрывать остальные.

#### Scenario: Alor outage

- **WHEN** подключение Алора недоступно
- **THEN** `GET /api/accounts` возвращает счета других брокеров и ошибку подключения Алора в `errors`
