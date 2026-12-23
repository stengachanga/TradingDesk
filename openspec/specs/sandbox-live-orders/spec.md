# sandbox-live-orders Specification

## Purpose

Лимитная заявка в песочнице T-Invest за явным opt-in: выставление, снятие и правило, когда кнопка «Выставить» доступна.

## Requirements

### Requirement: Sandbox placement needs explicit opt-in

`POST /api/place` SHALL принимать сторону заявки `side` (`buy` или `sell`) и отправлять лимитную заявку только в песочницу и только когда `TINVEST_SANDBOX_LIVE=1`. Без этого opt-in ответ SHALL содержать `LiveDisabled` и `dryRun: true`, и поручение SHALL NOT создаваться. Боевой хост SHALL оставаться закрытым.

#### Scenario: Opt-in is off

- **WHEN** клиент вызывает `POST /api/place`, а `TINVEST_SANDBOX_LIVE` не равен `1`
- **THEN** ответ содержит `LiveDisabled`, и заявка в песочнице не создана

#### Scenario: Opt-in is on

- **WHEN** `TINVEST_SANDBOX_LIVE=1`, указана сторона `buy` или `sell` и проверка лота и шага цены прошла
- **THEN** песочница принимает лимитную заявку в выбранном направлении, а ответ содержит `orderId`, `side` и статус

### Requirement: Place repeats the preview checks

Перед `PostSandboxOrder` feed SHALL повторить локальную проверку лота и шага цены. Неуспешная проверка SHALL вернуть `issues` и SHALL NOT создавать поручение.

#### Scenario: Price off the step

- **WHEN** цена не кратна шагу цены инструмента
- **THEN** ответ содержит issue `PriceStep`, и заявка не создана

### Requirement: Place button is gated

Кнопка «Выставить» SHALL быть активна только когда live песочницы включён и последняя проверка «Проверить» прошла успешно для тех же тикера, стороны (`buy`/`sell`), лотов и цены. Во всех остальных случаях кнопка SHALL быть выключена, а рядом SHALL быть видна причина.

#### Scenario: Live is off

- **WHEN** `liveTrading` равен `false`
- **THEN** «Выставить» выключена, и подсказка говорит, что live песочницы выключен и нужен `quote_feed` с `TINVEST_SANDBOX_LIVE=1`

#### Scenario: No successful preview yet

- **WHEN** live включён, но проверка не запускалась, не прошла или тикер, сторона, лоты или цена изменились после неё
- **THEN** «Выставить» выключена, и подсказка говорит, что нужна успешная проверка «Проверить»

#### Scenario: Preview passed with live on

- **WHEN** live включён и проверка текущих параметров прошла
- **THEN** «Выставить» активна, подписана в соответствии со стороной (покупка/продажа), и подсказка говорит, что лимит уйдёт в песочницу, не на боевой счёт

### Requirement: Cancel needs the same opt-in

`POST /api/cancel` SHALL отклонять пустой `orderId` с `InvalidArgument` и снимать заявку песочницы только при `TINVEST_SANDBOX_LIVE=1`. Иначе ответ SHALL содержать `LiveDisabled`.

#### Scenario: Cancel with live off

- **WHEN** клиент вызывает `POST /api/cancel` без opt-in
- **THEN** ответ содержит `LiveDisabled`, и заявка не снята

#### Scenario: Empty order id

- **WHEN** клиент вызывает `POST /api/cancel` с пустым `orderId` при включённом live
- **THEN** ответ возвращает HTTP 400 и `InvalidArgument`
