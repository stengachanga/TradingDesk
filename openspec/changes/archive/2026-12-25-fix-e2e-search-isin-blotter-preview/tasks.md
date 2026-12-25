# Tasks

- [x] Rank search results by relevance before `limit` in `filter_instruments` (HTTP + MCP) with unit tests.
- [x] Share ISIN validation via `desk_core::is_valid_isin`; HTTP invalid `isin` -> `400 InvalidFilter`; unit tests.
- [x] Session blotter on `OmsStore` retaining cancelled orders in `GET /api/orders`; unit tests.
- [x] Money formatting with >= 2 decimals for preview notional; commission note in API and UI; unit tests.
- [x] Update docs and spec v1.0.1; run local checks.
