//! Shared local backend (V2-3, C6): connection manager, accountKey routing
//! through AccountSafetyGuard (C1), preview binding and the SQLite order journal (C4).
//!
//! Used by the loopback HTTP feed (quote_feed) and by desk-mcp, so both see the
//! same connections, the same per-connection live opt-in and the same cancelled
//! orders. Tokens never leave the SecretStore except to call the broker.

pub mod analytics;
pub mod backtest;
mod ccxt;
mod quik;
pub mod quote_hub;
pub mod robots;
pub mod trades;
mod transaq;
pub mod window_layout;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::ccxt::ccxt_market_unsupported;
use desk_adapter_alor::{AlorAdapter, AlorOrderRow};
use desk_adapter_ccxt::CcxtAdapter;
use desk_adapter_finam::{FinamAdapter, FinamOrderRow};
use desk_adapter_quik::QuikAdapter;
use desk_adapter_tinvest::{
    cancel_sandbox_order_on_account, classify_adapter_error, list_sandbox_accounts,
    list_sandbox_orders, load_sandbox_portfolio, load_sandbox_token, load_share,
    place_sandbox_limit_on_account, replace_sandbox_order_on_account, with_sandbox_token,
    SandboxOrder,
};
use desk_adapter_transaq::TransaqAdapter;
use desk_core::{
    preview_limit_order_with_side, preview_modify_limit_order, verify_preview_binding, AccountKey,
    AccountMode, ApiError, BrokerId, DecimalString, ErrorCode, PreviewBinding, Side,
};
use desk_engine::{
    connections_path, journal_path, ConnectionManager, EnvSecretStore, LayeredSecretStore,
    NewConnection, OrderJournal,
};
use serde::Deserialize;
use serde_json::{json, Value};

pub const DEFAULT_CONNECTION_ID: &str = "tinvest-sandbox-default";

fn dll_file_present(env_name: &str, explicit: Option<&str>) -> bool {
    let path = explicit
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| std::env::var(env_name).ok())
        .unwrap_or_default();
    !path.trim().is_empty() && std::path::Path::new(path.trim()).is_file()
}

