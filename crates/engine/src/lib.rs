//! Engine: OMS state machine, broker snapshot reconciliation, and live-routing guard.
//!
//! Performs no broker I/O itself. After a reconnect, the authoritative order
//! snapshot comes from the broker adapter and reconciles local OMS state.

use std::collections::{BTreeMap, HashSet};

pub use desk_core::{InstrumentId, OrderStatus, Side, LIVE_TRADING_DEFAULT};

/// Whether this process will route live orders by default. Always `false`.
pub fn live_trading_enabled() -> bool {
    LIVE_TRADING_DEFAULT
}

/// Human-readable engine build label for the status bar.
pub fn build_label() -> &'static str {
    "engine oms-v1"
}

/// Terminal order states (§14.1). Once reached, an order does not change further.
pub const fn is_terminal_status(status: OrderStatus) -> bool {
    matches!(
        status,
        OrderStatus::Filled | OrderStatus::Cancelled | OrderStatus::Rejected | OrderStatus::Expired
    )
}

/// Whether an order in this state can accept a cancel request.
pub const fn can_cancel_status(status: OrderStatus) -> bool {
    matches!(
        status,
        OrderStatus::PendingNew | OrderStatus::New | OrderStatus::PartiallyFilled
    )
}

/// Validate an OMS state transition according to §14.1.
pub const fn can_transition(from: OrderStatus, to: OrderStatus) -> bool {
    if matches!(
        (from, to),
        (OrderStatus::PendingNew, OrderStatus::PendingNew)
            | (OrderStatus::New, OrderStatus::New)
            | (OrderStatus::PartiallyFilled, OrderStatus::PartiallyFilled)
            | (OrderStatus::Filled, OrderStatus::Filled)
            | (OrderStatus::PendingCancel, OrderStatus::PendingCancel)
            | (OrderStatus::Cancelled, OrderStatus::Cancelled)
            | (OrderStatus::Rejected, OrderStatus::Rejected)
            | (OrderStatus::Expired, OrderStatus::Expired)
    ) {
        return true;
    }
    match from {
        OrderStatus::PendingNew => matches!(
            to,
            OrderStatus::New
                | OrderStatus::PartiallyFilled
                | OrderStatus::Filled
                | OrderStatus::PendingCancel
                | OrderStatus::Cancelled
                | OrderStatus::Rejected
                | OrderStatus::Expired
        ),
        OrderStatus::New => matches!(
            to,
            OrderStatus::PartiallyFilled
                | OrderStatus::Filled
                | OrderStatus::PendingCancel
                | OrderStatus::Cancelled
                | OrderStatus::Rejected
                | OrderStatus::Expired
        ),
        OrderStatus::PartiallyFilled => matches!(
            to,
            OrderStatus::Filled
                | OrderStatus::PendingCancel
                | OrderStatus::Cancelled
                | OrderStatus::Expired
        ),
        OrderStatus::PendingCancel => matches!(
            to,
            OrderStatus::Cancelled | OrderStatus::Filled | OrderStatus::PartiallyFilled
        ),
        OrderStatus::Filled
        | OrderStatus::Cancelled
        | OrderStatus::Rejected
        | OrderStatus::Expired => false,
    }
}

/// Snapshot record tracked by the local OMS store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OmsOrder {
    pub order_id: String,
    pub client_order_id: Option<String>,
    pub account_id: String,
    pub ticker: String,
    pub venue: String,
    pub side: Side,
    pub qty_lots: i64,
    pub filled_qty_lots: i64,
    pub price: Option<String>,
    pub status: OrderStatus,
    pub created_at: Option<String>,
}

/// Filter for querying orders from `OmsStore`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OmsFilter {
    pub account_id: Option<String>,
    pub only_active: bool,
}

/// Result of reconciling local OMS memory against an authoritative broker snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    pub inserted: usize,
    pub updated: usize,
    pub pruned_stale: usize,
}

/// In-memory OMS store reconciled from authoritative broker snapshots (§14 / M8).
#[derive(Clone, Debug, Default)]
pub struct OmsStore {
    orders: BTreeMap<String, OmsOrder>,
}

