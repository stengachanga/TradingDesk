# Finam adapter

## Purpose

Второй брокер (V2-5): адаптер Finam Trade API и мультиброкерная маршрутизация по `accountKey`.

## Requirements

### Requirement: Finam connections are configured without exposing secrets

`POST /api/connections` SHALL принимать `brokerId: "finam"` с `mode`, `label`, `token` и необязательными `clientId` и `endpoint`. Секретный токен SHALL храниться только в `SecretStore` и SHALL NOT попадать в `connections.json`, ответы HTTP/MCP и логи.

#### Scenario: Add a Finam connection

- **WHEN** клиент отправляет `POST /api/connections` с `brokerId: "finam"` и токеном
- **THEN** подключение создаётся с `liveEnabled: false`, ответ содержит `tokenConfigured: true` и не содержит токен

### Requirement: Finam instrument identity is cross-broker

Адаптер SHALL отображать символ Финама `ticker@mic` в `CanonicalInstrumentKey` по ISIN и публичной площадке (MIC `MISX` соответствует `MOEX`) и SHALL хранить символ, лот, шаг цены и валюту Финама в `BrokerInstrumentRef`.

#### Scenario: Same share at two brokers

- **WHEN** SBER получен от T-Invest (`MOEX`) и от Финама (`SBER@MISX`) с ISIN `RU0009029540`
- **THEN** оба инструмента имеют канонический ключ `isin:RU0009029540@MOEX`, а лот и шаг цены берутся у своего брокера

### Requirement: C1 applies to Finam trading

`place` и `cancel` на счёте Финама SHALL требовать `accountKey` в HTTP и MCP. Live SHALL быть выключен по умолчанию на каждом подключении Финама. Несовпадение preview binding SHALL давать `AccountMismatch`.

#### Scenario: Place without accountKey

- **WHEN** `POST /api/place` отправлен без `accountKey`
- **THEN** ответ — `InvalidArgument`, заявка Финаму не отправляется

### Requirement: Finam live is limited to a confirmed demo account

API Финама не различает демо-счёт и реальный. Включение live на подключении Финама SHALL требовать `demoAccountId` и SHALL разрешать `place` и `cancel` только на этом счёте. Без `demoAccountId` ответ SHALL быть `InvalidArgument`, live остаётся выключенным. Сохранённый live без подтверждённого счёта SHALL загружаться выключенным.

#### Scenario: Token also covers another account

- **WHEN** live включён с `demoAccountId: "A12345"`, а `place` отправлен на счёт `A777` того же подключения
- **THEN** ответ — `LiveDisabled`, заявка Финаму не отправляется

### Requirement: Finam failure is isolated

Ошибка подключения Финама SHALL попадать в `errors` списка счетов, сводного портфеля и сводного блоттера и SHALL NOT скрывать данные других подключений. Circuit breaker подключения SHALL открываться после серии транспортных ошибок.

#### Scenario: Finam endpoint unreachable

- **WHEN** endpoint подключения Финама недоступен
- **THEN** `GET /api/accounts` возвращает ошибку этого подключения в `errors`, а остальные подключения обрабатываются
