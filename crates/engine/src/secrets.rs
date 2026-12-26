//! Secret storage for broker connection tokens (V2-3, NFR-SEC-2).
//!
//! Tokens live only in a SecretStore. They are never serialized into
//! connection files, layouts, HTTP/MCP responses or logs. Secret redacts
//! itself in Debug and Display.
//!
//! Backends:
//! * MemorySecretStore: process memory (tests, headless fallback);
//! * EnvSecretStore: TINVEST_SANDBOX_TOKEN for the default connection and
//!   DESK_TOKEN_<CONNECTION_ID> for named connections (CI, headless);
//! * KeyringSecretStore: OS keychain through keyring 3 with native stores only
//!   (Linux kernel keyutils, macOS Keychain, Windows Credential Manager).
//!   No D-Bus / libsecret, so Linux builds need no system headers.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

/// Default T-Invest sandbox connection id (MVP compatible).
pub const DEFAULT_CONNECTION_ID: &str = "tinvest-sandbox-default";
/// Environment variable that still configures the default connection token.
pub const DEFAULT_TOKEN_ENV: &str = "TINVEST_SANDBOX_TOKEN";
/// Prefix of per-connection environment tokens: DESK_TOKEN_<CONNECTION_ID>.
pub const CONNECTION_TOKEN_ENV_PREFIX: &str = "DESK_TOKEN_";
/// Keychain service name.
pub const KEYRING_SERVICE: &str = "TradingDesk";

/// A secret string that never prints its value.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Expose the secret only to pass it to the broker client.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecretStoreError {
    /// The backend is not available on this machine (no keychain service, etc.).
    Unavailable(String),
    ReadOnly,
}

impl fmt::Display for SecretStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(reason) => write!(f, "secret store unavailable: {reason}"),
            Self::ReadOnly => f.write_str("secret store is read-only"),
        }
    }
}

pub trait SecretStore: Send + Sync {
    fn backend(&self) -> &'static str;
    fn get(&self, connection_id: &str) -> Result<Option<Secret>, SecretStoreError>;
    fn set(&self, connection_id: &str, secret: &Secret) -> Result<(), SecretStoreError>;
    fn delete(&self, connection_id: &str) -> Result<(), SecretStoreError>;
}

/// Process-memory store.
#[derive(Default)]
pub struct MemorySecretStore {
    inner: Mutex<HashMap<String, Secret>>,
}

impl MemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretStore for MemorySecretStore {
    fn backend(&self) -> &'static str {
        "memory"
    }

    fn get(&self, connection_id: &str) -> Result<Option<Secret>, SecretStoreError> {
        let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        Ok(guard.get(connection_id).cloned())
    }

    fn set(&self, connection_id: &str, secret: &Secret) -> Result<(), SecretStoreError> {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        guard.insert(connection_id.to_string(), secret.clone());
        Ok(())
    }

    fn delete(&self, connection_id: &str) -> Result<(), SecretStoreError> {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        guard.remove(connection_id);
        Ok(())
    }
}

/// Environment variable name for a connection token.
pub fn env_var_for_connection(connection_id: &str) -> String {
    if connection_id == DEFAULT_CONNECTION_ID {
        return DEFAULT_TOKEN_ENV.to_string();
    }
    let mut name = String::from(CONNECTION_TOKEN_ENV_PREFIX);
    for ch in connection_id.chars() {
        if ch.is_ascii_alphanumeric() {
            name.push(ch.to_ascii_uppercase());
        } else {
            name.push('_');
        }
    }
    name
}

/// Read-only store backed by environment variables, with an optional
/// .env fallback for the default token supplied by the adapter.
pub struct EnvSecretStore {
    default_fallback: Option<Arc<dyn Fn() -> Option<String> + Send + Sync>>,
}

impl EnvSecretStore {
    pub fn new() -> Self {
        Self {
            default_fallback: None,
        }
    }

    /// Use fallback (for example the adapter's gitignored .env reader) when
    /// TINVEST_SANDBOX_TOKEN is not in the process environment.
    pub fn with_default_fallback(
        fallback: impl Fn() -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            default_fallback: Some(Arc::new(fallback)),
        }
    }
}

