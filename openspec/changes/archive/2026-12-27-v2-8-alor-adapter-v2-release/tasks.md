# Tasks

- [x] Add `desk-adapter-alor` with REST client, refresh → JWT auth and caching, contour selection, capabilities and `BrokerAdapter` implementation.
- [x] Map Alor portfolios/exchanges and securities to `accountId` `EXCHANGE.PORTFOLIO`, `CanonicalInstrumentKey` and `BrokerInstrumentRef`; normalize quotes, positions, orders and errors.
- [x] Register `alor` in `ConnectionManager` (including `authEndpoint` and `portfolio`), `SecretStore` fallback and backend `accountKey` routing with C1 guards.
- [x] Merge three brokers in «Все счета» portfolio, blotter and analytics snapshots.
- [x] Update `W-connections` with the Alor broker, contour and optional hints; label the broker «Алор».
- [x] Add adapter, backend and UI tests against a local Alor mock.
- [x] Update docs, spec v2.0.0 and README; validate OpenSpec.
