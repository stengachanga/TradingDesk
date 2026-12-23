# Proposal: M11 — MCP v1 Server (`desk-mcp`)

## Why

Completes the final MVP milestone (**M11**), exposing the exact same sandbox market data, instrument search/card, portfolio, order preview, and safety-gated order placement/cancellation operations over MCP stdio JSON-RPC 2.0.

## What Changes

- Add one-shot `load_quote_bbo` (depth 1, no ladder) and `load_orderbook` (depth <= 50) in `crates/adapter-tinvest/src/market.rs`.
- Add `crates/mcp` (`desk-mcp`) workspace member with JSON-RPC 2.0 stdio transport (`initialize`, `notifications/initialized`, `ping`, `tools/list`, `tools/call`) and all 14 tools from §16.1.
- Enforce default `dryRun: true` on `place_order` and `cancel_order`, `LiveDisabled` when `dryRun: false` without `TINVEST_SANDBOX_LIVE=1`, and MCP `isError: true` + `ApiError` on every error.
- Add `docs/mcp-ru.md`, bump `docs/spec-ru.md` to v1.0.0 (all M1–M12 complete), and update `README.md`.
