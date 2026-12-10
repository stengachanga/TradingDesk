# Terminal shell

## Purpose

Оболочка, которая уже собрана: тёмный экран без брокера.

## Requirements

### Requirement: Sample watchlist selects the chart

Оболочка SHALL показывать sample-вочлист и SHALL менять заголовок графика на `ticker` и `venue` выбранной строки.

#### Scenario: Select a row

- **WHEN** пользователь выбирает строку вочлиста
- **THEN** заголовок графика показывает этот ticker и venue, а котировки остаются пустыми

### Requirement: Empty chart is not a DOM

Панель графика SHALL оставаться пустой, пока нет адаптера, и SHALL подписывать полосу BBO как котировку, а не как стакан.

#### Scenario: Bootstrap chart

- **WHEN** брокер не подключён
- **THEN** свечей нет, bid и ask показаны как пустые, и на панели есть подпись, что это не DOM
