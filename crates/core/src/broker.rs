//! Multi-account / multi-broker domain foundation (V2-1).
//!
//! Connections, account keys, account modes, the two-level instrument identity
//! (C5), adapter capabilities, the object-safe broker adapter traits and the
//! per-account `AccountSafetyGuard` (C1). Nothing here performs broker I/O,
//! and none of these types changes the MVP HTTP or MCP contracts.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::str::FromStr;

use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{
    is_valid_isin, Account, AccountKind, AccountStatus, ApiError, CandleInterval, DecimalString,
    ErrorCode, Instrument, OrderStatus, Side, TradingStatus,
};

/// Connection id of the single default T-Invest sandbox connection (MVP compatibility).
pub const DEFAULT_TINVEST_SANDBOX_CONNECTION: &str = "tinvest-sandbox-default";

const MAX_ID_LEN: usize = 128;

/// Broker `accountId` characters (v2.0.1): like `connectionId`, plus `:` because
/// some brokers (Finam, e.g. `TRQD05:123456`) use it inside account ids.
fn valid_account_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_ID_LEN
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(ErrorCode::InvalidArgument, message)
}

/// Identifier characters allowed inside `connectionId`.
/// `:` is excluded because it separates the parts of the canonical string.
fn valid_id_part(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_ID_LEN
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Broker of a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BrokerId {
    TInvest,
    Finam,
    Alor,
    Transaq,
    Quik,
    Ccxt,
}

impl BrokerId {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TInvest => "tinvest",
            Self::Finam => "finam",
            Self::Alor => "alor",
            Self::Transaq => "transaq",
            Self::Quik => "quik",
            Self::Ccxt => "ccxt",
        }
    }

    pub fn parse(value: &str) -> Result<Self, ApiError> {
        match value.trim() {
            "tinvest" => Ok(Self::TInvest),
            "finam" => Ok(Self::Finam),
            "alor" => Ok(Self::Alor),
            "transaq" => Ok(Self::Transaq),
            "quik" => Ok(Self::Quik),
            "ccxt" => Ok(Self::Ccxt),
            _ => Err(invalid("Неизвестный brokerId.").with_detail("brokerId", value)),
        }
    }

    /// Brokers that already have a working adapter in this build.
    /// TRANSAQ and QUIK are Windows clients.
    pub const fn adapter_ready(self) -> bool {
        matches!(
            self,
            Self::TInvest | Self::Finam | Self::Alor | Self::Transaq | Self::Quik | Self::Ccxt
        )
    }

    /// TRANSAQ and QUIK are Windows-only clients.
    pub const fn windows_only(self) -> bool {
        matches!(self, Self::Transaq | Self::Quik)
    }
}

/// One row of the broker picker (P5-1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokerCatalogItem {
    pub broker_id: BrokerId,
    pub name: &'static str,
    pub available: bool,
    pub reason: Option<&'static str>,
}

pub fn broker_catalog(os: &str) -> Vec<BrokerCatalogItem> {
    [
        (BrokerId::TInvest, "T-Invest"),
        (BrokerId::Finam, "Финам"),
        (BrokerId::Alor, "Алор"),
        (BrokerId::Transaq, "TRANSAQ"),
        (BrokerId::Quik, "QUIK"),
        (BrokerId::Ccxt, "Крипта (ccxt)"),
    ]
    .into_iter()
    .map(|(broker_id, name)| {
        let reason = broker_unavailable_reason(broker_id, os);
        BrokerCatalogItem {
            broker_id,
            name,
            available: reason.is_none(),
            reason,
        }
    })
    .collect()
}

pub fn broker_unavailable_reason(broker: BrokerId, os: &str) -> Option<&'static str> {
    if broker.windows_only() && os != "windows" {
        return Some("недоступен на этой ОС");
    }
    if !broker.adapter_ready() {
        return Some("адаптер ещё не подключён");
    }
    None
}

pub fn refuse_unavailable_broker(broker: BrokerId, os: &str) -> Result<(), ApiError> {
    let Some(reason) = broker_unavailable_reason(broker, os) else {
        return Ok(());
    };
    Err(ApiError::new(ErrorCode::AdapterUnavailable, reason)
        .with_detail("brokerId", broker.as_str())
        .with_detail("os", os))
}

impl fmt::Display for BrokerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for BrokerId {
    type Err = ApiError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for BrokerId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for BrokerId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(|err| de::Error::custom(err.message))
    }
}

/// Local identifier of one configured broker connection (one token / credential set).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct ConnectionId(String);

impl ConnectionId {
    pub fn parse(value: &str) -> Result<Self, ApiError> {
        let value = value.trim();
        if !valid_id_part(value) {
            return Err(invalid(
                "connectionId: допустимы 1–128 символов [A-Za-z0-9._-].",
            ));
        }
        Ok(Self(value.to_string()))
    }

    /// The single default T-Invest sandbox connection backed by `TINVEST_SANDBOX_TOKEN`.
    pub fn default_tinvest_sandbox() -> Self {
        Self(DEFAULT_TINVEST_SANDBOX_CONNECTION.to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_default_tinvest_sandbox(&self) -> bool {
        self.0 == DEFAULT_TINVEST_SANDBOX_CONNECTION
    }
}

impl fmt::Display for ConnectionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for ConnectionId {
    type Err = ApiError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl<'de> Deserialize<'de> for ConnectionId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(|err| de::Error::custom(err.message))
    }
}

/// Trading mode of a connection or account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccountMode {
    Sandbox,
    Live,
}

impl AccountMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sandbox => "sandbox",
            Self::Live => "live",
        }
    }
}

/// Globally unique account identity: `connectionId` + `brokerId` + `accountId` (C10).
///
/// JSON form is the object `{ "connectionId", "brokerId", "accountId" }`; the
/// canonical string form is `connectionId:brokerId:accountId`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountKey {
    connection_id: ConnectionId,
    broker_id: BrokerId,
    account_id: String,
}

impl AccountKey {
    pub fn new(
        connection_id: ConnectionId,
        broker_id: BrokerId,
        account_id: impl AsRef<str>,
    ) -> Result<Self, ApiError> {
        let account_id = account_id.as_ref().trim();
        if !valid_account_id(account_id) {
            return Err(invalid(
                "accountId: допустимы 1–128 символов [A-Za-z0-9._:-].",
            ));
        }
        Ok(Self {
            connection_id,
            broker_id,
            account_id: account_id.to_string(),
        })
    }

