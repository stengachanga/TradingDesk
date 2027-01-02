//! Connection manager (V2-3): several named broker connections, per-connection
//! live opt-in and accountKey routing through AccountSafetyGuard (C1).
//!
//! Only non-secret metadata is persisted (connections.json, atomic write).
//! Tokens are kept in a SecretStore and never appear in profiles or views.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use desk_core::{
    AccountKey, AccountMode, AccountSafetyGuard, ApiError, BrokerId, ConnectionId,
    ConnectionProfile, ErrorCode, PreviewBinding,
};
use serde::{Deserialize, Serialize};

use crate::secrets::{LayeredSecretStore, Secret, SecretStore, DEFAULT_CONNECTION_ID};

pub const CONNECTIONS_SCHEMA_VERSION: u32 = 1;

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(ErrorCode::InvalidArgument, message)
}

fn transaq_host_port(value: &str) -> bool {
    let Some((host, port)) = value.rsplit_once(':') else {
        return false;
    };
    !host.is_empty()
        && host.len() <= 253
        && !host.contains('/')
        && port.parse::<u16>().ok().is_some_and(|p| p > 0)
        && value.len() <= 256
}

/// Persisted connection metadata. Never contains a token.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredConnection {
    pub connection_id: ConnectionId,
    pub broker_id: BrokerId,
    pub mode: AccountMode,
    pub label: String,
    #[serde(default)]
    pub is_default: bool,
    /// Explicit per-connection live opt-in. Default false (NFR-SEC-1).
    #[serde(default)]
    pub live_enabled: bool,
    /// Optional broker API base URL override (V2-5, Finam). Not a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// Optional broker account hint (V2-5, Finam `clientId`; V2-8, Alor portfolio). Not a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// Optional Alor authorization server override (V2-8). Not a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_endpoint: Option<String>,
    /// The only Finam account live may trade on, confirmed by the user as demo.
    /// Set while live is on. Finam's API does not tell demo from real accounts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub demo_account_id: Option<String>,
    /// Path to `TXmlConnector.dll` on the user's machine (P5-2). Not a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dll_path: Option<String>,
}

impl StoredConnection {
    pub fn profile(&self) -> ConnectionProfile {
        ConnectionProfile {
            connection_id: self.connection_id.clone(),
            broker_id: self.broker_id,
            mode: self.mode,
            label: self.label.clone(),
            is_default: self.is_default,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConnectionsFile {
    schema_version: u32,
    connections: Vec<StoredConnection>,
}

/// Public view of a connection for HTTP/MCP. Never contains a token.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionView {
    pub connection_id: String,
    pub broker_id: BrokerId,
    pub mode: AccountMode,
    pub label: String,
    pub is_default: bool,
    pub token_configured: bool,
    /// memory | os-keychain | env, absent when no token.
    pub token_source: Option<&'static str>,
    pub secret_backend: &'static str,
    /// Explicit opt-in of this connection.
    pub live_enabled: bool,
    /// Effective permission for sandbox placement (includes legacy flag on the default connection).
    pub live_trading: bool,
    /// ok | noToken
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_endpoint: Option<String>,
    /// Finam only: the confirmed demo account live is limited to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub demo_account_id: Option<String>,
    /// TRANSAQ only: path to the user's `TXmlConnector.dll`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dll_path: Option<String>,
}

/// Input for POST /api/connections. The token is moved into the secret store.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewConnection {
    pub connection_id: String,
    #[serde(default)]
    pub broker_id: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub token: Option<String>,
    /// Optional API base URL (Finam). Defaults to the broker production gateway.
    #[serde(default)]
    pub endpoint: Option<String>,
    /// Optional account hint (Finam client id, Alor portfolio).
    #[serde(default, alias = "accountId", alias = "portfolio")]
    pub client_id: Option<String>,
    /// Optional Alor authorization server URL.
    #[serde(default, alias = "auth_endpoint")]
    pub auth_endpoint: Option<String>,
    /// TRANSAQ: path to `TXmlConnector.dll` on the user's machine.
    #[serde(default, alias = "dll_path")]
    pub dll_path: Option<String>,
}

impl std::fmt::Debug for NewConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewConnection")
            .field("connection_id", &self.connection_id)
            .field("broker_id", &self.broker_id)
            .field("mode", &self.mode)
            .field("label", &self.label)
            .field("token", &self.token.as_ref().map(|_| "***"))
            .field("endpoint", &self.endpoint)
            .field("client_id", &self.client_id)
            .field("auth_endpoint", &self.auth_endpoint)
            .field("dll_path", &self.dll_path)
            .finish()
    }
}

