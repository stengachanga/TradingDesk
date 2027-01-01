# trade-journal Specification

## Purpose

Локальный журнал исполненных сделок (fills) в SQLite по счетам и брокерам с метками источника, UTC-временем, каноническим инструментом, комиссиями, расчётом FIFO реализованного P&L, виджетом `W-trade-journal`, HTTP API и read-only MCP-инструментом `get_trade_journal`.

## Requirements

### Requirement: Executed trades are persisted and deduplicated per account in SQLite

Хранилище `OrderJournal` (`desk.sqlite`, WAL) SHALL сохранять исполненные сделки в `trade_journal` с ключом `(account_key, trade_id)`, полями счёта, брокера, `order_id`, `canonical_instrument`, `side`, `qty`, `price`, `fee`, `executed_at` (UTC) и `source`. Повторная загрузка SHALL быть идемпотентной, а нативная сделка брокера SHALL заменять синтетическую запись `orders:snapshot` для того же `order_id`.

#### Scenario: Idempotent ingestion and account isolation

- **WHEN** сделки загружаются повторно для двух разных счетов
- **THEN** дубликаты не создаются, а выборка по `accountKey` возвращает только сделки этого счёта

### Requirement: Trade journal exposes HTTP API, read-only MCP tool, and W-trade-journal widget

Локальный API SHALL предоставлять `GET /api/trades` и `POST /api/trades/sync`, а MCP SHALL предоставлять read-only инструмент `get_trade_journal` с расчётом FIFO реализованного P&L по закрытым циклам (`realizedPnl`, `summary`). Виджет `W-trade-journal` SHALL отображать сделки, фильтры и сводку.

#### Scenario: FIFO realized P&L across a closed round-trip

- **WHEN** по одному счёту и инструменту записаны покупка и последующая продажа
- **THEN** `GET /api/trades` и MCP `get_trade_journal` возвращают `realizedPnl` на закрывающей сделке с учётом комиссий и `closedRoundTrips >= 1`
