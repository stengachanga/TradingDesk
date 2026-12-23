# Design: M2–M3, M8, M12

- **Instrument identity stays `ticker + venue`:** `InstrumentSearch` adds entries to the watchlist keyed by `ticker:venue`; `InstrumentCard` renders `FIGI` as secondary muted text. Multiple listings of the same ISIN remain separate rows.
- **Authoritative OMS reconciliation:** `desk_engine::OmsStore::reconcile_snapshot` updates local orders from broker snapshots and prunes stale non-terminal orders within the reconciled account scope while keeping terminal history intact.
- **Unified error envelope:** `desk_core::ApiError` serializes as `{ isError: true, code, message, retryable, details? }` with exact §6 retryability and HTTP status mapping; UI widgets render `ErrorBanner` without replacing the sample watchlist on network errors.
