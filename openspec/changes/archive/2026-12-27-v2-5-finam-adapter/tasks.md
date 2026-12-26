# Tasks

- [x] Add `desk-adapter-finam` with REST client, secret → JWT auth, capabilities and `BrokerAdapter` implementation.
- [x] Map Finam instruments to `CanonicalInstrumentKey` and `BrokerInstrumentRef`; normalize errors; add circuit breaker.
- [x] Register `finam` in `ConnectionManager`, `SecretStore` fallback and backend `accountKey` routing with C1 guards.
- [x] Add `accountKey=all` aggregate portfolio and blotter in HTTP and MCP.
- [x] Update `W-connections`, `TopBar`, `OrderTicket`, `Blotter`, `Portfolio` with broker choice and badges.
- [x] Add adapter, backend and UI tests against a local Finam mock.
- [x] Update docs, spec v1.6.0 and README; validate OpenSpec.
