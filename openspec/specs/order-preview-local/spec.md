# order-preview-local Specification

## Purpose

Проверка лимитной заявки смотрит лот, шаг цены и сумму и не создаёт поручение у брокера.

## Requirements

### Requirement: Preview stays local

Проверка SHALL возвращать `dryRun: true`. Система MUST NOT вызывать создание поручения. Нулевое число лотов SHALL давать `LotSize`. Цена не по шагу SHALL давать `PriceStep`.

#### Scenario: Price off the step

- **WHEN** шаг цены `0.01`, а цена `273.971`
- **THEN** проверка неуспешна, в issues есть `PriceStep`, и поручение не создано

### Requirement: Place route is absent

Локальный feed SHALL принимать выставление только на явном маршруте `POST /api/place` и SHALL отправлять заявку только при `TINVEST_SANDBOX_LIVE=1`. Проверка `POST /api/preview` SHALL NOT создавать поручение. Другие пути заявок, например `/api/order`, SHALL отвечать 404.

#### Scenario: Place path

- **WHEN** клиент вызывает `POST /api/place` без `TINVEST_SANDBOX_LIVE=1`
- **THEN** маршрут отвечает `LiveDisabled`, и поручение не создано

#### Scenario: Unknown order path

- **WHEN** клиент вызывает `POST /api/order`
- **THEN** ответ 404
