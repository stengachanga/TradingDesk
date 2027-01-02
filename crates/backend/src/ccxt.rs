//! Crypto market-data routing via ccxt bridge (P6-1, read-only).

use std::sync::Arc;

use desk_adapter_ccxt::{
    CcxtAdapter, CCXT_BRIDGE_URL_ENV, CCXT_DEFAULT_BRIDGE_URL, CCXT_DEFAULT_EXCHANGE,
};
use desk_core::{
    AccountKey, AccountProvider, ApiError, BrokerId, CandleInterval, CanonicalInstrumentKey,
    ErrorCode, MarketDataProvider,
};
use serde_json::{json, Value};

use crate::DeskBackend;

impl DeskBackend {
    pub(crate) fn ccxt_adapter(&self, connection_id: &str) -> Result<Arc<CcxtAdapter>, ApiError> {
        let conn = self
            .manager
            .get(connection_id)
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Подключение не найдено."))?;
        if conn.broker_id != BrokerId::Ccxt {
            return Err(ApiError::new(
                ErrorCode::AccountMismatch,
                "Подключение не ccxt.",
            ));
        }
        let exchange = conn
            .client_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| CCXT_DEFAULT_EXCHANGE.to_string());
        let bridge_url = conn
            .endpoint
            .clone()
            .or_else(|| std::env::var(CCXT_BRIDGE_URL_ENV).ok())
            .unwrap_or_else(|| CCXT_DEFAULT_BRIDGE_URL.to_string());
        let signature = format!("{exchange}|{bridge_url}");
        let mut cache = self.ccxt.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((cached, existing)) = cache.get(connection_id) {
            if cached == &signature {
                return Ok(existing.clone());
            }
        }
        let adapter = Arc::new(CcxtAdapter::new(
            conn.connection_id.clone(),
            &exchange,
            Some(&bridge_url),
        )?);
        cache.insert(connection_id.to_string(), (signature, adapter.clone()));
        Ok(adapter)
    }

    pub(crate) async fn ccxt_accounts(&self, connection_id: &str) -> Result<Vec<Value>, ApiError> {
        let conn = self
            .manager
            .get(connection_id)
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Подключение не найдено."))?;
        let adapter = self.ccxt_adapter(connection_id)?;
        let accounts = adapter
            .list_accounts()
            .await
            .map_err(|e| e.with_detail("connectionId", connection_id))?;
        let ids: Vec<String> = accounts
            .iter()
            .map(|a| a.account_key.account_id().to_string())
            .collect();
        self.manager.register_accounts(connection_id, &ids);
        let mut rows = Vec::new();
        for account in accounts {
            let key = account.account_key.clone();
            let mut value = serde_json::to_value(&account).unwrap_or_else(|_| json!({}));
            if let Some(obj) = value.as_object_mut() {
                obj.insert("accountKey".into(), json!(key.to_canonical_string()));
                obj.insert("connectionId".into(), json!(connection_id));
                obj.insert("brokerId".into(), json!("ccxt"));
                obj.insert("accountId".into(), json!(key.account_id()));
                obj.insert("mode".into(), json!(conn.mode));
                obj.insert("liveTrading".into(), json!(false));
                obj.insert("readOnly".into(), json!(true));
                obj.insert("exchange".into(), json!(adapter.exchange()));
                obj.insert("venue".into(), json!(adapter.venue()));
            }
            rows.push(value);
        }
        Ok(rows)
    }

    pub(crate) fn ccxt_readonly_error(&self, op: &str, live_gate: bool) -> ApiError {
        let code = if live_gate {
            ErrorCode::LiveDisabled
        } else {
            ErrorCode::AdapterUnavailable
        };
        ApiError::new(
            code,
            "Адаптер ccxt в срезе P6-1 работает только на чтение рыночных данных; портфель и ордера запланированы в P6-2.",
        )
        .with_detail("brokerId", "ccxt")
        .with_detail("operation", op)
    }

    /// Resolve a ccxt adapter when `accountKey` points at a ccxt connection.
    pub async fn ccxt_market_route(
        &self,
        account_key: Option<&str>,
    ) -> Result<Option<Arc<CcxtAdapter>>, ApiError> {
        let Some(raw) = account_key.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let key = AccountKey::parse(raw)?;
        if key.broker_id() != BrokerId::Ccxt {
            return Ok(None);
        }
        let adapter = self.ccxt_adapter(key.connection_id().as_str())?;
        Ok(Some(adapter))
    }

    pub async fn ccxt_search(
        &self,
        adapter: &CcxtAdapter,
        query: &str,
        limit: Option<usize>,
    ) -> Result<Value, ApiError> {
        let items = adapter.find_instruments(query, limit).await?;
        let rows: Vec<Value> = items
            .iter()
            .map(|inst| {
                let canonical = CanonicalInstrumentKey::from_instrument(inst)
                    .map(|k| k.to_canonical_string())
                    .unwrap_or_else(|_| format!("tv:{}@{}", inst.ticker, inst.venue));
                let mut v = serde_json::to_value(inst).unwrap_or_else(|_| json!({}));
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("canonicalKey".into(), json!(canonical));
                }
                v
            })
            .collect();
        Ok(json!({ "items": rows, "brokerId": "ccxt", "venue": adapter.venue() }))
    }

    pub async fn ccxt_instrument(
        &self,
        adapter: &CcxtAdapter,
        ticker: &str,
        venue: Option<&str>,
    ) -> Result<Value, ApiError> {
        let inst = adapter.get_instrument(ticker, venue).await?;
        let canonical = CanonicalInstrumentKey::from_instrument(&inst)
            .map(|k| k.to_canonical_string())
            .unwrap_or_else(|_| format!("tv:{}@{}", inst.ticker, inst.venue));
        let mut value = serde_json::to_value(&inst)
            .map_err(|_| ApiError::new(ErrorCode::Internal, "Ошибка сериализации инструмента."))?;
        if let Some(obj) = value.as_object_mut() {
            obj.insert("canonicalKey".into(), json!(canonical));
        }
        Ok(value)
    }

    pub async fn ccxt_quote(
        &self,
        adapter: &CcxtAdapter,
        ticker: &str,
        venue: Option<&str>,
    ) -> Result<Value, ApiError> {
        let quote = adapter.get_quote(ticker, venue).await?;
        Ok(json!({
            "ticker": quote.ticker,
            "venue": quote.venue,
            "canonicalKey": format!("tv:{}@{}", quote.ticker, quote.venue),
            "last": quote.last.as_ref().map(|v| v.as_str()),
            "bid": quote.bid.as_ref().map(|v| v.as_str()),
            "ask": quote.ask.as_ref().map(|v| v.as_str()),
            "tradingStatus": quote.trading_status,
            "qtyUnit": quote.qty_unit,
            "asOf": quote.as_of,
        }))
    }

    pub async fn ccxt_candles(
        &self,
        adapter: &CcxtAdapter,
        ticker: &str,
        venue: Option<&str>,
        interval: &str,
    ) -> Result<Value, ApiError> {
        let interval = match interval.trim() {
            "1m" => CandleInterval::M1,
            "5m" => CandleInterval::M5,
            "15m" => CandleInterval::M15,
            "1h" => CandleInterval::H1,
            "1w" => CandleInterval::W1,
            _ => CandleInterval::D1,
        };
        let candles = adapter.get_candles(ticker, venue, interval).await?;
        let items: Vec<Value> = candles
            .iter()
            .map(|candle| {
                json!({
                    "time": iso_to_unix(&candle.time),
                    "open": candle.open.as_str(),
                    "high": candle.high.as_str(),
                    "low": candle.low.as_str(),
                    "close": candle.close.as_str(),
                    "volume": candle.volume.as_str(),
                    "isComplete": candle.is_complete,
                })
            })
            .collect();
        Ok(json!({ "items": items }))
    }

    pub async fn ccxt_orderbook(
        &self,
        adapter: &CcxtAdapter,
        ticker: &str,
        venue: Option<&str>,
        depth: i32,
    ) -> Result<Value, ApiError> {
        let book = adapter.get_orderbook(ticker, venue, depth).await?;
        serde_json::to_value(book)
            .map_err(|_| ApiError::new(ErrorCode::Internal, "Ошибка сериализации стакана."))
    }
}

fn iso_to_unix(value: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(value)
        .map(|dt| dt.timestamp())
        .or_else(|_| value.parse::<i64>())
        .unwrap_or(0)
}
