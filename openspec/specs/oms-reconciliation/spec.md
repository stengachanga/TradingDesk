# OMS Reconciliation Specification

## Purpose

OMS лимитной заявки (M8): конечный автомат состояний §14.1, реконсиляция по снимку брокера после реконнекта и управление заявками в блоттере.

## Requirements

### Requirement: OMS enforces §14.1 order state transitions and reconciles from broker snapshots

`desk_engine::OmsStore` SHALL запрещать повторное открытие терминальных состояний (`Filled`, `Cancelled`, `Rejected`, `Expired`) и SHALL обновлять/очищать устаревшие нетерминальные заявки при вызове `reconcile_snapshot` по авторитетному снимку брокера.

#### Scenario: Reconnect prunes stale active local orders

- **WHEN** после реконнекта приходит снимок заявок брокера для счёта `acc-1` без локальной активной заявки `ord-stale`
- **THEN** `reconcile_snapshot` удаляет `ord-stale` и сохраняет актуальные заявки брокера

### Requirement: Blotter supports status badges, filtering, order details, and account filtering

`GET /api/orders` SHALL поддерживать опциональный параметр `accountId` и возвращать `avgFillPrice`, а UI `Blotter` SHALL отображать бейджи статусов, фильтры (`Все`, `Активные`, `Исполненные`, `Снятые`) и панель деталей выбранной заявки.

#### Scenario: User filters active orders and inspects details

- **WHEN** пользователь включает фильтр «Активные» и нажимает на строку заявки в блоттере
- **THEN** отображаются только активные заявки и раскрывается панель с `orderId`, `clientOrderId`, `accountId` и средней ценой исполнения
