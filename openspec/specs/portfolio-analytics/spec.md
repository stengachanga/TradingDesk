# portfolio-analytics Specification

## Purpose

Локальная история SQLite WAL и детерминированный движок аналитики портфеля (V2-6).

## Requirements

### Requirement: Analytics history is stored in SQLite WAL with versioned migrations

Хранилище `desk-analytics` SHALL хранить историю в `desk.sqlite` (общий файл с журналом заявок V2-3) в таблицах `operations_ledger`, `daily_nav_snapshots`, `position_snapshots`, `cash_snapshots`, `fx_rates`, `benchmark_series`, `sync_state` с `journal_mode=WAL`, `busy_timeout` не меньше 5 с и `foreign_keys=ON`. Миграции SHALL нумероваться в `analytics_migrations` и применяться в транзакции; база более новой версии схемы SHALL NOT открываться на запись и SHALL сообщать понятную ошибку.

#### Scenario: Reopen applies migrations once

- **WHEN** база открывается повторно
- **THEN** версия схемы остаётся текущей, а журнал миграций содержит одну запись на версию

#### Scenario: Newer schema

- **WHEN** в `analytics_migrations` записана версия больше поддерживаемой
- **THEN** открытие завершается ошибкой `NewerSchema` с номерами версий

### Requirement: Operations sync is idempotent per account

Операции SHALL храниться с ключом `(account_key, operation_id)`. Повторная синхронизация SHALL NOT создавать дублей вводов, выводов, дивидендов и купонов. Одинаковый `operation_id` на разных `accountKey` SHALL храниться раздельно.

#### Scenario: Repeated sync

- **WHEN** один и тот же набор операций записывается дважды
- **THEN** число строк не меняется, второй вызов сообщает `inserted: 0`

### Requirement: Returns, P&L, drawdown, risk and allocation are deterministic

Движок SHALL считать TWR с поправкой на внешние потоки, MWR/XIRR, реализованный P&L по FIFO и нереализованный P&L, разбивку доходов и расходов, просадку по индексу TWR, волатильность, Sharpe и Sortino, аллокацию, HHI и top-N. Деньги SHALL считаться точной десятичной арифметикой. Недоступная метрика SHALL быть `null` с полем `reason`.

#### Scenario: Mid-period deposit and withdrawal

- **WHEN** NAV 100 → 160 при вводе 50, затем 160 → 156 при выводе 20
- **THEN** TWR равен 21%

#### Scenario: Not enough data

- **WHEN** есть меньше 20 дневных доходностей
- **THEN** волатильность, Sharpe и Sortino равны `null` с `reason: "insufficientData"`

### Requirement: Missing FX rates are reported, never fabricated

При агрегации в базовую валюту отсутствующий курс SHALL NOT подменяться. Ответ SHALL содержать `fxComplete: false` и список `missingFx`, а пересчитанные итоги SHALL быть `null` или помечены неполными.

#### Scenario: USD account without USD/RUB rate

- **WHEN** сводка «Все счета» включает счёт в USD, а курса нет
- **THEN** `missingFx` содержит USD, и TWR равен `null` с `reason: "incompleteData"`

### Requirement: Analytics HTTP API is read-only for trading

`GET /api/analytics/summary`, `/api/analytics/equity-curve`, `/api/analytics/allocation`, `/api/analytics/pnl` SHALL только читать локальную историю. `POST /api/analytics/sync` SHALL только читать операции и портфель у брокеров и записывать их в локальную историю. Некорректные даты, период, валюта и `accountKey` SHALL давать `400 InvalidArgument`, неизвестный счёт — `404 NotFound`. Расчёт SHALL выполняться в пуле блокирующих задач, вне задачи потока котировок.

#### Scenario: Invalid date

- **WHEN** клиент запрашивает `GET /api/analytics/summary?from=2026-13-01`
- **THEN** ответ `400` с `code: "InvalidArgument"`

### Requirement: Five portfolio analytics widgets follow account, period and base currency

Рабочие столы SHALL предоставлять виджеты `W-analytics-summary`, `W-allocation`, `W-equity-curve`, `W-pnl-attribution` и `W-risk`, в том числе в пресете «Портфель и аналитика». Виджеты SHALL учитывать активный `accountKey` или «Все счета», период и базовую валюту. «Синхронизировать» SHALL вызывать `POST /api/analytics/sync` и обновлять все виджеты аналитики.

#### Scenario: Period change

- **WHEN** пользователь выбирает период `3М` в любом виджете аналитики
- **THEN** все виджеты аналитики перечитывают данные с `period=3m`

#### Scenario: Missing FX or no history

- **WHEN** ответ содержит `fxComplete: false` или в локальной истории нет счетов
- **THEN** виджет показывает уведомление `missingFx` или предложение синхронизации, а недоступные метрики отображаются как «—» с причиной
