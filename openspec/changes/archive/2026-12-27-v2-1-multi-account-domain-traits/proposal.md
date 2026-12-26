# Proposal: V2-1 multi-account domain foundation

## Why

План v2 ([docs/roadmap-v2-ru.md](../../../../docs/roadmap-v2-ru.md)) требует отвязать домен и OMS от одного токена и одного брокера до перестройки UI и API. В MVP один `TINVEST_SANDBOX_LIVE` на процесс, а place/cancel берут первый счёт (C1); `accountId` не содержит брокера (C10); для сводной аналитики нужен кросс-брокерный ключ, а для заявки — правила конкретного брокера (C5).

## What Changes

- `desk-core`: `BrokerId`, `ConnectionId`, `AccountKey`, `AccountMode`, `ConnectionProfile`, `AccountSummary`, `CanonicalInstrumentKey`, `BrokerInstrumentRef`, `AdapterCapabilities`.
- `desk-core`: object-safe трейты `MarketDataProvider`, `AccountProvider`, `TradingProvider`, `OperationsProvider`, `BrokerAdapter`.
- `desk-core`: `AccountSafetyGuard` с поаккаунтным и попереключательным opt-in, ограниченным legacy-флагом и `verify_preview_binding`.
- `desk-engine`: хранилище `OmsStore` по `AccountKey`.
- `desk-adapter-tinvest`: `TInvestAdapter` реализует `BrokerAdapter`; HTTP и MCP не меняются.

## Out of Scope

- Обязательный `accountKey` в `POST /api/place` / `POST /api/cancel`, `/api/connections`, Keychain (V2-3).
- Боевой режим T-Invest и история операций (V2-6).