impl Default for EnvSecretStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SecretStore for EnvSecretStore {
    fn backend(&self) -> &'static str {
        "env"
    }

    fn get(&self, connection_id: &str) -> Result<Option<Secret>, SecretStoreError> {
        let name = env_var_for_connection(connection_id);
        if let Ok(value) = std::env::var(&name) {
            let value = value.trim().to_string();
            if !value.is_empty() {
                return Ok(Some(Secret::new(value)));
            }
        }
        if connection_id == DEFAULT_CONNECTION_ID {
            if let Some(fallback) = &self.default_fallback {
                if let Some(value) = fallback() {
                    let value = value.trim().to_string();
                    if !value.is_empty() {
                        return Ok(Some(Secret::new(value)));
                    }
                }
            }
        }
        Ok(None)
    }

    fn set(&self, _connection_id: &str, _secret: &Secret) -> Result<(), SecretStoreError> {
        Err(SecretStoreError::ReadOnly)
    }

    fn delete(&self, _connection_id: &str) -> Result<(), SecretStoreError> {
        Err(SecretStoreError::ReadOnly)
    }
}

/// OS keychain store (keyring, native stores only).
pub struct KeyringSecretStore;

fn platform_unavailable(err: &keyring::Error) -> bool {
    matches!(
        err,
        keyring::Error::PlatformFailure(_) | keyring::Error::NoStorageAccess(_)
    )
}

impl KeyringSecretStore {
    /// Probe whether the platform store works in this process.
    pub fn available() -> bool {
        match keyring::Entry::new(KEYRING_SERVICE, "desk-probe") {
            Ok(entry) => match entry.get_password() {
                Ok(_) | Err(keyring::Error::NoEntry) => true,
                Err(err) => !platform_unavailable(&err),
            },
            Err(_) => false,
        }
    }
}

impl SecretStore for KeyringSecretStore {
    fn backend(&self) -> &'static str {
        "os-keychain"
    }

    fn get(&self, connection_id: &str) -> Result<Option<Secret>, SecretStoreError> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, connection_id)
            .map_err(|err| SecretStoreError::Unavailable(err.to_string()))?;
        match entry.get_password() {
            Ok(value) => Ok(Some(Secret::new(value))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(SecretStoreError::Unavailable(err.to_string())),
        }
    }

    fn set(&self, connection_id: &str, secret: &Secret) -> Result<(), SecretStoreError> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, connection_id)
            .map_err(|err| SecretStoreError::Unavailable(err.to_string()))?;
        entry
            .set_password(secret.expose())
            .map_err(|err| SecretStoreError::Unavailable(err.to_string()))
    }

    fn delete(&self, connection_id: &str) -> Result<(), SecretStoreError> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, connection_id)
            .map_err(|err| SecretStoreError::Unavailable(err.to_string()))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(SecretStoreError::Unavailable(err.to_string())),
        }
    }
}

/// Layered store: writes go to the OS keychain when available, otherwise to
/// memory; reads check memory, then keychain, then environment.
pub struct LayeredSecretStore {
    memory: MemorySecretStore,
    keyring: Option<KeyringSecretStore>,
    env: EnvSecretStore,
}

impl LayeredSecretStore {
    pub fn new(keyring: Option<KeyringSecretStore>, env: EnvSecretStore) -> Self {
        Self {
            memory: MemorySecretStore::new(),
            keyring,
            env,
        }
    }

    /// Production default: OS keychain when the platform store answers, plus env fallback.
    pub fn platform(env: EnvSecretStore) -> Self {
        let keyring = if KeyringSecretStore::available() {
            Some(KeyringSecretStore)
        } else {
            None
        };
        Self::new(keyring, env)
    }

    /// Tests and headless runs: memory + env, never touches the OS keychain.
    pub fn memory_and_env(env: EnvSecretStore) -> Self {
        Self::new(None, env)
    }

    pub fn writable_backend(&self) -> &'static str {
        if self.keyring.is_some() {
            "os-keychain"
        } else {
            "memory"
        }
    }

    /// Where the token of a connection comes from, without exposing it.
    pub fn source(&self, connection_id: &str) -> Option<&'static str> {
        if matches!(self.memory.get(connection_id), Ok(Some(_))) {
            return Some("memory");
        }
        if let Some(keyring) = &self.keyring {
            if matches!(keyring.get(connection_id), Ok(Some(_))) {
                return Some("os-keychain");
            }
        }
        if matches!(self.env.get(connection_id), Ok(Some(_))) {
            return Some("env");
        }
        None
    }
}

