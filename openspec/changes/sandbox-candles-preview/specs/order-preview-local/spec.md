# Spec Delta

## Purpose

Проверка лимитной заявки смотрит лот, шаг цены и сумму и не создаёт поручение у брокера.

## ADDED Requirements

### Requirement: Preview stays local

Проверка SHALL возвращать `dryRun: true`. Система MUST NOT вызывать создание поручения. Нулевое число лотов SHALL давать `LotSize`. Цена не по шагу SHALL давать `PriceStep`.

#### Scenario: Price off the step

- **WHEN** шаг цены `0.01`, а цена `273.971`
- **THEN** проверка неуспешна, в issues есть `PriceStep`, и поручение не создано

### Requirement: Place route is absent

Локальный feed SHALL NOT принимать a request that places an order.

#### Scenario: Place path

- **WHEN** клиент вызывает выставление заявки на feed
- **THEN** маршрут не существует
