# Strategies

Примеры стратегий. Это не ядро терминала.

Стратегия — отдельный процесс. Она говорит с терминалом только по robot IPC v1
(JSON-строки stdin/stdout) и вызывает методы engine: `get_status`, `preview`,
`place`, `cancel`. Сокета к брокеру нет, токены брокера в процесс не передаются.

## `preview_once.py`

Один проход после старта:

1. `get_status`
2. если белый список не пуст и задан `DESK_STRATEGY_PRICE`, `preview` и, только
   при `result.ok: true`, `place` с `dryRun: true` по первому разрешённому
   тикеру и `maxQtyLots`
3. ждёт `shutdown`

Запуск как процесс робота:

```bash
DESK_ROBOT_BIN=strategies/preview_once.py DESK_STRATEGY_PRICE=270.00
```

`DESK_ROBOT_BIN` может указывать на `.py`: хост запускает файл через Python.
Без `DESK_STRATEGY_PRICE` пример только читает статус и не собирает заявку.
Live не включается.
