//! HTTP routes for the loopback feed.
//! `GET /api/orders` reads active/recent sandbox orders for the blotter.
//! `POST /api/place` and `POST /api/cancel` reach the sandbox only when the explicit
//! opt-in `TINVEST_SANDBOX_LIVE=1` is set. The production host stays closed.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FeedRoute {
    Quotes,
    Stream,
    Status,
    Orders {
        account_id: Option<String>,
        account_key: Option<String>,
    },
    Accounts,
    Portfolio {
        account_id: Option<String>,
        account_key: Option<String>,
    },
    Candles {
        ticker: String,
        interval: String,
        venue: Option<String>,
        account_key: Option<String>,
    },
    Instrument {
        ticker: String,
        venue: Option<String>,
        account_key: Option<String>,
    },
    OrderBook {
        ticker: String,
        venue: Option<String>,
        depth: i32,
        account_key: Option<String>,
    },
    /// P6-1 review: unary BBO quote for a ccxt account (W-watch bid/ask, chart BBO).
    Quote {
        ticker: String,
        venue: Option<String>,
        account_key: Option<String>,
    },
    InstrumentSearch {
        query: Option<String>,
        ticker: Option<String>,
        isin: Option<String>,
        venue: Option<String>,
        kind: Option<String>,
        limit: Option<usize>,
        account_key: Option<String>,
    },
    Preview,
    Place,
    PreviewModify,
    Modify,
    Cancel,
    Brokers,
    Connections,
    ConnectionsCreate,
    ConnectionsLive,
    ConnectionsDelete {
        connection_id: Option<String>,
    },
    /// V2-4: SSE stream registered in the shared quote hub for one window.
    HubStream {
        window_id: Option<String>,
    },
    /// V2-4: quote hub counters (subscribers vs upstream streams).
    QuoteHub,
    /// V2-4: current colour-channel instruments shared by all windows.
    WindowLinks,
    /// V2-4: publish a colour-channel change from one window.
    WindowLinksUpdate,
    /// V2-6: read-only portfolio analytics. `view` is summary | equity-curve | allocation | pnl.
    Analytics {
        view: String,
        query: String,
    },
    /// V2-6: pull operations and record portfolio snapshots into the local history.
    AnalyticsSync,
    /// V2-6: store FX rates used for base-currency conversion.
    AnalyticsFxRates,
    /// P4-1: list robot processes.
    Robots,
    /// P4-1: start the sidecar on one accountKey.
    RobotsStart,
    /// P4-1: stop the sidecar.
    RobotsStop,
    /// P4-2: allowedTickers, maxQtyLots, maxLoss, robotEnabled.
    RobotsConfig,
    /// P4-3: stop every robot and cancel its working orders when live allows.
    RobotsKill,
    /// P4-4: robot event log.
    RobotsLog,
    /// R-11: local trade journal (SQLite executions + FIFO realized P&L).
    Trades {
        query: String,
    },
    /// R-11: pull fills from connected brokers into the local trade journal.
    TradesSync,
    /// P6-3: list built-in backtest strategies and parameter schemas.
    BacktestStrategies,
    /// P6-3: run a deterministic historical backtest (read-only, never places orders).
    BacktestRun,
    /// P6-3: poll status / progress / result of a backtest job.
    BacktestStatus {
        job_id: Option<String>,
    },
    /// P6-3: cooperatively cancel a running backtest job.
    BacktestCancel,
    NotFound,
}