impl SecretStore for LayeredSecretStore {
    fn backend(&self) -> &'static str {
        self.writable_backend()
    }

    fn get(&self, connection_id: &str) -> Result<Option<Secret>, SecretStoreError> {
        if let Some(secret) = self.memory.get(connection_id)? {
            return Ok(Some(secret));
        }
        if let Some(keyring) = &self.keyring {
            if let Ok(Some(secret)) = keyring.get(connection_id) {
                return Ok(Some(secret));
            }
        }
        self.env.get(connection_id)
    }

    fn set(&self, connection_id: &str, secret: &Secret) -> Result<(), SecretStoreError> {
        if let Some(keyring) = &self.keyring {
            if keyring.set(connection_id, secret).is_ok() {
                let _ = self.memory.set(connection_id, secret);
                return Ok(());
            }
        }
        self.memory.set(connection_id, secret)
    }

    fn delete(&self, connection_id: &str) -> Result<(), SecretStoreError> {
        let _ = self.memory.delete(connection_id);
        if let Some(keyring) = &self.keyring {
            let _ = keyring.delete(connection_id);
        }
        Ok(())
    }
}

/// Remove any occurrence of known secrets from a text (defence in depth for logs/errors).
pub fn redact_secrets(text: &str, secrets: &[Secret]) -> String {
    let mut out = text.to_string();
    for secret in secrets {
        let value = secret.expose().trim();
        if value.len() >= 6 && out.contains(value) {
            out = out.replace(value, "***");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_debug_and_display_are_redacted() {
        let secret = Secret::new("t.super-secret-token-value");
        assert_eq!(format!("{secret:?}"), "Secret(***)");
        assert_eq!(format!("{secret}"), "***");
    }

    #[test]
    fn memory_store_roundtrip() {
        let store = MemorySecretStore::new();
        assert!(store.get("a").unwrap().is_none());
        store.set("a", &Secret::new("tok-aaaaaa")).unwrap();
        assert_eq!(store.get("a").unwrap().unwrap().expose(), "tok-aaaaaa");
        store.delete("a").unwrap();
        assert!(store.get("a").unwrap().is_none());
    }

    #[test]
    fn env_var_names() {
        assert_eq!(
            env_var_for_connection(DEFAULT_CONNECTION_ID),
            "TINVEST_SANDBOX_TOKEN"
        );
        assert_eq!(
            env_var_for_connection("tinvest-2.b"),
            "DESK_TOKEN_TINVEST_2_B"
        );
    }

    #[test]
    fn env_store_is_read_only_and_uses_fallback_for_default() {
        let store = EnvSecretStore::with_default_fallback(|| Some("fallback-token".into()));
        assert_eq!(
            store.set("x", &Secret::new("y")),
            Err(SecretStoreError::ReadOnly)
        );
        if std::env::var(DEFAULT_TOKEN_ENV)
            .map(|v| v.trim().is_empty())
            .unwrap_or(true)
        {
            assert_eq!(
                store.get(DEFAULT_CONNECTION_ID).unwrap().unwrap().expose(),
                "fallback-token"
            );
        }
        assert!(store.get("no-such-connection-zz").unwrap().is_none());
    }

    #[test]
    fn layered_memory_write_and_source() {
        let store = LayeredSecretStore::memory_and_env(EnvSecretStore::new());
        store
            .set("conn-layered", &Secret::new("layered-secret"))
            .unwrap();
        assert_eq!(store.source("conn-layered"), Some("memory"));
        assert_eq!(store.writable_backend(), "memory");
        store.delete("conn-layered").unwrap();
        assert_eq!(store.source("conn-layered"), None);
    }

    #[test]
    fn redact_replaces_secret_values() {
        let text = "failed with token t.abcdef123456 in message";
        let red = redact_secrets(text, &[Secret::new("t.abcdef123456")]);
        assert!(!red.contains("abcdef123456"));
        assert!(red.contains("***"));
    }
}