pub struct DeskBackend {
    pub manager: ConnectionManager,
    pub journal: OrderJournal,
    /// Shared quote hub and cross-window link bus (V2-4).
    pub windows: quote_hub::WindowHub,
    /// Finam adapters per connection (V2-5): keep the JWT cache and circuit breaker.
    finam: Mutex<HashMap<String, (u64, String, Arc<FinamAdapter>)>>,
    /// Alor adapters per connection (V2-8): keep the JWT cache and circuit breaker.
    alor: Mutex<HashMap<String, (u64, String, Arc<AlorAdapter>)>>,
    /// TRANSAQ sessions per connection (P5-2).
    transaq: Mutex<HashMap<String, (u64, String, Arc<TransaqAdapter>)>>,
    /// QUIK sessions per connection (P5-3).
    quik: Mutex<HashMap<String, (String, Arc<QuikAdapter>)>>,
    /// ccxt crypto market-data adapters per connection (P6-1).
    ccxt: Mutex<HashMap<String, (String, Arc<CcxtAdapter>)>>,
    /// Local SQLite WAL analytics history (V2-6), same desk.sqlite as the order journal.
    pub analytics: analytics::AnalyticsService,
    /// Deterministic historical backtest manager (P6-3, read-only).
    pub backtest: backtest::BacktestManager,
    /// Isolated robot processes (P4-1). Shared by the feed after `bind_robot_engine`.
    pub robots: Arc<desk_robots::RobotHost>,
    /// Average entry prices rebuilt from account operations for the `maxLoss` check.
    robot_costs: Mutex<HashMap<String, robots::CostCache>>,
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

fn fingerprint(secret: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    secret.hash(&mut hasher);
    hasher.finish()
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
            finam: Mutex::new(HashMap::new()),
            alor: Mutex::new(HashMap::new()),
            transaq: Mutex::new(HashMap::new()),
            quik: Mutex::new(HashMap::new()),
            ccxt: Mutex::new(HashMap::new()),
            analytics: analytics::AnalyticsService::open_default(),
            backtest: backtest::BacktestManager::new(),
            robots: Arc::new(desk_robots::RobotHost::new()),
            robot_costs: Mutex::new(HashMap::new()),
        }
    }

    /// In-memory backend for tests: no files, no OS keychain.
    pub fn in_memory(legacy_live: bool) -> Self {
        let secrets = Arc::new(LayeredSecretStore::memory_and_env(EnvSecretStore::new()));
        Self {
            manager: ConnectionManager::new(None, secrets, legacy_live),
            journal: OrderJournal::memory(),
            windows: quote_hub::WindowHub::new(),
            finam: Mutex::new(HashMap::new()),
            alor: Mutex::new(HashMap::new()),
            transaq: Mutex::new(HashMap::new()),
            quik: Mutex::new(HashMap::new()),
            ccxt: Mutex::new(HashMap::new()),
            analytics: analytics::AnalyticsService::memory(),
            backtest: backtest::BacktestManager::new(),
            robots: Arc::new(desk_robots::RobotHost::new()),
            robot_costs: Mutex::new(HashMap::new()),
        }
    }

    /// Connection views with broker-specific environment fallbacks reflected
    /// (v2.0.1): a Finam connection served by FINAM_API_TOKEN or an Alor
    /// connection served by ALOR_REFRESH_TOKEN reports tokenConfigured true
    /// and tokenSource env, matching what token_for actually uses.
    fn connection_views(&self) -> Vec<Value> {
        self.manager
            .list()
            .into_iter()
            .map(|view| {
                let mut value = serde_json::to_value(&view).unwrap_or(Value::Null);
                self.apply_env_token_fallback(&mut value);
                value
            })
            .collect()
    }

    fn connection_view_json<T: serde::Serialize>(&self, view: &T) -> Value {
        let mut value = serde_json::to_value(view).unwrap_or(Value::Null);
        self.apply_env_token_fallback(&mut value);
        value
    }

    fn apply_env_token_fallback(&self, value: &mut Value) {
        let Some(obj) = value.as_object_mut() else {
            return;
        };
        if obj.get("tokenConfigured").and_then(Value::as_bool) == Some(true) {
            return;
        }
        let broker = obj.get("brokerId").and_then(Value::as_str).unwrap_or("");
        let env_name = match broker {
            "finam" => desk_adapter_finam::FINAM_TOKEN_ENV,
            "alor" => desk_adapter_alor::ALOR_TOKEN_ENV,
            "transaq" => desk_adapter_transaq::TRANSAQ_PASSWORD_ENV,
            _ => return,
        };
        let present = std::env::var(env_name)
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false);
        if present {
            obj.insert("tokenConfigured".into(), json!(true));
            obj.insert("tokenSource".into(), json!("env"));
            obj.insert("status".into(), json!("ok"));
        }
    }

    pub fn brokers_json(&self) -> Value {
        json!({ "items": self.broker_catalog() })
    }

    pub fn broker_catalog(&self) -> Vec<desk_core::BrokerCatalogItem> {
        self.broker_catalog_for(std::env::consts::OS)
    }

    /// P5-4: a Windows catalog without the user's DLL stays honest. Other brokers stay available.
    pub fn broker_catalog_for(&self, os: &str) -> Vec<desk_core::BrokerCatalogItem> {
        let mut items = desk_core::broker_catalog(os);
        if os != "windows" {
            return items;
        }
        for item in &mut items {
            if item.available
                && matches!(item.broker_id, BrokerId::Transaq | BrokerId::Quik)
                && !self.windows_dll_ready(item.broker_id)
            {
                item.available = false;
                item.reason = Some("нет DLL");
            }
        }
        items
    }

    pub fn adapter_notice(&self) -> Option<String> {
        let refused: Vec<String> = self
            .broker_catalog()
            .into_iter()
            .filter(|item| !item.available)
            .map(|item| format!("{} — {}", item.name, item.reason.unwrap_or("недоступен")))
            .collect();
        if refused.is_empty() {
            None
        } else {
            Some(format!("AdapterUnavailable: {}", refused.join("; ")))
        }
    }

    fn windows_dll_ready(&self, broker: BrokerId) -> bool {
        let env = match broker {
            BrokerId::Transaq => desk_adapter_transaq::DLL_ENV,
            BrokerId::Quik => desk_adapter_quik::DLL_ENV,
            _ => return true,
        };
        if dll_file_present(env, None) {
            return true;
        }
        self.manager.list().iter().any(|view| {
            view.broker_id == broker
                && view.dll_path.as_deref().is_some_and(|path| {
                    let path = path.trim();
                    !path.is_empty() && std::path::Path::new(path).is_file()
                })
        })
    }

    fn refuse_missing_dll(&self, input: &NewConnection) -> Result<(), ApiError> {
        if std::env::consts::OS != "windows" {
            return Ok(());
        }
        let broker = input.broker_id.as_deref().unwrap_or("tinvest");
        let (env, label) = match broker {
            "transaq" => (desk_adapter_transaq::DLL_ENV, "TXmlConnector.dll"),
            "quik" => (desk_adapter_quik::DLL_ENV, "TRANS2QUIK.DLL"),
            _ => return Ok(()),
        };
        if dll_file_present(env, input.dll_path.as_deref()) {
            return Ok(());
        }
        Err(
            ApiError::new(ErrorCode::AdapterUnavailable, format!("нет DLL: {label}"))
                .with_detail("brokerId", broker)
                .with_detail("os", "windows"),
        )
    }

    pub fn connections_json(&self) -> Value {
        json!({
            "items": self.connection_views(),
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
        self.refuse_missing_dll(&input)?;
        let view = self.manager.add(input)?;
        Ok(json!({ "ok": true, "connection": self.connection_view_json(&view) }))
    }

    pub fn set_connection_live(&self, body: &str) -> Result<Value, ApiError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Body {
            connection_id: String,
            live_enabled: bool,
            #[serde(default)]
            demo_account_id: Option<String>,
        }
        let parsed: Body = serde_json::from_str(body).map_err(|_| {
            ApiError::new(
                ErrorCode::InvalidArgument,
                "Ожидаются connectionId и liveEnabled.",
            )
            .with_detail("operation", "set_connection_live")
        })?;
        let view = self.manager.set_live(
            parsed.connection_id.trim(),
            parsed.live_enabled,
            parsed.demo_account_id.as_deref(),
        )?;
        Ok(json!({ "ok": true, "connection": self.connection_view_json(&view) }))
    }

    pub fn remove_connection(&self, connection_id: &str) -> Result<Value, ApiError> {
        self.manager.remove(connection_id.trim())?;
        self.finam
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(connection_id.trim());
        self.alor
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(connection_id.trim());
        self.transaq
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(connection_id.trim());
        self.quik
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(connection_id.trim());
        Ok(json!({ "ok": true }))
    }

    pub(crate) fn token_for(&self, connection_id: &str) -> Result<String, ApiError> {
        if let Some(secret) = self.manager.token(connection_id) {
            return Ok(secret.expose().to_string());
        }
        // V2-5: FINAM_API_TOKEN is a fallback only for Finam connections.
        if self
            .manager
            .get(connection_id)
            .is_some_and(|c| c.broker_id == BrokerId::Finam)
        {
            if let Ok(value) = std::env::var(desk_adapter_finam::FINAM_TOKEN_ENV) {
                if !value.trim().is_empty() {
                    return Ok(value.trim().to_string());
                }
            }
        }
        // V2-8: ALOR_REFRESH_TOKEN is a fallback only for Alor connections.
        if self
            .manager
            .get(connection_id)
            .is_some_and(|c| c.broker_id == BrokerId::Alor)
        {
            if let Ok(value) = std::env::var(desk_adapter_alor::ALOR_TOKEN_ENV) {
                if !value.trim().is_empty() {
                    return Ok(value.trim().to_string());
                }
            }
        }
        if self
            .manager
            .get(connection_id)
            .is_some_and(|c| matches!(c.broker_id, BrokerId::Quik | BrokerId::Ccxt))
        {
            return Ok(String::new());
        }
        if self
            .manager
            .get(connection_id)
            .is_some_and(|c| c.broker_id == BrokerId::Transaq)
        {
            if let Ok(value) = std::env::var(desk_adapter_transaq::TRANSAQ_PASSWORD_ENV) {
                if !value.trim().is_empty() {
                    return Ok(value.trim().to_string());
                }
            }
        }
        Err(no_token(connection_id))
    }

    /// Cached Alor adapter for a connection. Rebuilt when the secret, contour or endpoints change.
    pub(crate) fn alor_adapter(&self, connection_id: &str) -> Result<Arc<AlorAdapter>, ApiError> {
        let conn = self
            .manager
            .get(connection_id)
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Подключение не найдено."))?;
        let token = self.token_for(connection_id)?;
        let print = fingerprint(&token);
        let signature = format!(
            "{:?}|{}|{}",
            conn.mode,
            conn.endpoint.clone().unwrap_or_default(),
            conn.auth_endpoint.clone().unwrap_or_default()
        );
        let mut cache = self.alor.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((cached_print, cached_signature, existing)) = cache.get(connection_id) {
            if *cached_print == print && *cached_signature == signature {
                return Ok(existing.clone());
            }
        }
        let adapter = Arc::new(
            AlorAdapter::new(
                conn.connection_id.clone(),
                conn.mode,
                token,
                conn.endpoint.as_deref(),
                conn.auth_endpoint.as_deref(),
            )?
            .with_portfolio_hint(conn.client_id.clone()),
        );
        cache.insert(
            connection_id.to_string(),
            (print, signature, adapter.clone()),
        );
        Ok(adapter)
    }

    fn broker_of(&self, connection_id: &str) -> Option<BrokerId> {
        self.manager.get(connection_id).map(|c| c.broker_id)
    }

    /// Cached Finam adapter for a connection. Rebuilt when the secret or endpoint changes.
    pub(crate) fn finam_adapter(&self, connection_id: &str) -> Result<Arc<FinamAdapter>, ApiError> {
        let conn = self
            .manager
            .get(connection_id)
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Подключение не найдено."))?;
        let token = self.token_for(connection_id)?;
        let print = fingerprint(&token);
        let endpoint = conn.endpoint.clone().unwrap_or_default();
        let mut cache = self.finam.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((cached_print, cached_endpoint, existing)) = cache.get(connection_id) {
            if *cached_print == print && *cached_endpoint == endpoint {
                return Ok(existing.clone());
            }
        }
        let adapter = Arc::new(
            FinamAdapter::new(
                conn.connection_id.clone(),
                conn.mode,
                token,
                conn.endpoint.as_deref(),
            )?
            .with_account_hint(conn.client_id.clone()),
        );
        cache.insert(
            connection_id.to_string(),
            (print, endpoint, adapter.clone()),
        );
        Ok(adapter)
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
            let token = match self.token_for(&connection_id) {
                Ok(token) => token,
                Err(_) => {
                    if conn.is_default && connections.len() == 1 {
                        return Err(no_token(&connection_id));
                    }
                    errors.push(json!({
                        "connectionId": connection_id,
                        "code": "Unauthenticated",
                        "message": "Для этого подключения не задан токен.",
                    }));
                    continue;
                }
            };
            let token = Some(token);
            #[allow(irrefutable_let_patterns)]
            let Some(token) = token
            else {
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
            if conn.broker_id == BrokerId::Ccxt {
                match self.ccxt_accounts(&connection_id).await {
                    Ok(rows) => items.extend(rows),
                    Err(api) => errors.push(json!({
                        "connectionId": connection_id,
                        "brokerId": "ccxt",
                        "code": api.code,
                        "message": api.message,
                    })),
                }
                continue;
            }
            if conn.broker_id == BrokerId::Quik {
                match self.quik_accounts(&connection_id).await {
                    Ok(rows) => items.extend(rows),
                    Err(api) => errors.push(json!({
                        "connectionId": connection_id,
                        "brokerId": "quik",
                        "code": api.code,
                        "message": api.message,
                    })),
                }
                continue;
            }
            if conn.broker_id == BrokerId::Transaq {
                match self.transaq_accounts(&connection_id).await {
                    Ok(rows) => items.extend(rows),
                    Err(api) => errors.push(json!({
                        "connectionId": connection_id,
                        "brokerId": "transaq",
                        "code": api.code,
                        "message": api.message,
                    })),
                }
                continue;
            }
            if conn.broker_id == BrokerId::Alor {
                match self.alor_accounts(&connection_id).await {
                    Ok(rows) => items.extend(rows),
                    Err(api) => errors.push(json!({
                        "connectionId": connection_id,
                        "brokerId": "alor",
                        "code": api.code,
                        "message": api.message,
                    })),
                }
                continue;
            }
            if conn.broker_id == BrokerId::Finam {
                match self.finam_accounts(&connection_id).await {
                    Ok(rows) => items.extend(rows),
                    Err(api) => errors.push(json!({
                        "connectionId": connection_id,
                        "brokerId": "finam",
                        "code": api.code,
                        "message": api.message,
                    })),
                }
                continue;
            }
            let result = with_sandbox_token(token.to_string(), list_sandbox_accounts()).await;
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

    /// Finam accounts of one connection, tagged like T-Invest rows.
    async fn finam_accounts(&self, connection_id: &str) -> Result<Vec<Value>, ApiError> {
        let conn = self
            .manager
            .get(connection_id)
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Подключение не найдено."))?;
        let adapter = self.finam_adapter(connection_id)?;
        let accounts = adapter
            .accounts()
            .await
            .map_err(|e| e.with_detail("connectionId", connection_id))?;
        let ids: Vec<String> = accounts.iter().map(|a| a.account_id.clone()).collect();
        self.manager.register_accounts(connection_id, &ids);
        let mut rows = Vec::new();
        for account in accounts {
            let key = AccountKey::new(
                conn.connection_id.clone(),
                BrokerId::Finam,
                &account.account_id,
            )?;
            let mut value = serde_json::to_value(&account).unwrap_or_else(|_| json!({}));
            if let Some(obj) = value.as_object_mut() {
                obj.insert("accountKey".into(), json!(key.to_canonical_string()));
                obj.insert("connectionId".into(), json!(connection_id));
                obj.insert("brokerId".into(), json!("finam"));
                obj.insert("mode".into(), json!(conn.mode));
                obj.insert("liveTrading".into(), json!(self.manager.live_allowed(&key)));
            }
            rows.push(value);
        }
        Ok(rows)
    }

    /// Alor accounts of one connection, tagged like T-Invest rows.
    async fn alor_accounts(&self, connection_id: &str) -> Result<Vec<Value>, ApiError> {
        let conn = self
            .manager
            .get(connection_id)
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Подключение не найдено."))?;
        let adapter = self.alor_adapter(connection_id)?;
        let accounts = adapter
            .accounts()
            .await
            .map_err(|e| e.with_detail("connectionId", connection_id))?;
        let ids: Vec<String> = accounts.iter().map(|a| a.account_id.clone()).collect();
        self.manager.register_accounts(connection_id, &ids);
        let mut rows = Vec::new();
        for account in accounts {
            let key = AccountKey::new(
                conn.connection_id.clone(),
                BrokerId::Alor,
                &account.account_id,
            )?;
            let mut value = serde_json::to_value(&account).unwrap_or_else(|_| json!({}));
            if let Some(obj) = value.as_object_mut() {
                obj.insert("accountKey".into(), json!(key.to_canonical_string()));
                obj.insert("connectionId".into(), json!(connection_id));
                obj.insert("brokerId".into(), json!("alor"));
                obj.insert("mode".into(), json!(conn.mode));
                obj.insert("liveTrading".into(), json!(self.manager.live_allowed(&key)));
            }
            rows.push(value);
        }
        Ok(rows)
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
        if self.broker_of(&target.connection_id) == Some(BrokerId::Ccxt) {
            return Err(self.ccxt_readonly_error("get_portfolio", false));
        }
        if self.broker_of(&target.connection_id) == Some(BrokerId::Quik) {
            return self
                .quik_portfolio(&target.connection_id, target.account_id.as_deref())
                .await;
        }
        if self.broker_of(&target.connection_id) == Some(BrokerId::Transaq) {
            return self
                .transaq_portfolio(&target.connection_id, target.account_id.as_deref())
                .await;
        }
        if self.broker_of(&target.connection_id) == Some(BrokerId::Alor) {
            return self.alor_portfolio(&target).await;
        }
        if self.broker_of(&target.connection_id) == Some(BrokerId::Finam) {
            return self.finam_portfolio(&target).await;
        }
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

    async fn finam_portfolio(&self, target: &Target) -> Result<Value, ApiError> {
        let adapter = self.finam_adapter(&target.connection_id)?;
        let account_id = match &target.account_id {
            Some(id) => id.clone(),
            None => adapter
                .accounts()
                .await
                .map_err(|e| e.with_detail("connectionId", &target.connection_id))?
                .first()
                .map(|a| a.account_id.clone())
                .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Счёт Финама не найден."))?,
        };
        let mut value = adapter
            .portfolio_json(&account_id)
            .await
            .map_err(|e| e.with_detail("connectionId", &target.connection_id))?;
        let key = AccountKey::parse(&format!("{}:finam:{}", target.connection_id, account_id))?;
        self.manager
            .register_accounts(&target.connection_id, std::slice::from_ref(&account_id));
        if let Some(obj) = value.as_object_mut() {
            obj.insert("accountKey".into(), json!(key.to_canonical_string()));
            obj.insert("connectionId".into(), json!(target.connection_id));
            obj.insert("brokerId".into(), json!("finam"));
        }
        Ok(value)
    }

    async fn alor_portfolio(&self, target: &Target) -> Result<Value, ApiError> {
        let adapter = self.alor_adapter(&target.connection_id)?;
        let account_id = match &target.account_id {
            Some(id) => id.clone(),
            None => adapter
                .accounts()
                .await
                .map_err(|e| e.with_detail("connectionId", &target.connection_id))?
                .first()
                .map(|a| a.account_id.clone())
                .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Счёт Алора не найден."))?,
        };
        let mut value = adapter
            .portfolio_json(&account_id)
            .await
            .map_err(|e| e.with_detail("connectionId", &target.connection_id))?;
        let key = AccountKey::parse(&format!("{}:alor:{}", target.connection_id, account_id))?;
        self.manager
            .register_accounts(&target.connection_id, std::slice::from_ref(&account_id));
        if let Some(obj) = value.as_object_mut() {
            obj.insert("accountKey".into(), json!(key.to_canonical_string()));
            obj.insert("connectionId".into(), json!(target.connection_id));
            obj.insert("brokerId".into(), json!("alor"));
        }
        Ok(value)
    }

    /// «Все счета»: portfolio snapshots of every account of every connection.
    /// A failing connection is reported in `errors` and does not hide the others.
    pub async fn portfolio_all(&self) -> Result<Value, ApiError> {
        let accounts = self.accounts().await?;
        let mut items = Vec::new();
        let mut errors = accounts
            .get("errors")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        for account in accounts
            .get("items")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
        {
            let Some(key) = account
                .get("accountKey")
                .and_then(|v| v.as_str())
                .and_then(|k| AccountKey::parse(k).ok())
            else {
                continue;
            };
            match self.portfolio(Some(&key), None).await {
                Ok(snapshot) => items.push(snapshot),
                Err(err) => errors.push(json!({
                    "connectionId": key.connection_id().as_str(),
                    "brokerId": key.broker_id(),
                    "accountKey": key.to_canonical_string(),
                    "code": err.code,
                    "message": err.message,
                })),
            }
        }
        Ok(json!({ "scope": "all", "items": items, "errors": errors }))
    }

    /// «Все счета»: orders of every account of every connection, each tagged with brokerId.
    pub async fn orders_all(
        &self,
        session: &(dyn Fn(Vec<SandboxOrder>, Option<&str>) -> Vec<SandboxOrder> + Sync),
    ) -> Result<Value, ApiError> {
        let accounts = self.accounts().await?;
        let mut items = Vec::new();
        let mut errors = accounts
            .get("errors")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        for account in accounts
            .get("items")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
        {
            let Some(key) = account
                .get("accountKey")
                .and_then(|v| v.as_str())
                .and_then(|k| AccountKey::parse(k).ok())
            else {
                continue;
            };
            match self.orders(Some(&key), None, session).await {
                Ok(snapshot) => {
                    if let Some(rows) = snapshot.get("items").and_then(|v| v.as_array()) {
                        items.extend(rows.iter().cloned());
                    }
                }
                Err(err) => errors.push(json!({
                    "connectionId": key.connection_id().as_str(),
                    "brokerId": key.broker_id(),
                    "accountKey": key.to_canonical_string(),
                    "code": err.code,
                    "message": err.message,
                })),
            }
        }
        Ok(json!({ "scope": "all", "items": items, "errors": errors }))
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
        if self.broker_of(&target.connection_id) == Some(BrokerId::Ccxt) {
            return self
                .ccxt_orders(&target.connection_id, target.account_id.as_deref())
                .await;
        }
        if self.broker_of(&target.connection_id) == Some(BrokerId::Quik) {
            return self
                .quik_orders(&target.connection_id, target.account_id.as_deref())
                .await;
        }
        if self.broker_of(&target.connection_id) == Some(BrokerId::Transaq) {
            return self
                .transaq_orders(&target.connection_id, target.account_id.as_deref())
                .await;
        }
        if self.broker_of(&target.connection_id) == Some(BrokerId::Alor) {
            return self.alor_orders(&target).await;
        }
        if self.broker_of(&target.connection_id) == Some(BrokerId::Finam) {
            return self.finam_orders(&target).await;
        }
        let mut value = self.tinvest_orders(&target, session).await?;
        if let Some(rows) = value.get_mut("items").and_then(|v| v.as_array_mut()) {
            for row in rows {
                if let Some(obj) = row.as_object_mut() {
                    obj.entry("brokerId").or_insert(json!("tinvest"));
                }
            }
        }
        Ok(value)
    }

    async fn finam_orders(&self, target: &Target) -> Result<Value, ApiError> {
        let adapter = self.finam_adapter(&target.connection_id)?;
        let account_id = match &target.account_id {
            Some(id) => id.clone(),
            None => adapter
                .accounts()
                .await?
                .first()
                .map(|a| a.account_id.clone())
                .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Счёт Финама не найден."))?,
        };
        let key = AccountKey::parse(&format!("{}:finam:{}", target.connection_id, account_id))?;
        self.manager
            .register_accounts(&target.connection_id, std::slice::from_ref(&account_id));
        let rows = adapter
            .order_rows(&key)
            .await
            .map_err(|e| e.with_detail("connectionId", &target.connection_id))?;
        let scope = key.to_canonical_string();
        let mut items: Vec<Value> = rows.iter().map(|row| finam_row_json(row, &scope)).collect();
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
            "connectionId": target.connection_id,
            "brokerId": "finam",
        }))
    }

    async fn alor_orders(&self, target: &Target) -> Result<Value, ApiError> {
        let adapter = self.alor_adapter(&target.connection_id)?;
        let account_id = match &target.account_id {
            Some(id) => id.clone(),
            None => adapter
                .accounts()
                .await?
                .first()
                .map(|a| a.account_id.clone())
                .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Счёт Алора не найден."))?,
        };
        let key = AccountKey::parse(&format!("{}:alor:{}", target.connection_id, account_id))?;
        self.manager
            .register_accounts(&target.connection_id, std::slice::from_ref(&account_id));
        let rows = adapter
            .order_rows(&key)
            .await
            .map_err(|e| e.with_detail("connectionId", &target.connection_id))?;
        let scope = key.to_canonical_string();
        let mut items: Vec<Value> = rows.iter().map(|row| alor_row_json(row, &scope)).collect();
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
            "connectionId": target.connection_id,
            "brokerId": "alor",
        }))
    }

    async fn tinvest_orders(
        &self,
        target: &Target,
        session: &(dyn Fn(Vec<SandboxOrder>, Option<&str>) -> Vec<SandboxOrder> + Sync),
    ) -> Result<Value, ApiError> {
        let target = target.clone();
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
        // P6-2: ccxt quantities are fractional decimals and are parsed in ccxt_preview.
        let ccxt_request = parse_account_key_value(body.get("accountKey"))?
            .is_some_and(|k| k.broker_id() == BrokerId::Ccxt);
        let qty_lots = if ccxt_request {
            0
        } else {
            parse_qty(body.get("qtyLots"))?
        };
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
        let order_type = body
            .get("orderType")
            .and_then(|v| v.as_str())
            .unwrap_or("limit")
            .trim()
            .to_ascii_lowercase();
        if order_type != "limit" && order_type != "market" {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                "orderType должен быть limit или market.",
            )
            .with_detail("orderType", order_type));
        }
        let (account_key, token) = self.preview_account(key.as_ref()).await?;
        if order_type == "market" && account_key.broker_id() == BrokerId::Ccxt {
            return Err(ccxt_market_unsupported());
        }
        if order_type == "market" && account_key.broker_id() != BrokerId::Alor {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                "Рыночные заявки поддерживаются только для Алора через API.",
            )
            .with_detail("orderType", "market")
            .with_detail("brokerId", account_key.broker_id().as_str()));
        }
        if account_key.broker_id() == BrokerId::Ccxt {
            let venue = body.get("venue").and_then(|v| v.as_str());
            return self
                .ccxt_preview(&account_key, &ticker, venue, side, body)
                .await;
        }
        if account_key.broker_id() == BrokerId::Quik {
            let venue = body.get("venue").and_then(|v| v.as_str());
            return self
                .quik_preview(&account_key, &ticker, venue, side, qty_lots, &price)
                .await;
        }
        if account_key.broker_id() == BrokerId::Transaq {
            let venue = body.get("venue").and_then(|v| v.as_str());
            return self
                .transaq_preview(&account_key, &ticker, venue, side, qty_lots, &price)
                .await;
        }
        if account_key.broker_id() == BrokerId::Alor {
            let venue = body.get("venue").and_then(|v| v.as_str());
            return self
                .alor_preview(
                    &account_key,
                    &ticker,
                    venue,
                    side,
                    qty_lots,
                    &price,
                    &order_type,
                )
                .await;
        }
        if account_key.broker_id() == BrokerId::Finam {
            let venue = body.get("venue").and_then(|v| v.as_str());
            return self
                .finam_preview(&account_key, &ticker, venue, side, qty_lots, &price)
                .await;
        }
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

    /// Finam preview: when Finam returned no price step, still check that the price
    /// is a decimal string and the lot count is valid, but do not reject the order
    /// for a step the broker did not provide. The price itself is never changed.
    fn finam_preview_outcome(
        side: Side,
        qty_lots: u32,
        price: &str,
        step: &str,
        lot: u32,
    ) -> desk_core::PreviewOutcome {
        if step.is_empty() {
            let mut outcome = preview_limit_order_with_side(side, qty_lots, price, price, lot);
            if DecimalString::parse(price).is_err() {
                for issue in &mut outcome.issues {
                    if issue.code == "InvalidArgument" {
                        issue.message = "Цена должна быть десятичной строкой.".into();
                    }
                }
            }
            return outcome;
        }
        preview_limit_order_with_side(side, qty_lots, price, step, lot)
    }

    /// Preview against Finam rules: lot, price step and currency come from Finam,
    /// never from T-Invest. Nothing is sent to the exchange.
    async fn finam_preview(
        &self,
        account_key: &AccountKey,
        ticker: &str,
        venue: Option<&str>,
        side: Side,
        qty_lots: u32,
        price: &str,
    ) -> Result<Value, ApiError> {
        let connection_id = account_key.connection_id().as_str().to_string();
        let adapter = self.finam_adapter(&connection_id)?;
        let facts = adapter
            .resolve_instrument(ticker, venue, Some(account_key.account_id()))
            .await
            .map_err(|e| {
                e.with_detail("ticker", ticker)
                    .with_detail("connectionId", &connection_id)
            })?;
        let lot = u32::try_from(facts.instrument.lot.max(1)).unwrap_or(1);
        let step = facts
            .instrument
            .price_step
            .as_ref()
            .map(|s| s.as_str().to_string())
            .unwrap_or_default();
        let outcome = Self::finam_preview_outcome(side, qty_lots, price, &step, lot);
        let binding = self.manager.binding(account_key)?;
        Ok(json!({
            "ok": outcome.ok,
            "dryRun": outcome.dry_run,
            "side": side,
            "notional": outcome.notional.as_ref().map(|value| value.as_str()),
            "issues": outcome.issues,
            "lot": facts.instrument.lot,
            "priceStep": step,
            "currency": facts.instrument.currency,
            "commission": Option::<String>::None,
            "commissionNote": desk_core::COMMISSION_UNAVAILABLE_NOTE,
            "accountKey": account_key.to_canonical_string(),
            "brokerId": binding.broker_id,
            "mode": binding.mode,
            "liveTrading": self.manager.live_allowed(account_key),
            "brokerSymbol": facts.reference.broker_symbol,
            "canonicalKey": facts.reference.canonical.to_canonical_string(),
            "instrumentRef": facts.reference,
        }))
    }

    /// Preview against Alor rules: lot, price step and currency come from Alor,
    /// never from T-Invest. Nothing is sent to the exchange.
    async fn alor_preview(
        &self,
        account_key: &AccountKey,
        ticker: &str,
        venue: Option<&str>,
        side: Side,
        qty_lots: u32,
        price: &str,
        order_type: &str,
    ) -> Result<Value, ApiError> {
        let connection_id = account_key.connection_id().as_str().to_string();
        let adapter = self.alor_adapter(&connection_id)?;
        let facts = adapter
            .resolve_instrument(ticker, venue)
            .await
            .map_err(|e| {
                e.with_detail("ticker", ticker)
                    .with_detail("connectionId", &connection_id)
            })?;
        let lot = u32::try_from(facts.instrument.lot.max(1)).unwrap_or(1);
        let step = facts
            .instrument
            .price_step
            .as_ref()
            .map(|s| s.as_str().to_string())
            .unwrap_or_default();
        let binding = self.manager.binding(account_key)?;
        if order_type == "market" {
            let ok = qty_lots > 0;
            let issues = if ok {
                Vec::new()
            } else {
                vec![json!({
                    "code": "InvalidArgument",
                    "field": "qtyLots",
                    "message": "Количество лотов должно быть больше нуля."
                })]
            };
            return Ok(json!({
                "ok": ok,
                "dryRun": true,
                "orderType": "market",
                "side": side,
                "notional": Option::<String>::None,
                "issues": issues,
                "lot": facts.instrument.lot,
                "priceStep": step,
                "currency": facts.instrument.currency,
                "commission": Option::<String>::None,
                "commissionNote": desk_core::COMMISSION_UNAVAILABLE_NOTE,
                "accountKey": account_key.to_canonical_string(),
                "brokerId": binding.broker_id,
                "mode": binding.mode,
                "liveTrading": self.manager.live_allowed(account_key),
                "brokerSymbol": facts.reference.broker_symbol,
                "canonicalKey": facts.reference.canonical.to_canonical_string(),
                "instrumentRef": facts.reference,
            }));
        }
        let outcome = preview_limit_order_with_side(side, qty_lots, price, &step, lot);
        Ok(json!({
            "ok": outcome.ok,
            "dryRun": outcome.dry_run,
            "orderType": "limit",
            "side": side,
            "notional": outcome.notional.as_ref().map(|value| value.as_str()),
            "issues": outcome.issues,
            "lot": facts.instrument.lot,
            "priceStep": step,
            "currency": facts.instrument.currency,
            "commission": Option::<String>::None,
            "commissionNote": desk_core::COMMISSION_UNAVAILABLE_NOTE,
            "accountKey": account_key.to_canonical_string(),
            "brokerId": binding.broker_id,
            "mode": binding.mode,
            "liveTrading": self.manager.live_allowed(account_key),
            "brokerSymbol": facts.reference.broker_symbol,
            "canonicalKey": facts.reference.canonical.to_canonical_string(),
            "instrumentRef": facts.reference,
        }))
    }

    /// Cross-broker instrument resolution for one account: canonical key + broker rules.
    pub async fn resolve_instrument(
        &self,
        key: Option<&AccountKey>,
        ticker: &str,
        venue: Option<&str>,
    ) -> Result<Value, ApiError> {
        if let Some(key) = key {
            if key.broker_id() == BrokerId::Alor {
                self.manager.route_read(Some(key))?;
                let adapter = self.alor_adapter(key.connection_id().as_str())?;
                let facts = adapter.resolve_instrument(ticker, venue).await?;
                return Ok(json!({
                    "instrument": facts.instrument,
                    "instrumentRef": facts.reference,
                    "canonicalKey": facts.reference.canonical.to_canonical_string(),
                    "brokerId": "alor",
                    "accountKey": key.to_canonical_string(),
                }));
            }
            if key.broker_id() == BrokerId::Finam {
                self.manager.route_read(Some(key))?;
                let adapter = self.finam_adapter(key.connection_id().as_str())?;
                let facts = adapter
                    .resolve_instrument(ticker, venue, Some(key.account_id()))
                    .await?;
                return Ok(json!({
                    "instrument": facts.instrument,
                    "instrumentRef": facts.reference,
                    "canonicalKey": facts.reference.canonical.to_canonical_string(),
                    "brokerId": "finam",
                    "accountKey": key.to_canonical_string(),
                }));
            }
        }
        let share = load_share(ticker)
            .await
            .map_err(|err| classify_adapter_error(&err, "get_instrument"))?;
        let canonical = match key {
            Some(_) | None => format!(
                "tv:{}@{}",
                share.ticker.to_ascii_uppercase(),
                share.venue.to_ascii_uppercase()
            ),
        };
        Ok(json!({
            "instrument": {
                "ticker": share.ticker,
                "venue": share.venue,
                "name": share.name,
                "lot": share.lot,
                "priceStep": share.price_step,
                "currency": share.currency,
            },
            "canonicalKey": canonical,
            "brokerId": "tinvest",
            "accountKey": key.map(|k| k.to_canonical_string()),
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
        let requested_type = body
            .get("orderType")
            .and_then(|v| v.as_str())
            .unwrap_or("limit")
            .trim()
            .to_ascii_lowercase();
        if key.broker_id() == BrokerId::Ccxt && requested_type == "market" {
            return Err(ccxt_market_unsupported());
        }
        if !live {
            self.manager.require_trade(Some(&key))?;
        }
        let ticker = body
            .get("ticker")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let side = parse_side(body.get("side"))?;
        // P6-2b: ccxt uses fractional quantities parsed inside ccxt_place/ccxt_preview.
        let qty_lots = if key.broker_id() == BrokerId::Ccxt {
            0
        } else {
            parse_qty(body.get("qtyLots"))?
        };
        let price = body
            .get("price")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let order_type = body
            .get("orderType")
            .and_then(|v| v.as_str())
            .unwrap_or("limit")
            .trim()
            .to_ascii_lowercase();
        if order_type != "limit" && order_type != "market" {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                "orderType должен быть limit или market.",
            )
            .with_detail("orderType", order_type));
        }
        if order_type == "market" && key.broker_id() == BrokerId::Ccxt {
            return Err(ccxt_market_unsupported());
        }
        if order_type == "market" && key.broker_id() != BrokerId::Alor {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                "Рыночные заявки поддерживаются только для Алора через API.",
            )
            .with_detail("orderType", "market")
            .with_detail("brokerId", key.broker_id().as_str()));
        }
        let account_id = key.account_id().to_string();
        if key.broker_id() == BrokerId::Ccxt {
            let _ = token;
            let venue = body.get("venue").and_then(|v| v.as_str());
            return self.ccxt_place(&key, &ticker, venue, side, body).await;
        }
        if key.broker_id() == BrokerId::Quik {
            let _ = token;
            let venue = body.get("venue").and_then(|v| v.as_str());
            return self
                .quik_place(&key, &ticker, venue, side, qty_lots, &price)
                .await;
        }
        if key.broker_id() == BrokerId::Transaq {
            let _ = token;
            let venue = body.get("venue").and_then(|v| v.as_str());
            return self
                .transaq_place(&key, &ticker, venue, side, qty_lots, &price)
                .await;
        }
        if key.broker_id() == BrokerId::Alor {
            let _ = token;
            let venue = body.get("venue").and_then(|v| v.as_str());
            let client_order_id = body.get("clientOrderId").and_then(|v| v.as_str());
            return self
                .alor_place(
                    &key,
                    &ticker,
                    venue,
                    side,
                    qty_lots,
                    &price,
                    client_order_id,
                    order_type == "market",
                )
                .await;
        }
        if key.broker_id() == BrokerId::Finam {
            let _ = token;
            let venue = body.get("venue").and_then(|v| v.as_str());
            let client_order_id = body.get("clientOrderId").and_then(|v| v.as_str());
            return self
                .finam_place(
                    &key,
                    &ticker,
                    venue,
                    side,
                    qty_lots,
                    &price,
                    client_order_id,
                )
                .await;
        }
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

    #[allow(clippy::too_many_arguments)]
    async fn finam_place(
        &self,
        key: &AccountKey,
        ticker: &str,
        venue: Option<&str>,
        side: Side,
        qty_lots: u32,
        price: &str,
        client_order_id: Option<&str>,
    ) -> Result<Value, ApiError> {
        let connection_id = key.connection_id().as_str().to_string();
        let adapter = self.finam_adapter(&connection_id)?;
        adapter.set_live_opt_in(self.manager.live_allowed(key));
        let facts = adapter
            .resolve_instrument(ticker, venue, Some(key.account_id()))
            .await
            .map_err(|e| e.with_detail("accountKey", &key.to_canonical_string()))?;
        let lot = u32::try_from(facts.instrument.lot.max(1)).unwrap_or(1);
        let step = facts
            .instrument
            .price_step
            .as_ref()
            .map(|s| s.as_str().to_string())
            .unwrap_or_default();
        let preview = Self::finam_preview_outcome(side, qty_lots, price, &step, lot);
        if !preview.ok {
            let mut v = serde_json::to_value(&preview).unwrap_or_else(|_| json!({}));
            if let Some(obj) = v.as_object_mut() {
                obj.insert("accountKey".into(), json!(key.to_canonical_string()));
                obj.insert("brokerId".into(), json!("finam"));
            }
            return Ok(v);
        }
        let placed = adapter
            .place_limit(key, &facts, side, qty_lots, price, client_order_id)
            .await
            .map_err(|e| e.with_detail("accountKey", &key.to_canonical_string()))?;
        Ok(json!({
            "dryRun": false,
            "orderId": placed.order_id,
            "side": side,
            "status": desk_adapter_finam::order_status_label(placed.status),
            "lotsRequested": qty_lots,
            "lotsExecuted": 0,
            "accountKey": key.to_canonical_string(),
            "brokerId": "finam",
        }))
    }

    #[allow(clippy::too_many_arguments)]
    async fn alor_place(
        &self,
        key: &AccountKey,
        ticker: &str,
        venue: Option<&str>,
        side: Side,
        qty_lots: u32,
        price: &str,
        client_order_id: Option<&str>,
        market: bool,
    ) -> Result<Value, ApiError> {
        let connection_id = key.connection_id().as_str().to_string();
        let adapter = self.alor_adapter(&connection_id)?;
        adapter.set_live_opt_in(self.manager.live_allowed(key));
        let facts = adapter
            .resolve_instrument(ticker, venue)
            .await
            .map_err(|e| e.with_detail("accountKey", &key.to_canonical_string()))?;
        if !market {
            let lot = u32::try_from(facts.instrument.lot.max(1)).unwrap_or(1);
            let step = facts
                .instrument
                .price_step
                .as_ref()
                .map(|s| s.as_str().to_string())
                .unwrap_or_default();
            let preview = preview_limit_order_with_side(side, qty_lots, price, &step, lot);
            if !preview.ok {
                let mut v = serde_json::to_value(&preview).unwrap_or_else(|_| json!({}));
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("accountKey".into(), json!(key.to_canonical_string()));
                    obj.insert("brokerId".into(), json!("alor"));
                }
                return Ok(v);
            }
        }
        let placed = if market {
            adapter
                .place_market(key, &facts, side, qty_lots, client_order_id)
                .await
        } else {
            adapter
                .place_limit(key, &facts, side, qty_lots, price, client_order_id)
                .await
        }
        .map_err(|e| e.with_detail("accountKey", &key.to_canonical_string()))?;
        Ok(json!({
            "dryRun": false,
            "orderId": placed.order_id,
            "side": side,
            "status": desk_adapter_alor::order_status_label(placed.status),
            "lotsRequested": qty_lots,
            "lotsExecuted": 0,
            "accountKey": key.to_canonical_string(),
            "brokerId": "alor",
        }))
    }

    /// Preview modifying price and/or total quantity of a working limit order against
    /// the executing broker's rules (lot, price step, partial-fill guard, capability).
    /// Nothing is sent to the exchange.
    pub async fn preview_modify(&self, body: &Value) -> Result<Value, ApiError> {
        let order_id = body
            .get("orderId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if order_id.is_empty() {
            return Err(
                ApiError::new(ErrorCode::InvalidArgument, "Не указан orderId.")
                    .with_detail("field", "orderId"),
            );
        }
        let ticker = body
            .get("ticker")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if ticker.is_empty() {
            return Err(
                ApiError::new(ErrorCode::InvalidArgument, "Не указан тикер инструмента.")
                    .with_detail("field", "ticker"),
            );
        }
        let side = parse_side(body.get("side"))?;
        let qty_lots = parse_qty(body.get("qtyLots"))?;
        let filled_qty_lots = parse_filled_qty(body.get("filledQtyLots"))?;
        let price = body
            .get("price")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let key = parse_account_key_value(body.get("accountKey"))?;
        let (account_key, token) = self.preview_account(key.as_ref()).await?;
        if account_key.broker_id() == BrokerId::Ccxt {
            // Same honest read-only refusal as preview_order; never fall through to T-Invest.
            return Err(self.ccxt_readonly_error("preview_modify", false));
        }
        let binding = self.manager.binding(&account_key)?;

        if account_key.broker_id() == BrokerId::Finam {
            return Ok(json!({
                "ok": false,
                "dryRun": true,
                "modifySupported": false,
                "orderId": order_id,
                "side": side,
                "qtyLots": qty_lots,
                "filledQtyLots": filled_qty_lots,
                "price": price,
                "notional": Option::<String>::None,
                "issues": [{
                    "code": "Unsupported",
                    "message": "Finam Trade API v1 не поддерживает нативное изменение заявки; отмените заявку и выставьте новую."
                }],
                "accountKey": account_key.to_canonical_string(),
                "brokerId": binding.broker_id,
                "mode": binding.mode,
                "liveTrading": self.manager.live_allowed(&account_key),
            }));
        }
        if account_key.broker_id() == BrokerId::Transaq {
            let venue = body.get("venue").and_then(|v| v.as_str());
            return self
                .transaq_preview_modify(
                    &account_key,
                    &order_id,
                    &ticker,
                    venue,
                    side,
                    qty_lots,
                    filled_qty_lots,
                    &price,
                )
                .await;
        }
        if account_key.broker_id() == BrokerId::Alor {
            let venue = body.get("venue").and_then(|v| v.as_str());
            let connection_id = account_key.connection_id().as_str().to_string();
            let adapter = self.alor_adapter(&connection_id)?;
            let facts = adapter
                .resolve_instrument(&ticker, venue)
                .await
                .map_err(|e| {
                    e.with_detail("ticker", &ticker)
                        .with_detail("connectionId", &connection_id)
                })?;
            let lot = u32::try_from(facts.instrument.lot.max(1)).unwrap_or(1);
            let step = facts
                .instrument
                .price_step
                .as_ref()
                .map(|s| s.as_str().to_string())
                .unwrap_or_default();
            let outcome =
                preview_modify_limit_order(side, qty_lots, filled_qty_lots, &price, &step, lot);
            return Ok(json!({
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
                "lot": facts.instrument.lot,
                "priceStep": step,
                "currency": facts.instrument.currency,
                "commission": Option::<String>::None,
                "commissionNote": desk_core::COMMISSION_UNAVAILABLE_NOTE,
                "accountKey": account_key.to_canonical_string(),
                "brokerId": binding.broker_id,
                "mode": binding.mode,
                "liveTrading": self.manager.live_allowed(&account_key),
                "brokerSymbol": facts.reference.broker_symbol,
                "canonicalKey": facts.reference.canonical.to_canonical_string(),
            }));
        }
        let share = with_sandbox_token(token, load_share(&ticker))
            .await
            .map_err(|err| {
                classify_adapter_error(&err, "preview_modify").with_detail("ticker", &ticker)
            })?;
        let lot = u32::try_from(share.lot).unwrap_or(0);
        let outcome = preview_modify_limit_order(
            side,
            qty_lots,
            filled_qty_lots,
            &price,
            &share.price_step,
            lot,
        );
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

    /// Modify price and/or total quantity of a working limit order on the explicit accountKey.
    /// Uses the same safety path as `place`: accountKey required, preview binding check,
    /// live opt-in gate, executing-broker validation, and partial-fill / race guards.
    pub async fn modify(&self, body: &Value) -> Result<Value, ApiError> {
        let (key, token, live) = self.check_trade(body, "modify_order", true)?;
        if key.broker_id() == BrokerId::Ccxt {
            // ccxt is read-only in P6-1: refuse before the live gate and never reach T-Invest.
            let _ = (token, live);
            return Err(self.ccxt_readonly_error("modify_order", true));
        }
        if !live {
            self.manager.require_trade(Some(&key))?;
        }
        let order_id = body
            .get("orderId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if order_id.is_empty() {
            return Err(
                ApiError::new(ErrorCode::InvalidArgument, "Не указан orderId.")
                    .with_detail("field", "orderId"),
            );
        }
        let ticker = body
            .get("ticker")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if ticker.is_empty() {
            return Err(
                ApiError::new(ErrorCode::InvalidArgument, "Не указан тикер инструмента.")
                    .with_detail("field", "ticker"),
            );
        }
        let side = parse_side(body.get("side"))?;
        let qty_lots = parse_qty(body.get("qtyLots"))?;
        let filled_qty_lots = parse_filled_qty(body.get("filledQtyLots"))?;
        let price = body
            .get("price")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let venue = body.get("venue").and_then(|v| v.as_str());
        let client_order_id = body.get("clientOrderId").and_then(|v| v.as_str());

        if key.broker_id() == BrokerId::Finam {
            return Err(ApiError::new(
                ErrorCode::Unsupported,
                "Finam Trade API v1 не поддерживает нативное изменение заявки; отмените заявку и выставьте новую.",
            )
            .with_detail("brokerId", "finam")
            .with_detail("operation", "modify_order")
            .with_detail("accountKey", &key.to_canonical_string()));
        }
        if key.broker_id() == BrokerId::Transaq {
            let _ = token;
            return self
                .transaq_modify(
                    &key,
                    &order_id,
                    &ticker,
                    venue,
                    side,
                    qty_lots,
                    filled_qty_lots,
                    &price,
                )
                .await;
        }
        if key.broker_id() == BrokerId::Alor {
            let _ = token;
            return self
                .alor_modify(
                    &key,
                    &order_id,
                    &ticker,
                    venue,
                    side,
                    qty_lots,
                    filled_qty_lots,
                    &price,
                    client_order_id,
                )
                .await;
        }
        let account_id = key.account_id().to_string();
        let oid = order_id.clone();
        let cid = client_order_id.map(str::to_string);
        let result = with_sandbox_token(token, async move {
            replace_sandbox_order_on_account(
                &account_id,
                &oid,
                &ticker,
                side,
                qty_lots,
                filled_qty_lots,
                &price,
                cid.as_deref(),
                live,
            )
            .await
        })
        .await;
        match result {
            Ok(Ok(order)) => Ok(json!({
                "ok": true,
                "dryRun": false,
                "orderId": order.order_id,
                "previousOrderId": order_id,
                "side": order.side,
                "status": order.status,
                "lotsRequested": order.lots_requested,
                "lotsExecuted": order.lots_executed,
                "accountKey": key.to_canonical_string(),
                "brokerId": "tinvest",
            })),
            Ok(Err(preview)) => {
                let mut v = serde_json::to_value(&preview).unwrap_or_else(|_| json!({}));
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("orderId".into(), json!(order_id));
                    obj.insert("accountKey".into(), json!(key.to_canonical_string()));
                    obj.insert("brokerId".into(), json!("tinvest"));
                }
                Ok(v)
            }
            Err(err) => Err(classify_adapter_error(&err, "modify_order")
                .with_detail("orderId", &order_id)
                .with_detail("accountKey", &key.to_canonical_string())),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn alor_modify(
        &self,
        key: &AccountKey,
        order_id: &str,
        ticker: &str,
        venue: Option<&str>,
        side: Side,
        qty_lots: u32,
        filled_qty_lots: u32,
        price: &str,
        client_order_id: Option<&str>,
    ) -> Result<Value, ApiError> {
        let connection_id = key.connection_id().as_str().to_string();
        let adapter = self.alor_adapter(&connection_id)?;
        adapter.set_live_opt_in(self.manager.live_allowed(key));
        let facts = adapter
            .resolve_instrument(ticker, venue)
            .await
            .map_err(|e| e.with_detail("accountKey", &key.to_canonical_string()))?;
        let mut effective_filled = filled_qty_lots;
        if let Ok(rows) = adapter.order_rows(key).await {
            if let Some(existing) = rows.iter().find(|r| r.order_id == order_id) {
                match existing.status.as_str() {
                    "filled" => {
                        return Err(ApiError::new(
                            ErrorCode::AlreadyFilled,
                            "Заявка уже исполнена и не может быть изменена.",
                        )
                        .with_detail("orderId", order_id)
                        .with_detail("accountKey", &key.to_canonical_string()));
                    }
                    "cancelled" | "rejected" | "expired" => {
                        return Err(ApiError::new(
                            ErrorCode::Rejected,
                            "Заявка уже закрыта и не может быть изменена.",
                        )
                        .with_detail("orderId", order_id)
                        .with_detail("accountKey", &key.to_canonical_string()));
                    }
                    _ => {}
                }
                let live_filled = u32::try_from(existing.filled_qty_lots.max(0)).unwrap_or(0);
                if live_filled > effective_filled {
                    effective_filled = live_filled;
                }
            }
        }
        let lot = u32::try_from(facts.instrument.lot.max(1)).unwrap_or(1);
        let step = facts
            .instrument
            .price_step
            .as_ref()
            .map(|s| s.as_str().to_string())
            .unwrap_or_default();
        let preview =
            preview_modify_limit_order(side, qty_lots, effective_filled, price, &step, lot);
        if !preview.ok {
            let mut v = serde_json::to_value(&preview).unwrap_or_else(|_| json!({}));
            if let Some(obj) = v.as_object_mut() {
                obj.insert("orderId".into(), json!(order_id));
                obj.insert("accountKey".into(), json!(key.to_canonical_string()));
                obj.insert("brokerId".into(), json!("alor"));
            }
            return Ok(v);
        }
        let modified = adapter
            .modify_limit(
                key,
                order_id,
                &facts,
                side,
                qty_lots,
                effective_filled,
                price,
                client_order_id,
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
            "status": desk_adapter_alor::order_status_label(modified.status),
            "lotsRequested": modified.qty_lots,
            "lotsExecuted": effective_filled,
            "price": modified.price.as_str(),
            "accountKey": key.to_canonical_string(),
            "brokerId": "alor",
        }))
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
        if key.broker_id() == BrokerId::Ccxt {
            let _ = (token, live);
            let symbol = body
                .get("symbol")
                .or_else(|| body.get("ticker"))
                .and_then(|v| v.as_str());
            return self.ccxt_cancel(&key, &order_id, symbol).await;
        }
        if key.broker_id() == BrokerId::Quik {
            let _ = (token, live);
            return self.quik_cancel(&key, &order_id).await;
        }
        if key.broker_id() == BrokerId::Transaq {
            let _ = (token, live);
            return self.transaq_cancel(&key, &order_id).await;
        }
        if key.broker_id() == BrokerId::Alor {
            let _ = (token, live);
            let adapter = self.alor_adapter(key.connection_id().as_str())?;
            adapter.set_live_opt_in(self.manager.live_allowed(&key));
            let existing = adapter
                .order_rows(&key)
                .await
                .ok()
                .and_then(|rows| rows.into_iter().find(|r| r.order_id == order_id));
            adapter.cancel(&key, &order_id).await.map_err(|err| {
                err.with_detail("orderId", &order_id)
                    .with_detail("accountKey", &key.to_canonical_string())
            })?;
            let mut row = existing
                .map(|r| alor_row_json(&r, &key.to_canonical_string()))
                .unwrap_or_else(|| {
                    json!({
                        "orderId": order_id,
                        "accountId": key.account_id(),
                        "accountKey": key.to_canonical_string(),
                        "brokerId": "alor",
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
                .record_cancelled(&key.to_canonical_string(), &order_id, &row.to_string());
            return Ok(json!({
                "ok": true,
                "dryRun": false,
                "orderId": order_id,
                "accountKey": key.to_canonical_string(),
                "brokerId": "alor",
            }));
        }
        if key.broker_id() == BrokerId::Finam {
            let _ = (token, live);
            let adapter = self.finam_adapter(key.connection_id().as_str())?;
            adapter.set_live_opt_in(self.manager.live_allowed(&key));
            let existing = adapter
                .order_rows(&key)
                .await
                .ok()
                .and_then(|rows| rows.into_iter().find(|r| r.order_id == order_id));
            adapter.cancel(&key, &order_id).await.map_err(|err| {
                err.with_detail("orderId", &order_id)
                    .with_detail("accountKey", &key.to_canonical_string())
            })?;
            let mut row = existing
                .map(|r| finam_row_json(&r, &key.to_canonical_string()))
                .unwrap_or_else(|| {
                    json!({
                        "orderId": order_id,
                        "accountId": key.account_id(),
                        "accountKey": key.to_canonical_string(),
                        "brokerId": "finam",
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
                .record_cancelled(&key.to_canonical_string(), &order_id, &row.to_string());
            return Ok(json!({
                "ok": true,
                "dryRun": false,
                "orderId": order_id,
                "accountKey": key.to_canonical_string(),
                "brokerId": "finam",
            }));
        }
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

fn finam_row_json(row: &FinamOrderRow, account_key: &str) -> Value {
    let mut v = serde_json::to_value(row).unwrap_or_else(|_| json!({}));
    if let Some(obj) = v.as_object_mut() {
        obj.insert("accountKey".into(), json!(account_key));
        obj.insert("brokerId".into(), json!("finam"));
    }
    v
}

fn alor_row_json(row: &AlorOrderRow, account_key: &str) -> Value {
    let mut v = serde_json::to_value(row).unwrap_or_else(|_| json!({}));
    if let Some(obj) = v.as_object_mut() {
        obj.insert("accountKey".into(), json!(account_key));
        obj.insert("brokerId".into(), json!("alor"));
    }
    v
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

pub fn parse_filled_qty(value: Option<&Value>) -> Result<u32, ApiError> {
    match value {
        None | Some(Value::Null) => Ok(0),
        Some(Value::Number(n)) => n
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::InvalidArgument,
                    "filledQtyLots должен быть неотрицательным целым числом.",
                )
                .with_detail("field", "filledQtyLots")
            }),
        Some(Value::String(s)) => s.trim().parse::<u32>().map_err(|_| {
            ApiError::new(
                ErrorCode::InvalidArgument,
                "filledQtyLots должен быть неотрицательным целым числом.",
            )
            .with_detail("field", "filledQtyLots")
        }),
        _ => Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "filledQtyLots должен быть неотрицательным целым числом.",
        )
        .with_detail("field", "filledQtyLots")),
    }
}

fn parse_qty(value: Option<&Value>) -> Result<u32, ApiError> {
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
