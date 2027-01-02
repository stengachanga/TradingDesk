# backtest Specification

## Purpose

Опциональный детерминированный бэктест стратегий на исторических свечах (срез P6-3, виджет `W-backtest`, HTTP API и read-only MCP `run_backtest`).

## Requirements

### Requirement: Deterministic zero-look-ahead backtest engine

Движок `desk-backtest` SHALL выполнять симуляцию стратегий на исторических OHLCV-свечах детерминированно и строго без заглядывания в будущее (zero look-ahead): стратегия на свече `i` SHALL видеть только свечи `0..=i`, а любая заявка, поданная на свече `i`, SHALL активироваться только со свечи `i + 1`. Рыночные заявки SHALL исполняться по `open[i + 1]` с проскальзыванием `slippageBps`, лимитная покупка по цене `L` — при `low[j] <= L` по `min(open[j], L)`, лимитная продажа — при `high[j] >= L` по `max(open[j], L)`. Движок SHALL поддерживать округление шага цены, целочисленные лоты и дробное количество (для крипто-пар), а также комиссию `commissionBps`.

#### Scenario: Modifying future bars does not change past fills or equity

- **WHEN** исторический ряд свечей изменяется на индексах `k > cutoff`
- **THEN** сделки и кривая капитала на индексах `<= cutoff` остаются побитово идентичными

### Requirement: Multi-source historical data and Phase 4 robot IPC support

Бэктест SHALL принимать исторические свечи как от любого подключённого адаптера (`T-Invest`, `Finam`, `Alor`, `ccxt`, `QUIK`, `TRANSAQ`) через существующий маршрут свечей, так и через импорт CSV (`time,open,high,low,close[,volume]`). Движок SHALL поддерживать встроенные стратегии и запуск существующих роботов фазы 4 по `robot IPC v1` с удалением секретов и токенов брокеров из окружения дочернего процесса. Бэктест SHALL NOT выставлять реальные заявки.

#### Scenario: Backtest runs on CSV or adapter candles without placing real orders

- **WHEN** пользователь или MCP-клиент вызывает `POST /api/backtest/run` или `run_backtest`
- **THEN** расчёт выполняется на фоновом потоке (`spawn_blocking`), поддерживает отмену и ограниченную память, и не обращается к `place` брокера

### Requirement: W-backtest widget, metrics, export and license policy

Виджет `W-backtest` SHALL позволять выбрать источник данных (адаптер или CSV), стратегию и параметры, интервал, период, комиссию и проскальзывание, отображать прогресс/отмену, кривую капитала, метрики (доходность, макс. просадка, win rate, profit factor, Sharpe с явной формулой, число сделок, экспозиция), таблицу сделок и экспорт CSV/JSON. Виджет и ответы API SHALL содержать русское предупреждение, что результаты на истории не гарантируют будущей доходности и использование рыночных данных должно соответствовать условиям провайдера. Зависимость NautilusTrader (LGPL-3.0) SHALL NOT добавляться в репозиторий; QuantConnect LEAN (Apache-2.0) допускается только как опциональная внешняя интеграция без включения в сборку.

#### Scenario: W-backtest displays disclaimer, metrics, equity chart and trades

- **WHEN** пользователь открывает `W-backtest` и запускает расчёт на тестовом CSV
- **THEN** отображаются предупреждение на русском языке, метрики, график кривой капитала, таблица сделок и кнопки экспорта CSV/JSON
