# chart-indicators Specification

## Purpose

Индикаторы TA-Lib на графике (P2-4, `W-indicators`): SMA на серии свечей и RSI на отдельной шкале. Свой RSI не пишется. Вкл/выкл и период задаются в легенде.

## Requirements

### Requirement: SMA and RSI come from TA-Lib

График SHALL строить SMA и RSI вызовами TA-Lib (официальный npm-пакет `ta-lib`, BSD-3-Clause), а не собственной формулой RSI. Значения SHALL выравниваться на времена свечей с lookback TA-Lib: SMA = `period - 1`, RSI = `period`.

#### Scenario: SMA on a daily series

- **WHEN** на графике есть не меньше `period` закрытий и SMA включена
- **THEN** на той же шкале, что свечи, рисуется линия SMA с периодом из легенды

#### Scenario: RSI uses a separate pane

- **WHEN** RSI включён и ряда достаточно для периода
- **THEN** RSI рисуется отдельной шкалой под свечами, не поверх цены

### Requirement: Legend toggles and period

Легенда (`IndicatorLegend`, виджет `W-indicators`) SHALL давать включить и выключить SMA и RSI и задать период (минимум 2). Смена периода SHALL пересчитать серию. Реестр рабочих столов SHALL содержать `W-indicators` с русским заголовком «Индикаторы».

#### Scenario: Turn SMA off

- **WHEN** пользователь снимает флажок SMA в легенде
- **THEN** линия SMA исчезает, свечи и RSI (если включён) остаются