/// Resolved routing target for one accountKey.
#[derive(Clone, Debug)]
pub struct RoutedAccount {
    pub account_key: AccountKey,
    pub connection: StoredConnection,
}

struct Inner {
    connections: BTreeMap<ConnectionId, StoredConnection>,
    guard: AccountSafetyGuard,
    /// accountKey -> mode, registered lazily.
    known_accounts: BTreeMap<AccountKey, AccountMode>,
}

pub struct ConnectionManager {
    inner: Mutex<Inner>,
    secrets: Arc<LayeredSecretStore>,
    path: Option<PathBuf>,
    legacy_live: bool,
}

fn default_connection() -> StoredConnection {
    let profile = ConnectionProfile::default_tinvest_sandbox();
    StoredConnection {
        connection_id: profile.connection_id,
        broker_id: profile.broker_id,
        mode: profile.mode,
        label: profile.label,
        is_default: true,
        live_enabled: false,
        endpoint: None,
        client_id: None,
        auth_endpoint: None,
        demo_account_id: None,
        dll_path: None,
    }
}

/// Apply the live opt-in to the guard. A Finam opt-in covers one confirmed demo
/// account, never the whole connection.
fn apply_live(
    guard: &mut AccountSafetyGuard,
    item: &StoredConnection,
    enabled: bool,
    demo_account_id: Option<&str>,
) -> Result<(), ApiError> {
    if item.broker_id == BrokerId::Ccxt {
        if enabled && item.mode != AccountMode::Sandbox {
            return Err(ApiError::new(
                ErrorCode::LiveDisabled,
                "Выставление крипто-заявок на mainnet запрещено: адаптер ccxt работает только в тестовой сети (sandbox).",
            )
            .with_detail("brokerId", "ccxt")
            .with_detail("mode", item.mode.as_str()));
        }
        return guard.set_connection_live_opt_in(&item.connection_id, enabled);
    }
    if item.broker_id != BrokerId::Finam {
        return guard.set_connection_live_opt_in(&item.connection_id, enabled);
    }
    let demo = match demo_account_id.map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => Some(AccountKey::new(
            item.connection_id.clone(),
            item.broker_id,
            id,
        )?),
        None if enabled => {
            return Err(invalid(
                "Укажите номер демо-счёта Финама: live включается только для него. API Финама не отличает демо-счёт от реального.",
            )
            .with_detail("field", "demoAccountId"));
        }
        None => None,
    };
    if let Some(previous) = item.demo_account_id.as_deref() {
        let previous = AccountKey::new(item.connection_id.clone(), item.broker_id, previous)?;
        guard.register_account(&previous, item.mode)?;
        guard.set_account_live_opt_in(&previous, false)?;
    }
    if let (true, Some(key)) = (enabled, demo) {
        guard.register_account(&key, item.mode)?;
        guard.set_account_live_opt_in(&key, true)?;
    }
    Ok(())
}

