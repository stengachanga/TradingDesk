# Tasks

## 1. Sandbox-live в спеках

- [x] 1.1 Заархивировать выполненные change `review-mvp-start`, `sandbox-quote-stream`, `sandbox-candles-preview` и перенести их требования в `openspec/specs`.
- [x] 1.2 Описать sandbox-live, снятие и gating кнопки «Выставить» в delta `sandbox-live-orders`.
- [x] 1.3 Заменить устаревшее требование «Place route is absent» в `order-preview-local`; уточнить `live-trading` и `terminal-shell`.

## 2. Код и документы

- [x] 2.1 Вернуть в `OrderTicket` условие: «Выставить» активна только после успешного preview текущих параметров и при включённом live; показать причину рядом с кнопкой. Проверка: `npm run build` в `ui/`.
- [x] 2.2 Обновить `docs/spec-ru.md` до 0.4.0: текущее состояние, локальный feed, кнопка, прогресс MVP.
- [x] 2.3 Пометить `preview_and_candles_are_explicit` как `#[test]`, обновить комментарий `route.rs` и таблицу README.

## 3. CI

- [x] 3.1 Перевести `actions/checkout` на v6, который определяет формат SHA-256 репозитория.

## 4. Проверка

- [x] 4.1 `npx openspec validate --all --strict` без ошибок.
