# Proposal: V2-5 second broker — Finam Trade API adapter

## Why

Мультиброкерный контракт V2-1/V2-3 нужно проверить на втором брокере РФ. Счета T-Invest и Финама должны быть видны в одном рабочем столе и одном блоттере, а заявка — проверяться по правилам целевого брокера.

## What Changes

- Новый крейт `desk-adapter-finam`: `BrokerAdapter` поверх REST-шлюза Finam Trade API, авторизация секрет → JWT, маскирование секретов, настраиваемый endpoint, circuit breaker и нормализация ошибок.
- Маппинг `ticker@mic` → `CanonicalInstrumentKey` (ISIN + площадка, `MISX` → `MOEX`) и `BrokerInstrumentRef` с лотом, шагом цены и валютой Финама.
- `ConnectionManager` принимает `brokerId: "finam"` с необязательными `clientId` и `endpoint`; `FINAM_API_TOKEN` — fallback только для подключений Финама.
- Маршрутизация счетов, портфеля, заявок, preview, place и cancel по брокеру `accountKey`; C1 для Финама.
- `accountKey=all` для сводного портфеля и блоттера в HTTP и MCP.
- UI: выбор брокера в `W-connections`, бейджи брокера в `TopBar`, `OrderTicket`, блоттере и сводном портфеле.

## Out of scope

Аналитика (V2-6, V2-7), третий брокер Alor и экспорт раскладок (V2-8), боевой режим.
