# Proposal: V2-6 local SQLite WAL history and portfolio analytics engine

## Why

Аналитике портфеля нужна история операций и снимков NAV за длительный период, которой нет ни в сессионном блоттере, ни в снимке брокера (C4). Расчёт должен быть детерминированным и не мешать потоку котировок (C7).

## What Changes

- Новый крейт `desk-analytics`: SQLite WAL-хранилище с версионируемыми миграциями (`operations_ledger`, `daily_nav_snapshots`, `position_snapshots`, `cash_snapshots`, `fx_rates`, `benchmark_series`, `sync_state`) и движок TWR, MWR/XIRR, FIFO P&L, просадки, риска, аллокации, HHI и сравнения с бенчмарком.
- T-Invest: история операций песочницы через `GetSandboxOperationsByCursor` с курсорной пагинацией и инкрементальной догрузкой; `operations_history: true`.
- `desk-backend`: read-only `GET /api/analytics/summary`, `/equity-curve`, `/allocation`, `/pnl`; `POST /api/analytics/sync`; `POST /api/analytics/fx-rates`.
- Документация: spec v1.7.0, roadmap, local feed API, README.

## Out of scope

Виджеты аналитики и read-only инструменты MCP (V2-7); история операций Финама (API транзакций не подключён, синхронизация сообщает `unsupported`); внешняя загрузка бенчмарков и курсов.
