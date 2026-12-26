# multi-account-connections Specification

## Purpose

Подключения, хранение секретов и маршрутизация по `accountKey` в HTTP и MCP (V2-3).

## Requirements

### Requirement: Connections are managed without exposing tokens

Бэкенд SHALL хранить именованные подключения и SHALL NOT возвращать токены в ответах HTTP/MCP, логах и `connections.json`. Токены SHALL храниться в `SecretStore`.

#### Scenario: List connections

- **WHEN** клиент вызывает `GET /api/connections`
- **THEN** ответ содержит `tokenConfigured` и `liveEnabled`, но не содержит токен

### Requirement: Place and cancel require accountKey

`POST /api/place`, `POST /api/cancel`, MCP `place_order` и MCP `cancel_order` SHALL требовать `accountKey`. Без ключа ответ SHALL быть `InvalidArgument`, а не операция на первом счёте.

#### Scenario: Place without accountKey

- **WHEN** клиент отправляет `POST /api/place` без `accountKey`
- **THEN** ответ `400` с кодом `InvalidArgument`

### Requirement: Preview binding is verified

Preview SHALL возвращать `accountKey`, `brokerId` и `mode`. Place с `previewAccountKey` другого счёта SHALL вернуть `AccountMismatch`.

#### Scenario: Account changed after preview

- **WHEN** place указывает `accountKey`, отличный от `previewAccountKey`
- **THEN** ответ содержит код `AccountMismatch`

### Requirement: Cancelled orders are journaled per accountKey

Снятые заявки SHALL сохраняться в SQLite (WAL) с ключом `(accountKey, orderId)` и SHALL быть видны после перезапуска и в `desk-mcp`.

#### Scenario: Restart after cancel

- **WHEN** заявка снята и процесс перезапущен
- **THEN** `/api/orders` показывает её со статусом `cancelled`
