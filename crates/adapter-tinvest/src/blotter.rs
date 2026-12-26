//! Session blotter: reconciles active broker snapshots through `desk_engine::OmsStore`
//! and retains orders cancelled during this `quote_feed` session.
//!
//! T-Invest `GetSandboxOrders` only returns active orders, so a cancelled order
//! disappears from the broker snapshot right after `POST /api/cancel`. The session
//! blotter keeps such orders with terminal status `cancelled` so the UI filter
//! «Снятые» can show them until the feed process restarts.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};

use desk_core::{OrderStatus, Side};
use desk_engine::{is_terminal_status, OmsFilter, OmsOrder, OmsStore};

use crate::orders::SandboxOrder;

/// Thread-safe in-memory session blotter shared by all `quote_feed` connections.
pub type SessionBlotterHandle = Arc<Mutex<SessionBlotter>>;

pub fn new_session_blotter() -> SessionBlotterHandle {
    Arc::new(Mutex::new(SessionBlotter::default()))
}

fn status_from_name(name: &str) -> OrderStatus {
    match name {
        "pendingNew" => OrderStatus::PendingNew,
        "new" => OrderStatus::New,
        "partiallyFilled" => OrderStatus::PartiallyFilled,
        "filled" => OrderStatus::Filled,
        "pendingCancel" => OrderStatus::PendingCancel,
        "cancelled" => OrderStatus::Cancelled,
        "rejected" => OrderStatus::Rejected,
        "expired" => OrderStatus::Expired,
        _ => OrderStatus::New,
    }
}

fn status_name(status: OrderStatus) -> &'static str {
    match status {
        OrderStatus::PendingNew => "pendingNew",
        OrderStatus::New => "new",
        OrderStatus::PartiallyFilled => "partiallyFilled",
        OrderStatus::Filled => "filled",
        OrderStatus::PendingCancel => "pendingCancel",
        OrderStatus::Cancelled => "cancelled",
        OrderStatus::Rejected => "rejected",
        OrderStatus::Expired => "expired",
    }
}

fn to_oms(order: &SandboxOrder) -> OmsOrder {
    OmsOrder {
        order_id: order.order_id.clone(),
        client_order_id: order.client_order_id.clone(),
        account_id: order.account_id.clone(),
        ticker: order.ticker.clone(),
        venue: order.venue.clone(),
        side: if order.side == "sell" {
            Side::Sell
        } else {
            Side::Buy
        },
        qty_lots: order.qty_lots,
        filled_qty_lots: order.filled_qty_lots,
        price: order.price.clone(),
        status: status_from_name(&order.status),
        created_at: order.created_at.clone(),
    }
}

fn is_active_name(status: &str) -> bool {
    !is_terminal_status(status_from_name(status))
}

/// Session-scoped order memory for the blotter.
#[derive(Clone, Debug, Default)]
pub struct SessionBlotter {
    oms: OmsStore,
    /// Full broker view of every tracked order (OMS keeps only domain fields).
    views: BTreeMap<String, SandboxOrder>,
    /// Orders cancelled through this session (kept even if the broker still lists them briefly).
    cancelled_here: HashSet<String>,
}

