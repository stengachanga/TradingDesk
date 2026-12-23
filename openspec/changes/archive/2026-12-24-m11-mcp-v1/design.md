# Design: M11 — MCP v1

- **Zero new external dependencies:** `desk-mcp` uses only workspace crates plus `serde`, `serde_json`, and `tokio` (already locked in `Cargo.lock`), keeping cross-platform builds (Ubuntu/Windows/macOS) and `cargo-deny` license checks clean.
- **Clean stdio framing:** line-delimited JSON-RPC 2.0 on `stdin`/`stdout`; diagnostics strictly on `stderr`; notifications receive no response.
- **Strict BBO vs. OrderBook separation:** `get_quote` returns top-of-book BBO without `bids`/`asks` arrays; `get_orderbook` caps depth at 50 (NFR-RES-1).
