# MCP v1 Server Specification

## ADDED Requirements

### Requirement: MCP exposes four read-only portfolio analytics tools

`tools/list` SHALL включать `get_portfolio_analytics`, `get_allocation`, `get_equity_curve` и `get_operations_summary` с `readOnlyHint: true`. Инструменты SHALL принимать `accountKey` (один, список или `all`), `from`, `to`, `period` и `baseCurrency` с той же проверкой, что HTTP API аналитики, и SHALL NOT выставлять или снимать заявки и запускать синхронизацию.

#### Scenario: Invalid filter

- **WHEN** клиент вызывает `get_equity_curve` с `period: "2w"`
- **THEN** результат `isError: true` с `code: "InvalidArgument"`

#### Scenario: Empty history

- **WHEN** локальная история пуста
- **THEN** `get_portfolio_analytics` возвращает метрики `null` с причиной, а `get_operations_summary` — `operationsCount: 0`