    /// Parse the canonical string `connectionId:brokerId:accountId`.
    ///
    /// The short form `connectionId:accountId` (C10) carries no broker and is
    /// rejected here; resolve it with [`AccountKey::parse_short`].
    pub fn parse(value: &str) -> Result<Self, ApiError> {
        // `connectionId` and `brokerId` never contain `:`, so splitting on the
        // first two colons is unambiguous and lets `accountId` contain `:`.
        let value = value.trim();
        let mut parts = value.splitn(3, ':');
        let connection = parts.next().unwrap_or("");
        match (parts.next(), parts.next()) {
            (Some(broker), Some(account)) => Self::new(
                ConnectionId::parse(connection)?,
                BrokerId::parse(broker)?,
                account,
            ),
            (Some(_), None) => Err(invalid(
                "accountKey без brokerId неоднозначен: используйте connectionId:brokerId:accountId.",
            )),
            _ => Err(invalid(
                "accountKey должен иметь вид connectionId:brokerId:accountId.",
            )),
        }
    }

    /// Resolve the short form `connectionId:accountId` when the broker of that connection is known.
    pub fn parse_short(value: &str, broker_id: BrokerId) -> Result<Self, ApiError> {
        // `connectionId` never contains `:`; the rest (which may) is the accountId.
        match value.trim().split_once(':') {
            Some((connection, account)) if !account.is_empty() => {
                Self::new(ConnectionId::parse(connection)?, broker_id, account)
            }
            _ => Err(invalid(
                "Короткая форма accountKey должна иметь вид connectionId:accountId.",
            )),
        }
    }

    /// Key of an account on the default T-Invest sandbox connection.
    pub fn default_tinvest_sandbox(account_id: &str) -> Result<Self, ApiError> {
        Self::new(
            ConnectionId::default_tinvest_sandbox(),
            BrokerId::TInvest,
            account_id,
        )
    }

    pub fn connection_id(&self) -> &ConnectionId {
        &self.connection_id
    }

    pub fn broker_id(&self) -> BrokerId {
        self.broker_id
    }

    pub fn account_id(&self) -> &str {
        &self.account_id
    }

    /// Canonical string `connectionId:brokerId:accountId`.
    pub fn to_canonical_string(&self) -> String {
        format!(
            "{}:{}:{}",
            self.connection_id, self.broker_id, self.account_id
        )
    }
}

impl fmt::Display for AccountKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_canonical_string())
    }
}

impl FromStr for AccountKey {
    type Err = ApiError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl<'de> Deserialize<'de> for AccountKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct KeyVisitor;

        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct KeyObject {
            connection_id: String,
            broker_id: String,
            account_id: String,
        }

        impl<'de> Visitor<'de> for KeyVisitor {
            type Value = AccountKey;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("accountKey string or { connectionId, brokerId, accountId }")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<AccountKey, E> {
                AccountKey::parse(value).map_err(|err| E::custom(err.message))
            }

            fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<AccountKey, M::Error> {
                let object = KeyObject::deserialize(de::value::MapAccessDeserializer::new(map))?;
                AccountKey::new(
                    ConnectionId::parse(&object.connection_id)
                        .map_err(|e| de::Error::custom(e.message))?,
                    BrokerId::parse(&object.broker_id).map_err(|e| de::Error::custom(e.message))?,
                    &object.account_id,
                )
                .map_err(|e| de::Error::custom(e.message))
            }
        }

        deserializer.deserialize_any(KeyVisitor)
    }
}

/// Metadata of a configured connection. Never contains a token or secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionProfile {
    pub connection_id: ConnectionId,
    pub broker_id: BrokerId,
    pub mode: AccountMode,
    pub label: String,
    /// `true` only for the single default T-Invest sandbox connection.
    pub is_default: bool,
}

impl ConnectionProfile {
    /// The MVP-compatible default connection (`TINVEST_SANDBOX_TOKEN`, sandbox only).
    pub fn default_tinvest_sandbox() -> Self {
        Self {
            connection_id: ConnectionId::default_tinvest_sandbox(),
            broker_id: BrokerId::TInvest,
            mode: AccountMode::Sandbox,
            label: "T-Invest sandbox".to_string(),
            is_default: true,
        }
    }
}

/// Account as seen through its connection: the broker `Account` plus its `AccountKey` and mode.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub account_key: AccountKey,
    pub name: String,
    pub kind: AccountKind,
    pub status: AccountStatus,
    pub mode: AccountMode,
}

impl AccountSummary {
    pub fn from_account(
        connection_id: &ConnectionId,
        broker_id: BrokerId,
        mode: AccountMode,
        account: &Account,
    ) -> Result<Self, ApiError> {
        Ok(Self {
            account_key: AccountKey::new(connection_id.clone(), broker_id, &account.account_id)?,
            name: account.name.clone(),
            kind: account.kind,
            status: account.status,
            mode,
        })
    }
}

fn valid_mic(value: &str) -> bool {
    (2..=12).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// Cross-broker instrument identity for aggregation, analytics and chart linking (C5).
///
/// It complements, and does not replace, the public `ticker` + `venue` key of
/// trading calls.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CanonicalInstrumentKey {
    /// Preferred: ISIN + MIC (venue).
    #[serde(rename_all = "camelCase")]
    IsinMic { isin: String, mic: String },
    /// Fallback when the broker gives no ISIN: ticker + venue.
    #[serde(rename_all = "camelCase")]
    TickerVenue { ticker: String, venue: String },
}

impl CanonicalInstrumentKey {
    pub fn isin_mic(isin: &str, mic: &str) -> Result<Self, ApiError> {
        let isin = isin.trim().to_ascii_uppercase();
        let mic = mic.trim().to_ascii_uppercase();
        if !is_valid_isin(&isin) {
            return Err(invalid("Некорректный ISIN канонического ключа."));
        }
        if !valid_mic(&mic) {
            return Err(invalid("Некорректный MIC/venue канонического ключа."));
        }
        Ok(Self::IsinMic { isin, mic })
    }

    pub fn ticker_venue(ticker: &str, venue: &str) -> Result<Self, ApiError> {
        let ticker = ticker.trim().to_ascii_uppercase();
        let venue = venue.trim().to_ascii_uppercase();
        if ticker.is_empty() || ticker.len() > 32 || ticker.contains([':', '|', ' ']) {
            return Err(invalid("Некорректный ticker канонического ключа."));
        }
        if !valid_mic(&venue) {
            return Err(invalid("Некорректный venue канонического ключа."));
        }
        Ok(Self::TickerVenue { ticker, venue })
    }

    /// Build from a broker instrument: ISIN + venue when ISIN is valid, else ticker + venue.
    pub fn from_instrument(instrument: &Instrument) -> Result<Self, ApiError> {
        match instrument.isin.as_deref().map(str::trim) {
            Some(isin) if is_valid_isin(&isin.to_ascii_uppercase()) => {
                Self::isin_mic(isin, &instrument.venue)
            }
            _ => Self::ticker_venue(&instrument.ticker, &instrument.venue),
        }
    }

