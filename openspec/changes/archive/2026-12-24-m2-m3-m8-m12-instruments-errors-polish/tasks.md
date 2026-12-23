# Tasks

- [x] Add `ErrorCode`, `ApiError`, `InstrumentKind`, `Instrument` to `desk-core` with unit tests.
- [x] Implement `OmsStore`, §14.1 state transitions, and `reconcile_snapshot` in `desk-engine` with unit tests.
- [x] Implement `search_instruments`, `load_instrument_card`, and error mapping in `desk-adapter-tinvest` with unit tests.
- [x] Update `route.rs`, `orders.rs`, and `examples/quote_feed.rs` for `/api/instruments/search`, full `/api/instrument`, `/api/orders?accountId=…`, `/api/status` (`tokenConfigured`), and unified `ApiError` responses.
- [x] Build `InstrumentSearch`, `InstrumentCard`, `ErrorBanner`, updated `TopBar`, `Blotter` filters/details, and unified UI error handling.
- [x] Update `docs/spec-ru.md` (v0.7.0), `docs/local-feed-api-ru.md`, `README.md`, and OpenSpec archive.
