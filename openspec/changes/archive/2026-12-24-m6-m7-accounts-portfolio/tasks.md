# Tasks

## 1. Адаптер и маршруты

- [x] 1.1 Реализовать `portfolio.rs` (`map_account`, `map_balances`, `map_position`, `map_portfolio`, `list_sandbox_accounts`, `load_sandbox_portfolio`) с юнит-тестами без сети.
- [x] 1.2 Добавить read-only маршруты `GET /api/accounts` и `GET /api/portfolio` в `route.rs` и `examples/quote_feed.rs`.

## 2. Интерфейс и документация

- [x] 2.1 Создать `Portfolio.tsx` и сделать нижнюю панель со вкладками «Заявки» и «Портфель» в `App.tsx`.
- [x] 2.2 Обновить `docs/spec-ru.md` (0.6.0, M6 и M7 — сделано), `docs/local-feed-api-ru.md` и `README.md`.
- [x] 2.3 Заархивировать change и проверить `npx openspec validate --all --strict`.