    /// Stable string form: `isin:RU0009029540@MOEX` or `tv:SBER@MOEX`.
    pub fn to_canonical_string(&self) -> String {
        match self {
            Self::IsinMic { isin, mic } => format!("isin:{isin}@{mic}"),
            Self::TickerVenue { ticker, venue } => format!("tv:{ticker}@{venue}"),
        }
    }
}

impl fmt::Display for CanonicalInstrumentKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_canonical_string())
    }
}

/// Broker-native instrument reference with the trading rules of that broker (C5).
///
/// Required for preview and place. Lot, price step and currency are never
/// copied between brokers. `figi` and `instrument_uid` are adapter details and
/// never become public keys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokerInstrumentRef {
    pub broker_id: BrokerId,
    pub canonical: CanonicalInstrumentKey,
    pub ticker: String,
    pub venue: String,
    pub broker_symbol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub figi: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument_uid: Option<String>,
    pub lot: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_step: Option<DecimalString>,
    pub currency: String,
    pub trading_status: TradingStatus,
    pub api_trade_available: bool,
}

impl BrokerInstrumentRef {
    /// Build the T-Invest reference from a mapped domain instrument.
    /// The broker symbol is `ticker_classCode` (for example `SBER_TQBR`).
    pub fn from_tinvest_instrument(instrument: &Instrument) -> Result<Self, ApiError> {
        let class_code = instrument
            .class_code
            .clone()
            .unwrap_or_else(|| instrument.venue.clone());
        Ok(Self {
            broker_id: BrokerId::TInvest,
            canonical: CanonicalInstrumentKey::from_instrument(instrument)?,
            ticker: instrument.ticker.clone(),
            venue: instrument.venue.clone(),
            broker_symbol: format!("{}_{}", instrument.ticker, class_code),
            figi: instrument.figi.clone(),
            instrument_uid: instrument.broker_instrument_id.clone(),
            lot: instrument.lot,
            price_step: instrument.price_step.clone(),
            currency: instrument.currency.clone(),
            trading_status: instrument.trading_status,
            api_trade_available: instrument.api_trade_available,
        })
    }
}

/// What an adapter supports. Unsupported calls return `AdapterUnavailable`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdapterCapabilities {
    pub quotes: bool,
    pub orderbook: bool,
    pub candles: bool,
    pub accounts: bool,
    pub portfolio: bool,
    pub orders: bool,
    #[serde(default)]
    pub modify_orders: bool,
    pub sandbox: bool,
    pub live_trading: bool,
    pub operations_history: bool,
    #[serde(default)]
    pub trades_history: bool,
}

/// Alias used by the V2-1 task description.
pub type BrokerCapabilities = AdapterCapabilities;

// ---------------------------------------------------------------------------
// AccountSafetyGuard (C1)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct ConnectionState {
    broker_id: BrokerId,
    mode: AccountMode,
    is_default: bool,
    opt_in: bool,
    legacy_opt_in: bool,
}

#[derive(Clone, Debug)]
struct AccountState {
    mode: AccountMode,
    opt_in: bool,
}

/// Per-connection and per-account live opt-in (C1, NFR-SEC-1).
///
/// Every new connection and account starts with live opt-in `false`. An opt-in
/// on one account never unlocks another account. The legacy process flag
/// `TINVEST_SANDBOX_LIVE=1` can unlock only sandbox accounts of the single
/// default T-Invest sandbox connection.
#[derive(Clone, Debug, Default)]
pub struct AccountSafetyGuard {
    connections: BTreeMap<ConnectionId, ConnectionState>,
    accounts: BTreeMap<AccountKey, AccountState>,
}

