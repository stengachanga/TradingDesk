# Design

## Context

Локальный feed `quote_feed` уже отдаёт котировки, свечи, заявки и тикет. Добавляем два read-only маршрута для счетов и портфеля, используя уже скомпилированные protobuf-типы из `users.proto` и `operations.proto`.

## Goals / Non-Goals

**Goals:**

- Точное десятичное представление всех сумм, цен, балансов и доходностей (`DecimalString`).
- Маппинг `TQBR` → `MOEX` в позициях портфеля.
- Компактная нижняя панель со вкладками «Заявки» и «Портфель».

**Non-Goals:**

- Реконсиляция OMS (M8), MCP v1 (M11), пополнение счёта из UI, боевой контур.

## Decisions

### Объединение `GetSandboxPortfolio` и `GetSandboxPositions`

`GET /api/portfolio` объединяет оценку и позиции из `GetSandboxPortfolio` с денежными остатками (`available` / `blocked`) из `GetSandboxPositions` в один снимок `PortfolioSnapshot`, чтобы UI получал консистентный экран за один запрос.

### Опциональный `?accountId=…`

Если `accountId` не передан, сервер автоматически берёт первый счёт песочницы; если счетов нет — возвращает пустой снимок с `valuation: "0"` и пустыми массивами без ошибки.
