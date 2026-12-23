# broker-sandbox Specification

## Purpose

Песочница T-Invest как единственный контур первого торгового среза: свой адрес, свой токен и виртуальный счёт, который не трогает боевой портфель.

## Requirements

### Requirement: Sandbox token stays on the sandbox host

Система SHALL отправлять sandbox-токен только на контур песочницы. Боевой контур с этим токеном SHALL завершаться отказом и SHALL NOT создавать поручение.

#### Scenario: Sandbox token on production

- **WHEN** сохранён sandbox-токен, а запрос уходит на боевой адрес
- **THEN** ответ — `Unauthenticated` или `PermissionDenied`, и поручение не создано

### Requirement: Virtual account and ruble funding

Если виртуального счёта нет, система SHALL создать его в песочнице. Пополнение этого счёта SHALL принимать только рубли.

#### Scenario: First connect with an empty sandbox

- **WHEN** пользователь подключает sandbox-токен и счетов песочницы нет
- **THEN** появляется виртуальный счёт, а запрос пополнения в валюте кроме RUB отклонён до отправки

### Requirement: Session end drops unfilled sandbox orders

После сверки с брокером система SHALL показать неисполненную заявку песочницы как снятую, когда торговая сессия её удалила.

#### Scenario: Order still open locally after the session

- **WHEN** локальный статус заявки `new`, а брокер после конца сессии её больше не возвращает
- **THEN** блоттер показывает `cancelled` или `expired`, а не висящий `new`
