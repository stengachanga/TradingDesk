# Instrument Search and Card Specification

## Purpose

Поиск инструментов (M2) и полная карточка инструмента (M3) через адаптер песочницы T-Invest, локальный feed и UI.

## Requirements

### Requirement: Instrument search supports query, ticker, ISIN, venue, kind, and limit

`GET /api/instruments/search` SHALL искать инструменты в песочнице T-Invest и возвращать `{ "items": [...] }`. Отсутствие совпадений SHALL возвращать пустой список `items: []` без ошибки. Несколько листингов одного ISIN SHALL оставаться отдельными строками.

#### Scenario: Multiple listings of the same ISIN stay separate

- **WHEN** поиск возвращает один ISIN на `TQBR` и `SPBXM`
- **THEN** обе строки сохраняются в `items` с разными `venue` (`MOEX` и `SPBXM`)

#### Scenario: Missing ISIN returns empty list

- **WHEN** поиск по ISIN не находит совпадений
- **THEN** ответ возвращает `items: []` без ошибки `InvalidFilter`

### Requirement: Full instrument card exposes trading attributes with FIGI secondary

`GET /api/instrument?ticker=…&venue=…` SHALL возвращать карточку бумаги с `ticker`, `venue`, `name`, `isin`, `figi`, `classCode`, `kind`, `currency`, `lot`, `priceStep`, `tradingStatus`, `apiTradeAvailable`, `forQualInvestor` и `exchange`. В UI `InstrumentCard` SHALL показывать `FIGI` вторичным текстом.

#### Scenario: Instrument card loads for MOEX share

- **WHEN** пользователь выбирает `SBER · MOEX`
- **THEN** `InstrumentCard` запрашивает `GET /api/instrument?ticker=SBER&venue=MOEX` и отображает лот, шаг цены, валюту, ISIN, торговый статус и вторичный FIGI
