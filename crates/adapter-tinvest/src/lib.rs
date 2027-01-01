//! Sandbox client for T-Invest.
//!
//! The channel trusts the Russian Trusted Root CA only for this endpoint.
//! A sandbox token is never paired with the production host. A production
//! token is refused for the whole MVP.

use tonic::metadata::MetadataValue;
use tonic::service::Interceptor;
use tonic::transport::{Certificate, Channel, ClientTlsConfig};
use tonic::{Request, Status};

pub const APP_NAME: &str = "deskterminal.TradingDesk";
pub const SANDBOX_ENDPOINT: &str = "https://sandbox-invest-public-api.tbank.ru:443";
pub const PRODUCTION_ENDPOINT: &str = "https://invest-public-api.tbank.ru:443";

const RUSSIAN_TRUSTED_ROOT_CA: &[u8] = include_bytes!("../russian_trusted_root_ca.pem");

pub mod api {
    tonic::include_proto!("tinkoff.public.invest.api.contract.v1");
}

mod adapter;
mod bbo;
mod blotter;
mod errors;
mod history;
mod instruments;
mod market;
mod operations;
mod orders;
mod portfolio;
mod route;
mod session;
mod stream;

pub use adapter::{operations_to_trades, tinvest_capabilities, TInvestAdapter};
pub use blotter::{new_session_blotter, SessionBlotter, SessionBlotterHandle};
pub use errors::{classify_adapter_error, map_tonic_status};
pub use history::{load_candles, load_share, CandleBar, ShareFacts};
pub use instruments::{
    class_code_for_venue, filter_instruments, load_instrument_card, map_full_instrument,
    map_instrument_kind, map_instrument_short, map_trading_status, parse_instrument_kind,
    search_instruments, validate_isin_filter, InstrumentSearchFilter,
};
pub use market::{
    load_orderbook, load_quote_bbo, map_bbo_quote, map_orderbook_snapshot, map_stream_orderbook,
    map_stream_trade, BboQuote, OrderBookLevel, OrderBookSnapshot, TapePrint, MAX_ORDERBOOK_DEPTH,
};
pub use operations::{
    kind_for_operation_type, load_sandbox_operations, map_operation_item, INCREMENTAL_OVERLAP_SECS,
};
pub use orders::{
    cancel_sandbox_order, cancel_sandbox_order_on_account, list_sandbox_orders, map_order_state,
    order_direction, place_sandbox_limit, place_sandbox_limit_on_account,
    replace_sandbox_order_on_account, PlacedOrder, SandboxOrder,
};
pub use portfolio::{
    list_sandbox_accounts, load_sandbox_portfolio, map_account, map_balances, map_portfolio,
    map_position, CashBalance, PortfolioPositionView, PortfolioSnapshot,
};
pub use route::{classify_request, percent_decode, FeedRoute};
pub use session::{sandbox_live_opt_in, with_sandbox_token};

pub use stream::{
    run_quote_stream, snapshot, BoardHandle, LiveQuote, MarketStreamEvent, QuoteBoard,
    STREAM_ORDERBOOK_DEPTH, WATCH,
};

pub use session::{
    load_sandbox_token, sandbox_snapshot, FoundInstrument, LastTrade, SandboxSnapshot,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Sandbox,
    Production,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndpointError {
    /// Sandbox token on the production host.
    SandboxTokenOnProduction,
    /// MVP does not open a channel with a production token.
    ProductionTokenDisabled,
}

/// Choose the gRPC URL before any socket is opened.
pub fn grpc_endpoint(token: TokenKind) -> Result<&'static str, EndpointError> {
    authorize_endpoint(token, SANDBOX_ENDPOINT)?;
    Ok(SANDBOX_ENDPOINT)
}

/// Refuse a sandbox token on the production host, and any production token.
pub fn authorize_endpoint(token: TokenKind, endpoint: &str) -> Result<(), EndpointError> {
    match token {
        TokenKind::Production => Err(EndpointError::ProductionTokenDisabled),
        TokenKind::Sandbox if endpoint == PRODUCTION_ENDPOINT => {
            Err(EndpointError::SandboxTokenOnProduction)
        }
        TokenKind::Sandbox => Ok(()),
    }
}

pub fn sandbox_tls() -> ClientTlsConfig {
    let ca = Certificate::from_pem(RUSSIAN_TRUSTED_ROOT_CA);
    ClientTlsConfig::new()
        .ca_certificate(ca)
        .domain_name("sandbox-invest-public-api.tbank.ru")
}

/// Headers on every RPC. An empty token still sends `x-app-name`.
#[derive(Clone)]
pub struct InvestHeaders {
    token: String,
}

impl InvestHeaders {
    pub fn sandbox(token: impl Into<String>) -> Self {
        Self {
            token: token.into(),
        }
    }
}

impl Interceptor for InvestHeaders {
    fn call(&mut self, mut request: Request<()>) -> Result<Request<()>, Status> {
        if !self.token.is_empty() {
            let value = format!("Bearer {}", self.token)
                .parse()
                .map_err(|_| Status::internal("authorization header rejected"))?;
            request.metadata_mut().insert("authorization", value);
        }
        let app: MetadataValue<_> = APP_NAME
            .parse()
            .map_err(|_| Status::internal("x-app-name rejected"))?;
        request.metadata_mut().insert("x-app-name", app);
        Ok(request)
    }
}

pub async fn sandbox_channel() -> Result<Channel, tonic::transport::Error> {
    Channel::from_static(SANDBOX_ENDPOINT)
        .tls_config(sandbox_tls())?
        .connect()
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tonic::Code;

    #[test]
    fn sandbox_token_uses_the_sandbox_host() {
        assert_eq!(grpc_endpoint(TokenKind::Sandbox).unwrap(), SANDBOX_ENDPOINT);
    }

    #[test]
    fn production_token_does_not_open_a_channel() {
        assert_eq!(
            grpc_endpoint(TokenKind::Production),
            Err(EndpointError::ProductionTokenDisabled)
        );
    }

    #[test]
    fn sandbox_token_is_refused_on_the_production_host() {
        assert_eq!(
            authorize_endpoint(TokenKind::Sandbox, PRODUCTION_ENDPOINT),
            Err(EndpointError::SandboxTokenOnProduction)
        );
    }

    #[tokio::test]
    async fn sandbox_host_answers_grpc_without_a_token() {
        let channel = sandbox_channel().await.expect("tls handshake");
        let mut client = api::sandbox_service_client::SandboxServiceClient::with_interceptor(
            channel,
            InvestHeaders::sandbox(""),
        );
        let err = client
            .get_sandbox_accounts(Request::new(api::GetAccountsRequest::default()))
            .await
            .expect_err("missing token");
        assert!(
            matches!(
                err.code(),
                Code::Unauthenticated | Code::InvalidArgument | Code::PermissionDenied
            ),
            "unexpected status {}",
            err
        );
    }
}
