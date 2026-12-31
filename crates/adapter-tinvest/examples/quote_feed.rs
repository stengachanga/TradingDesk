//! Loopback quote feed. The browser talks to Vite, which proxies /api here.

use std::sync::Arc;

use desk_adapter_tinvest::{
    classify_adapter_error, classify_request, load_candles, load_instrument_card, load_orderbook,
    load_sandbox_token, new_session_blotter, parse_instrument_kind, run_quote_stream,
    sandbox_live_opt_in, search_instruments, snapshot, BoardHandle, FeedRoute,
    InstrumentSearchFilter, MarketStreamEvent, SessionBlotterHandle,
};
use desk_backend::DeskBackend;
use desk_core::{ApiError, ErrorCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, RwLock};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let board: BoardHandle = Arc::new(RwLock::new(Default::default()));
    let (notify, _) = broadcast::channel(32);
    let (market_tx, _) = broadcast::channel::<MarketStreamEvent>(128);
    let stream_board = board.clone();
    let stream_notify = notify.clone();
    let stream_market = market_tx.clone();
    let blotter = new_session_blotter();
    let backend = Arc::new(DeskBackend::from_env());
    backend.bind_robot_engine();
    let loss_backend = backend.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(2));
        loop {
            tick.tick().await;
            let _ = loss_backend.robots_snapshot().await;
        }
    });
    tokio::spawn(async move {
        run_quote_stream(stream_board, stream_notify, Some(stream_market)).await;
    });

    // V2-4 shared quote hub: the single upstream stream feeds the hub once, and
    // the hub fans frames out to every window (bounded per-subscriber queues).
    {
        let hub = &backend.windows.quotes;
        hub.mark_upstream_stream_started();
        for (ticker, _) in desk_adapter_tinvest::WATCH {
            hub.register_upstream_subscription(&format!("{ticker}@MOEX"));
        }
    }
    let bridge_backend = backend.clone();
    let bridge_board = board.clone();
    let mut bridge_rx = notify.subscribe();
    tokio::spawn(async move {
        loop {
            match bridge_rx.recv().await {
                Ok(()) | Err(broadcast::error::RecvError::Lagged(_)) => {
                    let payload = current_json(&bridge_board).await;
                    let value = serde_json::from_str(&payload).unwrap_or(serde_json::Value::Null);
                    bridge_backend.windows.quotes.publish_quotes(value);
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    {
        let hub_backend = backend.clone();
        let mut market_rx = market_tx.subscribe();
        tokio::spawn(async move {
            loop {
                match market_rx.recv().await {
                    Ok(MarketStreamEvent::Orderbook(snapshot)) => {
                        hub_backend.windows.quotes.publish(
                            "orderbook",
                            serde_json::to_value(snapshot).unwrap_or_default(),
                        );
                    }
                    Ok(MarketStreamEvent::Trade(print)) => {
                        hub_backend
                            .windows
                            .quotes
                            .publish("trade", serde_json::to_value(print).unwrap_or_default());
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    let listener = TcpListener::bind("127.0.0.1:3921").await?;
    eprintln!("quote feed on http://127.0.0.1:3921");
    loop {
        let (socket, _) = listener.accept().await?;
        let board = board.clone();
        let notify = notify.clone();
        let blotter = blotter.clone();
        let backend = backend.clone();
        tokio::spawn(async move {
            if let Err(err) = handle(socket, board, notify, blotter, backend).await {
                eprintln!("feed client: {err}");
            }
        });
    }
}

async fn handle(
    mut socket: tokio::net::TcpStream,
    board: BoardHandle,
    notify: broadcast::Sender<()>,
    blotter: SessionBlotterHandle,
    backend: Arc<DeskBackend>,
) -> Result<(), std::io::Error> {
    let mut buf = vec![0_u8; 4096];
    let n = socket.read(&mut buf).await?;
    let text = String::from_utf8_lossy(&buf[..n]);
    let mut lines = text.lines();
    let request = lines.next().unwrap_or("");
    let mut parts = request.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    let cross_site = text.lines().any(|line| {
        let lower = line.to_ascii_lowercase();
        lower.starts_with("sec-fetch-site:")
            && !lower.contains("same-origin")
            && !lower.contains("none")
    });
    if cross_site {
        let err = ApiError::new(
            ErrorCode::PermissionDenied,
            "Кросс-сайтовые запросы к локальному feed запрещены.",
        );
        return write_api_error(&mut socket, &err).await;
    }
    match classify_request(method, target) {
        FeedRoute::Stream => {
            // Legacy SSE clients are subscribers of the same hub as well.
            let id = backend.windows.quotes.subscribe("legacy-stream");
            let result = write_stream(&mut socket, board, notify).await;
            backend.windows.quotes.unsubscribe(id);
            result
        }
        FeedRoute::HubStream { window_id } => {
            write_hub_stream(&mut socket, &backend, window_id.as_deref(), &board).await
        }
        FeedRoute::QuoteHub => write_json(&mut socket, 200, &backend.windows.quotes.stats()).await,
        FeedRoute::WindowLinks => {
            write_json(&mut socket, 200, &backend.windows.links.snapshot()).await
        }
        FeedRoute::WindowLinksUpdate => {
            let body = text.split("\r\n\r\n").nth(1).unwrap_or("");
            let result = backend.windows.links.update(body);
            if result.is_ok() {
                backend
                    .windows
                    .quotes
                    .publish("links", backend.windows.links.snapshot());
            }
            respond(&mut socket, result).await
        }
        FeedRoute::Quotes => {
            let body = current_json(&board).await;
            write_status(&mut socket, 200, "application/json", body.as_bytes()).await
        }
        FeedRoute::Orders {
            account_id,
            account_key,
        } => {
            write_orders(
                &mut socket,
                &backend,
                account_id.as_deref(),
                account_key.as_deref(),
                &blotter,
            )
            .await
        }
        FeedRoute::Accounts => write_accounts(&mut socket, &backend).await,
        FeedRoute::Portfolio {
            account_id,
            account_key,
        } => {
            write_portfolio(
                &mut socket,
                &backend,
                account_id.as_deref(),
                account_key.as_deref(),
            )
            .await
        }
        FeedRoute::Analytics { view, query } => {
            let params = desk_backend::analytics::AnalyticsParams::from_query(&query, |v| {
                desk_adapter_tinvest::percent_decode(v)
            });
            let result = match view.as_str() {
                "equity-curve" => backend.analytics_equity_curve(&params).await,
                "allocation" => backend.analytics_allocation(&params).await,
                "pnl" => backend.analytics_pnl(&params).await,
                _ => backend.analytics_summary(&params).await,
            };
            respond(&mut socket, result).await
        }
        FeedRoute::AnalyticsSync => {
            let body = text
                .split(
                    "

",
                )
                .nth(1)
                .unwrap_or("");
            respond(&mut socket, backend.analytics_sync(body).await).await
        }
        FeedRoute::AnalyticsFxRates => {
            let body = text
                .split(
                    "

",
                )
                .nth(1)
                .unwrap_or("");
            respond(&mut socket, backend.analytics_put_fx(body)).await
        }
        FeedRoute::Robots => write_json(&mut socket, 200, &backend.robots_snapshot().await).await,
        FeedRoute::RobotsStart => {
            let body = text.split("\r\n\r\n").nth(1).unwrap_or("");
            respond(&mut socket, backend.start_robot(body).await).await
        }
        FeedRoute::RobotsStop => {
            let body = text.split("\r\n\r\n").nth(1).unwrap_or("");
            respond(&mut socket, backend.stop_robot(body).await).await
        }
        FeedRoute::RobotsConfig => {
            let body = text.split("\r\n\r\n").nth(1).unwrap_or("");
            respond(&mut socket, backend.configure_robot(body)).await
        }
        FeedRoute::RobotsKill => respond(&mut socket, backend.kill_robots().await).await,
        FeedRoute::RobotsLog => write_json(&mut socket, 200, &backend.robot_log_json()).await,
        FeedRoute::Brokers => write_json(&mut socket, 200, &backend.brokers_json()).await,
        FeedRoute::Connections => write_json(&mut socket, 200, &backend.connections_json()).await,
        FeedRoute::ConnectionsCreate => {
            let body = text.split("\r\n\r\n").nth(1).unwrap_or("");
            respond(&mut socket, backend.add_connection(body)).await
        }
        FeedRoute::ConnectionsLive => {
            let body = text.split("\r\n\r\n").nth(1).unwrap_or("");
            respond(&mut socket, backend.set_connection_live(body)).await
        }
        FeedRoute::ConnectionsDelete { connection_id } => {
            let body = text.split("\r\n\r\n").nth(1).unwrap_or("");
            let id = connection_id.or_else(|| {
                serde_json::from_str::<serde_json::Value>(body)
                    .ok()
                    .and_then(|v| {
                        v.get("connectionId")
                            .and_then(|c| c.as_str())
                            .map(str::to_string)
                    })
            });
            let result = match id {
                Some(id) => backend.remove_connection(&id),
                None => Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    "Не указан connectionId.",
                )),
            };
            respond(&mut socket, result).await
        }
        FeedRoute::Candles {
            ticker,
            interval,
            venue,
            account_key,
        } => {
            write_candles(
                &mut socket,
                &backend,
                &ticker,
                &interval,
                venue.as_deref(),
                account_key.as_deref(),
            )
            .await
        }
        FeedRoute::Instrument {
            ticker,
            venue,
            account_key,
        } => {
            write_instrument(
                &mut socket,
                &backend,
                &ticker,
                venue.as_deref(),
                account_key.as_deref(),
            )
            .await
        }
        FeedRoute::OrderBook {
            ticker,
            venue,
            depth,
            account_key,
        } => {
            write_orderbook(
                &mut socket,
                &backend,
                &ticker,
                venue.as_deref(),
                depth,
                account_key.as_deref(),
            )
            .await
        }
        FeedRoute::InstrumentSearch {
            query,
            ticker,
            isin,
            venue,
            kind,
            limit,
            account_key,
        } => {
            write_instrument_search(
                &mut socket,
                &backend,
                InstrumentSearchWrite {
                    query,
                    ticker,
                    isin,
                    venue,
                    kind_raw: kind,
                    limit,
                    account_key,
                },
            )
            .await
        }
        FeedRoute::Status => {
            let body = serde_json::json!({
                "liveTrading": sandbox_live_opt_in(),
                "brokerEnv": "sandbox",
                "product": "Desk Terminal",
                "tokenConfigured": load_sandbox_token().is_ok(),
            });
            write_status(
                &mut socket,
                200,
                "application/json",
                body.to_string().as_bytes(),
            )
            .await
        }
        FeedRoute::Preview => {
            let body = text.split("\r\n\r\n").nth(1).unwrap_or("");
            write_preview(&mut socket, &backend, body).await
        }
        FeedRoute::Place => {
            let body = text.split("\r\n\r\n").nth(1).unwrap_or("");
            write_place(&mut socket, &backend, body).await
        }
        FeedRoute::Cancel => {
            let body = text.split("\r\n\r\n").nth(1).unwrap_or("");
            write_cancel(&mut socket, &backend, body, &blotter).await
        }
        FeedRoute::NotFound => {
            let err = ApiError::new(ErrorCode::NotFound, "Маршрут локального API не найден.");
            write_api_error(&mut socket, &err).await
        }
    }
}

async fn write_api_error(
    socket: &mut tokio::net::TcpStream,
    err: &ApiError,
) -> Result<(), std::io::Error> {
    let payload = serde_json::to_string(err).unwrap_or_else(|_| {
        "{\"isError\":true,\"code\":\"Internal\",\"message\":\"Ошибка сериализации ответа.\",\"retryable\":true}".into()
    });
    write_status(
        socket,
        err.http_status(),
        "application/json",
        payload.as_bytes(),
    )
    .await
}

/// `accountKey=all` means «Все счета» across brokers (V2-5).
fn is_all_scope(raw: Option<&str>) -> bool {
    raw.map(str::trim) == Some("all")
}

fn parse_key(raw: Option<&str>) -> Result<Option<desk_core::AccountKey>, ApiError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => desk_core::AccountKey::parse(raw).map(Some),
        None => Ok(None),
    }
}

async fn write_json(
    socket: &mut tokio::net::TcpStream,
    code: u16,
    body: &serde_json::Value,
) -> Result<(), std::io::Error> {
    write_status(
        socket,
        code,
        "application/json",
        body.to_string().as_bytes(),
    )
    .await
}

async fn respond(
    socket: &mut tokio::net::TcpStream,
    result: Result<serde_json::Value, ApiError>,
) -> Result<(), std::io::Error> {
    match result {
        Ok(body) => write_json(socket, 200, &body).await,
        Err(err) => write_api_error(socket, &err).await,
    }
}

async fn write_accounts(
    socket: &mut tokio::net::TcpStream,
    backend: &DeskBackend,
) -> Result<(), std::io::Error> {
    respond(socket, backend.accounts().await).await
}

async fn write_portfolio(
    socket: &mut tokio::net::TcpStream,
    backend: &DeskBackend,
    account_id: Option<&str>,
    account_key: Option<&str>,
) -> Result<(), std::io::Error> {
    let result = if is_all_scope(account_key) {
        backend.portfolio_all().await
    } else {
        match parse_key(account_key) {
            Ok(key) => backend.portfolio(key.as_ref(), account_id).await,
            Err(err) => Err(err),
        }
    };
    respond(socket, result).await
}

async fn write_orders(
    socket: &mut tokio::net::TcpStream,
    backend: &DeskBackend,
    account_id: Option<&str>,
    account_key: Option<&str>,
    blotter: &SessionBlotterHandle,
) -> Result<(), std::io::Error> {
    let session = |snapshot: Vec<desk_adapter_tinvest::SandboxOrder>, scope: Option<&str>| {
        reconcile_session_orders(blotter, snapshot, scope)
    };
    let result = if is_all_scope(account_key) {
        backend.orders_all(&session).await
    } else {
        match parse_key(account_key) {
            Ok(key) => backend.orders(key.as_ref(), account_id, &session).await,
            Err(err) => Err(err),
        }
    };
    respond(socket, result).await
}

async fn write_candles(
    socket: &mut tokio::net::TcpStream,
    backend: &DeskBackend,
    ticker: &str,
    interval: &str,
    venue: Option<&str>,
    account_key: Option<&str>,
) -> Result<(), std::io::Error> {
    if ticker.trim().is_empty() {
        let err = ApiError::new(ErrorCode::InvalidArgument, "Не указан тикер для свечей.")
            .with_detail("operation", "get_candles");
        return write_api_error(socket, &err).await;
    }
    match backend.quik_market_route(account_key).await {
        Ok(Some(adapter)) => {
            return respond(
                socket,
                backend.quik_candles(&adapter, ticker, venue, interval).await,
            )
            .await;
        }
        Err(err) => return write_api_error(socket, &err).await,
        Ok(None) => {}
    }
    match backend.transaq_market_route(account_key).await {
        Ok(Some(adapter)) => {
            return respond(
                socket,
                backend
                    .transaq_candles(&adapter, ticker, venue, interval)
                    .await,
            )
            .await;
        }
        Err(err) => return write_api_error(socket, &err).await,
        Ok(None) => {}
    }
    match load_candles(ticker, interval).await {
        Ok(bars) => {
            let body = serde_json::json!({ "items": bars });
            write_status(socket, 200, "application/json", body.to_string().as_bytes()).await
        }
        Err(err) => {
            eprintln!("candles failed ({ticker}, {interval}): {err}");
            let api_err = classify_adapter_error(&err, "get_candles").with_detail("ticker", ticker);
            write_api_error(socket, &api_err).await
        }
    }
}

async fn write_orderbook(
    socket: &mut tokio::net::TcpStream,
    backend: &DeskBackend,
    ticker: &str,
    venue: Option<&str>,
    depth: i32,
    account_key: Option<&str>,
) -> Result<(), std::io::Error> {
    match backend.quik_market_route(account_key).await {
        Ok(Some(adapter)) => {
            return respond(
                socket,
                backend
                    .quik_orderbook(&adapter, ticker, venue, depth)
                    .await,
            )
            .await;
        }
        Err(err) => return write_api_error(socket, &err).await,
        Ok(None) => {}
    }
    match backend.transaq_market_route(account_key).await {
        Ok(Some(adapter)) => {
            return respond(
                socket,
                backend
                    .transaq_orderbook(&adapter, ticker, venue, depth)
                    .await,
            )
            .await;
        }
        Err(err) => return write_api_error(socket, &err).await,
        Ok(None) => {}
    }
    if ticker.trim().is_empty() {
        let err = ApiError::new(ErrorCode::InvalidArgument, "Не указан тикер для стакана.")
            .with_detail("operation", "get_orderbook");
        return write_api_error(socket, &err).await;
    }
    match load_orderbook(ticker, venue, depth).await {
        Ok(book) => {
            write_status(
                socket,
                200,
                "application/json",
                serde_json::to_string(&book)
                    .unwrap_or_else(|_| "{}".into())
                    .as_bytes(),
            )
            .await
        }
        Err(err) => {
            eprintln!("orderbook failed ({ticker}): {:?}", err.code);
            write_api_error(socket, &err).await
        }
    }
}

async fn write_instrument(
    socket: &mut tokio::net::TcpStream,
    backend: &DeskBackend,
    ticker: &str,
    venue: Option<&str>,
    account_key: Option<&str>,
) -> Result<(), std::io::Error> {
    match backend.quik_market_route(account_key).await {
        Ok(Some(adapter)) => {
            return respond(
                socket,
                backend.quik_instrument(&adapter, ticker, venue).await,
            )
            .await;
        }
        Err(err) => return write_api_error(socket, &err).await,
        Ok(None) => {}
    }
    match backend.transaq_market_route(account_key).await {
        Ok(Some(adapter)) => {
            return respond(
                socket,
                backend.transaq_instrument(&adapter, ticker, venue).await,
            )
            .await;
        }
        Err(err) => return write_api_error(socket, &err).await,
        Ok(None) => {}
    }
    match load_instrument_card(ticker, venue).await {
        Ok(card) => {
            write_status(
                socket,
                200,
                "application/json",
                serde_json::to_string(&card)
                    .unwrap_or_else(|_| "{}".into())
                    .as_bytes(),
            )
            .await
        }
        Err(api_err) => {
            eprintln!("instrument failed ({ticker}): {:?}", api_err.code);
            write_api_error(socket, &api_err).await
        }
    }
}

struct InstrumentSearchWrite {
    query: Option<String>,
    ticker: Option<String>,
    isin: Option<String>,
    venue: Option<String>,
    kind_raw: Option<String>,
    limit: Option<usize>,
    account_key: Option<String>,
}

async fn write_instrument_search(
    socket: &mut tokio::net::TcpStream,
    backend: &DeskBackend,
    request: InstrumentSearchWrite,
) -> Result<(), std::io::Error> {
    let InstrumentSearchWrite {
        query,
        ticker,
        isin,
        venue,
        kind_raw,
        limit,
        account_key,
    } = request;
    let account_key = account_key.as_deref();
    match backend.quik_market_route(account_key).await {
        Ok(Some(adapter)) => {
            let q = query.clone().or(ticker.clone()).unwrap_or_default();
            return respond(socket, backend.quik_search(&adapter, &q, limit).await).await;
        }
        Err(err) => return write_api_error(socket, &err).await,
        Ok(None) => {}
    }
    match backend.transaq_market_route(account_key).await {
        Ok(Some(adapter)) => {
            let q = query.clone().or(ticker.clone()).unwrap_or_default();
            return respond(socket, backend.transaq_search(&adapter, &q, limit).await).await;
        }
        Err(err) => return write_api_error(socket, &err).await,
        Ok(None) => {}
    }
    let kind = match kind_raw.as_deref() {
        Some(raw) => match parse_instrument_kind(raw) {
            Some(parsed) => Some(parsed),
            None => {
                let err = ApiError::new(
                    ErrorCode::InvalidFilter,
                    format!("Неизвестный класс инструмента: {raw}."),
                )
                .with_detail("operation", "find_instruments");
                return write_api_error(socket, &err).await;
            }
        },
        None => None,
    };
    let filter = InstrumentSearchFilter {
        query,
        ticker,
        isin,
        venue,
        kind,
        limit,
    };
    match search_instruments(&filter).await {
        Ok(items) => {
            let body = serde_json::json!({ "items": items });
            write_status(socket, 200, "application/json", body.to_string().as_bytes()).await
        }
        Err(api_err) => {
            eprintln!("instrument search failed: {:?}", api_err.code);
            write_api_error(socket, &api_err).await
        }
    }
}

fn parse_body(body: &str, op: &str) -> Result<serde_json::Value, ApiError> {
    let value: serde_json::Value = serde_json::from_str(body).map_err(|_| {
        ApiError::new(
            ErrorCode::InvalidArgument,
            "Некорректное тело запроса: ожидается JSON-объект.",
        )
        .with_detail("operation", op)
    })?;
    if !value.is_object() {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "Некорректное тело запроса: ожидается JSON-объект.",
        )
        .with_detail("operation", op));
    }
    Ok(value)
}

async fn write_preview(
    socket: &mut tokio::net::TcpStream,
    backend: &DeskBackend,
    body: &str,
) -> Result<(), std::io::Error> {
    let result = match parse_body(body, "preview_order") {
        Ok(value) => backend.preview(&value).await,
        Err(err) => Err(err),
    };
    respond(socket, result).await
}

async fn write_place(
    socket: &mut tokio::net::TcpStream,
    backend: &DeskBackend,
    body: &str,
) -> Result<(), std::io::Error> {
    let result = match parse_body(body, "place_order") {
        Ok(value) => backend.place(&value).await,
        Err(err) => Err(err),
    };
    respond(socket, result).await
}

/// Reconcile the active broker snapshot through the session OMS and return
/// active orders plus orders cancelled earlier in this session.
fn reconcile_session_orders(
    blotter: &SessionBlotterHandle,
    snapshot: Vec<desk_adapter_tinvest::SandboxOrder>,
    account_id: Option<&str>,
) -> Vec<desk_adapter_tinvest::SandboxOrder> {
    let mut guard = blotter
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.reconcile_snapshot(snapshot, account_id);
    guard.list(account_id)
}

async fn write_cancel(
    socket: &mut tokio::net::TcpStream,
    backend: &DeskBackend,
    body: &str,
    blotter: &SessionBlotterHandle,
) -> Result<(), std::io::Error> {
    let value = match parse_body(body, "cancel_order") {
        Ok(value) => value,
        Err(err) => return write_api_error(socket, &err).await,
    };
    let before = |order_id: &str| {
        let mut guard = blotter.lock().unwrap_or_else(|p| p.into_inner());
        guard.mark_pending_cancel(order_id);
    };
    let lookup = |order_id: &str| {
        let mut guard = blotter.lock().unwrap_or_else(|p| p.into_inner());
        guard.record_cancelled(order_id);
        guard.view(order_id)
    };
    respond(socket, backend.cancel(&value, &before, &lookup).await).await
}

/// V2-4: SSE subscriber of the shared quote hub. The hub coalesces quote frames
/// and drops intermediate quotes for slow windows, never reliable events.
async fn write_hub_stream(
    socket: &mut tokio::net::TcpStream,
    backend: &Arc<DeskBackend>,
    window_id: Option<&str>,
    board: &BoardHandle,
) -> Result<(), std::io::Error> {
    let header = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\nconnection: keep-alive\r\n\r\n";
    socket.write_all(header.as_bytes()).await?;
    let hub = &backend.windows.quotes;
    let id = hub.subscribe(window_id.unwrap_or("window"));
    let initial = current_json(board).await;
    let mut result = socket
        .write_all(format!("event: quotes\ndata: {initial}\n\n").as_bytes())
        .await;
    while result.is_ok() {
        let hub_ref = backend.clone();
        let events = tokio::task::spawn_blocking(move || {
            hub_ref
                .windows
                .quotes
                .wait(id, std::time::Duration::from_secs(15))
        })
        .await
        .unwrap_or_default();
        if events.is_empty() {
            // Heartbeat keeps proxies and closed sockets detectable.
            result = socket.write_all(b": ping\n\n").await;
            continue;
        }
        for event in events {
            let payload = serde_json::to_string(&event.payload).unwrap_or_else(|_| "null".into());
            let kind: String = event
                .kind
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                .collect();
            result = socket
                .write_all(format!("event: {kind}\ndata: {payload}\n\n").as_bytes())
                .await;
            if result.is_err() {
                break;
            }
        }
    }
    hub.unsubscribe(id);
    Ok(())
}

async fn current_json(board: &BoardHandle) -> String {
    let guard = board.read().await;
    let body = snapshot(&guard, !guard.is_empty(), None);
    serde_json::to_string(&body).unwrap_or_else(|_| "{\"connected\":false,\"items\":[]}".into())
}

async fn write_stream(
    socket: &mut tokio::net::TcpStream,
    board: BoardHandle,
    notify: broadcast::Sender<()>,
) -> Result<(), std::io::Error> {
    let header = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\nconnection: keep-alive\r\n\r\n";
    socket.write_all(header.as_bytes()).await?;
    let mut rx = notify.subscribe();
    loop {
        let payload = current_json(&board).await;
        socket
            .write_all(format!("data: {payload}\n\n").as_bytes())
            .await?;
        socket.flush().await?;
        if rx.recv().await.is_err() {
            break;
        }
    }
    Ok(())
}

async fn write_status(
    socket: &mut tokio::net::TcpStream,
    code: u16,
    content_type: &str,
    body: &[u8],
) -> Result<(), std::io::Error> {
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Error",
    };
    let header = format!(
        "HTTP/1.1 {code} {reason}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    socket.write_all(header.as_bytes()).await?;
    socket.write_all(body).await?;
    Ok(())
}
