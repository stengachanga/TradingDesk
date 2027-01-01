//! Loopback quote feed. The browser talks to Vite, which proxies /api here.

mod feed_handler {
    include!("common/quote_feed_handler.rs");
}

use std::sync::Arc;

use desk_adapter_tinvest::{
    new_session_blotter, run_quote_stream, BoardHandle, MarketStreamEvent,
};
use desk_backend::DeskBackend;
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
                    let payload = feed_handler::current_json(&bridge_board).await;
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

    let port: u16 = std::env::var("DESK_FEED_PORT")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(3921);
    let addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&addr).await?;
    eprintln!("quote feed on http://{addr}");
    loop {
        let (socket, _) = listener.accept().await?;
        let board = board.clone();
        let notify = notify.clone();
        let blotter = blotter.clone();
        let backend = backend.clone();
        tokio::spawn(async move {
            if let Err(err) = feed_handler::handle(socket, board, notify, blotter, backend).await {
                eprintln!("feed client: {err}");
            }
        });
    }
}

