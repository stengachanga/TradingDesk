//! QUIK routing (P5-3). Orders go to the installed terminal through Trans2QUIK.

use std::sync::Arc;

use desk_adapter_quik::{QuikAdapter, QuikOrderRow, DIR_ENV, DLL_ENV};
use desk_core::{
    preview_limit_order_with_side, AccountKey, ApiError, BrokerId, CandleInterval, ErrorCode,
    MarketDataProvider, Side,
};
use serde_json::{json, Value};

use crate::DeskBackend;

impl DeskBackend {
    pub(crate) fn quik_adapter(&self, connection_id: &str) -> Result<Arc<QuikAdapter>, ApiError> {
        let conn = self
            .manager
            .get(connection_id)
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Подключение не найдено."))?;
        if conn.broker_id != BrokerId::Quik {
            return Err(ApiError::new(
                ErrorCode::AccountMismatch,
                "Подключение не QUIK.",
            ));
        }
        let quik_dir = conn
            .endpoint
            .clone()
            .or_else(|| std::env::var(DIR_ENV).ok())
            .unwrap_or_default();
        let dll_path = conn
            .dll_path
            .clone()
            .or_else(|| std::env::var(DLL_ENV).ok())
            .filter(|s| !s.trim().is_empty());
        let signature = format!("{quik_dir}|{}", dll_path.clone().unwrap_or_default());
        let mut cache = self.quik.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((cached, existing)) = cache.get(connection_id) {
            if cached == &signature {
                return Ok(existing.clone());
            }
        }
        let adapter = Arc::new(QuikAdapter::new(
            conn.connection_id.clone(),
            conn.mode,
            quik_dir,
            dll_path,
            conn.client_id.clone(),
        ));
        cache.insert(connection_id.to_string(), (signature, adapter.clone()));
        Ok(adapter)
    }

