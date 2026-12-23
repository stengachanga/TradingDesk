# order-blotter Specification

## Purpose

Блоттер заявок песочницы: чтение активных и недавних заявок через `GET /api/orders`, отображение в таблице и отмена активных заявок из интерфейса.

## Requirements

### Requirement: Sandbox orders are listed via read-only route

`GET /api/orders` SHALL возвращать список заявок первого счёта песочницы в виде `{ "items": [...] }` с десятичной ценой, публичной площадкой (`TQBR` → `MOEX`), стороной (`buy`/`sell`), статусом и флагом `cancellable`. `POST /api/orders` и `DELETE /api/orders` SHALL отвечать 404.

#### Scenario: Empty sandbox book

- **WHEN** на счёте песочницы нет активных заявок
- **THEN** `GET /api/orders` возвращает HTTP 200 и `{ "items": [] }`, а блоттер показывает «Нет заявок за сессию»

#### Scenario: Active limit order in blotter

- **WHEN** на счёте песочницы есть заявка со статусом `new` или `partiallyFilled`
- **THEN** запись имеет `cancellable: true`, и в строке блоттера отображается кнопка «Отменить»

### Requirement: Blotter cancels orders through the live gate

Кнопка «Отменить» в блоттере SHALL вызывать `POST /api/cancel` с `orderId`, быть активной только при включённом live песочницы (`TINVEST_SANDBOX_LIVE=1`) и автоматически обновлять список заявок после успешной отмены.

#### Scenario: Cancel button when live is off

- **WHEN** `liveTrading` равен `false`
- **THEN** кнопка «Отменить» выключена и подсказка объясняет, что нужен `TINVEST_SANDBOX_LIVE=1`

#### Scenario: Cancel succeeds when live is on

- **WHEN** пользователь нажимает «Отменить» при включённом live и песочница подтверждает снятие
- **THEN** блоттер показывает подтверждение отмены и обновляет таблицу заявок
