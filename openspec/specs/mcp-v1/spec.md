# MCP v1 Server Specification

## Purpose

MCP v1 сервер (`desk-mcp`) поверх stdio JSON-RPC 2.0 с 14 инструментами §16.1, dry-run по умолчанию и единым форматом ошибок `isError: true`.

## Requirements

### Requirement: MCP v1 stdio server implements JSON-RPC 2.0 and exposes 14 MVP tools

`desk-mcp` SHALL поддерживать методы `initialize`, `notifications/initialized`, `ping`, `tools/list` и `tools/call` и предоставлять каталог из 14 инструментов §16.1 с JSON Schema.

#### Scenario: Client initializes and lists tools

- **WHEN** MCP-клиент отправляет `initialize`, затем `tools/list`
- **THEN** сервер возвращает `protocolVersion: "2024-11-05"` и ровно 14 описаний tools с JSON Schema

### Requirement: Quote and orderbook tools stay strictly separated

`get_quote` SHALL возвращать только BBO (`last`, `bid`, `ask`, `bidQty`, `askQty`) без массивов `bids`/`asks`, а `get_orderbook` SHALL ограничивать глубину `<= 50`.

#### Scenario: Quote omits ladder fields

- **WHEN** агент вызывает `get_quote` для `SBER` на `MOEX`
- **THEN** JSON ответа не содержит ключей `bids` и `asks`

### Requirement: MCP errors always set isError true and enforce dry-run safety gates

Любая ошибка MCP tool SHALL выставлять `isError: true` и сериализовать `ApiError`. `place_order` и `cancel_order` SHALL использовать `dryRun: true` по умолчанию и возвращать `LiveDisabled` при `dryRun: false` и выключенном `TINVEST_SANDBOX_LIVE=1`.

#### Scenario: Live placement refused when liveTrading is off

- **WHEN** агент вызывает `place_order` с `dryRun: false` при выключенном `liveTrading`
- **THEN** сервер возвращает `isError: true` и JSON с `code: "LiveDisabled"`, `retryable: false`

#### Scenario: Invalid ISIN returns InvalidFilter

- **WHEN** агент вызывает `find_instruments` с невалидным ISIN
- **THEN** сервер возвращает `isError: true` и JSON с `code: "InvalidFilter"`

### Requirement: MCP exposes four read-only portfolio analytics tools

`tools/list` SHALL включать `get_portfolio_analytics`, `get_allocation`, `get_equity_curve` и `get_operations_summary` с `readOnlyHint: true`. Инструменты SHALL принимать `accountKey` (один, список или `all`), `from`, `to`, `period` и `baseCurrency` с той же проверкой, что HTTP API аналитики, и SHALL NOT выставлять или снимать заявки и запускать синхронизацию.

#### Scenario: Invalid filter

- **WHEN** клиент вызывает `get_equity_curve` с `period: "2w"`
- **THEN** результат `isError: true` с `code: "InvalidArgument"`

#### Scenario: Empty history

- **WHEN** локальная история пуста
- **THEN** `get_portfolio_analytics` возвращает метрики `null` с причиной, а `get_operations_summary` — `operationsCount: 0`