impl SessionBlotter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reconcile an authoritative active-order snapshot from `GetSandboxOrders`.
    ///
    /// * Broker rows win for orders that are still listed, except orders this session
    ///   already cancelled (they stay `cancelled`).
    /// * A tracked active order that vanished from the snapshot after a cancel request
    ///   (`pendingCancel`) is retained as `cancelled`.
    /// * Other vanished active orders (filled or cancelled elsewhere) are pruned, as before.
    pub fn reconcile_snapshot(&mut self, snapshot: Vec<SandboxOrder>, account_scope: Option<&str>) {
        let scope = account_scope.map(str::trim).filter(|s| !s.is_empty());
        let mut broker_rows = Vec::with_capacity(snapshot.len());
        let mut seen = HashSet::new();
        for mut order in snapshot {
            seen.insert(order.order_id.clone());
            if self.cancelled_here.contains(&order.order_id) && is_active_name(&order.status) {
                order.status = "cancelled".into();
                order.cancellable = false;
            }
            broker_rows.push(to_oms(&order));
            self.views.insert(order.order_id.clone(), order);
        }

        // Active orders that disappeared after we asked to cancel them -> cancelled.
        let vanished_after_cancel: Vec<OmsOrder> = self
            .oms
            .list(&OmsFilter::default())
            .into_iter()
            .filter(|o| !seen.contains(&o.order_id))
            .filter(|o| scope.map(|acc| o.account_id == acc).unwrap_or(true))
            .filter(|o| o.status == OrderStatus::PendingCancel)
            .collect();
        for order in &vanished_after_cancel {
            self.cancelled_here.insert(order.order_id.clone());
        }

        self.oms.reconcile_snapshot(broker_rows, scope);

        for mut order in vanished_after_cancel {
            let id = order.order_id.clone();
            order.status = OrderStatus::Cancelled;
            self.oms.upsert_local(order);
            if let Some(view) = self.views.get_mut(&id) {
                view.status = "cancelled".into();
                view.cancellable = false;
            }
        }
    }

    /// Record that a cancel request is in flight for `order_id`.
    pub fn mark_pending_cancel(&mut self, order_id: &str) -> bool {
        self.oms.mark_pending_cancel(order_id.trim())
    }

    /// Record a successful cancellation: the order is retained as `cancelled`.
    ///
    /// If the order was never seen in a snapshot, a minimal cancelled row is kept so
    /// the blotter still shows the cancellation.
    pub fn record_cancelled(&mut self, order_id: &str) {
        let id = order_id.trim().to_string();
        if id.is_empty() {
            return;
        }
        self.cancelled_here.insert(id.clone());
        match self.oms.get(&id).cloned() {
            Some(mut existing) => {
                existing.status = OrderStatus::Cancelled;
                self.oms.upsert_local(existing);
            }
            None => {
                self.oms.upsert_local(OmsOrder {
                    order_id: id.clone(),
                    client_order_id: None,
                    account_id: String::new(),
                    ticker: String::new(),
                    venue: String::new(),
                    side: Side::Buy,
                    qty_lots: 0,
                    filled_qty_lots: 0,
                    price: None,
                    status: OrderStatus::Cancelled,
                    created_at: None,
                });
            }
        }
        let view = self
            .views
            .entry(id.clone())
            .or_insert_with(|| SandboxOrder {
                order_id: id.clone(),
                client_order_id: None,
                account_id: String::new(),
                ticker: String::new(),
                venue: String::new(),
                side: "unknown".into(),
                order_type: "limit".into(),
                qty_lots: 0,
                filled_qty_lots: 0,
                price: None,
                avg_fill_price: None,
                currency: String::new(),
                status: "cancelled".into(),
                cancellable: false,
                created_at: None,
            });
        view.status = "cancelled".into();
        view.cancellable = false;
    }

    /// Stored view of an order, if the session has seen it.
    pub fn view(&self, order_id: &str) -> Option<SandboxOrder> {
        self.views.get(order_id.trim()).cloned()
    }

    /// Orders for the blotter: active broker rows plus terminal rows retained this session,
    /// newest first (same ordering as `list_sandbox_orders`).
    pub fn list(&self, account_id: Option<&str>) -> Vec<SandboxOrder> {
        let scope = account_id.map(str::trim).filter(|s| !s.is_empty());
        let mut out: Vec<SandboxOrder> = self
            .oms
            .list(&OmsFilter::default())
            .into_iter()
            .filter(|o| {
                scope
                    .map(|acc| o.account_id == acc || o.account_id.is_empty())
                    .unwrap_or(true)
            })
            .filter_map(|o| {
                let mut view = self.views.get(&o.order_id)?.clone();
                view.status = status_name(o.status).to_string();
                if is_terminal_status(o.status) {
                    view.cancellable = false;
                }
                Some(view)
            })
            .collect();
        out.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.order_id.cmp(&a.order_id))
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(id: &str, status: &str, created_at: &str) -> SandboxOrder {
        SandboxOrder {
            order_id: id.into(),
            client_order_id: None,
            account_id: "acc-1".into(),
            ticker: "SBER".into(),
            venue: "MOEX".into(),
            side: "buy".into(),
            order_type: "limit".into(),
            qty_lots: 1,
            filled_qty_lots: 0,
            price: Some("240".into()),
            avg_fill_price: None,
            currency: "rub".into(),
            status: status.into(),
            cancellable: matches!(status, "new" | "partiallyFilled"),
            created_at: Some(created_at.into()),
        }
    }

    #[test]
    fn cancelled_order_is_retained_after_it_vanishes_from_broker_snapshot() {
        let mut blotter = SessionBlotter::new();
        blotter.reconcile_snapshot(
            vec![
                order("ord-1", "new", "2026-12-25T10:00:00Z"),
                order("ord-2", "new", "2026-12-25T10:01:00Z"),
            ],
            None,
        );
        assert_eq!(blotter.list(None).len(), 2);

        blotter.record_cancelled("ord-1");
        // Broker now returns only active orders: ord-1 is gone.
        blotter.reconcile_snapshot(vec![order("ord-2", "new", "2026-12-25T10:01:00Z")], None);

        let items = blotter.list(None);
        assert_eq!(items.len(), 2);
        let cancelled = items.iter().find(|o| o.order_id == "ord-1").unwrap();
        assert_eq!(cancelled.status, "cancelled");
        assert!(!cancelled.cancellable);
        assert_eq!(cancelled.ticker, "SBER");
        assert_eq!(cancelled.price.as_deref(), Some("240"));

        // Repeated polls keep the cancelled order (session retention).
        blotter.reconcile_snapshot(vec![order("ord-2", "new", "2026-12-25T10:01:00Z")], None);
        assert!(blotter
            .list(None)
            .iter()
            .any(|o| o.order_id == "ord-1" && o.status == "cancelled"));
    }

    #[test]
    fn pending_cancel_that_disappears_becomes_cancelled() {
        let mut blotter = SessionBlotter::new();
        blotter.reconcile_snapshot(vec![order("ord-3", "new", "2026-12-25T10:00:00Z")], None);
        assert!(blotter.mark_pending_cancel("ord-3"));
        blotter.reconcile_snapshot(vec![], None);
        let items = blotter.list(None);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].status, "cancelled");
    }

    #[test]
    fn vanished_active_order_without_cancel_is_pruned_as_before() {
        let mut blotter = SessionBlotter::new();
        blotter.reconcile_snapshot(vec![order("ord-4", "new", "2026-12-25T10:00:00Z")], None);
        blotter.reconcile_snapshot(vec![], None);
        assert!(blotter.list(None).is_empty());
    }

    #[test]
    fn broker_still_listing_a_cancelled_order_does_not_revive_it() {
        let mut blotter = SessionBlotter::new();
        blotter.reconcile_snapshot(vec![order("ord-5", "new", "2026-12-25T10:00:00Z")], None);
        blotter.record_cancelled("ord-5");
        blotter.reconcile_snapshot(vec![order("ord-5", "new", "2026-12-25T10:00:00Z")], None);
        let items = blotter.list(None);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].status, "cancelled");
        assert!(!items[0].cancellable);
    }

    #[test]
    fn cancel_of_unseen_order_keeps_minimal_cancelled_row_and_account_filter_applies() {
        let mut blotter = SessionBlotter::new();
        blotter.record_cancelled("ord-x");
        assert_eq!(blotter.list(None)[0].status, "cancelled");
        assert_eq!(blotter.list(Some("acc-1")).len(), 1);

        blotter.reconcile_snapshot(
            vec![
                order("ord-6", "new", "2026-12-25T11:00:00Z"),
                SandboxOrder {
                    account_id: "acc-2".into(),
                    ..order("ord-7", "new", "2026-12-25T11:01:00Z")
                },
            ],
            None,
        );
        let acc2 = blotter.list(Some("acc-2"));
        assert_eq!(acc2.len(), 2, "ord-7 plus the account-less cancelled stub");
        assert!(acc2.iter().all(|o| o.order_id != "ord-6"));
    }

    #[test]
    fn list_is_sorted_newest_first_deterministically() {
        let mut blotter = SessionBlotter::new();
        blotter.reconcile_snapshot(
            vec![
                order("a", "new", "2026-12-25T10:00:00Z"),
                order("c", "new", "2026-12-25T12:00:00Z"),
                order("b", "new", "2026-12-25T11:00:00Z"),
            ],
            None,
        );
        blotter.record_cancelled("b");
        let ids: Vec<String> = blotter.list(None).into_iter().map(|o| o.order_id).collect();
        assert_eq!(ids, vec!["c", "b", "a"]);
    }
}
