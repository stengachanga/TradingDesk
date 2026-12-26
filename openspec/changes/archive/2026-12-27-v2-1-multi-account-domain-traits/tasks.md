# Tasks

- [x] Add `BrokerId`, `ConnectionId`, `AccountKey`, `AccountMode`, `ConnectionProfile`, `AccountSummary` with parsing and validation.
- [x] Add `CanonicalInstrumentKey` and `BrokerInstrumentRef`.
- [x] Add `AdapterCapabilities` and object-safe broker adapter traits.
- [x] Add `AccountSafetyGuard`, legacy default-sandbox helper and `verify_preview_binding`.
- [x] Scope `OmsStore` by `AccountKey` without changing existing methods.
- [x] Implement `BrokerAdapter` in `desk-adapter-tinvest` without changing HTTP/MCP routes.
- [x] Unit tests for keys, instrument identity, guard isolation, preview binding and OMS isolation.
- [x] Update roadmap, spec v1.2.0 and README; validate OpenSpec.
