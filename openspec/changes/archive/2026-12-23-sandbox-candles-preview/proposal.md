# Proposal

## Why

Поток bid/ask уже на экране, а график пустой. Следующий срез плана — свечи выбранной бумаги и проверка лимитной заявки без записи в книгу.

## What Changes

- `GET /api/candles` отдаёт дневные, часовые и минутные свечи `TQBR` как десятичные строки.
- График Lightweight Charts рисует их и умеет пустое состояние, загрузку и ошибку.
- `POST /api/preview` считает лот, шаг цены и сумму локально. Метода выставления заявки у feed нет.

## Capabilities

### New Capabilities

- `candles`: история свечей выбранного тикера на основной доске.
- `order-preview-local`: проверка лимита не создаёт поручение.

### Modified Capabilities

- Нет.

## Impact

- Зависимость UI: Lightweight Charts (Apache-2.0), attribution уже в `NOTICE`.
- Боевой токен и `PostSandboxOrder` не используются.
