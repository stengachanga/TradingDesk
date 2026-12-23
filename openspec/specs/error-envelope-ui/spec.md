# Error Envelope and UI Status Specification

## Purpose

Единый структурированный конверт ошибок API и UI (M12) и индикация статуса подключения в TopBar (M1).

## Requirements

### Requirement: All HTTP feed errors use the unified ApiError envelope

Любая ошибка на маршрутах `/api/*` SHALL возвращать JSON `{ "isError": true, "code": "<ErrorCode>", "message": "...", "retryable": <bool> }` без секретов и стектрейсов.

#### Scenario: Missing token returns Unauthenticated envelope

- **WHEN** токен песочницы не задан или отклонён брокером
- **THEN** маршрут возвращает HTTP 401 с `isError: true`, `code: "Unauthenticated"` и `retryable: false`

### Requirement: UI widgets display unified ErrorBanner without overwriting sample watchlist

Все виджеты MVP SHALL отображать ошибки через общий `ErrorBanner` с `code` и `message` (и кнопкой «Повторить» при `retryable: true`). Ошибка потока котировок SHALL НЕ затирать sample-вочлист.

#### Scenario: Feed offline keeps watchlist intact

- **WHEN** поток `/api/stream` недоступен
- **THEN** `TopBar` показывает `Disconnected`, `Watchlist` показывает `ErrorBanner` с `Unavailable`, а список бумаг остаётся доступным
