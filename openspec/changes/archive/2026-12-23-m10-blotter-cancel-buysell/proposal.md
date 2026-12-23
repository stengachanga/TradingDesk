# Proposal

## Why

На шаге `sandbox-live-orders` выставление лимитной заявки работало только в сторону `buy`, а снятие (`POST /api/cancel`) существовало лишь на стороне HTTP-feed без списка заявок и кнопки отмены в UI. Для закрытия фичи M10 (спецификация `docs/spec-ru.md` §17.5, §17.6, §25.1) нужны выбор стороны Buy/Sell, чтение заявок песочницы (`GET /api/orders`) и блоттер в интерфейсе с отменой заявки.

## What Changes

- Добавить выбор стороны `buy` / `sell` («Купить» / «Продать») в `OrderTicket` и протащить `side` через `POST /api/preview`, `POST /api/place`, `desk-core` и `desk-adapter-tinvest`. Смена стороны сбрасывает подтверждение preview.
- Добавить `GET /api/orders` в `quote_feed` поверх `SandboxService/GetSandboxOrders` и чистый маппер `map_order_state` в `desk-adapter-tinvest`.
- Добавить виджет `Blotter` в `ui/src/components/Blotter.tsx`: таблица заявок песочницы, ручное обновление, опрос раз в 5 с при живом потоке, немедленное обновление после выставления и кнопка «Отменить» (`POST /api/cancel`) для активных и частично исполненных заявок.
- Обновить `docs/spec-ru.md` до 0.5.0 (M10 — сделано), добавить справочник `docs/local-feed-api-ru.md` и обновить `README.md`.

## Capabilities

### New Capabilities

- `order-blotter`: чтение списка заявок песочницы (`GET /api/orders`), отображение в UI и отмена активных заявок кнопкой «Отменить».

### Modified Capabilities

- `sandbox-live-orders`: поддержка обеих сторон (`buy` / `sell`) при проверке и выставлении, сброс preview при смене стороны и валидация пустого `orderId` при отмене.

## Impact

- Код: `crates/core/src/preview.rs`, `crates/adapter-tinvest/src/orders.rs`, `route.rs`, `examples/quote_feed.rs`, `ui/src/components/OrderTicket.tsx`, `Blotter.tsx`, `ChartPane.tsx`, `App.tsx`.
- Документация: `docs/spec-ru.md` 0.5.0, `docs/local-feed-api-ru.md`, `README.md`.
- Боевой контур по-прежнему закрыт; счета (M6), портфель (M7), OMS (M8) и MCP (M11) в этот change не входят.