    pub(crate) async fn quik_accounts(&self, connection_id: &str) -> Result<Vec<Value>, ApiError> {
        let conn = self
            .manager
            .get(connection_id)
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Подключение не найдено."))?;
        let adapter = self.quik_adapter(connection_id)?;
        let accounts = adapter
            .accounts()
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
                obj.insert("brokerId".into(), json!("quik"));
                obj.insert("accountId".into(), json!(key.account_id()));
                obj.insert("mode".into(), json!(conn.mode));
                obj.insert("liveTrading".into(), json!(self.manager.live_allowed(&key)));
            }
            rows.push(value);
        }
        Ok(rows)
    }

    pub(crate) async fn quik_portfolio(
        &self,
        connection_id: &str,
        account_id: Option<&str>,
    ) -> Result<Value, ApiError> {
        let adapter = self.quik_adapter(connection_id)?;
        let account_id = match account_id {
            Some(id) => id.to_string(),
            None => adapter
                .accounts()
                .await?
                .first()
                .map(|a| a.account_key.account_id().to_string())
                .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Счёт QUIK не найден."))?,
        };
        let mut value = adapter.portfolio_json(&account_id).await?;
        let key = AccountKey::parse(&format!("{connection_id}:quik:{account_id}"))?;
        self.manager
            .register_accounts(connection_id, std::slice::from_ref(&account_id));
        if let Some(obj) = value.as_object_mut() {
            obj.insert("accountKey".into(), json!(key.to_canonical_string()));
            obj.insert("connectionId".into(), json!(connection_id));
            obj.insert("brokerId".into(), json!("quik"));
        }
        Ok(value)
    }

    pub(crate) async fn quik_orders(
        &self,
        connection_id: &str,
        account_id: Option<&str>,
    ) -> Result<Value, ApiError> {
        let adapter = self.quik_adapter(connection_id)?;
        let account_id = match account_id {
            Some(id) => id.to_string(),
            None => adapter
                .accounts()
                .await?
                .first()
                .map(|a| a.account_key.account_id().to_string())
                .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Счёт QUIK не найден."))?,
        };
        let key = AccountKey::parse(&format!("{connection_id}:quik:{account_id}"))?;
        let rows = adapter.order_rows(&key).await?;
        let scope = key.to_canonical_string();
        let items: Vec<Value> = rows.iter().map(|row| quik_row_json(row, &scope)).collect();
        Ok(json!({
            "items": items,
            "accountKey": scope,
            "connectionId": connection_id,
            "brokerId": "quik",
        }))
    }

    pub(crate) async fn quik_preview(
        &self,
        account_key: &AccountKey,
        ticker: &str,
        venue: Option<&str>,
        side: Side,
        qty_lots: u32,
        price: &str,
    ) -> Result<Value, ApiError> {
        let adapter = self.quik_adapter(account_key.connection_id().as_str())?;
        let (instrument, reference) = adapter.resolve_instrument(ticker, venue)?;
        let lot = u32::try_from(instrument.lot.max(1)).unwrap_or(1);
        let step = instrument
            .price_step
            .as_ref()
            .map(|s| s.as_str().to_string());
        let outcome = match step.as_deref() {
            Some(step) => preview_limit_order_with_side(side, qty_lots, price, step, lot),
            None => {
                let mut outcome = preview_limit_order_with_side(side, qty_lots, price, price, lot);
                if desk_core::DecimalString::parse(price).is_err() {
                    for issue in &mut outcome.issues {
                        if issue.code == "InvalidArgument" {
                            issue.message = "Цена должна быть десятичной строкой.".into();
                        }
                    }
                }
                outcome
            }
        };
        let step = step.unwrap_or_default();
        let binding = self.manager.binding(account_key)?;
        Ok(json!({
            "ok": outcome.ok,
            "dryRun": outcome.dry_run,
            "side": side,
            "notional": outcome.notional.as_ref().map(|value| value.as_str()),
            "issues": outcome.issues,
            "lot": instrument.lot,
            "priceStep": step,
            "currency": instrument.currency,
            "accountKey": account_key.to_canonical_string(),
            "brokerId": binding.broker_id,
            "mode": binding.mode,
            "liveTrading": self.manager.live_allowed(account_key),
            "brokerSymbol": reference.broker_symbol,
            "instrumentRef": reference,
        }))
    }

    pub(crate) async fn quik_place(
        &self,
        key: &AccountKey,
        ticker: &str,
        venue: Option<&str>,
        side: Side,
        qty_lots: u32,
        price: &str,
    ) -> Result<Value, ApiError> {
        let adapter = self.quik_adapter(key.connection_id().as_str())?;
        adapter.set_live_opt_in(self.manager.live_allowed(key));
        let preview = self
            .quik_preview(key, ticker, venue, side, qty_lots, price)
            .await?;
        if preview.get("ok").and_then(|v| v.as_bool()) != Some(true) {
            return Ok(preview);
        }
        let placed = adapter
            .place_limit(key, ticker, venue, side, qty_lots, price)
            .await?;
        Ok(json!({
            "dryRun": false,
            "orderId": placed.order_id,
            "side": side,
            "status": "new",
            "lotsRequested": qty_lots,
            "lotsExecuted": 0,
            "accountKey": key.to_canonical_string(),
            "brokerId": "quik",
        }))
    }

    pub(crate) async fn quik_cancel(
        &self,
        key: &AccountKey,
        order_id: &str,
    ) -> Result<Value, ApiError> {
        let adapter = self.quik_adapter(key.connection_id().as_str())?;
        adapter.set_live_opt_in(self.manager.live_allowed(key));
        adapter.cancel(key, order_id).await?;
        Ok(json!({
            "ok": true,
            "orderId": order_id,
            "accountKey": key.to_canonical_string(),
            "brokerId": "quik",
        }))
    }

    pub async fn quik_market_route(
        &self,
        account_key: Option<&str>,
    ) -> Result<Option<Arc<QuikAdapter>>, ApiError> {
        let Some(raw) = account_key.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        if raw == "all" {
            return Ok(None);
        }
        let key = AccountKey::parse(raw)?;
        if key.broker_id() != BrokerId::Quik {
            return Ok(None);
        }
        Ok(Some(self.quik_adapter(key.connection_id().as_str())?))
    }

    pub async fn quik_search(
        &self,
        adapter: &QuikAdapter,
        query: &str,
        limit: Option<usize>,
    ) -> Result<Value, ApiError> {
        let items = adapter.find_instruments(query, limit).await?;
        Ok(json!({ "items": items }))
    }

    pub async fn quik_instrument(
        &self,
        adapter: &QuikAdapter,
        ticker: &str,
        venue: Option<&str>,
    ) -> Result<Value, ApiError> {
        let instrument = adapter.get_instrument(ticker, venue).await?;
        serde_json::to_value(instrument).map_err(|_| {
            ApiError::new(
                ErrorCode::Internal,
                "Ошибка сериализации карточки инструмента.",
            )
        })
    }

    pub async fn quik_quote(
        &self,
        adapter: &QuikAdapter,
        ticker: &str,
        venue: Option<&str>,
    ) -> Result<Value, ApiError> {
        let quote = adapter.get_quote(ticker, venue).await?;
        Ok(json!({
            "ticker": quote.ticker,
            "venue": quote.venue,
            "last": quote.last.as_ref().map(|v| v.as_str()),
            "bid": quote.bid.as_ref().map(|v| v.as_str()),
            "ask": quote.ask.as_ref().map(|v| v.as_str()),
            "tradingStatus": quote.trading_status,
            "qtyUnit": quote.qty_unit,
            "asOf": quote.as_of,
        }))
    }

    pub async fn quik_candles(
        &self,
        adapter: &QuikAdapter,
        ticker: &str,
        venue: Option<&str>,
        interval: &str,
    ) -> Result<Value, ApiError> {
        let interval = match interval.trim() {
            "1m" => CandleInterval::M1,
            "5m" => CandleInterval::M5,
            "1h" => CandleInterval::H1,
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

    pub async fn quik_orderbook(
        &self,
        adapter: &QuikAdapter,
        ticker: &str,
        venue: Option<&str>,
        depth: i32,
    ) -> Result<Value, ApiError> {
        let book = adapter.get_orderbook(ticker, venue, depth).await?;
        serde_json::to_value(book)
            .map_err(|_| ApiError::new(ErrorCode::Internal, "Ошибка сериализации стакана."))
    }
}

fn iso_to_unix(raw: &str) -> i64 {
    chrono::NaiveDateTime::parse_from_str(raw.trim_end_matches('Z'), "%Y-%m-%dT%H:%M:%S")
        .map(|dt| dt.and_utc().timestamp())
        .unwrap_or(0)
}

fn quik_row_json(row: &QuikOrderRow, account_key: &str) -> Value {
    let mut value = serde_json::to_value(row).unwrap_or_else(|_| json!({}));
    if let Some(obj) = value.as_object_mut() {
        obj.insert("accountKey".into(), json!(account_key));
        obj.insert("brokerId".into(), json!("quik"));
    }
    value
}
