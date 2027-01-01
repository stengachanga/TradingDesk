//! TRANSAQ routing (P5-2). Quotes, candles and limit orders go through the
//! user's `TXmlConnector.dll` on Windows. Other OS return `AdapterUnavailable`.

use std::sync::Arc;

use desk_adapter_transaq::{
    parse_interval, TransaqAdapter, TransaqOrderRow, DLL_ENV, TRANSAQ_HOST_ENV, TRANSAQ_LOGIN_ENV,
    TRANSAQ_PORT_ENV,
};
use desk_core::{
    preview_limit_order_with_side, preview_modify_limit_order, AccountKey, ApiError, BrokerId,
    ErrorCode, MarketDataProvider, Side,
};
use serde_json::{json, Value};

use crate::{fingerprint, DeskBackend};

impl DeskBackend {
    /// Register a mocked TRANSAQ connection for cross-platform backend tests (R-6).
    #[doc(hidden)]
    pub fn attach_mock_transaq(
        &self,
        connection_id: &str,
        login: &str,
        password: &str,
        host: &str,
        port: u16,
        adapter: Arc<TransaqAdapter>,
    ) -> Result<Value, ApiError> {
        let view = self.manager.add_for_os(
            desk_engine::NewConnection {
                connection_id: connection_id.to_string(),
                broker_id: Some("transaq".to_string()),
                mode: Some("sandbox".to_string()),
                label: Some("TRANSAQ Mock".to_string()),
                token: Some(password.to_string()),
                endpoint: Some(format!("{host}:{port}")),
                client_id: Some(login.to_string()),
                auth_endpoint: None,
                dll_path: None,
            },
            "windows",
        )?;
        let print = fingerprint(password);
        let signature = format!("{login}|{host}|{port}|");
        let mut cache = self.transaq.lock().unwrap_or_else(|p| p.into_inner());
        cache.insert(connection_id.to_string(), (print, signature, adapter));
        Ok(json!({ "ok": true, "connection": view }))
    }

