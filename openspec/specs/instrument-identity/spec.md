# Instrument identity

## Purpose

Публичный ключ инструмента в текущем коде. Числовой id брокера и FIGI наружу не выходят.

## Requirements

### Requirement: Ticker and venue

Система SHALL идентифицировать инструмент парой `ticker` и `venue`.

#### Scenario: Sberbank on MOEX

- **WHEN** код создаёт идентификатор с ticker `SBER` и venue `MOEX`
- **THEN** оба поля сохраняются и сравниваются как ключ
