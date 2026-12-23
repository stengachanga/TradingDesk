# candles Specification

## Purpose

График показывает историю свечей выбранной бумаги основной доски и честно остаётся пустым, если брокер ничего не вернул.

## Requirements

### Requirement: Candles use decimal prices

Ответ свечей SHALL содержать open, high, low, close как `DecimalString`, время начала бара и признак завершённости. Интервалы SHALL быть `1m`, `5m`, `1h` и `D`.

#### Scenario: Daily bar

- **WHEN** клиент запрашивает дневные свечи `SBER` на `MOEX`
- **THEN** каждая свеча имеет четыре десятичные цены и время, а пустой ответ — пустой список, не ошибка

### Requirement: Unknown interval is rejected

Неизвестный интервал SHALL получать отказ `InvalidArgument` и SHALL NOT запрашивать брокера с интервалом по умолчанию.

#### Scenario: Bad interval

- **WHEN** интервал равен `2h`
- **THEN** ответ — ошибка `InvalidArgument`
