# Proposal: Fix live E2E findings (search ranking, ISIN parity, cancelled blotter, preview money)

## Why

The live T-Invest sandbox E2E run on MVP v1.0.0 found four issues: `SBER · MOEX` was buried at #139 in search results and dropped by `limit=20`; an invalid `isin` returned `200 { items: [] }` over HTTP but `InvalidFilter` over MCP; cancelled orders vanished from `GET /api/orders`, so the blotter filter «Снятые» stayed empty; preview notional lacked kopecks (`255` instead of `255.00`) and commission was not surfaced.

## What Changes

- Rank instrument search results deterministically before truncating to `limit` (shared `filter_instruments` for HTTP and MCP).
- Validate `isin` in `search_instruments` with the shared `desk_core::is_valid_isin`; invalid values return `400 InvalidFilter` over HTTP, matching MCP.
- Add a thread-safe session blotter (`crates/adapter-tinvest/src/blotter.rs`) backed by `desk_engine::OmsStore`; `quote_feed` retains orders cancelled in the session as `cancelled` in `GET /api/orders`.
- Format preview `notional` with at least two decimals; add `currency`, `commission` (`null`) and `commissionNote` to preview responses; show amount with currency and a commission line in `OrderTicket.tsx`.
- Update `docs/local-feed-api-ru.md` and bump `docs/spec-ru.md` to v1.0.1.