impl OmsStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.orders.len()
    }

    pub fn is_empty(&self) -> bool {
        self.orders.is_empty()
    }

    pub fn get(&self, order_id: &str) -> Option<&OmsOrder> {
        self.orders.get(order_id)
    }

    /// Record a locally submitted pending order before the next broker snapshot arrives.
    pub fn upsert_local(&mut self, order: OmsOrder) {
        self.orders.insert(order.order_id.clone(), order);
    }

    /// Mark an active order as `PendingCancel` when a cancel request is in flight.
    pub fn mark_pending_cancel(&mut self, order_id: &str) -> bool {
        if let Some(existing) = self.orders.get_mut(order_id) {
            if can_transition(existing.status, OrderStatus::PendingCancel) {
                existing.status = OrderStatus::PendingCancel;
                return true;
            }
        }
        false
    }

    /// Reconcile local state with an authoritative broker snapshot (e.g. after reconnect).
    ///
    /// Broker records always win for matching `order_id`s. Any non-terminal local order
    /// absent from the broker snapshot (for the reconciled account scope) is pruned so
    /// stale UI memory never masquerades as live broker state.
    pub fn reconcile_snapshot(
        &mut self,
        broker_orders: Vec<OmsOrder>,
        account_scope: Option<&str>,
    ) -> ReconcileReport {
        let mut report = ReconcileReport::default();
        let mut seen = HashSet::with_capacity(broker_orders.len());

        for order in broker_orders {
            seen.insert(order.order_id.clone());
            match self.orders.get(&order.order_id) {
                None => {
                    report.inserted += 1;
                    self.orders.insert(order.order_id.clone(), order);
                }
                Some(prev) => {
                    if prev != &order {
                        report.updated += 1;
                        self.orders.insert(order.order_id.clone(), order);
                    }
                }
            }
        }

        let stale_ids: Vec<String> = self
            .orders
            .iter()
            .filter(|(id, existing)| {
                let in_scope = account_scope
                    .map(|acc| existing.account_id == acc)
                    .unwrap_or(true);
                in_scope && !seen.contains(*id) && !is_terminal_status(existing.status)
            })
            .map(|(id, _)| id.clone())
            .collect();

        for id in stale_ids {
            self.orders.remove(&id);
            report.pruned_stale += 1;
        }

        report
    }

    /// Return orders sorted newest-first, optionally filtered by account and active status.
    pub fn list(&self, filter: &OmsFilter) -> Vec<OmsOrder> {
        let mut out: Vec<OmsOrder> = self
            .orders
            .values()
            .filter(|order| {
                if let Some(ref acc) = filter.account_id {
                    if &order.account_id != acc {
                        return false;
                    }
                }
                if filter.only_active && is_terminal_status(order.status) {
                    return false;
                }
                true
            })
            .cloned()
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

    fn sample_order(id: &str, account_id: &str, status: OrderStatus, created_at: &str) -> OmsOrder {
        OmsOrder {
            order_id: id.into(),
            client_order_id: Some(format!("cli-{id}")),
            account_id: account_id.into(),
            ticker: "SBER".into(),
            venue: "MOEX".into(),
            side: Side::Buy,
            qty_lots: 1,
            filled_qty_lots: if status == OrderStatus::Filled { 1 } else { 0 },
            price: Some("270.00".into()),
            status,
            created_at: Some(created_at.into()),
        }
    }

    #[test]
    fn live_path_is_hard_off() {
        assert!(!live_trading_enabled());
    }

    #[test]
    fn oms_state_transitions_follow_spec_section_14() {
        assert!(can_transition(OrderStatus::PendingNew, OrderStatus::New));
        assert!(can_transition(
            OrderStatus::New,
            OrderStatus::PartiallyFilled
        ));
        assert!(can_transition(
            OrderStatus::PartiallyFilled,
            OrderStatus::Filled
        ));
        assert!(can_transition(OrderStatus::New, OrderStatus::PendingCancel));
        assert!(can_transition(
            OrderStatus::PendingCancel,
            OrderStatus::Cancelled
        ));
        assert!(can_transition(
            OrderStatus::PendingCancel,
            OrderStatus::Filled
        ));

        // Terminal states cannot reopen.
        assert!(!can_transition(OrderStatus::Filled, OrderStatus::Cancelled));
        assert!(!can_transition(OrderStatus::Cancelled, OrderStatus::New));
        assert!(!can_transition(OrderStatus::Rejected, OrderStatus::New));
        assert!(!can_transition(OrderStatus::Expired, OrderStatus::New));

        assert!(can_cancel_status(OrderStatus::New));
        assert!(can_cancel_status(OrderStatus::PartiallyFilled));
        assert!(!can_cancel_status(OrderStatus::Filled));
        assert!(!can_cancel_status(OrderStatus::Cancelled));
    }

    #[test]
    fn reconcile_snapshot_updates_and_prunes_stale_non_terminal_orders() {
        let mut oms = OmsStore::new();
        oms.upsert_local(sample_order(
            "ord-1",
            "acc-1",
            OrderStatus::PendingNew,
            "2026-12-24T10:00:00Z",
        ));
        oms.upsert_local(sample_order(
            "ord-stale",
            "acc-1",
            OrderStatus::New,
            "2026-12-24T09:55:00Z",
        ));
        oms.upsert_local(sample_order(
            "ord-done",
            "acc-1",
            OrderStatus::Filled,
            "2026-12-24T09:00:00Z",
        ));
        oms.upsert_local(sample_order(
            "ord-other",
            "acc-2",
            OrderStatus::New,
            "2026-12-24T09:50:00Z",
        ));

        let report = oms.reconcile_snapshot(
            vec![
                sample_order("ord-1", "acc-1", OrderStatus::New, "2026-12-24T10:00:00Z"),
                sample_order(
                    "ord-2",
                    "acc-1",
                    OrderStatus::PartiallyFilled,
                    "2026-12-24T10:05:00Z",
                ),
            ],
            Some("acc-1"),
        );

        assert_eq!(report.inserted, 1);
        assert_eq!(report.updated, 1);
        assert_eq!(report.pruned_stale, 1);
        assert_eq!(oms.get("ord-1").unwrap().status, OrderStatus::New);
        assert!(
            oms.get("ord-stale").is_none(),
            "stale active order must be pruned"
        );
        assert!(
            oms.get("ord-done").is_some(),
            "historical terminal order stays"
        );
        assert!(
            oms.get("ord-other").is_some(),
            "other account out of scope stays"
        );
    }

    #[test]
    fn list_filters_by_account_and_active_status_newest_first() {
        let mut oms = OmsStore::new();
        oms.upsert_local(sample_order(
            "ord-1",
            "acc-1",
            OrderStatus::New,
            "2026-12-24T10:00:00Z",
        ));
        oms.upsert_local(sample_order(
            "ord-2",
            "acc-1",
            OrderStatus::Filled,
            "2026-12-24T10:10:00Z",
        ));
        oms.upsert_local(sample_order(
            "ord-3",
            "acc-2",
            OrderStatus::New,
            "2026-12-24T10:20:00Z",
        ));

        let active_acc1 = oms.list(&OmsFilter {
            account_id: Some("acc-1".into()),
            only_active: true,
        });
        assert_eq!(active_acc1.len(), 1);
        assert_eq!(active_acc1[0].order_id, "ord-1");

        let all = oms.list(&OmsFilter::default());
        assert_eq!(
            all.iter().map(|o| o.order_id.as_str()).collect::<Vec<_>>(),
            vec!["ord-3", "ord-2", "ord-1"]
        );
    }

    #[test]
    fn mark_pending_cancel_only_applies_to_cancellable_orders() {
        let mut oms = OmsStore::new();
        oms.upsert_local(sample_order(
            "ord-1",
            "acc-1",
            OrderStatus::New,
            "2026-12-24T10:00:00Z",
        ));
        oms.upsert_local(sample_order(
            "ord-2",
            "acc-1",
            OrderStatus::Filled,
            "2026-12-24T10:05:00Z",
        ));

        assert!(oms.mark_pending_cancel("ord-1"));
        assert_eq!(oms.get("ord-1").unwrap().status, OrderStatus::PendingCancel);
        assert!(!oms.mark_pending_cancel("ord-2"));
        assert_eq!(oms.get("ord-2").unwrap().status, OrderStatus::Filled);
    }
}