impl AccountSafetyGuard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a connection. Live opt-in starts `false`.
    /// Only one default connection is allowed, and it must be the T-Invest sandbox default.
    pub fn register_connection(&mut self, profile: &ConnectionProfile) -> Result<(), ApiError> {
        if profile.is_default
            && (profile.broker_id != BrokerId::TInvest
                || profile.mode != AccountMode::Sandbox
                || !profile.connection_id.is_default_tinvest_sandbox())
        {
            return Err(invalid(
                "Подключением по умолчанию может быть только sandbox-подключение T-Invest по умолчанию.",
            ));
        }
        if profile.is_default
            && self
                .connections
                .iter()
                .any(|(id, c)| c.is_default && id != &profile.connection_id)
        {
            return Err(invalid("Подключение по умолчанию уже зарегистрировано."));
        }
        self.connections
            .entry(profile.connection_id.clone())
            .or_insert(ConnectionState {
                broker_id: profile.broker_id,
                mode: profile.mode,
                is_default: profile.is_default,
                opt_in: false,
                legacy_opt_in: false,
            });
        Ok(())
    }

    /// Forget a connection with its accounts, so a new one with the same id
    /// starts locked and in its own mode.
    pub fn unregister_connection(&mut self, id: &ConnectionId) {
        self.connections.remove(id);
        self.accounts.retain(|key, _| key.connection_id() != id);
    }

    /// Register an account of a registered connection. Live opt-in starts `false`.
    pub fn register_account(
        &mut self,
        key: &AccountKey,
        mode: AccountMode,
    ) -> Result<(), ApiError> {
        let connection = self
            .connections
            .get(key.connection_id())
            .ok_or_else(|| invalid("Подключение accountKey не зарегистрировано."))?;
        if connection.broker_id != key.broker_id() {
            return Err(ApiError::new(
                ErrorCode::AccountMismatch,
                "brokerId в accountKey не совпадает с брокером подключения.",
            ));
        }
        if connection.mode == AccountMode::Sandbox && mode == AccountMode::Live {
            return Err(invalid(
                "Боевой счёт не может принадлежать sandbox-подключению.",
            ));
        }
        self.accounts.entry(key.clone()).or_insert(AccountState {
            mode,
            opt_in: false,
        });
        Ok(())
    }

    fn connection_mut(&mut self, id: &ConnectionId) -> Result<&mut ConnectionState, ApiError> {
        self.connections
            .get_mut(id)
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Подключение не зарегистрировано."))
    }

    /// Explicit per-connection opt-in (applies to all accounts of that connection).
    pub fn set_connection_live_opt_in(
        &mut self,
        id: &ConnectionId,
        enabled: bool,
    ) -> Result<(), ApiError> {
        self.connection_mut(id)?.opt_in = enabled;
        Ok(())
    }

    /// Explicit per-account opt-in.
    pub fn set_account_live_opt_in(
        &mut self,
        key: &AccountKey,
        enabled: bool,
    ) -> Result<(), ApiError> {
        let account = self
            .accounts
            .get_mut(key)
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Счёт не зарегистрирован."))?;
        account.opt_in = enabled;
        Ok(())
    }

    /// Compatible legacy opt-in from `TINVEST_SANDBOX_LIVE=1`.
    ///
    /// Stored on the default T-Invest sandbox connection only and honoured only
    /// for its sandbox accounts. Returns `false` (and changes nothing) when the
    /// default connection is not registered.
    pub fn apply_legacy_tinvest_sandbox_live(&mut self, enabled: bool) -> bool {
        let id = ConnectionId::default_tinvest_sandbox();
        match self.connections.get_mut(&id) {
            Some(connection)
                if connection.is_default
                    && connection.broker_id == BrokerId::TInvest
                    && connection.mode == AccountMode::Sandbox =>
            {
                connection.legacy_opt_in = enabled;
                true
            }
            _ => false,
        }
    }

    fn lookup<'a>(
        &'a self,
        key: Option<&'a AccountKey>,
    ) -> Result<(&'a AccountKey, &'a ConnectionState, &'a AccountState), ApiError> {
        let key = key.ok_or_else(|| {
            invalid("Для торговой операции обязателен accountKey.")
                .with_detail("field", "accountKey")
        })?;
        let connection = self.connections.get(key.connection_id()).ok_or_else(|| {
            ApiError::new(
                ErrorCode::NotFound,
                "Подключение accountKey не зарегистрировано.",
            )
        })?;
        if connection.broker_id != key.broker_id() {
            return Err(ApiError::new(
                ErrorCode::AccountMismatch,
                "brokerId в accountKey не совпадает с брокером подключения.",
            ));
        }
        let account = self.accounts.get(key).ok_or_else(|| {
            ApiError::new(ErrorCode::NotFound, "Счёт accountKey не зарегистрирован.")
        })?;
        Ok((key, connection, account))
    }

    /// Effective mode of an account (live if either the connection or the account is live).
    pub fn account_mode(&self, key: &AccountKey) -> Result<AccountMode, ApiError> {
        let (_, connection, account) = self.lookup(Some(key))?;
        Ok(
            if connection.mode == AccountMode::Live || account.mode == AccountMode::Live {
                AccountMode::Live
            } else {
                AccountMode::Sandbox
            },
        )
    }

    /// Whether place/cancel is currently allowed on this account.
    pub fn live_allowed(&self, key: &AccountKey) -> Result<bool, ApiError> {
        let (_, connection, account) = self.lookup(Some(key))?;
        let mode = if connection.mode == AccountMode::Live || account.mode == AccountMode::Live {
            AccountMode::Live
        } else {
            AccountMode::Sandbox
        };
        let legacy = connection.legacy_opt_in
            && connection.is_default
            && connection.broker_id == BrokerId::TInvest
            && mode == AccountMode::Sandbox;
        Ok(account.opt_in || connection.opt_in || legacy)
    }

    /// Gate for `place` and `cancel`.
    ///
    /// `None` is `InvalidArgument` (never the first account). A known account
    /// without opt-in is `LiveDisabled`.
    pub fn require_live_allowed(
        &self,
        account_key: Option<&AccountKey>,
    ) -> Result<AccountKey, ApiError> {
        let (key, _, _) = self.lookup(account_key)?;
        if self.live_allowed(key)? {
            Ok(key.clone())
        } else {
            Err(ApiError::new(
                ErrorCode::LiveDisabled,
                "Live выключен для этого счёта. Включите opt-in именно для него.",
            )
            .with_detail("accountKey", key.to_canonical_string()))
        }
    }

    /// Binding a preview returns and place must match.
    pub fn preview_binding(&self, key: &AccountKey) -> Result<PreviewBinding, ApiError> {
        Ok(PreviewBinding {
            account_key: key.clone(),
            broker_id: key.broker_id(),
            mode: self.account_mode(key)?,
        })
    }
}

/// Account, broker and mode captured by a preview.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewBinding {
    pub account_key: AccountKey,
    pub broker_id: BrokerId,
    pub mode: AccountMode,
}

/// Place must target exactly the account, broker and mode of its preview.
/// Any switch of account, broker or mode invalidates the preview (`AccountMismatch`).
pub fn verify_preview_binding(
    preview: &PreviewBinding,
    requested: &PreviewBinding,
) -> Result<(), ApiError> {
    if preview == requested
        && preview.broker_id == preview.account_key.broker_id()
        && requested.broker_id == requested.account_key.broker_id()
    {
        return Ok(());
    }
    Err(ApiError::new(
        ErrorCode::AccountMismatch,
        "Счёт, брокер или режим изменились после preview. Повторите preview.",
    )
    .with_detail(
        "previewAccountKey",
        preview.account_key.to_canonical_string(),
    )
    .with_detail(
        "requestedAccountKey",
        requested.account_key.to_canonical_string(),
    ))
}

// ---------------------------------------------------------------------------
// Broker adapter traits
// ---------------------------------------------------------------------------

/// Boxed future returned by adapter traits, so they stay object-safe (`dyn BrokerAdapter`).
pub type AdapterFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Market-data queries, addressed by the public `ticker` + `venue` key.
pub trait MarketDataProvider: Send + Sync {
    fn find_instruments<'a>(
        &'a self,
        query: &'a str,
        limit: Option<usize>,
    ) -> AdapterFuture<'a, Result<Vec<Instrument>, ApiError>>;

    fn get_instrument<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
    ) -> AdapterFuture<'a, Result<Instrument, ApiError>>;

    fn get_quote<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
    ) -> AdapterFuture<'a, Result<crate::Quote, ApiError>>;

    fn get_orderbook<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
        depth: i32,
    ) -> AdapterFuture<'a, Result<OrderBookSnapshot, ApiError>>;

    fn get_candles<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
        interval: CandleInterval,
    ) -> AdapterFuture<'a, Result<Vec<crate::Candle>, ApiError>>;
}

/// Broker-neutral order book snapshot returned through the adapter trait.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderBookSnapshot {
    pub ticker: String,
    pub venue: String,
    pub depth: i32,
    pub bids: Vec<OrderBookLevel>,
    pub asks: Vec<OrderBookLevel>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderBookLevel {
    pub price: String,
    pub qty: String,
}

/// Accounts, balances and portfolio of one connection.
pub trait AccountProvider: Send + Sync {
    fn list_accounts(&self) -> AdapterFuture<'_, Result<Vec<AccountSummary>, ApiError>>;

    fn get_portfolio<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<PortfolioView, ApiError>>;
}

/// Broker-neutral portfolio snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortfolioView {
    pub account_key: AccountKey,
    pub valuation: String,
    pub valuation_currency: String,
    pub positions: Vec<PortfolioPosition>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortfolioPosition {
    pub ticker: String,
    pub venue: String,
    pub qty: String,
    pub currency: String,
}

