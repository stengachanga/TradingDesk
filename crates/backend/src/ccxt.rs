//! Crypto market-data routing via ccxt bridge (P6-1, read-only).

use std::sync::Arc;

use desk_adapter_ccxt::{
    preview_crypto_limit, CcxtAdapter, CCXT_BRIDGE_URL_ENV, CCXT_DEFAULT_BRIDGE_URL,
    CCXT_DEFAULT_EXCHANGE,
};
use desk_core::{
    AccountKey, AccountProvider, ApiError, BrokerId, CandleInterval, CanonicalInstrumentKey,
    ErrorCode, MarketDataProvider, Side,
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
        let sandbox_trading = adapter.sandbox_trading().await;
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
                obj.insert("liveTrading".into(), json!(self.manager.live_allowed(&key)));
                obj.insert("readOnly".into(), json!(false));
                obj.insert("testnet".into(), json!(true));
                obj.insert("sandboxTrading".into(), json!(sandbox_trading));
                if sandbox_trading == Some(false) {
                    obj.insert("readOnly".into(), json!(true));
                }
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
        let message = if live_gate {
            "Изменение крипто-заявок ccxt не поддерживается; отмените заявку и выставьте новую в тестовой сети (ccxt sandbox)."
        } else {
            "Портфель и изменение заявок для счёта ccxt не поддерживаются в срезе P6-2b; доступны dry-run, выставление, снятие и список заявок тестовой сети (ccxt sandbox)."
        };
        ApiError::new(code, message)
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

/// P6-2: market orders on ccxt accounts are explicitly unsupported (limit only).
pub(crate) fn ccxt_market_unsupported() -> ApiError {
    ApiError::new(
        ErrorCode::Unsupported,
        "Рыночные заявки для крипто-счетов ccxt не поддерживаются: доступны только лимитные заявки (dry-run и тестовая сеть ccxt sandbox).",
    )
    .with_detail("brokerId", "ccxt")
    .with_detail("orderType", "market")
}

fn decimal_text(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

impl DeskBackend {
    /// P6-2: dry-run of a crypto limit order. Validates and rounds quantity and price
    /// against the ccxt market rules (amount/price step, min/max amount, min/max cost)
    /// and estimates the fee from the market maker rate. Nothing is sent to an exchange.
    pub(crate) async fn ccxt_preview(
        &self,
        account_key: &AccountKey,
        ticker: &str,
        venue: Option<&str>,
        side: Side,
        body: &Value,
    ) -> Result<Value, ApiError> {
        let adapter = self.ccxt_adapter(account_key.connection_id().as_str())?;
        if account_key.account_id() != adapter.venue() {
            return Err(ApiError::new(
                ErrorCode::AccountMismatch,
                "accountKey принадлежит другой бирже ccxt.",
            )
            .with_detail("operation", "preview_order"));
        }
        // Fractional quantity: "qty" (preferred) or "qtyLots" as a decimal string/number.
        let qty = decimal_text(body.get("qty"))
            .or_else(|| decimal_text(body.get("qtyLots")))
            .unwrap_or_default();
        let price = decimal_text(body.get("price")).unwrap_or_default();
        let rules = adapter.market_rules(ticker, venue).await?;
        let preview = preview_crypto_limit(&rules, side, &qty, &price);
        let binding = self.manager.binding(account_key)?;
        let issues: Vec<Value> = preview
            .checks
            .iter()
            .filter(|c| !c.ok)
            .map(|c| json!({ "code": c.code, "message": c.message }))
            .collect();
        let checks: Vec<Value> = preview
            .checks
            .iter()
            .map(|c| json!({ "code": c.code, "ok": c.ok, "message": c.message }))
            .collect();
        Ok(json!({
            "ok": preview.ok,
            "dryRun": true,
            "side": side,
            "orderType": "limit",
            "ticker": rules.symbol,
            "venue": adapter.venue(),
            "canonicalKey": format!("tv:{}@{}", rules.symbol, adapter.venue()),
            "qty": preview.qty,
            "qtyRounded": preview.qty_rounded,
            "price": preview.price,
            "priceRounded": preview.price_rounded,
            "rounded": preview.rounded,
            "notional": preview.notional,
            "estimatedFee": preview.estimated_fee,
            "feeRate": preview.fee_rate,
            "feeRole": preview.fee_role,
            "feeCurrency": preview.fee_currency,
            "commission": preview.estimated_fee,
            "commissionNote": if preview.estimated_fee.is_some() {
                "Оценка по ставке maker рынка ccxt; фактическая комиссия биржи может отличаться."
            } else {
                "Биржа не сообщила ставку комиссии."
            },
            "amountStep": rules.amount_step.map(|d| d.normalize().to_string()),
            "priceStep": rules.price_step.map(|d| d.normalize().to_string()),
            "minAmount": rules.min_amount.map(|d| d.normalize().to_string()),
            "minCost": rules.min_cost.map(|d| d.normalize().to_string()),
            "base": rules.base,
            "currency": rules.quote,
            "lot": 1,
            "checks": checks,
            "issues": issues,
            "placementNote": if rules.sandbox_trading == Some(false) {
                "Тестовая сеть у этой биржи недоступна — только рыночные данные и dry-run"
            } else {
                "Тестовая сеть биржи (ccxt sandbox). Выставление и снятие доступны только при включённом live-переключателе подключения; mainnet запрещён."
            },
            "sandboxTrading": rules.sandbox_trading,
            "testnet": true,
            "accountKey": account_key.to_canonical_string(),
            "brokerId": binding.broker_id,
            "mode": binding.mode,
            "liveTrading": self.manager.live_allowed(account_key),
        }))
    }

    /// P6-2b: open orders for a ccxt account on the exchange TESTNET (ccxt sandbox).
    pub(crate) async fn ccxt_orders(
        &self,
        connection_id: &str,
        account_id: Option<&str>,
    ) -> Result<Value, ApiError> {
        let adapter = self.ccxt_adapter(connection_id)?;
        let expected_venue = adapter.venue();
        let target_id = account_id.unwrap_or(expected_venue);
        let key = AccountKey::new(
            desk_core::ConnectionId::parse(connection_id)?,
            BrokerId::Ccxt,
            target_id,
        )?;
        let orders = adapter.list_testnet_orders(&key, None).await?;
        let items: Vec<Value> = orders
            .into_iter()
            .map(|o| {
                let quote = o.symbol.split('/').nth(1).unwrap_or("USDT").to_string();
                json!({
                    "orderId": o.order_id,
                    "clientOrderId": o.client_order_id,
                    "accountId": key.account_id(),
                    "accountKey": key.to_canonical_string(),
                    "brokerId": "ccxt",
                    "testnet": true,
                    "ticker": o.symbol,
                    "venue": o.venue,
                    "side": o.side,
                    "orderType": o.order_type,
                    "qty": o.amount,
                    "filledQty": o.filled,
                    "qtyLots": o.amount.parse::<f64>().unwrap_or(0.0),
                    "filledQtyLots": o.filled.parse::<f64>().unwrap_or(0.0),
                    "price": o.price,
                    "currency": quote,
                    "status": o.status,
                    "cancellable": o.cancellable,
                    "createdAt": o.created_at,
                })
            })
            .collect();
        Ok(json!({
            "accountId": key.account_id(),
            "accountKey": key.to_canonical_string(),
            "brokerId": "ccxt",
            "mode": "sandbox",
            "testnet": true,
            "items": items,
        }))
    }

    /// P6-2b: place a limit order on the exchange TESTNET (ccxt sandbox).
    /// Runs P6-2 dry-run validation first and submits the rounded quantity and price.
    pub(crate) async fn ccxt_place(
        &self,
        key: &AccountKey,
        ticker: &str,
        venue: Option<&str>,
        side: Side,
        body: &Value,
    ) -> Result<Value, ApiError> {
        let adapter = self.ccxt_adapter(key.connection_id().as_str())?;
        let live = self.manager.live_allowed(key);
        adapter.set_live_opt_in(live);
        if !live {
            self.manager.require_trade(Some(key))?;
        }
        let preview = self.ccxt_preview(key, ticker, venue, side, body).await?;
        if preview.get("sandboxTrading").and_then(Value::as_bool) == Some(false) {
            return Err(ApiError::new(
                ErrorCode::Unsupported,
                "Тестовая сеть у этой биржи недоступна — только рыночные данные и dry-run",
            )
            .with_detail("brokerId", "ccxt"));
        }
        if preview.get("ok").and_then(|v| v.as_bool()) != Some(true) {
            return Ok(preview);
        }
        let qty_rounded = preview
            .get("qtyRounded")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let price_rounded = preview
            .get("priceRounded")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let client_order_id = body
            .get("clientOrderId")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty());
        let placed = adapter
            .place_testnet_limit(
                key,
                ticker,
                venue,
                side,
                qty_rounded,
                price_rounded,
                client_order_id,
            )
            .await?;
        Ok(json!({
            "dryRun": false,
            "testnet": true,
            "orderId": placed.order_id,
            "clientOrderId": placed.client_order_id,
            "ticker": placed.symbol,
            "venue": placed.venue,
            "side": placed.side,
            "orderType": "limit",
            "qty": placed.amount,
            "filledQty": placed.filled,
            "price": placed.price,
            "status": placed.status,
            "accountKey": key.to_canonical_string(),
            "brokerId": "ccxt",
            "mode": "sandbox",
        }))
    }

    /// P6-2b: cancel an order on the exchange TESTNET (ccxt sandbox).
    pub(crate) async fn ccxt_cancel(
        &self,
        key: &AccountKey,
        order_id: &str,
        symbol: Option<&str>,
    ) -> Result<Value, ApiError> {
        let adapter = self.ccxt_adapter(key.connection_id().as_str())?;
        let live = self.manager.live_allowed(key);
        adapter.set_live_opt_in(live);
        if !live {
            self.manager.require_trade(Some(key))?;
        }
        adapter.cancel_testnet_order(key, order_id, symbol).await?;
        Ok(json!({
            "ok": true,
            "testnet": true,
            "orderId": order_id,
            "accountKey": key.to_canonical_string(),
            "brokerId": "ccxt",
        }))
    }
}
