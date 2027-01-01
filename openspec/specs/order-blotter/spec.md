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

### Requirement: Blotter modifies working limit orders through preview and live gate

Блоттер SHALL предоставлять инлайн-изменение цены и количества лотов активной лимитной заявки (кнопка «Изменить» и `F2`) с обязательной проверкой (`POST /api/orders/modify/preview`) и применением (`POST /api/orders/modify`) только при включённом live и `modify_orders: true`. Брокеры без нативной замены SHALL возвращать `Unsupported`.

#### Scenario: Apply stays disabled until preview passes and live is enabled

- **WHEN** пользователь открывает инлайн-редактирование активной заявки и меняет цену или количество лотов
- **THEN** кнопка «Применить» остаётся выключенной до успешного ответа `POST /api/orders/modify/preview` и включённого live-замка счёта

#### Scenario: Partial fill lower bound is enforced

- **WHEN** заявка частично исполнена и пользователь указывает новое количество лотов меньше `filledQtyLots`
- **THEN** проверка отклоняет изменение и не отправляет запрос брокеру

#### Scenario: Unsupported broker returns explicit error

- **WHEN** клиент вызывает `POST /api/orders/modify` или MCP `modify_order` (`dryRun: false`) для счёта Финама
- **THEN** сервер возвращает ошибку `Unsupported` (HTTP 501) без неатомарного снятия и повторного выставления
