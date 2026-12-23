//! HTTP routes for the loopback feed. `POST /api/place` and `POST /api/cancel` exist,
//! but they reach the sandbox only when the explicit opt-in `TINVEST_SANDBOX_LIVE=1` is set.
//! The production host stays closed.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FeedRoute {
    Quotes,
    Stream,
    Status,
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
    fn place_route_is_explicit_and_other_order_paths_are_absent() {
        assert_eq!(classify_request("POST", "/api/place"), FeedRoute::Place);
        assert_eq!(classify_request("POST", "/api/order"), FeedRoute::NotFound);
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
