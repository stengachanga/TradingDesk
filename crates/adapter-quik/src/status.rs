//! Map Trans2QUIK order status onto OMS states from spec §14.1.
//!
//! Trans2QUIK: `1` active, `2` cancelled, otherwise filled. An active order
//! with a remaining balance below the original quantity is partially filled.

use desk_core::OrderStatus;

pub fn map_order_status(n_status: i32, qty: i64, balance: i64) -> OrderStatus {
    match n_status {
        1 if balance > 0 && qty > 0 && balance < qty => OrderStatus::PartiallyFilled,
        1 => OrderStatus::New,
        2 if balance > 0 && qty > 0 && balance < qty => OrderStatus::Cancelled,
        2 => OrderStatus::Cancelled,
        _ => OrderStatus::Filled,
    }
}

pub fn status_label(status: OrderStatus) -> &'static str {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trans2quik_status_matches_oms_states() {
        assert_eq!(map_order_status(1, 10, 10), OrderStatus::New);
        assert_eq!(map_order_status(1, 10, 4), OrderStatus::PartiallyFilled);
        assert_eq!(map_order_status(2, 10, 10), OrderStatus::Cancelled);
        assert_eq!(map_order_status(2, 10, 3), OrderStatus::Cancelled);
        assert_eq!(map_order_status(0, 10, 0), OrderStatus::Filled);
    }
}
