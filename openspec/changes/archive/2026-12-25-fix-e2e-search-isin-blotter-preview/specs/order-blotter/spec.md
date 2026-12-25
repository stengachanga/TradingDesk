# Spec Delta

## ADDED Requirements

### Requirement: Orders cancelled in the session stay visible in the blotter

`quote_feed` SHALL reconcile active `GetSandboxOrders` snapshots through a session `OmsStore`. After a successful `POST /api/cancel`, the order SHALL be retained with status `cancelled` and `cancellable: false` in `GET /api/orders` for the lifetime of the feed process. A tracked order marked pending cancel that disappears from the broker snapshot SHALL be retained as `cancelled`. The list SHALL stay sorted newest first.

#### Scenario: Cancelled order appears under «Снятые»

- **WHEN** an active order is cancelled via `POST /api/cancel` and the broker snapshot no longer lists it
- **THEN** `GET /api/orders` still returns it with `status: "cancelled"`
