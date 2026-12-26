# Proposal: V2-8 third broker — Alor OpenAPI adapter and v2.0.0 release

## Why

План v2 завершается третьим брокером. Alor OpenAPI — REST-протокол с обменом refresh-токена на JWT и отдельным тестовым контуром. Три брокера (T-Invest, Финам, Алор) должны работать одновременно в одном рабочем столе, портфеле, блоттере и аналитике.

## What Changes

- Новый крейт `desk-adapter-alor`: `BrokerAdapter` поверх Alor OpenAPI REST на hyper + rustls (ring), refresh-токен → JWT (`POST /refresh?token=`), кэш JWT до `exp` с запасом, маскирование секретов, circuit breaker и нормализация ошибок.
- Контуры: `sandbox` = dev/test (`apidev.alor.ru` + `oauthdev.alor.ru`), `live` = боевой (`api.alor.ru` + `oauth.alor.ru`); `endpoint` и `authEndpoint` переопределяются для локального mock.
- Счёт Алора — портфель на бирже: `accountId` = `EXCHANGE.PORTFOLIO` (например `MOEX.D12345`). Инструменты `EXCHANGE:SYMBOL` отображаются в `CanonicalInstrumentKey` по ISIN и бирже.
- Лимитные и рыночные заявки с ключом идемпотентности `X-REQID` / `X-ALOR-REQHEADER`, снятие заявки.
- `ConnectionManager` принимает `brokerId: "alor"`, `mode: "sandbox" | "live"`, `portfolio`, `endpoint`, `authEndpoint`; `ALOR_REFRESH_TOKEN` — fallback только для подключений Алора.
- Маршрутизация по `accountKey` и C1 для Алора в HTTP и MCP; «Все счета» объединяет три брокера.
- UI: Алор в `W-connections` (контур, портфель, endpoint, oauth endpoint), бейдж «Алор».
- Полировка: колонка «Тип» в портфеле одного счёта скрывается в узкой панели, чтобы таблица помещалась без горизонтальной прокрутки.
- Документация v2.0.0: все этапы V2-1…V2-8 реализованы.

## Out of scope

WebSocket-подписки Алора (котировки читаются REST), история операций Алора, боевой режим T-Invest и Финама.
