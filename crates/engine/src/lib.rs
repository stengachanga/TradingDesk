//! Engine: OMS state machine, broker snapshot reconciliation, and live-routing guard.
//!
//! Performs no broker I/O itself. After a reconnect, the authoritative order
//! snapshot comes from the broker adapter and reconciles local OMS state.

use std::collections::{BTreeMap, HashSet};

pub use desk_core::{AccountKey, InstrumentId, OrderStatus, Side, LIVE_TRADING_DEFAULT};

/// Whether this process will route live orders by default. Always `false`.
pub mod connections;
pub mod journal;
pub mod secrets;

pub use connections::{
    connections_path, data_dir, journal_path, ConnectionManager, ConnectionView, NewConnection,
    RoutedAccount, StoredConnection,
};
pub use journal::{JournalOrder, OrderJournal, TradeJournalFilter, TradeJournalRow};
pub use secrets::{
    redact_secrets, EnvSecretStore, KeyringSecretStore, LayeredSecretStore, MemorySecretStore,
    Secret, SecretStore, SecretStoreError,
};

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
    /// Orders scoped by `AccountKey` (V2-1). Separate from the legacy single-account map,
    /// so identical broker `order_id`s on different accounts never collide.
    scoped: BTreeMap<(AccountKey, String), OmsOrder>,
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

    // ----- Multi-account scope (V2-1) -----

    /// Number of orders stored under any `AccountKey`.
    pub fn scoped_len(&self) -> usize {
        self.scoped.len()
    }

    pub fn get_for_account(&self, account: &AccountKey, order_id: &str) -> Option<&OmsOrder> {
        self.scoped.get(&(account.clone(), order_id.to_string()))
    }

    /// Record a locally submitted order for one account.
    pub fn upsert_local_for_account(&mut self, account: &AccountKey, mut order: OmsOrder) {
        order.account_id = account.account_id().to_string();
        self.scoped
            .insert((account.clone(), order.order_id.clone()), order);
    }

    /// Mark an active order of one account as `PendingCancel`.
    pub fn mark_pending_cancel_for_account(
        &mut self,
        account: &AccountKey,
        order_id: &str,
    ) -> bool {
        if let Some(existing) = self
            .scoped
            .get_mut(&(account.clone(), order_id.to_string()))
        {
            if can_transition(existing.status, OrderStatus::PendingCancel) {
                existing.status = OrderStatus::PendingCancel;
                return true;
            }
        }
        false
    }

    /// Reconcile the snapshot of exactly one account. Orders of other `AccountKey`s
    /// (including the same `accountId` on another connection or broker) are never
    /// inserted, updated or pruned.
    pub fn reconcile_snapshot_for_account(
        &mut self,
        account: &AccountKey,
        broker_orders: Vec<OmsOrder>,
    ) -> ReconcileReport {
        let mut report = ReconcileReport::default();
        let mut seen = HashSet::with_capacity(broker_orders.len());

        for mut order in broker_orders {
            order.account_id = account.account_id().to_string();
            seen.insert(order.order_id.clone());
            let key = (account.clone(), order.order_id.clone());
            match self.scoped.get(&key) {
                None => {
                    report.inserted += 1;
                    self.scoped.insert(key, order);
                }
                Some(prev) => {
                    if prev != &order {
                        report.updated += 1;
                        self.scoped.insert(key, order);
                    }
                }
            }
        }

        let stale: Vec<(AccountKey, String)> = self
            .scoped
            .iter()
            .filter(|((acc, id), existing)| {
                acc == account && !seen.contains(id) && !is_terminal_status(existing.status)
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in stale {
            self.scoped.remove(&key);
            report.pruned_stale += 1;
        }
        report
    }

    /// Orders of one account, newest first.
    pub fn list_for_account(&self, account: &AccountKey, only_active: bool) -> Vec<OmsOrder> {
        let mut out: Vec<OmsOrder> = self
            .scoped
            .iter()
            .filter(|((acc, _), order)| {
                acc == account && !(only_active && is_terminal_status(order.status))
            })
            .map(|(_, order)| order.clone())
            .collect();
        out.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.order_id.cmp(&a.order_id))
        });
        out
    }

    /// Every scoped order across accounts, newest first (aggregate "all accounts" view).
    pub fn list_all_accounts(&self, only_active: bool) -> Vec<(AccountKey, OmsOrder)> {
        let mut out: Vec<(AccountKey, OmsOrder)> = self
            .scoped
            .iter()
            .filter(|(_, order)| !(only_active && is_terminal_status(order.status)))
            .map(|((acc, _), order)| (acc.clone(), order.clone()))
            .collect();
        out.sort_by(|a, b| {
            b.1.created_at
                .cmp(&a.1.created_at)
                .then_with(|| b.1.order_id.cmp(&a.1.order_id))
                .then_with(|| a.0.cmp(&b.0))
        });
        out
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

    fn key(connection: &str, broker: desk_core::BrokerId, account: &str) -> AccountKey {
        AccountKey::new(
            desk_core::ConnectionId::parse(connection).unwrap(),
            broker,
            account,
        )
        .unwrap()
    }

    #[test]
    fn scoped_oms_isolates_same_order_id_across_accounts_and_brokers() {
        use desk_core::BrokerId;
        let a = key("conn-a", BrokerId::TInvest, "acc-1");
        let b = key("conn-b", BrokerId::TInvest, "acc-1");
        let f = key("conn-f", BrokerId::Finam, "acc-1");
        let mut oms = OmsStore::new();
        oms.upsert_local_for_account(
            &a,
            sample_order("ord-1", "x", OrderStatus::New, "2026-12-27T10:00:00Z"),
        );
        oms.upsert_local_for_account(
            &b,
            sample_order("ord-1", "x", OrderStatus::New, "2026-12-27T10:00:00Z"),
        );
        oms.upsert_local_for_account(
            &f,
            sample_order("ord-1", "x", OrderStatus::Filled, "2026-12-27T10:00:00Z"),
        );
        assert_eq!(oms.scoped_len(), 3);

        assert!(oms.mark_pending_cancel_for_account(&a, "ord-1"));
        assert_eq!(
            oms.get_for_account(&a, "ord-1").unwrap().status,
            OrderStatus::PendingCancel
        );
        assert_eq!(
            oms.get_for_account(&b, "ord-1").unwrap().status,
            OrderStatus::New
        );
        assert_eq!(
            oms.get_for_account(&f, "ord-1").unwrap().status,
            OrderStatus::Filled
        );
        assert_eq!(
            oms.get_for_account(&a, "ord-1").unwrap().account_id,
            "acc-1"
        );

        // Snapshot of account b with no orders prunes only b.
        let report = oms.reconcile_snapshot_for_account(&b, vec![]);
        assert_eq!(report.pruned_stale, 1);
        assert!(oms.get_for_account(&b, "ord-1").is_none());
        assert!(oms.get_for_account(&a, "ord-1").is_some());
        assert!(oms.get_for_account(&f, "ord-1").is_some());

        assert_eq!(oms.list_for_account(&a, true).len(), 1);
        assert_eq!(oms.list_for_account(&f, true).len(), 0);
        assert_eq!(oms.list_for_account(&f, false).len(), 1);
        assert_eq!(oms.list_all_accounts(false).len(), 2);
        // Legacy unscoped map is untouched by scoped writes.
        assert!(oms.is_empty());
    }

    #[test]
    fn scoped_reconcile_updates_and_keeps_terminal_history() {
        use desk_core::BrokerId;
        let a = key("conn-a", BrokerId::TInvest, "acc-1");
        let mut oms = OmsStore::new();
        oms.upsert_local_for_account(
            &a,
            sample_order(
                "done",
                "acc-1",
                OrderStatus::Cancelled,
                "2026-12-27T09:00:00Z",
            ),
        );
        oms.upsert_local_for_account(
            &a,
            sample_order(
                "live",
                "acc-1",
                OrderStatus::PendingNew,
                "2026-12-27T10:00:00Z",
            ),
        );
        let report = oms.reconcile_snapshot_for_account(
            &a,
            vec![sample_order(
                "live",
                "acc-1",
                OrderStatus::New,
                "2026-12-27T10:00:00Z",
            )],
        );
        assert_eq!(report.updated, 1);
        assert_eq!(report.pruned_stale, 0);
        assert_eq!(
            oms.get_for_account(&a, "done").unwrap().status,
            OrderStatus::Cancelled
        );
        assert_eq!(
            oms.get_for_account(&a, "live").unwrap().status,
            OrderStatus::New
        );
    }
}
