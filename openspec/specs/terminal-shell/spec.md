# Terminal shell

## Purpose

Оболочка, которая уже собрана: тёмный экран без брокера.

## Requirements

### Requirement: Sample watchlist selects the chart

Оболочка SHALL показывать sample-вочлист и SHALL менять заголовок графика на `ticker` и `venue` выбранной строки. Когда локальный feed `quote_feed` доступен, строка SHALL показывать bid, ask и last из потока песочницы.

#### Scenario: Select a row

- **WHEN** пользователь выбирает строку вочлиста
- **THEN** заголовок графика показывает этот ticker и venue, а при доступном feed строка и график показывают bid, ask и last

### Requirement: Empty chart is not a DOM

Панель графика SHALL рисовать свечи выбранной бумаги, когда feed их отдал, и SHALL оставаться пустым состоянием, если свечей нет. Полоса BBO SHALL подписываться как котировка, а не как стакан.

#### Scenario: Bootstrap chart

- **WHEN** локальный feed недоступен
- **THEN** свечей нет, bid и ask показаны как пустые, видна ошибка, и на панели есть подпись, что это не DOM
