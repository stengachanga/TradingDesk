# Spec Delta

## MODIFIED Requirements

### Requirement: Place route is absent

Локальный feed SHALL принимать выставление только на явном маршруте `POST /api/place` и SHALL отправлять заявку только при `TINVEST_SANDBOX_LIVE=1`. Проверка `POST /api/preview` SHALL NOT создавать поручение. Другие пути заявок, например `/api/order`, SHALL отвечать 404.

#### Scenario: Place path

- **WHEN** клиент вызывает `POST /api/place` без `TINVEST_SANDBOX_LIVE=1`
- **THEN** маршрут отвечает `LiveDisabled`, и поручение не создано

#### Scenario: Unknown order path

- **WHEN** клиент вызывает `POST /api/order`
- **THEN** ответ 404
