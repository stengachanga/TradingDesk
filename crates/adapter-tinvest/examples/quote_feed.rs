//! Loopback quote feed. The browser talks to Vite, which proxies /api here.

use std::sync::Arc;

use desk_adapter_tinvest::{
    cancel_sandbox_order, classify_adapter_error, classify_request, list_sandbox_accounts,
    list_sandbox_orders, load_candles, load_instrument_card, load_sandbox_portfolio,
    load_sandbox_token, load_share, new_session_blotter, parse_instrument_kind,
    place_sandbox_limit, run_quote_stream, sandbox_live_opt_in, search_instruments, snapshot,
    BoardHandle, FeedRoute, InstrumentSearchFilter, SessionBlotterHandle,
};
use desk_core::{preview_limit_order_with_side, ApiError, ErrorCode, Side};
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, RwLock};

fn default_buy() -> Side {
    Side::Buy
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreviewBody {
    ticker: String,
    #[serde(default = "default_buy")]
    side: Side,
    qty_lots: u32,
    price: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CancelBody {
    order_id: String,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let board: BoardHandle = Arc::new(RwLock::new(Default::default()));
    let (notify, _) = broadcast::channel(32);
    let stream_board = board.clone();
    let stream_notify = notify.clone();
    let blotter = new_session_blotter();
    tokio::spawn(async move {
        run_quote_stream(stream_board, stream_notify).await;
    });

    let listener = TcpListener::bind("127.0.0.1:3921").await?;
    eprintln!("quote feed on http://127.0.0.1:3921");
    loop {
        let (socket, _) = listener.accept().await?;
        let board = board.clone();
        let notify = notify.clone();
        let blotter = blotter.clone();
        tokio::spawn(async move {
            if let Err(err) = handle(socket, board, notify, blotter).await {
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
        FeedRoute::Stream => write_stream(&mut socket, board, notify).await,
        FeedRoute::Quotes => {
            let body = current_json(&board).await;
            write_status(&mut socket, 200, "application/json", body.as_bytes()).await
        }
        FeedRoute::Orders { account_id } => {
            write_orders(&mut socket, account_id.as_deref(), &blotter).await
        }
        FeedRoute::Accounts => write_accounts(&mut socket).await,
        FeedRoute::Portfolio { account_id } => {
            write_portfolio(&mut socket, account_id.as_deref()).await
        }
        FeedRoute::Candles { ticker, interval } => {
            write_candles(&mut socket, &ticker, &interval).await
        }
        FeedRoute::Instrument { ticker, venue } => {
            write_instrument(&mut socket, &ticker, venue.as_deref()).await
        }
        FeedRoute::InstrumentSearch {
            query,
            ticker,
            isin,
            venue,
            kind,
            limit,
        } => write_instrument_search(&mut socket, query, ticker, isin, venue, kind, limit).await,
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
            write_preview(&mut socket, body).await
        }
        FeedRoute::Place => {
            let body = text.split("\r\n\r\n").nth(1).unwrap_or("");
            write_place(&mut socket, body).await
        }
        FeedRoute::Cancel => {
            let body = text.split("\r\n\r\n").nth(1).unwrap_or("");
            write_cancel(&mut socket, body, &blotter).await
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

async fn write_accounts(socket: &mut tokio::net::TcpStream) -> Result<(), std::io::Error> {
    match list_sandbox_accounts().await {
        Ok(items) => {
            let body = serde_json::json!({ "items": items });
            write_status(socket, 200, "application/json", body.to_string().as_bytes()).await
        }
        Err(err) => {
            eprintln!("accounts failed: {err}");
            let api_err = classify_adapter_error(&err, "get_accounts");
            write_api_error(socket, &api_err).await
        }
    }
}

async fn write_portfolio(
    socket: &mut tokio::net::TcpStream,
    account_id: Option<&str>,
) -> Result<(), std::io::Error> {
    match load_sandbox_portfolio(account_id).await {
        Ok(Some(snapshot)) => {
            write_status(
                socket,
                200,
                "application/json",
                serde_json::to_string(&snapshot)
                    .unwrap_or_else(|_| "{}".into())
                    .as_bytes(),
            )
            .await
        }
        Ok(None) => {
            let empty = serde_json::json!({
                "accountId": null,
                "valuation": "0",
                "valuationCurrency": "RUB",
                "balances": [],
                "positions": [],
            });
            write_status(
                socket,
                200,
                "application/json",
                empty.to_string().as_bytes(),
            )
            .await
        }
        Err(err) => {
            eprintln!("portfolio failed: {err}");
            let api_err = classify_adapter_error(&err, "get_portfolio");
            write_api_error(socket, &api_err).await
        }
    }
}

async fn write_orders(
    socket: &mut tokio::net::TcpStream,
    account_id: Option<&str>,
    blotter: &SessionBlotterHandle,
) -> Result<(), std::io::Error> {
    match list_sandbox_orders(account_id).await {
        Ok(snapshot) => {
            let items = reconcile_session_orders(blotter, snapshot, account_id);
            let body = serde_json::json!({ "items": items });
            write_status(socket, 200, "application/json", body.to_string().as_bytes()).await
        }
        Err(err) => {
            eprintln!("orders failed: {err}");
            let api_err = classify_adapter_error(&err, "get_orders");
            write_api_error(socket, &api_err).await
        }
    }
}

async fn write_candles(
    socket: &mut tokio::net::TcpStream,
    ticker: &str,
    interval: &str,
) -> Result<(), std::io::Error> {
    if ticker.trim().is_empty() {
        let err = ApiError::new(ErrorCode::InvalidArgument, "Не указан тикер для свечей.")
            .with_detail("operation", "get_candles");
        return write_api_error(socket, &err).await;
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

async fn write_instrument(
    socket: &mut tokio::net::TcpStream,
    ticker: &str,
    venue: Option<&str>,
) -> Result<(), std::io::Error> {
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

async fn write_instrument_search(
    socket: &mut tokio::net::TcpStream,
    query: Option<String>,
    ticker: Option<String>,
    isin: Option<String>,
    venue: Option<String>,
    kind_raw: Option<String>,
    limit: Option<usize>,
) -> Result<(), std::io::Error> {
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

async fn write_preview(
    socket: &mut tokio::net::TcpStream,
    body: &str,
) -> Result<(), std::io::Error> {
    let parsed: PreviewBody = match serde_json::from_str(body) {
        Ok(parsed) => parsed,
        Err(_) => {
            let err = ApiError::new(
                ErrorCode::InvalidArgument,
                "Некорректное тело запроса preview: ожидаются ticker, side, qtyLots, price.",
            )
            .with_detail("operation", "preview_order");
            return write_api_error(socket, &err).await;
        }
    };
    let share = match load_share(&parsed.ticker).await {
        Ok(share) => share,
        Err(err) => {
            eprintln!("preview share failed ({}): {err}", parsed.ticker);
            let api_err =
                classify_adapter_error(&err, "preview_order").with_detail("ticker", &parsed.ticker);
            return write_api_error(socket, &api_err).await;
        }
    };
    let lot = u32::try_from(share.lot).unwrap_or(0);
    let outcome = preview_limit_order_with_side(
        parsed.side,
        parsed.qty_lots,
        &parsed.price,
        &share.price_step,
        lot,
    );
    let body = serde_json::json!({
        "ok": outcome.ok,
        "dryRun": outcome.dry_run,
        "side": parsed.side,
        "notional": outcome.notional.as_ref().map(|value| value.as_str()),
        "issues": outcome.issues,
        "lot": share.lot,
        "priceStep": share.price_step,
        "currency": share.currency,
        // The local pre-check never calls the broker, so no commission is known.
        "commission": Option::<String>::None,
        "commissionNote": desk_core::COMMISSION_UNAVAILABLE_NOTE,
    });
    write_status(socket, 200, "application/json", body.to_string().as_bytes()).await
}

async fn write_place(socket: &mut tokio::net::TcpStream, body: &str) -> Result<(), std::io::Error> {
    let parsed: PreviewBody = match serde_json::from_str(body) {
        Ok(parsed) => parsed,
        Err(_) => {
            let err = ApiError::new(
                ErrorCode::InvalidArgument,
                "Некорректное тело запроса place: ожидаются ticker, side, qtyLots, price.",
            )
            .with_detail("operation", "place_order");
            return write_api_error(socket, &err).await;
        }
    };
    match place_sandbox_limit(
        &parsed.ticker,
        parsed.side,
        parsed.qty_lots,
        &parsed.price,
        sandbox_live_opt_in(),
    )
    .await
    {
        Ok(Ok(order)) => {
            write_status(
                socket,
                200,
                "application/json",
                serde_json::to_string(&order)
                    .unwrap_or_else(|_| "{}".into())
                    .as_bytes(),
            )
            .await
        }
        Ok(Err(preview)) => {
            write_status(
                socket,
                200,
                "application/json",
                serde_json::to_string(&preview)
                    .unwrap_or_else(|_| "{}".into())
                    .as_bytes(),
            )
            .await
        }
        Err(err) => {
            eprintln!("place failed: {err}");
            let api_err =
                classify_adapter_error(&err, "place_order").with_detail("ticker", &parsed.ticker);
            write_api_error(socket, &api_err).await
        }
    }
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
    body: &str,
    blotter: &SessionBlotterHandle,
) -> Result<(), std::io::Error> {
    let parsed: CancelBody = match serde_json::from_str(body) {
        Ok(parsed) => parsed,
        Err(_) => {
            let err = ApiError::new(
                ErrorCode::InvalidArgument,
                "Некорректное тело запроса cancel: ожидается orderId.",
            )
            .with_detail("operation", "cancel_order");
            return write_api_error(socket, &err).await;
        }
    };
    {
        let mut guard = blotter
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.mark_pending_cancel(&parsed.order_id);
    }
    match cancel_sandbox_order(&parsed.order_id, sandbox_live_opt_in()).await {
        Ok(()) => {
            {
                let mut guard = blotter
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.record_cancelled(&parsed.order_id);
            }
            write_status(
                socket,
                200,
                "application/json",
                b"{\"ok\":true,\"dryRun\":false}",
            )
            .await
        }
        Err(err) => {
            eprintln!("cancel failed: {err}");
            let api_err = classify_adapter_error(&err, "cancel_order")
                .with_detail("orderId", &parsed.order_id);
            write_api_error(socket, &api_err).await
        }
    }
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
