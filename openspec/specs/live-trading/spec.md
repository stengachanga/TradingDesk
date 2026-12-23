# Live trading

## Purpose

Маршрутизация живых заявок в текущей сборке. Пока нет отдельного opt-in, процесс не отправляет поручения брокеру.

## Requirements

### Requirement: Live routing is off

Система SHALL держать live-торговлю выключенной, пока нет отдельного явного включения. Явное включение — `TINVEST_SANDBOX_LIVE=1` в окружении или локальном `.env`, и оно действует только для песочницы. По умолчанию флаг `false`, и боевой хост закрыт всегда.

#### Scenario: Bootstrap process

- **WHEN** процесс терминала читает флаг live-торговли без дополнительной настройки
- **THEN** флаг равен `false` и заявка на брокера не уходит

#### Scenario: Sandbox opt-in

- **WHEN** `TINVEST_SANDBOX_LIVE=1`
- **THEN** `GET /api/status` отдаёт `liveTrading: true`, а выставление и снятие идут только в песочницу