impl ConnectionManager {
    /// Build a manager. path = None keeps metadata in memory only (tests).
    pub fn new(path: Option<PathBuf>, secrets: Arc<LayeredSecretStore>, legacy_live: bool) -> Self {
        let mut connections = BTreeMap::new();
        if let Some(path) = &path {
            if let Ok(text) = std::fs::read_to_string(path) {
                if let Ok(file) = serde_json::from_str::<ConnectionsFile>(&text) {
                    if file.schema_version <= CONNECTIONS_SCHEMA_VERSION {
                        for item in file.connections {
                            // Alor `live` selects the production contour; trading still needs the
                            // per-connection live opt-in.
                            if (item.mode == AccountMode::Sandbox
                                && matches!(
                                    item.broker_id,
                                    BrokerId::TInvest | BrokerId::Finam | BrokerId::Alor
                                ))
                                || (item.mode == AccountMode::Live
                                    && item.broker_id == BrokerId::Alor)
                            {
                                connections.insert(item.connection_id.clone(), item);
                            }
                        }
                    }
                }
            }
        }
        let default_id = ConnectionId::default_tinvest_sandbox();
        connections
            .entry(default_id)
            .or_insert_with(default_connection);
        if let Some(item) = connections.get_mut(&ConnectionId::default_tinvest_sandbox()) {
            item.is_default = true;
        }
        let mut guard = AccountSafetyGuard::new();
        for item in connections.values_mut() {
            let _ = guard.register_connection(&item.profile());
            let demo = item.demo_account_id.clone();
            // A Finam opt-in saved before the demo confirmation existed is dropped here.
            if item.live_enabled && apply_live(&mut guard, item, true, demo.as_deref()).is_err() {
                item.live_enabled = false;
                item.demo_account_id = None;
            }
        }
        guard.apply_legacy_tinvest_sandbox_live(legacy_live);
        Self {
            inner: Mutex::new(Inner {
                connections,
                guard,
                known_accounts: BTreeMap::new(),
            }),
            secrets,
            path,
            legacy_live,
        }
    }

    pub fn secrets(&self) -> &Arc<LayeredSecretStore> {
        &self.secrets
    }

