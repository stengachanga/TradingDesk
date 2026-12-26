//! Shared local backend (V2-3, C6): connection manager, accountKey routing
//! through AccountSafetyGuard (C1), preview binding and the SQLite order journal (C4).
//!
//! Used by the loopback HTTP feed (quote_feed) and by desk-mcp, so both see the
//! same connections, the same per-connection live opt-in and the same cancelled
//! orders. Tokens never leave the SecretStore except to call the broker.

pub mod quote_hub;
pub mod window_layout;

use std::sync::Arc;

use desk_adapter_tinvest::{
    cancel_sandbox_order_on_account, classify_adapter_error, list_sandbox_accounts,
    list_sandbox_orders, load_sandbox_portfolio, load_sandbox_token, load_share,
    place_sandbox_limit_on_account, with_sandbox_token, SandboxOrder,
};
use desk_core::{
    preview_limit_order_with_side, verify_preview_binding, AccountKey, AccountMode, ApiError,
    BrokerId, ErrorCode, PreviewBinding, Side,
};
use desk_engine::{
    connections_path, journal_path, ConnectionManager, EnvSecretStore, LayeredSecretStore,
    NewConnection, OrderJournal,
};
use serde::Deserialize;
use serde_json::{json, Value};

pub const DEFAULT_CONNECTION_ID: &str = "tinvest-sandbox-default";

pub struct DeskBackend {
    pub manager: ConnectionManager,
    pub journal: OrderJournal,
    /// Shared quote hub and cross-window link bus (V2-4).
    pub windows: quote_hub::WindowHub,
}

/// Parse an optional accountKey from JSON: string or object, empty = None.
pub fn parse_account_key_value(value: Option<&Value>) -> Result<Option<AccountKey>, ApiError> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(Value::String(s)) => AccountKey::parse(s).map(Some),
        Some(other @ Value::Object(_)) => serde_json::from_value::<AccountKey>(other.clone())
            .map(Some)
            .map_err(|_| {
                ApiError::new(
                    ErrorCode::InvalidArgument,
                    "accountKey должен иметь вид connectionId:brokerId:accountId.",
                )
                .with_detail("field", "accountKey")
            }),
        Some(_) => Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "accountKey должен быть строкой connectionId:brokerId:accountId.",
        )
        .with_detail("field", "accountKey")),
    }
}

pub fn missing_account_key(op: &str) -> ApiError {
    ApiError::new(
        ErrorCode::InvalidArgument,
        "Для place и cancel обязателен accountKey (connectionId:brokerId:accountId). Первый счёт не выбирается.",
    )
    .with_detail("field", "accountKey")
    .with_detail("operation", op)
}

fn no_token(connection_id: &str) -> ApiError {
    ApiError::new(
        ErrorCode::Unauthenticated,
        "Для этого подключения не задан токен.",
    )
    .with_detail("connectionId", connection_id)
}

/// Target of a routed call.
#[derive(Clone, Debug)]
pub struct Target {
    pub connection_id: String,
    pub account_id: Option<String>,
    pub account_key: Option<AccountKey>,
    token: String,
}

impl DeskBackend {
    /// Production backend: persisted connections, platform secret store, SQLite journal.
    pub fn from_env() -> Self {
        let legacy_live = desk_adapter_tinvest::sandbox_live_opt_in();
        let env = EnvSecretStore::with_default_fallback(|| load_sandbox_token().ok());
        let secrets = Arc::new(LayeredSecretStore::platform(env));
        let manager = ConnectionManager::new(Some(connections_path()), secrets, legacy_live);
        let journal = OrderJournal::open(&journal_path());
        Self {
            manager,
            journal,
            windows: quote_hub::WindowHub::new(),
        }
    }

    /// In-memory backend for tests: no files, no OS keychain.
    pub fn in_memory(legacy_live: bool) -> Self {
        let secrets = Arc::new(LayeredSecretStore::memory_and_env(EnvSecretStore::new()));
        Self {
            manager: ConnectionManager::new(None, secrets, legacy_live),
            journal: OrderJournal::memory(),
            windows: quote_hub::WindowHub::new(),
        }
    }