pub fn classify_request(method: &str, target: &str) -> FeedRoute {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    match (method, path) {
        ("GET" | "HEAD", "/api/quotes") => FeedRoute::Quotes,
        ("GET" | "HEAD", "/api/status") => FeedRoute::Status,
        ("GET" | "HEAD", "/api/stream") => FeedRoute::Stream,
        ("GET" | "HEAD", "/api/hub/stream") => FeedRoute::HubStream {
            window_id: query_value(query, "window").filter(|v| !v.is_empty()),
        },
        ("GET" | "HEAD", "/api/quote-hub") => FeedRoute::QuoteHub,
        ("GET" | "HEAD", "/api/windows/links") => FeedRoute::WindowLinks,
        ("POST", "/api/windows/links") => FeedRoute::WindowLinksUpdate,
        ("GET" | "HEAD", "/api/orders") => FeedRoute::Orders {
            account_id: query_value(query, "accountId").filter(|v| !v.is_empty()),
            account_key: query_value(query, "accountKey").filter(|v| !v.is_empty()),
        },
        ("GET" | "HEAD", "/api/accounts") => FeedRoute::Accounts,
        ("GET" | "HEAD", "/api/portfolio") => FeedRoute::Portfolio {
            account_id: query_value(query, "accountId").filter(|v| !v.is_empty()),
            account_key: query_value(query, "accountKey").filter(|v| !v.is_empty()),
        },
        ("GET" | "HEAD", "/api/candles") => FeedRoute::Candles {
            ticker: query_value(query, "ticker").unwrap_or_default(),
            interval: query_value(query, "interval").unwrap_or_else(|| "D".into()),
            venue: query_value(query, "venue").filter(|v| !v.is_empty()),
            account_key: query_value(query, "accountKey").filter(|v| !v.is_empty()),
        },
        ("GET" | "HEAD", "/api/quote") => FeedRoute::Quote {
            ticker: query_value(query, "ticker").unwrap_or_default(),
            venue: query_value(query, "venue").filter(|v| !v.is_empty()),
            account_key: query_value(query, "accountKey").filter(|v| !v.is_empty()),
        },
        ("GET" | "HEAD", "/api/instrument") => FeedRoute::Instrument {
            ticker: query_value(query, "ticker").unwrap_or_default(),
            venue: query_value(query, "venue").filter(|v| !v.is_empty()),
            account_key: query_value(query, "accountKey").filter(|v| !v.is_empty()),
        },
        ("GET" | "HEAD", "/api/orderbook") => {
            let depth = query_value(query, "depth")
                .and_then(|v| v.parse::<i32>().ok())
                .unwrap_or(10)
                .clamp(1, 50);
            FeedRoute::OrderBook {
                ticker: query_value(query, "ticker").unwrap_or_default(),
                venue: query_value(query, "venue").filter(|v| !v.is_empty()),
                depth,
                account_key: query_value(query, "accountKey").filter(|v| !v.is_empty()),
            }
        }
        ("GET" | "HEAD", "/api/instruments/search") => FeedRoute::InstrumentSearch {
            query: query_value(query, "q")
                .or_else(|| query_value(query, "query"))
                .filter(|v| !v.is_empty()),
            ticker: query_value(query, "ticker").filter(|v| !v.is_empty()),
            isin: query_value(query, "isin").filter(|v| !v.is_empty()),
            venue: query_value(query, "venue").filter(|v| !v.is_empty()),
            kind: query_value(query, "kind").filter(|v| !v.is_empty()),
            limit: query_value(query, "limit").and_then(|v| v.parse::<usize>().ok()),
            account_key: query_value(query, "accountKey").filter(|v| !v.is_empty()),
        },
        ("POST", "/api/preview") => FeedRoute::Preview,
        ("POST", "/api/place") => FeedRoute::Place,
        ("POST", "/api/orders/modify/preview") => FeedRoute::PreviewModify,
        ("POST", "/api/orders/modify") => FeedRoute::Modify,
        ("POST", "/api/cancel") => FeedRoute::Cancel,
        ("GET" | "HEAD", "/api/brokers") => FeedRoute::Brokers,
        ("GET" | "HEAD", "/api/connections") => FeedRoute::Connections,
        ("POST", "/api/connections") => FeedRoute::ConnectionsCreate,
        ("POST", "/api/connections/live") => FeedRoute::ConnectionsLive,
        ("DELETE" | "POST", "/api/connections/delete") => FeedRoute::ConnectionsDelete {
            connection_id: query_value(query, "connectionId").filter(|v| !v.is_empty()),
        },
        ("GET" | "HEAD", "/api/analytics/summary") => FeedRoute::Analytics {
            view: "summary".into(),
            query: query.to_string(),
        },
        ("GET" | "HEAD", "/api/analytics/equity-curve") => FeedRoute::Analytics {
            view: "equity-curve".into(),
            query: query.to_string(),
        },
        ("GET" | "HEAD", "/api/analytics/allocation") => FeedRoute::Analytics {
            view: "allocation".into(),
            query: query.to_string(),
        },
        ("GET" | "HEAD", "/api/analytics/pnl") => FeedRoute::Analytics {
            view: "pnl".into(),
            query: query.to_string(),
        },
        ("POST", "/api/analytics/sync") => FeedRoute::AnalyticsSync,
        ("POST", "/api/analytics/fx-rates") => FeedRoute::AnalyticsFxRates,
        ("GET" | "HEAD", "/api/robots") => FeedRoute::Robots,
        ("POST", "/api/robots/start") => FeedRoute::RobotsStart,
        ("POST", "/api/robots/stop") => FeedRoute::RobotsStop,
        ("POST", "/api/robots/config") => FeedRoute::RobotsConfig,
        ("POST", "/api/robots/kill") => FeedRoute::RobotsKill,
        ("GET" | "HEAD", "/api/robots/log") => FeedRoute::RobotsLog,
        ("GET" | "HEAD", "/api/trades") => FeedRoute::Trades {
            query: query.to_string(),
        },
        ("POST", "/api/trades/sync") => FeedRoute::TradesSync,
        ("GET" | "HEAD", "/api/backtest/strategies") => FeedRoute::BacktestStrategies,
        ("POST", "/api/backtest/run") => FeedRoute::BacktestRun,
        ("GET" | "HEAD", "/api/backtest/status") => FeedRoute::BacktestStatus {
            job_id: query_value(query, "jobId").filter(|v| !v.is_empty()),
        },
        ("POST", "/api/backtest/cancel") => FeedRoute::BacktestCancel,
        _ => FeedRoute::NotFound,
    }
}

