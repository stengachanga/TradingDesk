# Proposal: V2-7 portfolio analytics widgets and read-only MCP analytics tools

## Why

Движок аналитики V2-6 доступен только через HTTP. Пользователю нужны виджеты в рабочих столах, а MCP-клиентам — read-only доступ к тем же расчётам.

## What Changes

- Пять виджетов: `W-analytics-summary`, `W-allocation`, `W-equity-curve`, `W-pnl-attribution`, `W-risk` в `ui/src/components/analytics/`, реестр рабочих столов и пресет «Портфель и аналитика».
- Общие период, базовая валюта и область счёта; кнопка «Синхронизировать» (`POST /api/analytics/sync`) обновляет все виджеты аналитики.
- Четыре read-only инструмента `desk-mcp`: `get_portfolio_analytics`, `get_allocation`, `get_equity_curve`, `get_operations_summary`; для последнего — метод `desk-backend` `analytics_operations_summary`.
- Документация: spec v1.8.0 (§27.4), roadmap, mcp-ru.md, README.

## Out of scope

Третий брокер Alor, экспорт раскладок и E2E v2.0 (V2-8); история операций Финама.