    pub fn connections_json(&self) -> Value {
        json!({
            "items": self.manager.list(),
            "secretBackend": self.manager.secrets().writable_backend(),
            "journalBackend": self.journal.backend(),
        })
    }

    pub fn add_connection(&self, body: &str) -> Result<Value, ApiError> {
        let input: NewConnection = serde_json::from_str(body).map_err(|_| {
            ApiError::new(
                ErrorCode::InvalidArgument,
                "Некорректное тело запроса: ожидаются connectionId, brokerId, mode, label, token.",
            )
            .with_detail("operation", "add_connection")
        })?;
        let view = self.manager.add(input)?;
        serde_json::to_value(view)
            .map(|v| json!({ "ok": true, "connection": v }))
            .map_err(|_| ApiError::new(ErrorCode::Internal, "Ошибка сериализации подключения."))
    }

    pub fn set_connection_live(&self, body: &str) -> Result<Value, ApiError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Body {
            connection_id: String,
            live_enabled: bool,
        }
        let parsed: Body = serde_json::from_str(body).map_err(|_| {
            ApiError::new(
                ErrorCode::InvalidArgument,
                "Ожидаются connectionId и liveEnabled.",
            )
            .with_detail("operation", "set_connection_live")
        })?;
        let view = self
            .manager
            .set_live(parsed.connection_id.trim(), parsed.live_enabled)?;
        Ok(json!({ "ok": true, "connection": view }))
    }

    pub fn remove_connection(&self, connection_id: &str) -> Result<Value, ApiError> {
        self.manager.remove(connection_id.trim())?;
        Ok(json!({ "ok": true }))
    }

    fn token_for(&self, connection_id: &str) -> Result<String, ApiError> {
        self.manager
            .token(connection_id)
            .map(|s| s.expose().to_string())
            .ok_or_else(|| no_token(connection_id))
    }

    /// Resolve a read target. Without accountKey the default connection is used
    /// and the broker account stays optional (legacy "first account" for reads only).
    fn read_target(
        &self,
        key: Option<&AccountKey>,
        legacy_account_id: Option<&str>,
    ) -> Result<Target, ApiError> {
        match self.manager.route_read(key)? {
            Some(routed) => {
                let connection_id = routed.account_key.connection_id().as_str().to_string();
                let token = self.token_for(&connection_id)?;
                Ok(Target {
                    connection_id,
                    account_id: Some(routed.account_key.account_id().to_string()),
                    account_key: Some(routed.account_key),
                    token,
                })
            }
            None => {
                let token = self.token_for(DEFAULT_CONNECTION_ID)?;
                Ok(Target {
                    connection_id: DEFAULT_CONNECTION_ID.to_string(),
                    account_id: legacy_account_id
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                    account_key: None,
                    token,
                })
            }
        }
    }

    /// All accounts of all connections, each tagged with its accountKey.
    /// A failing connection is reported in "errors" and does not hide others (bulkhead).
    pub async fn accounts(&self) -> Result<Value, ApiError> {
        let connections = self.manager.connections();
        let mut items = Vec::new();
        let mut errors = Vec::new();
        let mut default_error: Option<ApiError> = None;
        for conn in &connections {
            let connection_id = conn.connection_id.as_str().to_string();
            let Some(token) = self.manager.token(&connection_id) else {
                if conn.is_default && connections.len() == 1 {
                    return Err(no_token(&connection_id));
                }
                errors.push(json!({
                    "connectionId": connection_id,
                    "code": "Unauthenticated",
                    "message": "Для этого подключения не задан токен.",
                }));
                continue;
            };
            let result =
                with_sandbox_token(token.expose().to_string(), list_sandbox_accounts()).await;
            match result {
                Ok(accounts) => {
                    let ids: Vec<String> = accounts.iter().map(|a| a.account_id.clone()).collect();
                    self.manager.register_accounts(&connection_id, &ids);
                    for account in accounts {
                        let key = AccountKey::new(
                            conn.connection_id.clone(),
                            conn.broker_id,
                            &account.account_id,
                        )?;
                        let mut value =
                            serde_json::to_value(&account).unwrap_or_else(|_| json!({}));
                        if let Some(obj) = value.as_object_mut() {
                            obj.insert("accountKey".into(), json!(key.to_canonical_string()));
                            obj.insert("connectionId".into(), json!(connection_id));
                            obj.insert("brokerId".into(), json!(conn.broker_id));
                            obj.insert("mode".into(), json!(conn.mode));
                            obj.insert(
                                "liveTrading".into(),
                                json!(self.manager.live_allowed(&key)),
                            );
                        }
                        items.push(value);
                    }
                }
                Err(err) => {
                    let api = classify_adapter_error(&err, "get_accounts")
                        .with_detail("connectionId", &connection_id);
                    if conn.is_default && connections.len() == 1 {
                        default_error = Some(api);
                    } else {
                        errors.push(json!({
                            "connectionId": connection_id,
                            "code": api.code,
                            "message": api.message,
                        }));
                    }
                }
            }
        }
        if let Some(err) = default_error {
            return Err(err);
        }
        Ok(json!({ "items": items, "errors": errors }))
    }

    /// Resolve the accountKey of a read when the caller did not pass one:
    /// default connection + the account actually used.
    fn key_for_default(&self, account_id: &str) -> Option<String> {
        AccountKey::default_tinvest_sandbox(account_id)
            .ok()
            .map(|k| k.to_canonical_string())
    }

    pub async fn portfolio(
        &self,
        key: Option<&AccountKey>,
        legacy_account_id: Option<&str>,
    ) -> Result<Value, ApiError> {
        let target = self.read_target(key, legacy_account_id)?;
        let snapshot = with_sandbox_token(
            target.token.clone(),
            load_sandbox_portfolio(target.account_id.as_deref()),
        )
        .await
        .map_err(|err| {
            classify_adapter_error(&err, "get_portfolio")
                .with_detail("connectionId", &target.connection_id)
        })?;
        let mut value = match snapshot {
            Some(snap) => serde_json::to_value(&snap).unwrap_or_else(|_| json!({})),
            None => json!({
                "accountId": null,
                "valuation": "0",
                "valuationCurrency": "RUB",
                "balances": [],
                "positions": [],
            }),
        };
        let used_account = value
            .get("accountId")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let account_key = match &target.account_key {
            Some(k) => Some(k.to_canonical_string()),
            None => used_account
                .as_deref()
                .and_then(|id| self.key_for_default(id)),
        };
        if let (Some(obj), Some(id)) = (value.as_object_mut(), used_account.as_deref()) {
            if target.account_key.is_none() {
                if let Ok(k) = AccountKey::default_tinvest_sandbox(id) {
                    self.manager
                        .register_accounts(DEFAULT_CONNECTION_ID, &[id.to_string()]);
                    let _ = k;
                }
            }
            obj.insert("accountKey".into(), json!(account_key));
            obj.insert("connectionId".into(), json!(target.connection_id));
            obj.insert("brokerId".into(), json!("tinvest"));
        }
        Ok(value)
    }

    /// Orders for the blotter: broker snapshot reconciled with the session blotter,
    /// plus cancelled orders from the shared SQLite journal.
    pub async fn orders(
        &self,
        key: Option<&AccountKey>,
        legacy_account_id: Option<&str>,
        session: &(dyn Fn(Vec<SandboxOrder>, Option<&str>) -> Vec<SandboxOrder> + Sync),
    ) -> Result<Value, ApiError> {
        let target = self.read_target(key, legacy_account_id)?;
        let snapshot = with_sandbox_token(
            target.token.clone(),
            list_sandbox_orders(target.account_id.as_deref()),
        )
        .await
        .map_err(|err| {
            classify_adapter_error(&err, "get_orders")
                .with_detail("connectionId", &target.connection_id)
        })?;
        let scope_account = target
            .account_id
            .clone()
            .or_else(|| snapshot.first().map(|o| o.account_id.clone()));
        let mut items = session(snapshot, scope_account.as_deref());
        let journal_scope = match &target.account_key {
            Some(k) => Some(k.to_canonical_string()),
            None => scope_account
                .as_deref()
                .and_then(|id| self.key_for_default(id)),
        };
        let account_key_out = journal_scope.clone();
        for row in self.journal.cancelled(journal_scope.as_deref()) {
            if items.iter().any(|o| o.order_id == row.order_id) {
                for item in items.iter_mut().filter(|o| o.order_id == row.order_id) {
                    item.status = "cancelled".into();
                    item.cancellable = false;
                }
                continue;
            }
            if let Ok(mut order) = serde_json::from_str::<SandboxOrder>(&row.payload) {
                order.status = "cancelled".into();
                order.cancellable = false;
                items.push(order);
            }
        }
        let mut value_items = Vec::new();
        for item in &items {
            let mut v = serde_json::to_value(item).unwrap_or_else(|_| json!({}));
            if let Some(obj) = v.as_object_mut() {
                let k = match &target.account_key {
                    Some(k) => Some(k.to_canonical_string()),
                    None => self.key_for_default(&item.account_id),
                };
                obj.insert("accountKey".into(), json!(k));
            }
            value_items.push(v);
        }
        Ok(json!({
            "items": value_items,
            "accountKey": account_key_out,
            "connectionId": target.connection_id,
        }))
    }

    /// Account used by preview: explicit accountKey, otherwise the first account of
    /// the default connection (preview is dry-run and places nothing).
    async fn preview_account(
        &self,
        key: Option<&AccountKey>,
    ) -> Result<(AccountKey, String), ApiError> {
        if let Some(key) = key {
            let routed = self.manager.resolve_preview_account(Some(key))?;
            let connection_id = routed.account_key.connection_id().as_str().to_string();
            let token = self.token_for(&connection_id)?;
            return Ok((routed.account_key, token));
        }
        let token = self.token_for(DEFAULT_CONNECTION_ID)?;
        let accounts = with_sandbox_token(token.clone(), list_sandbox_accounts())
            .await
            .map_err(|err| classify_adapter_error(&err, "preview_order"))?;
        let first = accounts
            .first()
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Счёт песочницы не найден."))?;
        let key = AccountKey::default_tinvest_sandbox(&first.account_id)?;
        self.manager
            .register_accounts(DEFAULT_CONNECTION_ID, &[first.account_id.clone()]);
        Ok((key, token))
    }

    pub async fn preview(&self, body: &Value) -> Result<Value, ApiError> {
        let ticker = body
            .get("ticker")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let side = parse_side(body.get("side"))?;
        let qty_lots = parse_qty(body.get("qtyLots"))?;
        let price = body
            .get("price")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let key = parse_account_key_value(body.get("accountKey"))?;
        if ticker.trim().is_empty() {
            return Err(
                ApiError::new(ErrorCode::InvalidArgument, "Не указан тикер инструмента.")
                    .with_detail("field", "ticker"),
            );
        }
        let (account_key, token) = self.preview_account(key.as_ref()).await?;
        let share = with_sandbox_token(token, load_share(&ticker))
            .await
            .map_err(|err| {
                classify_adapter_error(&err, "preview_order").with_detail("ticker", &ticker)
            })?;
        let lot = u32::try_from(share.lot).unwrap_or(0);
        let outcome = preview_limit_order_with_side(side, qty_lots, &price, &share.price_step, lot);
        let binding = self.manager.binding(&account_key)?;
        Ok(json!({
            "ok": outcome.ok,
            "dryRun": outcome.dry_run,
            "side": side,
            "notional": outcome.notional.as_ref().map(|value| value.as_str()),
            "issues": outcome.issues,
            "lot": share.lot,
            "priceStep": share.price_step,
            "currency": share.currency,
            "commission": Option::<String>::None,
            "commissionNote": desk_core::COMMISSION_UNAVAILABLE_NOTE,
            "accountKey": account_key.to_canonical_string(),
            "brokerId": binding.broker_id,
            "mode": binding.mode,
            "liveTrading": self.manager.live_allowed(&account_key),
        }))
    }

    /// Check accountKey (required), live gate and preview binding. Returns the routed target.
    pub fn check_trade(
        &self,
        body: &Value,
        op: &str,
        check_binding: bool,
    ) -> Result<(AccountKey, String, bool), ApiError> {
        let key = parse_account_key_value(body.get("accountKey"))?;
        let Some(key) = key else {
            return Err(missing_account_key(op));
        };
        // Connection/broker validity before the live gate.
        self.manager.route_read(Some(&key))?;
        if check_binding {
            let preview_key = parse_account_key_value(body.get("previewAccountKey"))?;
            if let Some(preview_key) = preview_key {
                let preview_binding = PreviewBinding {
                    broker_id: match body.get("previewBrokerId").and_then(|v| v.as_str()) {
                        Some(raw) => BrokerId::parse(raw)?,
                        None => preview_key.broker_id(),
                    },
                    mode: match body.get("previewMode").and_then(|v| v.as_str()) {
                        Some("live") => AccountMode::Live,
                        _ => AccountMode::Sandbox,
                    },
                    account_key: preview_key,
                };
                let requested = self.manager.binding(&key)?;
                verify_preview_binding(&preview_binding, &requested)?;
            }
        }
        let live = self.manager.live_allowed(&key);
        // A disabled live gate is reported before a missing token.
        let token = if live {
            let connection_id = key.connection_id().as_str().to_string();
            self.token_for(&connection_id)?
        } else {
            String::new()
        };
        Ok((key, token, live))
    }

    /// Place on the explicit accountKey. Returns Ok(value) for success or preview failure body.
    pub async fn place(&self, body: &Value) -> Result<Value, ApiError> {
        let (key, token, live) = self.check_trade(body, "place_order", true)?;
        if !live {
            self.manager.require_trade(Some(&key))?;
        }
        let ticker = body
            .get("ticker")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let side = parse_side(body.get("side"))?;
        let qty_lots = parse_qty(body.get("qtyLots"))?;
        let price = body
            .get("price")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let account_id = key.account_id().to_string();
        let result = with_sandbox_token(token, async move {
            place_sandbox_limit_on_account(&account_id, &ticker, side, qty_lots, &price, live).await
        })
        .await;
        match result {
            Ok(Ok(order)) => {
                let mut v = serde_json::to_value(&order).unwrap_or_else(|_| json!({}));
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("accountKey".into(), json!(key.to_canonical_string()));
                }
                Ok(v)
            }
            Ok(Err(preview)) => {
                let mut v = serde_json::to_value(&preview).unwrap_or_else(|_| json!({}));
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("accountKey".into(), json!(key.to_canonical_string()));
                }
                Ok(v)
            }
            Err(err) => Err(classify_adapter_error(&err, "place_order")
                .with_detail("accountKey", &key.to_canonical_string())),
        }
    }

    /// Cancel on the explicit accountKey and journal the cancelled row.
    pub async fn cancel(
        &self,
        body: &Value,
        before: &(dyn Fn(&str) + Sync),
        lookup: &(dyn Fn(&str) -> Option<SandboxOrder> + Sync),
    ) -> Result<Value, ApiError> {
        let order_id = body
            .get("orderId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let (key, token, live) = self.check_trade(body, "cancel_order", false)?;
        if !live {
            self.manager.require_trade(Some(&key))?;
        }
        if order_id.is_empty() {
            return Err(
                ApiError::new(ErrorCode::InvalidArgument, "Не указан orderId.")
                    .with_detail("field", "orderId"),
            );
        }
        before(&order_id);
        let account_id = key.account_id().to_string();
        let oid = order_id.clone();
        with_sandbox_token(token, async move {
            cancel_sandbox_order_on_account(&account_id, &oid, live).await
        })
        .await
        .map_err(|err| {
            classify_adapter_error(&err, "cancel_order")
                .with_detail("orderId", &order_id)
                .with_detail("accountKey", &key.to_canonical_string())
        })?;
        let mut row = lookup(&order_id).unwrap_or(SandboxOrder {
            order_id: order_id.clone(),
            client_order_id: None,
            account_id: key.account_id().to_string(),
            ticker: String::new(),
            venue: String::new(),
            side: "unknown".into(),
            order_type: "limit".into(),
            qty_lots: 0,
            filled_qty_lots: 0,
            price: None,
            avg_fill_price: None,
            currency: String::new(),
            status: "cancelled".into(),
            cancellable: false,
            created_at: None,
        });
        row.status = "cancelled".into();
        row.cancellable = false;
        if row.account_id.is_empty() {
            row.account_id = key.account_id().to_string();
        }
        let payload = serde_json::to_string(&row).unwrap_or_else(|_| "{}".into());
        self.journal
            .record_cancelled(&key.to_canonical_string(), &order_id, &payload);
        Ok(json!({
            "ok": true,
            "dryRun": false,
            "orderId": order_id,
            "accountKey": key.to_canonical_string(),
        }))
    }
}

