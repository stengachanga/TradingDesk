//! HTTP routes for the loopback feed.
//! `GET /api/orders` reads active/recent sandbox orders for the blotter.
//! `POST /api/place` and `POST /api/cancel` reach the sandbox only when the explicit
//! opt-in `TINVEST_SANDBOX_LIVE=1` is set. The production host stays closed.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FeedRoute {
    Quotes,
    Stream,
    Status,
    Orders,
    Accounts,
    Portfolio { account_id: Option<String> },
    Candles { ticker: String, interval: String },
    Instrument { ticker: String },
    Preview,
    Place,
    Cancel,
    NotFound,
}

pub fn classify_request(method: &str, target: &str) -> FeedRoute {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    match (method, path) {
        ("GET" | "HEAD", "/api/quotes") => FeedRoute::Quotes,
        ("GET" | "HEAD", "/api/status") => FeedRoute::Status,
        ("GET" | "HEAD", "/api/stream") => FeedRoute::Stream,
        ("GET" | "HEAD", "/api/orders") => FeedRoute::Orders,
        ("GET" | "HEAD", "/api/accounts") => FeedRoute::Accounts,
        ("GET" | "HEAD", "/api/portfolio") => FeedRoute::Portfolio {
            account_id: query_value(query, "accountId").filter(|v| !v.is_empty()),
        },
        ("GET" | "HEAD", "/api/candles") => FeedRoute::Candles {
            ticker: query_value(query, "ticker").unwrap_or_default(),
            interval: query_value(query, "interval").unwrap_or_else(|| "D".into()),
        },
        ("GET" | "HEAD", "/api/instrument") => FeedRoute::Instrument {
            ticker: query_value(query, "ticker").unwrap_or_default(),
        },
        ("POST", "/api/preview") => FeedRoute::Preview,
        ("POST", "/api/place") => FeedRoute::Place,
        ("POST", "/api/cancel") => FeedRoute::Cancel,
        _ => FeedRoute::NotFound,
    }
}

fn query_value(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (name, value) = pair.split_once('=')?;
        (name == key).then(|| value.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_paths_are_not_routes() {
        for target in ["/api/order", "/api/orders", "/api/preview/place"] {
            assert_eq!(
                classify_request("POST", target),
                FeedRoute::NotFound,
                "{target}"
            );
        }
    }

    #[test]
    fn place_and_cancel_routes_are_explicit_and_other_order_paths_are_absent() {
        assert_eq!(classify_request("POST", "/api/place"), FeedRoute::Place);
        assert_eq!(classify_request("POST", "/api/cancel"), FeedRoute::Cancel);
        assert_eq!(classify_request("POST", "/api/order"), FeedRoute::NotFound);
        assert_eq!(classify_request("GET", "/api/place"), FeedRoute::NotFound);
        assert_eq!(classify_request("GET", "/api/cancel"), FeedRoute::NotFound);
    }

    #[test]
    fn orders_route_is_read_only_get_or_head() {
        assert_eq!(classify_request("GET", "/api/orders"), FeedRoute::Orders);
        assert_eq!(classify_request("HEAD", "/api/orders"), FeedRoute::Orders);
        assert_eq!(
            classify_request("GET", "/api/orders?accountId=abc"),
            FeedRoute::Orders
        );
        assert_eq!(classify_request("POST", "/api/orders"), FeedRoute::NotFound);
        assert_eq!(
            classify_request("DELETE", "/api/orders"),
            FeedRoute::NotFound
        );
    }

    #[test]
    fn accounts_and_portfolio_routes_are_read_only() {
        assert_eq!(
            classify_request("GET", "/api/accounts"),
            FeedRoute::Accounts
        );
        assert_eq!(
            classify_request("HEAD", "/api/accounts"),
            FeedRoute::Accounts
        );
        assert_eq!(
            classify_request("POST", "/api/accounts"),
            FeedRoute::NotFound
        );
        assert_eq!(
            classify_request("GET", "/api/portfolio"),
            FeedRoute::Portfolio { account_id: None }
        );
        assert_eq!(
            classify_request("GET", "/api/portfolio?accountId="),
            FeedRoute::Portfolio { account_id: None }
        );
        assert_eq!(
            classify_request("GET", "/api/portfolio?accountId=acc-99"),
            FeedRoute::Portfolio {
                account_id: Some("acc-99".into()),
            }
        );
        assert_eq!(
            classify_request("POST", "/api/portfolio"),
            FeedRoute::NotFound
        );
        assert_eq!(
            classify_request("DELETE", "/api/portfolio"),
            FeedRoute::NotFound
        );
    }

    #[test]
    fn preview_and_candles_are_explicit() {
        assert_eq!(classify_request("POST", "/api/preview"), FeedRoute::Preview);
        assert_eq!(
            classify_request("GET", "/api/candles?ticker=SBER&interval=D"),
            FeedRoute::Candles {
                ticker: "SBER".into(),
                interval: "D".into(),
            }
        );
    }
}
