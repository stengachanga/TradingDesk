# chart-history-scale Specification

## Purpose

Шкала истории графика (P2-6, `W-chart`): `firstCandleAt` — первая доступная дневная свеча. Прокрутка «в начало» не уходит левее этой даты.

## Requirements

### Requirement: Instrument exposes firstCandleAt

Полная карточка инструмента SHALL отдавать `firstCandleAt` (RFC3339) или `null`, если брокер не знает первую дневную свечу. Поиск (`InstrumentShort`) MAY оставлять поле пустым. T-Invest SHALL брать дату из `first_1day_candle_date`.

#### Scenario: SBER card includes first daily candle

- **WHEN** `GET /api/instrument?ticker=SBER&venue=MOEX` успешен
- **THEN** JSON содержит `firstCandleAt` как datetime или явно `null`

### Requirement: Chart does not scroll before firstCandleAt

График `W-chart` SHALL ограничивать видимый диапазон слева значением `firstCandleAt`. Если поле `null`, ограничение не применяется. Пользователь MAY видеть дату первой свечи на панели графика.

#### Scenario: Visible range is clamped

- **WHEN** пользователь прокручивает дневной график влево и `firstCandleAt` задан
- **THEN** левый край видимого диапазона не раньше `firstCandleAt`