pub fn parse_side(value: Option<&Value>) -> Result<Side, ApiError> {
    match value.and_then(|v| v.as_str()).unwrap_or("buy") {
        "buy" => Ok(Side::Buy),
        "sell" => Ok(Side::Sell),
        other => Err(ApiError::new(
            ErrorCode::InvalidArgument,
            format!("Неизвестная сторона заявки: {other}."),
        )
        .with_detail("field", "side")),
    }
}

pub fn parse_qty(value: Option<&Value>) -> Result<u32, ApiError> {
    match value {
        Some(Value::Number(n)) => n
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .ok_or_else(|| ApiError::new(ErrorCode::InvalidArgument, "qtyLots должен быть целым.")),
        Some(Value::String(s)) => s
            .trim()
            .parse::<u32>()
            .map_err(|_| ApiError::new(ErrorCode::InvalidArgument, "qtyLots должен быть целым.")),
        None | Some(Value::Null) => Ok(0),
        _ => Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "qtyLots должен быть целым.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_engine::SecretStore;

    fn backend() -> DeskBackend {
        DeskBackend::in_memory(false)
    }

    fn add(b: &DeskBackend, id: &str) {
        b.add_connection(
            &json!({"connectionId": id, "brokerId": "tinvest", "mode": "sandbox", "token": "t.secret-token-abc"})
                .to_string(),
        )
        .unwrap();
    }

    #[test]
    fn place_and_cancel_without_account_key_are_invalid_argument() {
        let b = backend();
        let err = b
            .check_trade(&json!({"ticker": "SBER"}), "place_order", true)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        let err = b
            .check_trade(
                &json!({"orderId": "1", "accountKey": ""}),
                "cancel_order",
                false,
            )
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
    }

    #[test]
    fn preview_binding_mismatch_is_account_mismatch() {
        let b = backend();
        add(&b, "second");
        let err = b
            .check_trade(
                &json!({
                    "accountKey": "second:tinvest:acc2",
                    "previewAccountKey": "tinvest-sandbox-default:tinvest:acc1"
                }),
                "place_order",
                true,
            )
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::AccountMismatch);
    }

    #[test]
    fn live_disabled_is_per_connection() {
        let b = backend();
        add(&b, "second");
        b.set_connection_live(&json!({"connectionId": "second", "liveEnabled": true}).to_string())
            .unwrap();
        let (_, _, live) = b
            .check_trade(
                &json!({"accountKey": "second:tinvest:a"}),
                "place_order",
                true,
            )
            .unwrap();
        assert!(live);
        let (_, _, live) = b
            .check_trade(
                &json!({"accountKey": "tinvest-sandbox-default:tinvest:a"}),
                "place_order",
                true,
            )
            .unwrap();
        assert!(!live);
        let key = AccountKey::parse("tinvest-sandbox-default:tinvest:a").unwrap();
        assert_eq!(
            b.manager.require_trade(Some(&key)).unwrap_err().code,
            ErrorCode::LiveDisabled
        );
    }

    #[test]
    fn connections_response_has_no_token() {
        let b = backend();
        add(&b, "second");
        let text = b.connections_json().to_string();
        assert!(!text.contains("secret-token"));
        assert!(text.contains("\"tokenConfigured\":true"));
        let stored = b.manager.secrets().get("second").unwrap().unwrap();
        assert_eq!(stored.expose(), "t.secret-token-abc");
    }

    #[test]
    fn object_and_string_account_keys_parse() {
        let k = parse_account_key_value(Some(&json!("c1:tinvest:a1")))
            .unwrap()
            .unwrap();
        assert_eq!(k.account_id(), "a1");
        let k = parse_account_key_value(Some(
            &json!({"connectionId": "c1", "brokerId": "tinvest", "accountId": "a1"}),
        ))
        .unwrap()
        .unwrap();
        assert_eq!(k.to_canonical_string(), "c1:tinvest:a1");
        assert!(parse_account_key_value(Some(&json!("bad"))).is_err());
    }
}
