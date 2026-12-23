# Proposal

## Why

После завершения M10 (тикет Buy/Sell, блоттер и отмена) пользователь не видит свои счета песочницы, денежные остатки и открытые позиции в терминале. Для закрытия M6 (Счета) и M7 (Портфель и позиции) нужны маршруты чтения `GET /api/accounts` и `GET /api/portfolio` и вкладка «Портфель» в интерфейсе.

## What Changes

- Добавить в `desk-adapter-tinvest` модуль `portfolio.rs` с чистыми мапперами `map_account`, `map_balances`, `map_position`, `map_portfolio` и асинхронными вызовами `GetSandboxAccounts`, `GetSandboxPortfolio`, `GetSandboxPositions`.
- Добавить read-only маршруты `GET /api/accounts` и `GET /api/portfolio` (с опциональным `?accountId=…`) в `route.rs` и `examples/quote_feed.rs`.
- Добавить компонент `ui/src/components/Portfolio.tsx` и объединить нижнюю панель со вкладками «Заявки» и «Портфель» в `ui/src/App.tsx`.
- Обновить `docs/spec-ru.md` до 0.6.0 (M6 и M7 — сделано), `docs/local-feed-api-ru.md` и `README.md`.

## Capabilities

### New Capabilities

- `accounts-portfolio`: чтение счетов, денежных остатков, оценки портфеля и позиций песочницы с отображением во вкладке «Портфель».

### Modified Capabilities

- Нет.

## Impact

- Код: `crates/adapter-tinvest/src/portfolio.rs`, `route.rs`, `lib.rs`, `examples/quote_feed.rs`, `ui/src/components/Portfolio.tsx`, `Blotter.tsx`, `App.tsx`.
- Только чтение в контуре песочницы; боевой контур закрыт.
