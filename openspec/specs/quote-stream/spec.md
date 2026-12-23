# quote-stream Specification

## Purpose

Один поток песочницы обновляет последнюю цену и лучшие bid и ask бумаг основной доски, а экран показывает эти числа без лестницы стакана.

## Requirements

### Requirement: Search keeps the main board

Поиск по тикеру SHALL возвращать режим `TQBR` как venue `MOEX` и SHALL NOT подменять его другим режимом того же тикера.

#### Scenario: Sberbank search

- **WHEN** поиск получает тикер `SBER` и среди ответов есть `classCode` `TQBR`
- **THEN** выбранная строка имеет ticker `SBER` и venue `MOEX`

### Requirement: One stream updates the BBO

Система SHALL держать один поток рыночных данных на набор бумаг. Сообщение потока SHALL обновлять last, bid или ask. Отдельный запрос котировки на каждый тик SHALL NOT использоваться. Глубина стакана в этом потоке SHALL быть 1, и лестница уровней SHALL NOT показываться.

#### Scenario: Book update arrives

- **WHEN** поток присылает стакан глубины 1 по `SBER`
- **THEN** на экране меняются bid и ask этой строки, а панель графика остаётся без лестницы уровней

### Requirement: Feed failure keeps prices empty

Если поток не открылся, виджет SHALL показать ошибку без секрета и SHALL оставить bid и ask пустыми.

#### Scenario: Token or network missing

- **WHEN** локальный поток котировок недоступен
- **THEN** вочлист остаётся на экране, цены показаны как пустые, и виден текст ошибки
