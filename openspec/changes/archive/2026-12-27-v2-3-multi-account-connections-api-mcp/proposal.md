# Proposal: V2-3 multi-account connections, API and MCP

## Why

MVP хранит один токен T-Invest и один флаг live на процесс, а `place`/`cancel` берут первый счёт. Для нескольких счетов и брокеров нужен менеджер подключений, безопасное хранение токенов и явный `accountKey`.

## What Changes

- Общий крейт `desk-backend` для `quote_feed` и `desk-mcp` (C6).
- `ConnectionManager` и `SecretStore` (память, env, OS keychain через `keyring` с нативными хранилищами без D-Bus); `connections.json` без токенов.
- `GET/POST /api/connections`, `POST /api/connections/live`, удаление подключения.
- `accountKey` в читающих маршрутах и инструментах MCP; обязательный `accountKey` для `place`/`cancel` в HTTP и MCP (C1).
- Preview возвращает `accountKey`, `brokerId`, `mode`; place сверяет preview binding.
- SQLite (WAL) журнал снятых заявок по `(accountKey, orderId)` (C4).
- UI: `W-connections`, селектор счёта в `TopBar`, строка счёта в `OrderTicket`, сброс preview при смене счёта.

## Out of scope

Мультимонитор (V2-4), второй брокер Finam (V2-5), аналитика (V2-6, V2-7), боевой режим.
