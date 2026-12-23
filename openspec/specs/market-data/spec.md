# market-data Specification

## Purpose

Котировка и свечи выбранной бумаги: десятичная цена, поток вместо опроса и остановка на квоте брокера.

## Requirements

### Requirement: Price is a decimal string

Цена из целой и дробной части брокера SHALL собираться в `DecimalString`. Заявка, чья цена не кратна `priceStep`, SHALL получать отказ `PriceStep` до отправки.

#### Scenario: Fractional quote

- **WHEN** брокер отдаёт цену целой частью и нано-частью
- **THEN** UI и MCP получают одну десятичную строку, без двоичной дроби

### Requirement: Selected quote is a stream

Пока соединение живо, котировка выбранного инструмента SHALL обновляться потоком. Цикл отдельных запросов котировки SHALL NOT быть способом держать bid и ask на экране.

#### Scenario: Watchlist row stays selected

- **WHEN** строка выбрана и поток котировок открыт
- **THEN** bid и ask этой строки меняются сообщениями потока, а не новым unary-запросом на каждый тик

### Requirement: Quota exhaustion is an error

При исчерпании квоты брокера система SHALL остановить повтор и вернуть ошибку с `retryable` и `retryAfterMs`, если брокер его сообщил.

#### Scenario: Tariff limit reached

- **WHEN** брокер отклоняет запрос из-за частоты
- **THEN** виджет показывает код ошибки и не запускает немедленный бесконечный повтор

### Requirement: Quote payload is not a book

Ответ котировки SHALL содержать last, bid и ask. Лестница цен SHALL приходить только отдельным методом стакана.

#### Scenario: Quote for the selected share

- **WHEN** клиент запрашивает котировку `SBER` на `MOEX`
- **THEN** в ответе есть bid и ask и нет массивов уровней стакана
