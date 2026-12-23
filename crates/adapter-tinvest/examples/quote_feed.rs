//! Loopback quote feed. The browser talks to Vite, which proxies /api here.

use std::sync::Arc;

use desk_adapter_tinvest::{
    cancel_sandbox_order, classify_request, list_sandbox_accounts, list_sandbox_orders,
    load_candles, load_sandbox_portfolio, load_share, place_sandbox_limit, run_quote_stream,
    sandbox_live_opt_in, snapshot, BoardHandle, FeedRoute,
};
use desk_core::{preview_limit_order_with_side, Side};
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
    tokio::spawn(async move {
        run_quote_stream(stream_board, stream_notify).await;
    });

    let listener = TcpListener::bind("127.0.0.1:3921").await?;
    eprintln!("quote feed on http://127.0.0.1:3921");
    loop {
        let (socket, _) = listener.accept().await?;
        let board = board.clone();
        let notify = notify.clone();
        tokio::spawn(async move {
            if let Err(err) = handle(socket, board, notify).await {
                eprintln!("feed client: {err}");
            }
        });
    }
}

async fn handle(
    mut socket: tokio::net::TcpStream,
    board: BoardHandle,
    notify: broadcast::Sender<()>,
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
        return write_status(
            &mut socket,
            403,
            "application/json",
            b"{\"error\":\"forbidden\"}",
        )
        .await;
    }
    match classify_request(method, target) {
        FeedRoute::Stream => write_stream(&mut socket, board, notify).await,
        FeedRoute::Quotes => {
            let body = current_json(&board).await;
            write_status(&mut socket, 200, "application/json", body.as_bytes()).await
        }
        FeedRoute::Orders => write_orders(&mut socket).await,
        FeedRoute::Accounts => write_accounts(&mut socket).await,
        FeedRoute::Portfolio { account_id } => {
            write_portfolio(&mut socket, account_id.as_deref()).await
        }
        FeedRoute::Candles { ticker, interval } => {
            write_candles(&mut socket, &ticker, &interval).await
        }
        FeedRoute::Instrument { ticker } => write_instrument(&mut socket, &ticker).await,
        FeedRoute::Status => {
            let body = serde_json::json!({
                "liveTrading": sandbox_live_opt_in(),
                "brokerEnv": "sandbox",
                "product": "Desk Terminal",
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
            write_cancel(&mut socket, body).await
        }
        FeedRoute::NotFound => {
            write_status(
                &mut socket,
                404,
                "application/json",
                b"{\"error\":\"not found\"}",
            )
            .await
        }
    }
}

async fn write_accounts(socket: &mut tokio::net::TcpStream) -> Result<(), std::io::Error> {
    match list_sandbox_accounts().await {
        Ok(items) => {
            let body = serde_json::json!({ "items": items });
            write_status(socket, 200, "application/json", body.to_string().as_bytes()).await
        }
        Err(err) => {
            eprintln!("accounts failed: {err}");
            write_status(
                socket,
                502,
                "application/json",
                b"{\"code\":\"Unavailable\",\"items\":[]}",
            )
            .await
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
            write_status(
                socket,
                502,
                "application/json",
                b"{\"code\":\"Unavailable\"}",
            )
            .await
        }
    }
}

async fn write_orders(socket: &mut tokio::net::TcpStream) -> Result<(), std::io::Error> {
    match list_sandbox_orders().await {
        Ok(items) => {
            let body = serde_json::json!({ "items": items });
            write_status(socket, 200, "application/json", body.to_string().as_bytes()).await
        }
        Err(err) => {
            eprintln!("orders failed: {err}");
            write_status(
                socket,
                502,
                "application/json",
                b"{\"code\":\"Unavailable\",\"items\":[]}",
            )
            .await
        }
    }
}

async fn write_candles(
    socket: &mut tokio::net::TcpStream,
    ticker: &str,
    interval: &str,
) -> Result<(), std::io::Error> {
    if ticker.is_empty() {
        return write_status(
            socket,
            400,
            "application/json",
            b"{\"code\":\"InvalidArgument\",\"items\":[]}",
        )
        .await;
    }
    match load_candles(ticker, interval).await {
        Ok(bars) => {
            let body = serde_json::json!({ "items": bars });
            write_status(socket, 200, "application/json", body.to_string().as_bytes()).await
        }
        Err(err) if err == "InvalidArgument" => {
            write_status(
                socket,
                400,
                "application/json",
                b"{\"code\":\"InvalidArgument\",\"items\":[]}",
            )
            .await
        }
        Err(_) => {
            write_status(
                socket,
                502,
                "application/json",
                b"{\"code\":\"Unavailable\",\"items\":[]}",
            )
            .await
        }
    }
}

async fn write_instrument(
    socket: &mut tokio::net::TcpStream,
    ticker: &str,
) -> Result<(), std::io::Error> {
    match load_share(ticker).await {
        Ok(share) => {
            write_status(
                socket,
                200,
                "application/json",
                serde_json::to_string(&share)
                    .unwrap_or_else(|_| "{}".into())
                    .as_bytes(),
            )
            .await
        }
        Err(_) => {
            write_status(
                socket,
                502,
                "application/json",
                b"{\"code\":\"Unavailable\"}",
            )
            .await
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
            return write_status(
                socket,
                400,
                "application/json",
                b"{\"code\":\"InvalidArgument\",\"dryRun\":true}",
            )
            .await;
        }
    };
    let share = match load_share(&parsed.ticker).await {
        Ok(share) => share,
        Err(_) => {
            return write_status(
                socket,
                502,
                "application/json",
                b"{\"code\":\"Unavailable\",\"dryRun\":true}",
            )
            .await;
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
    });
    write_status(socket, 200, "application/json", body.to_string().as_bytes()).await
}

async fn write_place(socket: &mut tokio::net::TcpStream, body: &str) -> Result<(), std::io::Error> {
    let parsed: PreviewBody = match serde_json::from_str(body) {
        Ok(parsed) => parsed,
        Err(_) => {
            return write_status(
                socket,
                400,
                "application/json",
                b"{\"code\":\"InvalidArgument\",\"dryRun\":true}",
            )
            .await;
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
            write_status(
                socket,
                502,
                "application/json",
                b"{\"code\":\"Unavailable\",\"dryRun\":true}",
            )
            .await
        }
    }
}

async fn write_cancel(
    socket: &mut tokio::net::TcpStream,
    body: &str,
) -> Result<(), std::io::Error> {
    let parsed: CancelBody = match serde_json::from_str(body) {
        Ok(parsed) => parsed,
        Err(_) => {
            return write_status(
                socket,
                400,
                "application/json",
                b"{\"code\":\"InvalidArgument\",\"dryRun\":true}",
            )
            .await;
        }
    };
    match cancel_sandbox_order(&parsed.order_id, sandbox_live_opt_in()).await {
        Ok(()) => {
            write_status(
                socket,
                200,
                "application/json",
                b"{\"ok\":true,\"dryRun\":false}",
            )
            .await
        }
        Err(err) if err == "InvalidArgument" => {
            write_status(
                socket,
                400,
                "application/json",
                b"{\"code\":\"InvalidArgument\",\"dryRun\":true}",
            )
            .await
        }
        Err(err) if err == "LiveDisabled" || err == "ProductionDisabled" => {
            let body = format!("{{\"code\":\"{err}\",\"dryRun\":true}}");
            write_status(socket, 200, "application/json", body.as_bytes()).await
        }
        Err(err) => {
            eprintln!("cancel failed: {err}");
            write_status(
                socket,
                502,
                "application/json",
                b"{\"code\":\"Unavailable\"}",
            )
            .await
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
    let reason = if code == 200 { "OK" } else { "Error" };
    let header = format!(
        "HTTP/1.1 {code} {reason}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    socket.write_all(header.as_bytes()).await?;
    socket.write_all(body).await?;
    Ok(())
}