    pub fn legacy_live(&self) -> bool {
        self.legacy_live
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn persist(&self, inner: &Inner) {
        let Some(path) = &self.path else { return };
        let file = ConnectionsFile {
            schema_version: CONNECTIONS_SCHEMA_VERSION,
            connections: inner.connections.values().cloned().collect(),
        };
        let Ok(text) = serde_json::to_string_pretty(&file) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }

    fn view(&self, item: &StoredConnection, inner: &Inner) -> ConnectionView {
        let id = item.connection_id.as_str();
        let source = self.secrets.source(id);
        let live_trading = item.live_enabled
            || (item.is_default && self.legacy_live && item.mode == AccountMode::Sandbox);
        let _ = inner;
        ConnectionView {
            connection_id: id.to_string(),
            broker_id: item.broker_id,
            mode: item.mode,
            label: item.label.clone(),
            is_default: item.is_default,
            token_configured: source.is_some(),
            token_source: source,
            secret_backend: self.secrets.writable_backend(),
            live_enabled: item.live_enabled,
            live_trading,
            status: if source.is_some() { "ok" } else { "noToken" },
            endpoint: item.endpoint.clone(),
            client_id: item.client_id.clone(),
            auth_endpoint: item.auth_endpoint.clone(),
            demo_account_id: item.demo_account_id.clone(),
            dll_path: item.dll_path.clone(),
        }
    }

    pub fn list(&self) -> Vec<ConnectionView> {
        let inner = self.lock();
        let mut items: Vec<ConnectionView> = inner
            .connections
            .values()
            .map(|c| self.view(c, &inner))
            .collect();
        items.sort_by(|a, b| {
            b.is_default
                .cmp(&a.is_default)
                .then(a.connection_id.cmp(&b.connection_id))
        });
        items
    }

    pub fn connections(&self) -> Vec<StoredConnection> {
        self.lock().connections.values().cloned().collect()
    }

    pub fn get(&self, connection_id: &str) -> Option<StoredConnection> {
        self.lock()
            .connections
            .values()
            .find(|c| c.connection_id.as_str() == connection_id)
            .cloned()
    }

    /// Number of configured connections.
    pub fn len(&self) -> usize {
        self.lock().connections.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn token(&self, connection_id: &str) -> Option<Secret> {
        self.secrets.get(connection_id).ok().flatten()
    }

    pub fn add(&self, input: NewConnection) -> Result<ConnectionView, ApiError> {
        self.add_for_os(input, std::env::consts::OS)
    }

    #[doc(hidden)]
    pub fn add_for_os(&self, input: NewConnection, os: &str) -> Result<ConnectionView, ApiError> {
        let connection_id = ConnectionId::parse(input.connection_id.trim())?;
        let broker = match input
            .broker_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => BrokerId::parse(raw)?,
            None => BrokerId::TInvest,
        };
        desk_core::refuse_unavailable_broker(broker, os)?;
        let endpoint = input
            .endpoint
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if let Some(endpoint) = &endpoint {
            if broker == BrokerId::Transaq {
                if !transaq_host_port(endpoint) {
                    return Err(invalid(
                        "Для TRANSAQ endpoint — это host:port сервера коннектора.",
                    )
                    .with_detail("field", "endpoint"));
                }
            } else if broker == BrokerId::Quik {
                if endpoint.len() > 512 || endpoint.contains('\0') {
                    return Err(
                        invalid("Некорректный каталог QUIK.").with_detail("field", "endpoint")
                    );
                }
            } else {
                let local = endpoint.starts_with("http://127.0.0.1")
                    || endpoint.starts_with("http://localhost");
                if !(endpoint.starts_with("https://") || local) || endpoint.len() > 256 {
                    return Err(invalid(
                        "endpoint должен начинаться с https:// (http:// только для локального mock).",
                    )
                    .with_detail("field", "endpoint"));
                }
            }
        }
        let check_endpoint = |value: &str, field: &str| -> Result<(), ApiError> {
            let local =
                value.starts_with("http://127.0.0.1") || value.starts_with("http://localhost");
            if !(value.starts_with("https://") || local) || value.len() > 256 {
                return Err(invalid(format!(
                    "{field} должен начинаться с https:// (http:// только для локального mock)."
                ))
                .with_detail("field", field));
            }
            Ok(())
        };
        let auth_endpoint = input
            .auth_endpoint
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if let Some(auth_endpoint) = &auth_endpoint {
            check_endpoint(auth_endpoint, "authEndpoint")?;
        }
        let client_id = input
            .client_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if broker == BrokerId::Ccxt {
            if let Some(ex) = &client_id {
                let lower = ex.to_ascii_lowercase();
                let valid = (2..=12).contains(&lower.len())
                    && lower
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
                if !valid || matches!(lower.as_str(), "moex" | "spbx" | "tqbr") {
                    return Err(invalid(
                        "Для ccxt укажите биржу (2–12 латинских букв/цифр, например binance, bybit, okx, kraken; не MOEX/SPBX).",
                    )
                    .with_detail("field", "clientId"));
                }
            }
        }
        let dll_path = input
            .dll_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if let Some(path) = &dll_path {
            if path.len() > 512 || path.contains('\0') {
                return Err(invalid("Некорректный путь к TXmlConnector.dll.")
                    .with_detail("field", "dllPath"));
            }
        }
        let mode = match input
            .mode
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some("sandbox") | None => AccountMode::Sandbox,
            // Alor: `live` = production contour (api.alor.ru); order placement still
            // requires the explicit per-connection live opt-in (off by default).
            Some("live") if broker == BrokerId::Alor => AccountMode::Live,
            Some(_) => {
                return Err(ApiError::new(
                    ErrorCode::PermissionDenied,
                    "Боевой режим подключений в v2 не включается: доступен только sandbox.",
                )
                .with_detail("field", "mode"));
            }
        };
        if connection_id.is_default_tinvest_sandbox() {
            return Err(invalid(
                "Подключение по умолчанию уже существует; задайте другой connectionId.",
            )
            .with_detail("field", "connectionId"));
        }
        let token = input
            .token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(Secret::new);
        let label = input
            .label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(connection_id.as_str())
            .to_string();
        let mut inner = self.lock();
        if inner.connections.contains_key(&connection_id) {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                "Подключение с таким connectionId уже существует.",
            )
            .with_detail("field", "connectionId"));
        }
        if matches!(broker, BrokerId::Transaq | BrokerId::Quik)
            && inner
                .connections
                .values()
                .any(|item| item.broker_id == broker)
        {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                "В процессе допускается одно подключение этого Windows-клиента: коннектор общий.",
            )
            .with_detail("field", "brokerId"));
        }
        let stored = StoredConnection {
            connection_id: connection_id.clone(),
            broker_id: broker,
            mode,
            label,
            is_default: false,
            live_enabled: false,
            endpoint,
            client_id,
            auth_endpoint,
            demo_account_id: None,
            dll_path,
        };
        inner.guard.register_connection(&stored.profile())?;
        if let Some(token) = token {
            self.secrets
                .set(connection_id.as_str(), &token)
                .map_err(|_| ApiError::new(ErrorCode::Internal, "Не удалось сохранить токен."))?;
        }
        inner.connections.insert(connection_id, stored.clone());
        self.persist(&inner);
        Ok(self.view(&stored, &inner))
    }

    pub fn remove(&self, connection_id: &str) -> Result<(), ApiError> {
        let id = ConnectionId::parse(connection_id)?;
        if id.is_default_tinvest_sandbox() {
            return Err(invalid("Подключение по умолчанию нельзя удалить."));
        }
        let mut inner = self.lock();
        if inner.connections.remove(&id).is_none() {
            return Err(ApiError::new(
                ErrorCode::NotFound,
                "Подключение не найдено.",
            ));
        }
        inner
            .known_accounts
            .retain(|key, _| key.connection_id() != &id);
        inner.guard.unregister_connection(&id);
        let _ = self.secrets.delete(id.as_str());
        self.persist(&inner);
        Ok(())
    }

    /// Per-connection live opt-in. Never affects other connections. Finam also
    /// needs `demo_account_id` to enable; other brokers ignore it.
    pub fn set_live(
        &self,
        connection_id: &str,
        enabled: bool,
        demo_account_id: Option<&str>,
    ) -> Result<ConnectionView, ApiError> {
        let id = ConnectionId::parse(connection_id)?;
        let mut inner = self.lock();
        let Inner {
            connections, guard, ..
        } = &mut *inner;
        let Some(item) = connections.get_mut(&id) else {
            return Err(ApiError::new(
                ErrorCode::NotFound,
                "Подключение не найдено.",
            ));
        };
        apply_live(guard, item, enabled, demo_account_id)?;
        item.live_enabled = enabled;
        item.demo_account_id = demo_account_id
            .map(|demo| demo.trim().to_string())
            .filter(|_| enabled && item.broker_id == BrokerId::Finam);
        let item = item.clone();
        self.persist(&inner);
        Ok(self.view(&item, &inner))
    }

    /// Remember accounts discovered from the broker so the guard can check them.
    pub fn register_accounts(&self, connection_id: &str, account_ids: &[String]) {
        let Ok(id) = ConnectionId::parse(connection_id) else {
            return;
        };
        let mut inner = self.lock();
        let Some(conn) = inner.connections.get(&id).cloned() else {
            return;
        };
        for account_id in account_ids {
            if let Ok(key) = AccountKey::new(id.clone(), conn.broker_id, account_id) {
                if inner.guard.register_account(&key, conn.mode).is_ok() {
                    inner.known_accounts.insert(key, conn.mode);
                }
            }
        }
    }

    fn ensure_account(inner: &mut Inner, key: &AccountKey) -> Result<StoredConnection, ApiError> {
        let conn = inner
            .connections
            .get(key.connection_id())
            .cloned()
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::NotFound,
                    "Подключение accountKey не зарегистрировано.",
                )
                .with_detail("accountKey", key.to_canonical_string())
            })?;
        if conn.broker_id != key.broker_id() {
            return Err(ApiError::new(
                ErrorCode::AccountMismatch,
                "brokerId в accountKey не совпадает с брокером подключения.",
            )
            .with_detail("accountKey", key.to_canonical_string()));
        }
        inner.guard.register_account(key, conn.mode)?;
        inner.known_accounts.insert(key.clone(), conn.mode);
        Ok(conn)
    }

    /// Parse an accountKey string (canonical or object already parsed).
    pub fn parse_account_key(&self, raw: &str) -> Result<AccountKey, ApiError> {
        AccountKey::parse(raw)
    }

    /// Route a read request. None means "all accounts" (legacy default behaviour
    /// is kept by the caller for the default connection).
    pub fn route_read(&self, key: Option<&AccountKey>) -> Result<Option<RoutedAccount>, ApiError> {
        let Some(key) = key else { return Ok(None) };
        let mut inner = self.lock();
        let connection = Self::ensure_account(&mut inner, key)?;
        Ok(Some(RoutedAccount {
            account_key: key.clone(),
            connection,
        }))
    }

    /// Gate for place/cancel: missing key is InvalidArgument, never the first account.
    /// Returns LiveDisabled when this account's connection has no opt-in.
    pub fn require_trade(&self, key: Option<&AccountKey>) -> Result<RoutedAccount, ApiError> {
        let Some(key) = key else {
            return Err(invalid(
                "Для place и cancel обязателен accountKey (connectionId:brokerId:accountId).",
            )
            .with_detail("field", "accountKey"));
        };
        let mut inner = self.lock();
        let connection = Self::ensure_account(&mut inner, key)?;
        inner.guard.require_live_allowed(Some(key))?;
        Ok(RoutedAccount {
            account_key: key.clone(),
            connection,
        })
    }

    /// Resolve an account for preview (no live gate: preview is dry-run).
    pub fn resolve_preview_account(
        &self,
        key: Option<&AccountKey>,
    ) -> Result<RoutedAccount, ApiError> {
        let mut inner = self.lock();
        let key = match key {
            Some(key) => key.clone(),
            None => {
                return Err(invalid("preview без accountKey").with_detail("field", "accountKey"));
            }
        };
        let connection = Self::ensure_account(&mut inner, &key)?;
        Ok(RoutedAccount {
            account_key: key,
            connection,
        })
    }

    pub fn binding(&self, key: &AccountKey) -> Result<PreviewBinding, ApiError> {
        let mut inner = self.lock();
        Self::ensure_account(&mut inner, key)?;
        inner.guard.preview_binding(key)
    }

    /// Whether live placement is allowed on this account right now.
    pub fn live_allowed(&self, key: &AccountKey) -> bool {
        let mut inner = self.lock();
        if Self::ensure_account(&mut inner, key).is_err() {
            return false;
        }
        inner.guard.live_allowed(key).unwrap_or(false)
    }

    /// Default connection token configured?
    pub fn default_token_configured(&self) -> bool {
        self.secrets.source(DEFAULT_CONNECTION_ID).is_some()
    }
}