/// Order snapshot row scoped to an `AccountKey`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokerOrder {
    pub order_id: String,
    pub account_key: AccountKey,
    pub ticker: String,
    pub venue: String,
    pub side: Side,
    pub qty_lots: i64,
    pub filled_qty_lots: i64,
    pub price: Option<String>,
    pub status: OrderStatus,
    pub created_at: Option<String>,
}

/// Limit order request. The account and the broker instrument reference are mandatory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaceOrderRequest {
    pub account: AccountKey,
    pub instrument: BrokerInstrumentRef,
    pub side: Side,
    pub qty_lots: u32,
    pub price: DecimalString,
    pub client_order_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlacedOrderRef {
    pub order_id: String,
    pub account_key: AccountKey,
    pub status: OrderStatus,
}

/// Request to modify price and/or total quantity (in lots) of a working limit order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModifyOrderRequest {
    pub account: AccountKey,
    pub order_id: String,
    pub instrument: BrokerInstrumentRef,
    pub side: Side,
    /// New total quantity in lots (must be > 0 and >= filled_qty_lots).
    pub qty_lots: u32,
    /// Already filled quantity in lots when known (used for local partial-fill guard).
    pub filled_qty_lots: u32,
    pub price: DecimalString,
    pub client_order_id: Option<String>,
}

/// Result of modifying a working limit order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModifiedOrderRef {
    /// Active order id after modification (may differ from previous_order_id on replace APIs).
    pub order_id: String,
    pub previous_order_id: String,
    pub account_key: AccountKey,
    pub status: OrderStatus,
    pub qty_lots: u32,
    pub price: DecimalString,
}

/// Trading calls always name the account explicitly.
pub trait TradingProvider: Send + Sync {
    fn list_orders<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<Vec<BrokerOrder>, ApiError>>;

    fn place_limit_order(
        &self,
        request: PlaceOrderRequest,
    ) -> AdapterFuture<'_, Result<PlacedOrderRef, ApiError>>;

    fn cancel_order<'a>(
        &'a self,
        account: &'a AccountKey,
        order_id: &'a str,
    ) -> AdapterFuture<'a, Result<(), ApiError>>;

    /// Modify price and/or quantity of a working limit order.
    /// Brokers without a native replace/modify endpoint default to `Unsupported`.
    fn modify_limit_order(
        &self,
        request: ModifyOrderRequest,
    ) -> AdapterFuture<'_, Result<ModifiedOrderRef, ApiError>> {
        let broker = request.account.broker_id().as_str().to_string();
        Box::pin(async move {
            Err(ApiError::new(
                ErrorCode::Unsupported,
                "Изменение выставленной заявки не поддерживается этим брокером.",
            )
            .with_detail("brokerId", broker)
            .with_detail("operation", "modify_order"))
        })
    }
}

/// One broker operation for analytics (V2-6).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokerOperation {
    pub operation_id: String,
    pub account_key: AccountKey,
    /// Normalized kind: deposit, withdrawal, buy, sell, dividend, coupon, redemption,
    /// fee, tax, securitiesIn, securitiesOut, other.
    pub kind: String,
    /// ISO-8601 UTC.
    pub time: String,
    /// Broker operation type as received (audit).
    #[serde(default)]
    pub broker_type: String,
    #[serde(default)]
    pub currency: String,
    /// Signed cash effect as reported by the broker (decimal string).
    #[serde(default)]
    pub payment: String,
    #[serde(default)]
    pub price: Option<String>,
    /// Commission embedded in the operation, if the broker reports it separately.
    #[serde(default)]
    pub commission: Option<String>,
    #[serde(default)]
    pub quantity: String,
    #[serde(default)]
    pub ticker: String,
    #[serde(default)]
    pub venue: String,
    #[serde(default)]
    pub instrument_type: String,
    #[serde(default)]
    pub figi: String,
}

/// One executed trade / fill for the local trade journal (R-11).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokerTrade {
    /// Broker-assigned execution/trade id (deduped with accountKey).
    pub trade_id: String,
    pub account_key: AccountKey,
    /// Originating order id when reported by the broker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_id: Option<String>,
    /// Canonical instrument key string (e.g. `isin:RU0009029540@MOEX` or `tv:SBER@MOEX`).
    pub canonical_instrument: String,
    pub ticker: String,
    pub venue: String,
    pub side: Side,
    /// Executed quantity (decimal string).
    pub qty: String,
    /// Execution price (decimal string).
    pub price: String,
    pub currency: String,
    /// Commission/fee if reported by the broker (decimal string).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee: Option<String>,
    /// ISO-8601 UTC timestamp.
    pub executed_at: String,
    /// Source tag identifying where the fill came from (e.g. `tinvest:operations`, `finam:trades`, `alor:trades`, `orders:snapshot`, `mock:trades`).
    pub source: String,
}

pub trait OperationsProvider: Send + Sync {
    fn list_operations<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<Vec<BrokerOperation>, ApiError>>;

    /// Executions/fills for the trade journal (R-11).
    /// Adapters without a fills endpoint return `AdapterUnavailable` explicitly.
    fn list_trades<'a>(
        &'a self,
        _account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<Vec<BrokerTrade>, ApiError>> {
        Box::pin(async {
            Err(ApiError::new(
                ErrorCode::AdapterUnavailable,
                "Адаптер не предоставляет историю исполненных сделок.",
            ))
        })
    }
}