    pub(crate) fn transaq_adapter(
        &self,
        connection_id: &str,
    ) -> Result<Arc<TransaqAdapter>, ApiError> {
        let conn = self
            .manager
            .get(connection_id)
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Подключение не найдено."))?;
        if conn.broker_id != BrokerId::Transaq {
            return Err(ApiError::new(
                ErrorCode::AccountMismatch,
                "Подключение не TRANSAQ.",
            ));
        }
        let password = self.token_for(connection_id)?;
        let login = conn
            .client_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| std::env::var(TRANSAQ_LOGIN_ENV).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::Unauthenticated,
                    "Для TRANSAQ нужен логин (clientId).",
                )
                .with_detail("connectionId", connection_id)
            })?;
        let (host, port) = transaq_endpoint(conn.endpoint.as_deref())?;
        let dll_path = conn
            .dll_path
            .clone()
            .or_else(|| std::env::var(DLL_ENV).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let print = fingerprint(&password);
        let signature = format!(
            "{login}|{host}|{port}|{}",
            dll_path.clone().unwrap_or_default()
        );
        let mut cache = self.transaq.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((cached_print, cached_signature, existing)) = cache.get(connection_id) {
            if *cached_print == print && *cached_signature == signature {
                return Ok(existing.clone());
            }
        }
        let adapter = Arc::new(TransaqAdapter::new(
            conn.connection_id.clone(),
            conn.mode,
            login,
            password,
            host,
            port,
            dll_path,
        ));
        cache.insert(
            connection_id.to_string(),
            (print, signature, adapter.clone()),
        );
        Ok(adapter)
    }

    pub(crate) async fn transaq_accounts(
        &self,
        connection_id: &str,
    ) -> Result<Vec<Value>, ApiError> {
        let conn = self
            .manager
            .get(connection_id)
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Подключение не найдено."))?;
        let adapter = self.transaq_adapter(connection_id)?;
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
                obj.insert("brokerId".into(), json!("transaq"));
                obj.insert("mode".into(), json!(conn.mode));
                obj.insert("liveTrading".into(), json!(self.manager.live_allowed(&key)));
                obj.insert("accountId".into(), json!(key.account_id()));
            }
            rows.push(value);
        }
        Ok(rows)
    }

    pub(crate) async fn transaq_portfolio(
        &self,
        connection_id: &str,
        account_id: Option<&str>,
    ) -> Result<Value, ApiError> {
        let adapter = self.transaq_adapter(connection_id)?;
        let account_id = match account_id {
            Some(id) => id.to_string(),
            None => adapter
                .accounts()
                .await?
                .first()
                .map(|a| a.account_key.account_id().to_string())
                .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Счёт TRANSAQ не найден."))?,
        };
        let mut value = adapter.portfolio_json(&account_id).await?;
        let key = AccountKey::parse(&format!("{connection_id}:transaq:{account_id}"))?;
        self.manager
            .register_accounts(connection_id, std::slice::from_ref(&account_id));
        if let Some(obj) = value.as_object_mut() {
            obj.insert("accountKey".into(), json!(key.to_canonical_string()));
            obj.insert("connectionId".into(), json!(connection_id));
            obj.insert("brokerId".into(), json!("transaq"));
        }
        Ok(value)
    }

    pub(crate) async fn transaq_orders(
        &self,
        connection_id: &str,
        account_id: Option<&str>,
    ) -> Result<Value, ApiError> {
        let adapter = self.transaq_adapter(connection_id)?;
        let account_id = match account_id {
            Some(id) => id.to_string(),
            None => adapter
                .accounts()
                .await?
                .first()
                .map(|a| a.account_key.account_id().to_string())
                .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Счёт TRANSAQ не найден."))?,
        };
        let key = AccountKey::parse(&format!("{connection_id}:transaq:{account_id}"))?;
        self.manager
            .register_accounts(connection_id, std::slice::from_ref(&account_id));
        let rows = adapter.order_rows(&key).await?;
        let scope = key.to_canonical_string();
        let mut items: Vec<Value> = rows
            .iter()
            .map(|row| transaq_row_json(row, &scope))
            .collect();
        for row in self.journal.cancelled(Some(&scope)) {
            if let Some(existing) = items
                .iter_mut()
                .find(|o| o.get("orderId").and_then(|v| v.as_str()) == Some(row.order_id.as_str()))
            {
                existing["status"] = json!("cancelled");
                existing["cancellable"] = json!(false);
                continue;
            }
            if let Ok(mut stored) = serde_json::from_str::<Value>(&row.payload) {
                stored["status"] = json!("cancelled");
                stored["cancellable"] = json!(false);
                items.push(stored);
            }
        }
        Ok(json!({
            "items": items,
            "accountKey": scope,
            "connectionId": connection_id,
            "brokerId": "transaq",
        }))
    }

    pub(crate) async fn transaq_preview(
        &self,
        account_key: &AccountKey,
        ticker: &str,
        venue: Option<&str>,
        side: Side,
        qty_lots: u32,
        price: &str,
    ) -> Result<Value, ApiError> {
        let connection_id = account_key.connection_id().as_str().to_string();
        let adapter = self.transaq_adapter(&connection_id)?;
        let (instrument, reference) = adapter.resolve_instrument(ticker, venue)?;
        let lot = u32::try_from(instrument.lot.max(1)).unwrap_or(1);
        let step = instrument
            .price_step
            .as_ref()
            .map(|s| s.as_str().to_string())
            .unwrap_or_default();
        let outcome = preview_limit_order_with_side(side, qty_lots, price, &step, lot);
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
            "commission": Option::<String>::None,
            "commissionNote": desk_core::COMMISSION_UNAVAILABLE_NOTE,
            "accountKey": account_key.to_canonical_string(),
            "brokerId": binding.broker_id,
            "mode": binding.mode,
            "liveTrading": self.manager.live_allowed(account_key),
            "brokerSymbol": reference.broker_symbol,
            "canonicalKey": reference.canonical.to_canonical_string(),
            "instrumentRef": reference,
        }))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn transaq_place(
        &self,
        key: &AccountKey,
        ticker: &str,
        venue: Option<&str>,
        side: Side,
        qty_lots: u32,
        price: &str,
    ) -> Result<Value, ApiError> {
        let adapter = self.transaq_adapter(key.connection_id().as_str())?;
        adapter.set_live_opt_in(self.manager.live_allowed(key));
        let (instrument, _) = adapter.resolve_instrument(ticker, venue)?;
        let lot = u32::try_from(instrument.lot.max(1)).unwrap_or(1);
        let step = instrument
            .price_step
            .as_ref()
            .map(|s| s.as_str().to_string())
            .unwrap_or_default();
        let preview = preview_limit_order_with_side(side, qty_lots, price, &step, lot);
        if !preview.ok {
            let mut v = serde_json::to_value(&preview).unwrap_or_else(|_| json!({}));
            if let Some(obj) = v.as_object_mut() {
                obj.insert("accountKey".into(), json!(key.to_canonical_string()));
                obj.insert("brokerId".into(), json!("transaq"));
            }
            return Ok(v);
        }
        let placed = adapter
            .place_limit(key, ticker, venue, side, qty_lots, price)
            .await
            .map_err(|e| e.with_detail("accountKey", &key.to_canonical_string()))?;
        Ok(json!({
            "dryRun": false,
            "orderId": placed.order_id,
            "side": side,
            "status": "new",
            "lotsRequested": qty_lots,
            "lotsExecuted": 0,
            "accountKey": key.to_canonical_string(),
            "brokerId": "transaq",
        }))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn transaq_preview_modify(
        &self,
        account_key: &AccountKey,
        order_id: &str,
        ticker: &str,
        venue: Option<&str>,
        side: Side,
        qty_lots: u32,
        filled_qty_lots: u32,
        price: &str,
    ) -> Result<Value, ApiError> {
        let adapter = self.transaq_adapter(account_key.connection_id().as_str())?;
        let (instrument, reference) = adapter.resolve_instrument(ticker, venue)?;
        let lot = u32::try_from(instrument.lot.max(1)).unwrap_or(1);
        let step = instrument
            .price_step
            .as_ref()
            .map(|s| s.as_str().to_string())
            .unwrap_or_default();
        let outcome =
            preview_modify_limit_order(side, qty_lots, filled_qty_lots, price, &step, lot);
        let binding = self.manager.binding(account_key)?;
        Ok(json!({
            "ok": outcome.ok,
            "dryRun": outcome.dry_run,
            "modifySupported": true,
            "orderId": order_id,
            "side": side,
            "qtyLots": qty_lots,
            "filledQtyLots": filled_qty_lots,
            "price": price,
            "notional": outcome.notional.as_ref().map(|v| v.as_str()),
            "issues": outcome.issues,
            "lot": instrument.lot,
            "priceStep": step,
            "currency": instrument.currency,
            "commission": Option::<String>::None,
            "commissionNote": desk_core::COMMISSION_UNAVAILABLE_NOTE,
            "accountKey": account_key.to_canonical_string(),
            "brokerId": binding.broker_id,
            "mode": binding.mode,
            "liveTrading": self.manager.live_allowed(account_key),
            "brokerSymbol": reference.broker_symbol,
            "canonicalKey": reference.canonical.to_canonical_string(),
        }))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn transaq_modify(
        &self,
        key: &AccountKey,
        order_id: &str,
        ticker: &str,
        venue: Option<&str>,
        side: Side,
        qty_lots: u32,
        filled_qty_lots: u32,
        price: &str,
    ) -> Result<Value, ApiError> {
        let adapter = self.transaq_adapter(key.connection_id().as_str())?;
        adapter.set_live_opt_in(self.manager.live_allowed(key));
        let (instrument, _) = adapter.resolve_instrument(ticker, venue)?;
        let lot = u32::try_from(instrument.lot.max(1)).unwrap_or(1);
        let step = instrument
            .price_step
            .as_ref()
            .map(|s| s.as_str().to_string())
            .unwrap_or_default();
        let preview =
            preview_modify_limit_order(side, qty_lots, filled_qty_lots, price, &step, lot);
        if !preview.ok {
            let mut v = serde_json::to_value(&preview).unwrap_or_else(|_| json!({}));
            if let Some(obj) = v.as_object_mut() {
                obj.insert("orderId".into(), json!(order_id));
                obj.insert("accountKey".into(), json!(key.to_canonical_string()));
                obj.insert("brokerId".into(), json!("transaq"));
            }
            return Ok(v);
        }
        let modified = adapter
            .modify_limit(
                key,
                order_id,
                ticker,
                venue,
                qty_lots,
                filled_qty_lots,
                price,
            )
            .await
            .map_err(|e| {
                e.with_detail("orderId", order_id)
                    .with_detail("accountKey", &key.to_canonical_string())
            })?;
        Ok(json!({
            "ok": true,
            "dryRun": false,
            "orderId": modified.order_id,
            "previousOrderId": modified.previous_order_id,
            "side": side,
            "status": "new",
            "lotsRequested": modified.qty_lots,
            "lotsExecuted": filled_qty_lots,
            "price": modified.price.as_str(),
            "accountKey": key.to_canonical_string(),
            "brokerId": "transaq",
        }))
    }

    pub(crate) async fn transaq_cancel(
        &self,
        key: &AccountKey,
        order_id: &str,
    ) -> Result<Value, ApiError> {
        let adapter = self.transaq_adapter(key.connection_id().as_str())?;
        adapter.set_live_opt_in(self.manager.live_allowed(key));
        let existing = adapter
            .order_rows(key)
            .await
            .ok()
            .and_then(|rows| rows.into_iter().find(|r| r.order_id == order_id));
        adapter.cancel(key, order_id).await.map_err(|err| {
            err.with_detail("orderId", order_id)
                .with_detail("accountKey", &key.to_canonical_string())
        })?;
        let mut row = existing
            .map(|r| transaq_row_json(&r, &key.to_canonical_string()))
            .unwrap_or_else(|| {
                json!({
                    "orderId": order_id,
                    "accountId": key.account_id(),
                    "accountKey": key.to_canonical_string(),
                    "brokerId": "transaq",
                    "ticker": "",
                    "venue": "",
                    "side": "unknown",
                    "orderType": "limit",
                    "qtyLots": 0,
                    "filledQtyLots": 0,
                    "currency": "",
                })
            });
        row["status"] = json!("cancelled");
        row["cancellable"] = json!(false);
        self.journal
            .record_cancelled(&key.to_canonical_string(), order_id, &row.to_string());
        Ok(json!({
            "ok": true,
            "dryRun": false,
            "orderId": order_id,
            "accountKey": key.to_canonical_string(),
            "brokerId": "transaq",
        }))
    }

    /// Market data for a TRANSAQ `accountKey`. `None` means the caller should
    /// keep the existing T-Invest path.
    pub async fn transaq_market_route(
        &self,
        account_key: Option<&str>,
    ) -> Result<Option<Arc<TransaqAdapter>>, ApiError> {
        let Some(raw) = account_key.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        if raw == "all" {
            return Ok(None);
        }
        let key = AccountKey::parse(raw)?;
        if key.broker_id() != BrokerId::Transaq {
            return Ok(None);
        }
        Ok(Some(self.transaq_adapter(key.connection_id().as_str())?))
    }

    pub async fn transaq_search(
        &self,
        adapter: &TransaqAdapter,
        query: &str,
        limit: Option<usize>,
    ) -> Result<Value, ApiError> {
        let items = adapter.find_instruments(query, limit).await?;
        Ok(json!({ "items": items }))
    }

    pub async fn transaq_instrument(
        &self,
        adapter: &TransaqAdapter,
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

    pub async fn transaq_quote(
        &self,
        adapter: &TransaqAdapter,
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

    pub async fn transaq_orderbook(
        &self,
        adapter: &TransaqAdapter,
        ticker: &str,
        venue: Option<&str>,
        depth: i32,
    ) -> Result<Value, ApiError> {
        let book = adapter.get_orderbook(ticker, venue, depth).await?;
        serde_json::to_value(book)
            .map_err(|_| ApiError::new(ErrorCode::Internal, "Ошибка сериализации стакана."))
    }

    pub async fn transaq_candles(
        &self,
        adapter: &TransaqAdapter,
        ticker: &str,
        venue: Option<&str>,
        interval: &str,
    ) -> Result<Value, ApiError> {
        let interval = parse_interval(interval)?;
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
}

fn transaq_row_json(row: &TransaqOrderRow, account_key: &str) -> Value {
    let mut v = serde_json::to_value(row).unwrap_or_else(|_| json!({}));
    if let Some(obj) = v.as_object_mut() {
        obj.insert("accountKey".into(), json!(account_key));
        obj.insert("brokerId".into(), json!("transaq"));
    }
    v
}

fn transaq_endpoint(endpoint: Option<&str>) -> Result<(String, u16), ApiError> {
    let raw = endpoint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            let host = std::env::var(TRANSAQ_HOST_ENV).ok()?;
            let port = std::env::var(TRANSAQ_PORT_ENV).ok()?;
            Some(format!("{}:{}", host.trim(), port.trim()))
        })
        .ok_or_else(|| {
            ApiError::new(
                ErrorCode::InvalidArgument,
                "Для TRANSAQ нужен endpoint host:port.",
            )
        })?;
    let (host, port) = raw.rsplit_once(':').ok_or_else(|| {
        ApiError::new(
            ErrorCode::InvalidArgument,
            "Для TRANSAQ endpoint — это host:port.",
        )
    })?;
    let port: u16 = port
        .parse()
        .map_err(|_| ApiError::new(ErrorCode::InvalidArgument, "Некорректный port TRANSAQ."))?;
    if host.is_empty() || port == 0 {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "Некорректный endpoint TRANSAQ.",
        ));
    }
    Ok((host.to_string(), port))
}

fn iso_to_unix(raw: &str) -> i64 {
    chrono::NaiveDateTime::parse_from_str(raw.trim_end_matches('Z'), "%Y-%m-%dT%H:%M:%S")
        .map(|dt| dt.and_utc().timestamp())
        .unwrap_or(0)
}
