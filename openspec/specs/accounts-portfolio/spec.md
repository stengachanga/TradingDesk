# accounts-portfolio Specification

## Purpose

Счета песочницы, денежные балансы и позиции портфеля: read-only чтение через локальный feed и отображение во вкладке «Портфель».

## Requirements

### Requirement: Sandbox accounts are listed via read-only route

`GET /api/accounts` SHALL возвращать список счетов песочницы в виде `{ "items": [...] }` с полями `accountId`, `name`, `kind`, `brokerEnv`, `status` и `access`. Не-GET запросы SHALL отвечать 404.

#### Scenario: Accounts request succeeds

- **WHEN** клиент запрашивает `GET /api/accounts`
- **THEN** ответ содержит массив счетов песочницы с `brokerEnv: "sandbox"`

### Requirement: Portfolio snapshot reports valuation, balances, and positions as decimal strings

`GET /api/portfolio` SHALL принимать опциональный параметр `accountId`, возвращать оценку портфеля, денежные балансы (`available`, `blocked`, `total`) и позиции с `TQBR` → `MOEX` и десятичными ценами/доходностями. Пустой счёт SHALL возвращать пустые таблицы без ошибки.

#### Scenario: Empty sandbox portfolio

- **WHEN** на счёте песочницы нет открытых позиций
- **THEN** `GET /api/portfolio` возвращает HTTP 200 с `positions: []`, а вкладка «Портфель» показывает «Позиций нет»

#### Scenario: Negative position yield is preserved

- **WHEN** по позиции есть отрицательная нереализованная доходность
- **THEN** `expectedYield` сохраняет знак минус как десятичная строка и подсвечивается в UI цветом убытка