/// One broker connection behind a common boundary.
pub trait BrokerAdapter:
    MarketDataProvider + AccountProvider + TradingProvider + OperationsProvider
{
    fn broker_id(&self) -> BrokerId;
    fn connection_id(&self) -> &ConnectionId;
    fn mode(&self) -> AccountMode;
    fn capabilities(&self) -> AdapterCapabilities;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InstrumentKind;

    fn conn(id: &str) -> ConnectionId {
        ConnectionId::parse(id).unwrap()
    }

    fn profile(id: &str, broker: BrokerId, mode: AccountMode) -> ConnectionProfile {
        ConnectionProfile {
            connection_id: conn(id),
            broker_id: broker,
            mode,
            label: id.to_string(),
            is_default: false,
        }
    }

    fn key(c: &str, broker: BrokerId, account: &str) -> AccountKey {
        AccountKey::new(conn(c), broker, account).unwrap()
    }

    #[test]
    fn account_key_round_trips_canonical_string_and_object() {
        let k = key("conn-1", BrokerId::TInvest, "2000123");
        assert_eq!(k.to_string(), "conn-1:tinvest:2000123");
        assert_eq!(AccountKey::parse("conn-1:tinvest:2000123").unwrap(), k);
        assert_eq!("conn-1:tinvest:2000123".parse::<AccountKey>().unwrap(), k);
        let json = serde_json::to_string(&k).unwrap();
        assert_eq!(
            json,
            r#"{"connectionId":"conn-1","brokerId":"tinvest","accountId":"2000123"}"#
        );
        assert_eq!(serde_json::from_str::<AccountKey>(&json).unwrap(), k);
        assert_eq!(
            serde_json::from_str::<AccountKey>(r#""conn-1:tinvest:2000123""#).unwrap(),
            k
        );
        assert_eq!(
            AccountKey::parse_short("conn-1:2000123", BrokerId::TInvest).unwrap(),
            k
        );
    }

    #[test]
    fn account_key_allows_colon_inside_account_id() {
        // Finam account ids look like TRQD05:123456 (v2.0.1).
        let k = key("finam-live", BrokerId::Finam, "TRQD05:123456");
        assert_eq!(k.account_id(), "TRQD05:123456");
        assert_eq!(k.to_canonical_string(), "finam-live:finam:TRQD05:123456");
        let parsed = AccountKey::parse("finam-live:finam:TRQD05:123456").unwrap();
        assert_eq!(parsed, k);
        assert_eq!(parsed.connection_id().as_str(), "finam-live");
        assert_eq!(parsed.broker_id(), BrokerId::Finam);
        assert_eq!(
            serde_json::from_str::<AccountKey>(r#""finam-live:finam:TRQD05:123456""#).unwrap(),
            k
        );
        assert_eq!(
            serde_json::from_str::<AccountKey>(
                r#"{"connectionId":"finam-live","brokerId":"finam","accountId":"TRQD05:123456"}"#
            )
            .unwrap(),
            k
        );
        assert_eq!(
            AccountKey::parse_short("finam-live:TRQD05:123456", BrokerId::Finam).unwrap(),
            k
        );
        // Several colons inside the accountId stay intact.
        let multi = AccountKey::parse("finam-live:finam:A:B:C").unwrap();
        assert_eq!(multi.account_id(), "A:B:C");
        // ':' is still rejected in connectionId.
        assert!(ConnectionId::parse("finam:live").is_err());
        assert!(AccountKey::parse("finam-live:finam:TRQD05:12 3456").is_err());
        assert!(AccountKey::parse("finam-live:finam:TRQD05/123456").is_err());
    }

    #[test]
    fn account_key_rejects_malformed_values() {
        for bad in [
            "",
            "acc-1",
            "conn-1:2000123",
            "conn-1:unknown:2000123",
            "conn 1:tinvest:2000123",
            "conn-1:tinvest:",
            "conn-1:tinvest:a/b",
        ] {
            let err = AccountKey::parse(bad).expect_err(bad);
            assert_eq!(err.code, ErrorCode::InvalidArgument, "{bad}");
        }
        assert!(ConnectionId::parse("a:b").is_err());
        assert!(ConnectionId::parse("").is_err());
        assert!(AccountKey::new(conn("c"), BrokerId::Finam, "x y").is_err());
        assert!(serde_json::from_str::<AccountKey>(
            r#"{"connectionId":"c","brokerId":"other","accountId":"a"}"#
        )
        .is_err());
        assert!(serde_json::from_str::<ConnectionId>(r#""bad:id""#).is_err());
    }

    fn instrument(isin: Option<&str>) -> Instrument {
        Instrument {
            ticker: "SBER".into(),
            venue: "MOEX".into(),
            name: "Сбербанк".into(),
            isin: isin.map(str::to_string),
            figi: Some("BBG004730N88".into()),
            broker_instrument_id: Some("uid-1".into()),
            class_code: Some("TQBR".into()),
            kind: InstrumentKind::Share,
            currency: "RUB".into(),
            lot: 10,
            price_step: DecimalString::parse("0.01").ok(),
            trading_status: TradingStatus::Trading,
            api_trade_available: true,
            for_qual_investor: false,
            exchange: None,
            first_candle_at: None,
        }
    }

    #[test]
    fn canonical_key_prefers_isin_and_falls_back_to_ticker_venue() {
        let with_isin =
            CanonicalInstrumentKey::from_instrument(&instrument(Some("RU0009029540"))).unwrap();
        assert_eq!(with_isin.to_string(), "isin:RU0009029540@MOEX");
        let without = CanonicalInstrumentKey::from_instrument(&instrument(None)).unwrap();
        assert_eq!(without.to_string(), "tv:SBER@MOEX");
        let bad_isin = CanonicalInstrumentKey::from_instrument(&instrument(Some("BAD"))).unwrap();
        assert_eq!(bad_isin, without);
        assert!(CanonicalInstrumentKey::isin_mic("BAD", "MOEX").is_err());
        assert!(CanonicalInstrumentKey::ticker_venue("", "MOEX").is_err());
        assert!(CanonicalInstrumentKey::ticker_venue("SBER", "mo ex").is_err());
        // Same ISIN on two venues stays two keys (two listings, §2).
        assert_ne!(
            CanonicalInstrumentKey::isin_mic("RU0009029540", "MOEX").unwrap(),
            CanonicalInstrumentKey::isin_mic("RU0009029540", "SPBX").unwrap()
        );
    }

    #[test]
    fn broker_instrument_ref_keeps_broker_rules_and_native_ids() {
        let r = BrokerInstrumentRef::from_tinvest_instrument(&instrument(Some("RU0009029540")))
            .unwrap();
        assert_eq!(r.broker_id, BrokerId::TInvest);
        assert_eq!(r.broker_symbol, "SBER_TQBR");
        assert_eq!(r.lot, 10);
        assert_eq!(r.price_step.as_ref().unwrap().as_str(), "0.01");
        assert_eq!(r.figi.as_deref(), Some("BBG004730N88"));
        assert_eq!(r.canonical.to_string(), "isin:RU0009029540@MOEX");
        // A second broker with the same canonical key keeps its own lot.
        let mut finam = r.clone();
        finam.broker_id = BrokerId::Finam;
        finam.lot = 1;
        assert_eq!(finam.canonical, r.canonical);
        assert_ne!(finam.lot, r.lot);
    }

    fn guard_with_two_accounts() -> (AccountSafetyGuard, AccountKey, AccountKey) {
        let mut g = AccountSafetyGuard::new();
        g.register_connection(&ConnectionProfile::default_tinvest_sandbox())
            .unwrap();
        g.register_connection(&profile("finam-1", BrokerId::Finam, AccountMode::Sandbox))
            .unwrap();
        let a = AccountKey::default_tinvest_sandbox("acc-a").unwrap();
        let b = AccountKey::default_tinvest_sandbox("acc-b").unwrap();
        g.register_account(&a, AccountMode::Sandbox).unwrap();
        g.register_account(&b, AccountMode::Sandbox).unwrap();
        (g, a, b)
    }

    #[test]
    fn missing_account_key_is_invalid_argument_not_first_account() {
        let (mut g, a, _) = guard_with_two_accounts();
        g.set_account_live_opt_in(&a, true).unwrap();
        let err = g.require_live_allowed(None).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert_eq!(err.http_status(), 400);
    }

    #[test]
    fn new_connections_and_accounts_start_with_live_off() {
        let (g, a, b) = guard_with_two_accounts();
        assert_eq!(
            g.require_live_allowed(Some(&a)).unwrap_err().code,
            ErrorCode::LiveDisabled
        );
        assert_eq!(
            g.require_live_allowed(Some(&b)).unwrap_err().code,
            ErrorCode::LiveDisabled
        );
        assert!(!g.live_allowed(&a).unwrap());
    }

    #[test]
    fn opt_in_on_one_account_does_not_unlock_another() {
        let (mut g, a, b) = guard_with_two_accounts();
        g.set_account_live_opt_in(&a, true).unwrap();
        assert_eq!(g.require_live_allowed(Some(&a)).unwrap(), a);
        assert_eq!(
            g.require_live_allowed(Some(&b)).unwrap_err().code,
            ErrorCode::LiveDisabled
        );
        g.set_account_live_opt_in(&a, false).unwrap();
        assert_eq!(
            g.require_live_allowed(Some(&a)).unwrap_err().code,
            ErrorCode::LiveDisabled
        );
    }

    #[test]
    fn connection_opt_in_does_not_leak_to_other_connections() {
        let (mut g, a, b) = guard_with_two_accounts();
        let f = key("finam-1", BrokerId::Finam, "acc-a");
        g.register_account(&f, AccountMode::Sandbox).unwrap();
        g.set_connection_live_opt_in(&conn("finam-1"), true)
            .unwrap();
        assert!(g.live_allowed(&f).unwrap());
        assert!(!g.live_allowed(&a).unwrap());
        assert!(!g.live_allowed(&b).unwrap());
    }

    #[test]
    fn legacy_flag_unlocks_only_default_tinvest_sandbox_accounts() {
        let (mut g, a, b) = guard_with_two_accounts();
        g.register_connection(&profile(
            "tinvest-2",
            BrokerId::TInvest,
            AccountMode::Sandbox,
        ))
        .unwrap();
        g.register_connection(&profile("live-1", BrokerId::TInvest, AccountMode::Live))
            .unwrap();
        let second = key("tinvest-2", BrokerId::TInvest, "acc-a");
        let live = key("live-1", BrokerId::TInvest, "acc-l");
        let finam = key("finam-1", BrokerId::Finam, "acc-a");
        g.register_account(&second, AccountMode::Sandbox).unwrap();
        g.register_account(&live, AccountMode::Live).unwrap();
        g.register_account(&finam, AccountMode::Sandbox).unwrap();

        assert!(g.apply_legacy_tinvest_sandbox_live(true));
        assert!(g.live_allowed(&a).unwrap());
        assert!(
            g.live_allowed(&b).unwrap(),
            "same default sandbox connection"
        );
        assert!(
            !g.live_allowed(&second).unwrap(),
            "other T-Invest connection"
        );
        assert!(!g.live_allowed(&finam).unwrap(), "other broker");
        assert!(!g.live_allowed(&live).unwrap(), "live mode");

        g.apply_legacy_tinvest_sandbox_live(false);
        assert!(!g.live_allowed(&a).unwrap());
    }

    #[test]
    fn legacy_flag_never_unlocks_live_mode_account_on_default_connection() {
        let mut g = AccountSafetyGuard::new();
        g.register_connection(&ConnectionProfile::default_tinvest_sandbox())
            .unwrap();
        let a = AccountKey::default_tinvest_sandbox("acc-a").unwrap();
        g.register_account(&a, AccountMode::Sandbox).unwrap();
        g.apply_legacy_tinvest_sandbox_live(true);
        // Mode reported live -> legacy ignored.
        g.accounts.get_mut(&a).unwrap().mode = AccountMode::Live;
        assert_eq!(g.account_mode(&a).unwrap(), AccountMode::Live);
        assert!(!g.live_allowed(&a).unwrap());
    }

    #[test]
    fn legacy_flag_without_default_connection_changes_nothing() {
        let mut g = AccountSafetyGuard::new();
        assert!(!g.apply_legacy_tinvest_sandbox_live(true));
        let mut bad = ConnectionProfile::default_tinvest_sandbox();
        bad.mode = AccountMode::Live;
        assert!(g.register_connection(&bad).is_err());
        let mut bad2 = profile("x", BrokerId::Finam, AccountMode::Sandbox);
        bad2.is_default = true;
        assert!(g.register_connection(&bad2).is_err());
    }

    #[test]
    fn unknown_or_mismatched_account_is_rejected() {
        let (g, _, _) = guard_with_two_accounts();
        let unknown = AccountKey::default_tinvest_sandbox("nope").unwrap();
        assert_eq!(
            g.require_live_allowed(Some(&unknown)).unwrap_err().code,
            ErrorCode::NotFound
        );
        let wrong_broker = key(DEFAULT_TINVEST_SANDBOX_CONNECTION, BrokerId::Finam, "acc-a");
        assert_eq!(
            g.require_live_allowed(Some(&wrong_broker))
                .unwrap_err()
                .code,
            ErrorCode::AccountMismatch
        );
        let mut g2 = AccountSafetyGuard::new();
        g2.register_connection(&ConnectionProfile::default_tinvest_sandbox())
            .unwrap();
        assert!(g2
            .register_account(&wrong_broker, AccountMode::Sandbox)
            .is_err());
        assert!(g2
            .register_account(
                &AccountKey::default_tinvest_sandbox("z").unwrap(),
                AccountMode::Live
            )
            .is_err());
    }

    #[test]
    fn preview_binding_rejects_account_broker_or_mode_switch() {
        let (mut g, a, b) = guard_with_two_accounts();
        let preview = g.preview_binding(&a).unwrap();
        assert_eq!(preview.broker_id, BrokerId::TInvest);
        assert_eq!(preview.mode, AccountMode::Sandbox);
        assert!(verify_preview_binding(&preview, &g.preview_binding(&a).unwrap()).is_ok());
        let switched = g.preview_binding(&b).unwrap();
        assert_eq!(
            verify_preview_binding(&preview, &switched)
                .unwrap_err()
                .code,
            ErrorCode::AccountMismatch
        );
        let live_mode = PreviewBinding {
            mode: AccountMode::Live,
            ..preview.clone()
        };
        assert!(verify_preview_binding(&preview, &live_mode).is_err());
        let other_broker = PreviewBinding {
            broker_id: BrokerId::Finam,
            ..preview.clone()
        };
        assert!(verify_preview_binding(&preview, &other_broker).is_err());
        g.register_connection(&profile("finam-1", BrokerId::Finam, AccountMode::Sandbox))
            .unwrap();
        let f = key("finam-1", BrokerId::Finam, "acc-a");
        g.register_account(&f, AccountMode::Sandbox).unwrap();
        assert!(verify_preview_binding(&preview, &g.preview_binding(&f).unwrap()).is_err());
    }

    struct Stub;

    impl MarketDataProvider for Stub {
        fn find_instruments<'a>(
            &'a self,
            _q: &'a str,
            _l: Option<usize>,
        ) -> AdapterFuture<'a, Result<Vec<Instrument>, ApiError>> {
            Box::pin(async { Ok(vec![]) })
        }
        fn get_instrument<'a>(
            &'a self,
            _t: &'a str,
            _v: Option<&'a str>,
        ) -> AdapterFuture<'a, Result<Instrument, ApiError>> {
            Box::pin(async { Err(ApiError::new(ErrorCode::NotFound, "нет")) })
        }
        fn get_quote<'a>(
            &'a self,
            _t: &'a str,
            _v: Option<&'a str>,
        ) -> AdapterFuture<'a, Result<crate::Quote, ApiError>> {
            Box::pin(async { Err(ApiError::new(ErrorCode::NotFound, "нет")) })
        }
        fn get_orderbook<'a>(
            &'a self,
            _t: &'a str,
            _v: Option<&'a str>,
            _d: i32,
        ) -> AdapterFuture<'a, Result<OrderBookSnapshot, ApiError>> {
            Box::pin(async { Err(ApiError::new(ErrorCode::NotFound, "нет")) })
        }
        fn get_candles<'a>(
            &'a self,
            _t: &'a str,
            _v: Option<&'a str>,
            _i: CandleInterval,
        ) -> AdapterFuture<'a, Result<Vec<crate::Candle>, ApiError>> {
            Box::pin(async { Ok(vec![]) })
        }
    }
    impl AccountProvider for Stub {
        fn list_accounts(&self) -> AdapterFuture<'_, Result<Vec<AccountSummary>, ApiError>> {
            Box::pin(async { Ok(vec![]) })
        }
        fn get_portfolio<'a>(
            &'a self,
            _a: &'a AccountKey,
        ) -> AdapterFuture<'a, Result<PortfolioView, ApiError>> {
            Box::pin(async { Err(ApiError::new(ErrorCode::NotFound, "нет")) })
        }
    }
    impl TradingProvider for Stub {
        fn list_orders<'a>(
            &'a self,
            _a: &'a AccountKey,
        ) -> AdapterFuture<'a, Result<Vec<BrokerOrder>, ApiError>> {
            Box::pin(async { Ok(vec![]) })
        }
        fn place_limit_order(
            &self,
            _r: PlaceOrderRequest,
        ) -> AdapterFuture<'_, Result<PlacedOrderRef, ApiError>> {
            Box::pin(async { Err(ApiError::new(ErrorCode::LiveDisabled, "off")) })
        }
        fn cancel_order<'a>(
            &'a self,
            _a: &'a AccountKey,
            _o: &'a str,
        ) -> AdapterFuture<'a, Result<(), ApiError>> {
            Box::pin(async { Err(ApiError::new(ErrorCode::LiveDisabled, "off")) })
        }
    }
    impl OperationsProvider for Stub {
        fn list_operations<'a>(
            &'a self,
            _a: &'a AccountKey,
        ) -> AdapterFuture<'a, Result<Vec<BrokerOperation>, ApiError>> {
            Box::pin(async { Err(ApiError::new(ErrorCode::AdapterUnavailable, "нет")) })
        }
    }
    impl BrokerAdapter for Stub {
        fn broker_id(&self) -> BrokerId {
            BrokerId::TInvest
        }
        fn connection_id(&self) -> &ConnectionId {
            unreachable!()
        }
        fn mode(&self) -> AccountMode {
            AccountMode::Sandbox
        }
        fn capabilities(&self) -> AdapterCapabilities {
            AdapterCapabilities::default()
        }
    }

    #[test]
    fn broker_catalog_marks_windows_only_adapters() {
        assert_eq!(BrokerId::parse("transaq").unwrap(), BrokerId::Transaq);
        assert_eq!(BrokerId::parse("quik").unwrap(), BrokerId::Quik);
        let linux = broker_catalog("linux");
        let transaq = linux
            .iter()
            .find(|item| item.broker_id == BrokerId::Transaq)
            .unwrap();
        assert!(!transaq.available);
        assert_eq!(transaq.reason, Some("недоступен на этой ОС"));
        assert!(linux
            .iter()
            .any(|item| item.broker_id == BrokerId::TInvest && item.available));
        let windows = broker_catalog("windows");
        let transaq_win = windows
            .iter()
            .find(|item| item.broker_id == BrokerId::Transaq)
            .unwrap();
        assert!(transaq_win.available);
        assert_eq!(transaq_win.reason, None);
        let quik = windows
            .iter()
            .find(|item| item.broker_id == BrokerId::Quik)
            .unwrap();
        assert!(quik.available);
        assert_eq!(quik.reason, None);
        let err = refuse_unavailable_broker(BrokerId::Transaq, "macos").unwrap_err();
        assert_eq!(err.code, ErrorCode::AdapterUnavailable);
    }

    #[test]
    fn broker_adapter_trait_is_object_safe() {
        let adapter: Box<dyn BrokerAdapter> = Box::new(Stub);
        assert_eq!(adapter.broker_id(), BrokerId::TInvest);
        assert_eq!(adapter.mode(), AccountMode::Sandbox);
        assert!(!adapter.capabilities().live_trading);
        let _: AdapterFuture<'_, Result<Vec<Instrument>, ApiError>> =
            adapter.find_instruments("SBER", None);
    }

    #[test]
    fn ccxt_crypto_pair_key_never_merges_with_moex() {
        assert_eq!(BrokerId::parse("ccxt").unwrap(), BrokerId::Ccxt);
        for os in ["linux", "macos", "windows"] {
            let catalog = broker_catalog(os);
            let item = catalog
                .iter()
                .find(|i| i.broker_id == BrokerId::Ccxt)
                .unwrap();
            assert!(item.available, "ccxt must be available on {os}");
            assert_eq!(item.reason, None);
        }
        let binance = CanonicalInstrumentKey::ticker_venue("BTC/USDT", "BINANCE").unwrap();
        let bybit = CanonicalInstrumentKey::ticker_venue("BTC/USDT", "BYBIT").unwrap();
        let moex = CanonicalInstrumentKey::ticker_venue("BTC/USDT", "MOEX").unwrap();
        assert_eq!(binance.to_canonical_string(), "tv:BTC/USDT@BINANCE");
        assert_ne!(binance, bybit);
        assert_ne!(binance, moex);
    }
}