/// Data directory for connections.json and the SQLite journal.
/// DESK_DATA_DIR overrides; otherwise a per-user directory.
pub fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("DESK_DATA_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir.trim());
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(base) = std::env::var("LOCALAPPDATA") {
            return Path::new(&base).join("TradingDesk");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return Path::new(&home)
                .join("Library")
                .join("Application Support")
                .join("TradingDesk");
        }
    }
    if let Ok(base) = std::env::var("XDG_DATA_HOME") {
        if !base.trim().is_empty() {
            return Path::new(&base).join("tradingdesk");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return Path::new(&home)
            .join(".local")
            .join("share")
            .join("tradingdesk");
    }
    std::env::temp_dir().join("tradingdesk")
}

pub fn connections_path() -> PathBuf {
    data_dir().join("connections.json")
}

pub fn journal_path() -> PathBuf {
    data_dir().join("desk.sqlite")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::EnvSecretStore;

    fn manager() -> ConnectionManager {
        ConnectionManager::new(
            None,
            Arc::new(LayeredSecretStore::memory_and_env(EnvSecretStore::new())),
            false,
        )
    }

    fn add(m: &ConnectionManager, id: &str, token: &str) -> ConnectionView {
        m.add(NewConnection {
            connection_id: id.into(),
            broker_id: Some("tinvest".into()),
            mode: Some("sandbox".into()),
            label: None,
            token: Some(token.into()),
            endpoint: None,
            client_id: None,
            auth_endpoint: None,
            dll_path: None,
        })
        .unwrap()
    }

    #[test]
    fn transaq_connection_follows_the_os() {
        let m = manager();
        let input = NewConnection {
            connection_id: "transaq-1".into(),
            broker_id: Some("transaq".into()),
            mode: Some("sandbox".into()),
            label: None,
            token: Some("unused".into()),
            endpoint: Some("127.0.0.1:3900".into()),
            client_id: Some("login".into()),
            auth_endpoint: None,
            dll_path: None,
        };
        if cfg!(windows) {
            let view = m.add(input).unwrap();
            assert_eq!(view.broker_id, BrokerId::Transaq);
            assert_eq!(m.list().len(), 2);
            let second = m
                .add(NewConnection {
                    connection_id: "transaq-2".into(),
                    broker_id: Some("transaq".into()),
                    mode: Some("sandbox".into()),
                    label: None,
                    token: Some("unused".into()),
                    endpoint: Some("127.0.0.1:3900".into()),
                    client_id: Some("login".into()),
                    auth_endpoint: None,
                    dll_path: None,
                })
                .unwrap_err();
            assert_eq!(second.code, ErrorCode::InvalidArgument);
        } else {
            let err = m.add(input).unwrap_err();
            assert_eq!(err.code, desk_core::ErrorCode::AdapterUnavailable);
            assert_eq!(m.list().len(), 1);
        }
    }

    #[test]
    fn default_connection_exists_and_live_is_off() {
        let m = manager();
        let list = m.list();
        assert_eq!(list.len(), 1);
        assert!(list[0].is_default);
        assert!(!list[0].live_enabled);
    }

    #[test]
    fn views_never_contain_tokens() {
        let m = manager();
        let view = add(&m, "second", "t.very-secret-token-123");
        let json = serde_json::to_string(&m.list()).unwrap();
        assert!(!json.contains("very-secret"));
        assert!(view.token_configured);
        let dbg = format!(
            "{:?}",
            NewConnection {
                connection_id: "x".into(),
                broker_id: None,
                mode: None,
                label: None,
                token: Some("t.very-secret-token-123".into()),
                endpoint: None,
                client_id: None,
                auth_endpoint: None,
                dll_path: None,
            }
        );
        assert!(!dbg.contains("very-secret"));
    }

    #[test]
    fn place_without_account_key_is_invalid_argument() {
        let m = manager();
        let err = m.require_trade(None).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
    }

    #[test]
    fn live_opt_in_is_isolated_between_connections() {
        let m = manager();
        add(&m, "second", "tok-second");
        m.set_live("second", true, None).unwrap();
        let second = AccountKey::parse("second:tinvest:acc1").unwrap();
        let default = AccountKey::parse("tinvest-sandbox-default:tinvest:acc1").unwrap();
        assert!(m.require_trade(Some(&second)).is_ok());
        let err = m.require_trade(Some(&default)).unwrap_err();
        assert_eq!(err.code, ErrorCode::LiveDisabled);
        m.set_live("second", false, None).unwrap();
        m.set_live(DEFAULT_CONNECTION_ID, true, None).unwrap();
        assert!(m.require_trade(Some(&default)).is_ok());
        let err = m.require_trade(Some(&second)).unwrap_err();
        assert_eq!(err.code, ErrorCode::LiveDisabled);
    }

    #[test]
    fn unknown_connection_is_not_found_and_wrong_broker_mismatches() {
        let m = manager();
        let missing = AccountKey::parse("ghost:tinvest:acc1").unwrap();
        assert_eq!(
            m.require_trade(Some(&missing)).unwrap_err().code,
            ErrorCode::NotFound
        );
        let wrong = AccountKey::parse("tinvest-sandbox-default:finam:acc1").unwrap();
        assert_eq!(
            m.route_read(Some(&wrong)).unwrap_err().code,
            ErrorCode::AccountMismatch
        );
    }

    #[test]
    fn live_mode_connections_are_refused() {
        let m = manager();
        let err = m
            .add(NewConnection {
                connection_id: "battle".into(),
                broker_id: None,
                mode: Some("live".into()),
                label: None,
                token: None,
                endpoint: None,
                client_id: None,
                auth_endpoint: None,
                dll_path: None,
            })
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::PermissionDenied);
    }

    #[test]
    fn metadata_persists_without_tokens() {
        let dir = std::env::temp_dir().join(format!("desk-conn-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("connections.json");
        let secrets = Arc::new(LayeredSecretStore::memory_and_env(EnvSecretStore::new()));
        {
            let m = ConnectionManager::new(Some(path.clone()), secrets.clone(), false);
            add(&m, "persist-me", "t.persisted-secret-xyz");
            m.set_live("persist-me", true, None).unwrap();
        }
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("persisted-secret"));
        let m = ConnectionManager::new(Some(path.clone()), secrets, false);
        let restored = m.get("persist-me").unwrap();
        assert!(restored.live_enabled);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_flag_only_unlocks_default_connection() {
        let m = ConnectionManager::new(
            None,
            Arc::new(LayeredSecretStore::memory_and_env(EnvSecretStore::new())),
            true,
        );
        add(&m, "second", "tok");
        let default = AccountKey::parse("tinvest-sandbox-default:tinvest:acc1").unwrap();
        let second = AccountKey::parse("second:tinvest:acc1").unwrap();
        assert!(m.require_trade(Some(&default)).is_ok());
        assert_eq!(
            m.require_trade(Some(&second)).unwrap_err().code,
            ErrorCode::LiveDisabled
        );
    }

    #[test]
    fn recreated_connection_starts_locked_and_takes_its_new_mode() {
        let m = manager();
        let alor = |mode: &str| NewConnection {
            connection_id: "reused".into(),
            broker_id: Some("alor".into()),
            mode: Some(mode.into()),
            label: None,
            token: Some("tok".into()),
            endpoint: None,
            client_id: None,
            auth_endpoint: None,
            dll_path: None,
        };
        let key = AccountKey::parse("reused:alor:MOEX.D1").unwrap();
        for mode in ["live", "live", "sandbox"] {
            let view = m.add(alor(mode)).unwrap();
            assert!(!view.live_enabled);
            assert!(!m.live_allowed(&key), "opt-in must not survive removal");
            assert_eq!(m.binding(&key).unwrap().mode, view.mode);
            m.set_live("reused", true, None).unwrap();
            assert!(m.live_allowed(&key));
            m.remove("reused").unwrap();
        }
    }

    #[test]
    fn finam_live_covers_only_the_confirmed_demo_account() {
        let dir = std::env::temp_dir().join(format!("desk-finam-live-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("connections.json");
        let secrets = Arc::new(LayeredSecretStore::memory_and_env(EnvSecretStore::new()));
        let open = || ConnectionManager::new(Some(path.clone()), secrets.clone(), false);
        let demo = AccountKey::parse("fin:finam:DEMO1").unwrap();
        let real = AccountKey::parse("fin:finam:REAL1").unwrap();
        let m = open();
        m.add(NewConnection {
            connection_id: "fin".into(),
            broker_id: Some("finam".into()),
            mode: None,
            label: None,
            token: Some("tok".into()),
            endpoint: None,
            client_id: None,
            auth_endpoint: None,
            dll_path: None,
        })
        .unwrap();

        for missing in [None, Some("  ")] {
            let err = m.set_live("fin", true, missing).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidArgument);
            assert!(!m.get("fin").unwrap().live_enabled);
        }
        let view = m.set_live("fin", true, Some(" DEMO1 ")).unwrap();
        assert_eq!(view.demo_account_id.as_deref(), Some("DEMO1"));
        assert!(m.live_allowed(&demo));
        assert_eq!(
            m.require_trade(Some(&real)).unwrap_err().code,
            ErrorCode::LiveDisabled
        );

        let reopened = open();
        assert!(reopened.live_allowed(&demo));
        assert!(!reopened.live_allowed(&real));

        m.set_live("fin", true, Some("DEMO2")).unwrap();
        assert!(
            !m.live_allowed(&demo),
            "confirming another account replaces the first"
        );
        m.set_live("fin", false, None).unwrap();
        assert!(!m.live_allowed(&AccountKey::parse("fin:finam:DEMO2").unwrap()));
        assert_eq!(m.get("fin").unwrap().demo_account_id, None);

        // File written before the confirmation existed.
        let text = std::fs::read_to_string(&path).unwrap();
        let old = text.replace("\"liveEnabled\": false", "\"liveEnabled\": true");
        assert_ne!(old, text);
        std::fs::write(&path, old).unwrap();
        let upgraded = open();
        assert!(!upgraded.get("fin").unwrap().live_enabled);
        assert!(!upgraded.live_allowed(&demo));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
