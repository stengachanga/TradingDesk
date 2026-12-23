# Tasks

## 1. Buy/Sell в core, адаптере и UI

- [x] 1.1 Добавить `preview_limit_order_with_side` и поле `side` в `PreviewOutcome` (`desk-core`) с юнит-тестом.
- [x] 1.2 Протащить `side: Side` в `place_sandbox_limit`, `PlacedOrder` и `quote_feed` (`/api/preview`, `/api/place`).
- [x] 1.3 Добавить переключатель «Купить» / «Продать» в `OrderTicket.tsx`, включить `side` в ключ сброса preview и обновить подсказки и стили кнопки.

## 2. Блоттер и отмена заявок

- [x] 2.1 Добавить маршрут `GET /api/orders` в `route.rs` и `list_sandbox_orders` + `map_order_state` в `orders.rs`, плюс проверку пустого `orderId` в `cancel_sandbox_order`.
- [x] 2.2 Реализовать компонент `Blotter.tsx` с ручным обновлением, опросом при живом потоке, обновлением после выставления и кнопкой «Отменить» (`POST /api/cancel`).

## 3. Тесты и документация

- [x] 3.1 Добавить юнит-тесты в `desk-core` и `desk-adapter-tinvest` на Buy/Sell, `/api/orders`, `/api/cancel` и маппинг `OrderState`.
- [x] 3.2 Обновить `docs/spec-ru.md` до 0.5.0 (M10 — сделано), написать `docs/local-feed-api-ru.md`, обновить `README.md`.
- [x] 3.3 Заархивировать change и проверить `npx openspec validate --all --strict`.
