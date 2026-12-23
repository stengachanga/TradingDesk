# Proposal: M2–M3, M8, M12 — Instrument Search & Card, OMS Reconciliation, Unified Errors & M1 Polish

## Why

After completing buy/sell orders, blotter cancellation (M10), and sandbox accounts/portfolio (M6–M7), the remaining non-MCP MVP requirements are:
- **M2–M3:** searching instruments across T-Invest sandbox and inspecting full instrument cards (lot, priceStep, ISIN, FIGI, currency, classCode, exchange, tradingStatus).
- **M8:** OMS state machine & authoritative broker snapshot reconciliation in `desk-engine`, plus blotter status badges, filters, and order details.
- **M12 & M1 polish:** unified `ApiError` envelope (`isError`, `code`, `message`, `retryable`, `details`) across all HTTP routes and a shared `ErrorBanner` component across every UI widget, plus connection/token status badges in `TopBar`.

## What Changes

- Add `ErrorCode` and `ApiError` in `crates/core/src/error.rs` and `Instrument` / `InstrumentKind` in `crates/core/src/model.rs`.
- Implement `OmsStore`, state transitions (§14.1), and `reconcile_snapshot` in `crates/engine/src/lib.rs`.
- Add `search_instruments`, `load_instrument_card`, and `map_tonic_status` / `classify_adapter_error` in `crates/adapter-tinvest`.
- Wire `GET /api/instruments/search`, full `GET /api/instrument`, `GET /api/orders?accountId=…`, `tokenConfigured` on `GET /api/status`, and unified `ApiError` responses across `quote_feed`.
- Add `InstrumentSearch`, `InstrumentCard`, `ErrorBanner`, blotter filters/details, and `TopBar` connection badges in `ui/src`.
- Update `docs/spec-ru.md` (0.7.0), `docs/local-feed-api-ru.md`, and `README.md`.
