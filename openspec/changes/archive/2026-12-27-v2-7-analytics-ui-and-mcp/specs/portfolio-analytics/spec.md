# Portfolio analytics

## ADDED Requirements

### Requirement: Five portfolio analytics widgets follow account, period and base currency

Рабочие столы SHALL предоставлять виджеты `W-analytics-summary`, `W-allocation`, `W-equity-curve`, `W-pnl-attribution` и `W-risk`, в том числе в пресете «Портфель и аналитика». Виджеты SHALL учитывать активный `accountKey` или «Все счета», период и базовую валюту. «Синхронизировать» SHALL вызывать `POST /api/analytics/sync` и обновлять все виджеты аналитики.

#### Scenario: Period change

- **WHEN** пользователь выбирает период `3М` в любом виджете аналитики
- **THEN** все виджеты аналитики перечитывают данные с `period=3m`

#### Scenario: Missing FX or no history

- **WHEN** ответ содержит `fxComplete: false` или в локальной истории нет счетов
- **THEN** виджет показывает уведомление `missingFx` или предложение синхронизации, а недоступные метрики отображаются как «—» с причиной
