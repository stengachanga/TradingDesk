# venue-map Specification

## Purpose

Публичная площадка инструмента берётся из явной таблицы режимов, чтобы листинги одного ISIN не склеивались в MOEX.

## Requirements

### Requirement: Known board TQBR is MOEX

Режим `TQBR` SHALL отображаться как venue `MOEX`.

#### Scenario: Sberbank main board

- **WHEN** каталог возвращает `SBER` с classCode `TQBR`
- **THEN** публичный ключ — ticker `SBER` и venue `MOEX`

### Requirement: Unknown board keeps its own venue

Код режима, которого нет в таблице, SHALL становиться отдельным venue, равным этому коду. Система MUST NOT подписывать его как `MOEX`.

#### Scenario: Second listing

- **WHEN** тот же ISIN приходит со вторым classCode, не равным `TQBR`
- **THEN** поиск возвращает две строки, и у второй venue не `MOEX`
