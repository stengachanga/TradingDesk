# Spec Delta

## ADDED Requirements

### Requirement: Search results are ranked by relevance before the limit is applied

`filter_instruments` SHALL sort matches before truncating to `limit`: exact ticker match (case-insensitive), then ticker prefix, then exact ISIN or FIGI, then substring in ticker, name or ISIN. Within a tier, shares and ETFs SHALL precede bonds, futures, options and other kinds, and API-tradable instruments SHALL precede non-tradable ones, with ticker, venue and FIGI as deterministic tie-breakers. HTTP `GET /api/instruments/search` and MCP `find_instruments` SHALL share this logic.

#### Scenario: SBER share is first

- **WHEN** a mixed broker list of bonds, futures, `SBERP` and the `SBER` share is searched with `q=SBER&limit=20`
- **THEN** the `SBER` share on `MOEX` is the first item

### Requirement: Invalid ISIN filter is rejected identically over HTTP and MCP

A non-empty `isin` that is not a valid ISO 6166 value SHALL be rejected with `InvalidFilter` by both `GET /api/instruments/search` (HTTP `400`, `ApiError` envelope) and MCP `find_instruments`, using the shared `desk_core::is_valid_isin`.

#### Scenario: Bad ISIN over HTTP

- **WHEN** a client calls `GET /api/instruments/search?isin=BAD`
- **THEN** the response is `400` with `isError: true` and `code: "InvalidFilter"`