fn query_value(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (name, value) = pair.split_once('=')?;
        (name == key).then(|| percent_decode(value))
    })
}

/// Decode URL percent-encoded query values (including UTF-8 Cyrillic and `+` spaces).
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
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
        assert_eq!(
            classify_request("GET", "/api/orders"),
            FeedRoute::Orders {
                account_id: None,
                account_key: None
            }
        );
        assert_eq!(
            classify_request("HEAD", "/api/orders"),
            FeedRoute::Orders {
                account_id: None,
                account_key: None
            }
        );
        assert_eq!(
            classify_request("GET", "/api/orders?accountId=abc"),
            FeedRoute::Orders {
                account_id: Some("abc".into()),
                account_key: None,
            }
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
            FeedRoute::Portfolio {
                account_id: None,
                account_key: None
            }
        );
        assert_eq!(
            classify_request("GET", "/api/portfolio?accountId="),
            FeedRoute::Portfolio {
                account_id: None,
                account_key: None
            }
        );
        assert_eq!(
            classify_request("GET", "/api/portfolio?accountId=acc-99"),
            FeedRoute::Portfolio {
                account_id: Some("acc-99".into()),
                account_key: None,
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
    fn instrument_search_and_card_routes_decode_queries() {
        assert_eq!(
            classify_request(
                "GET",
                "/api/instruments/search?q=%D0%A1%D0%B1%D0%B5%D1%80&venue=MOEX&kind=share&limit=25"
            ),
            FeedRoute::InstrumentSearch {
                query: Some("Сбер".into()),
                ticker: None,
                isin: None,
                venue: Some("MOEX".into()),
                kind: Some("share".into()),
                limit: Some(25),
                account_key: None,
            }
        );
        assert_eq!(
            classify_request("GET", "/api/instrument?ticker=SBER&venue=MOEX"),
            FeedRoute::Instrument {
                ticker: "SBER".into(),
                venue: Some("MOEX".into()),
                account_key: None,
            }
        );
        assert_eq!(
            classify_request("POST", "/api/instruments/search?q=SBER"),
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
                venue: None,
                account_key: None,
            }
        );
    }

    #[test]
    fn orderbook_route_is_read_only_get_with_default_depth() {
        assert_eq!(
            classify_request("GET", "/api/orderbook?ticker=SBER&venue=MOEX"),
            FeedRoute::OrderBook {
                ticker: "SBER".into(),
                venue: Some("MOEX".into()),
                depth: 10,
                account_key: None,
            }
        );
        assert_eq!(
            classify_request("GET", "/api/orderbook?ticker=SBER&depth=25"),
            FeedRoute::OrderBook {
                ticker: "SBER".into(),
                venue: None,
                depth: 25,
                account_key: None,
            }
        );
        assert_eq!(
            classify_request("POST", "/api/orderbook"),
            FeedRoute::NotFound
        );
    }

    #[test]
    fn broker_catalog_route_is_read_only() {
        assert_eq!(classify_request("GET", "/api/brokers"), FeedRoute::Brokers);
        assert_eq!(
            classify_request("POST", "/api/brokers"),
            FeedRoute::NotFound
        );
    }

    #[test]
    fn robot_routes_are_explicit() {
        assert_eq!(classify_request("GET", "/api/robots"), FeedRoute::Robots);
        assert_eq!(
            classify_request("POST", "/api/robots/start"),
            FeedRoute::RobotsStart
        );
        assert_eq!(
            classify_request("POST", "/api/robots/stop"),
            FeedRoute::RobotsStop
        );
        assert_eq!(
            classify_request("POST", "/api/robots/config"),
            FeedRoute::RobotsConfig
        );
        assert_eq!(
            classify_request("POST", "/api/robots/kill"),
            FeedRoute::RobotsKill
        );
        assert_eq!(
            classify_request("GET", "/api/robots/log"),
            FeedRoute::RobotsLog
        );
        assert_eq!(classify_request("POST", "/api/robots"), FeedRoute::NotFound);
        assert_eq!(
            classify_request("GET", "/api/robots/start"),
            FeedRoute::NotFound
        );
    }
}
