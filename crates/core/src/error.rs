//! Structured error envelope shared across HTTP feed, UI, and MCP (§5.4 & §6).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Machine-readable error codes (§6 of docs/spec-ru.md).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ErrorCode {
    NotFound,
    InvalidArgument,
    InvalidFilter,
    Timeout,
    Unavailable,
    AdapterUnavailable,
    Unauthenticated,
    PermissionDenied,
    LiveDisabled,
    DryRunRequired,
    Rejected,
    InsufficientFunds,
    LotSize,
    PriceStep,
    DuplicateClientOrderId,
    AlreadyFilled,
    AccountMismatch,
    Unsupported,
    Internal,
}

impl ErrorCode {
    /// Whether the same request can be retried without changing arguments (§6).
    pub const fn is_retryable(self) -> bool {
        matches!(self, Self::Timeout | Self::Unavailable | Self::Internal)
    }

    /// Default HTTP status code for local feed responses.
    pub const fn http_status(self) -> u16 {
        match self {
            Self::NotFound => 404,
            Self::InvalidArgument
            | Self::InvalidFilter
            | Self::LotSize
            | Self::PriceStep
            | Self::AccountMismatch => 400,
            Self::Unauthenticated => 401,
            Self::PermissionDenied | Self::LiveDisabled | Self::DryRunRequired => 403,
            Self::Rejected
            | Self::InsufficientFunds
            | Self::DuplicateClientOrderId
            | Self::AlreadyFilled => 409,
            Self::Timeout => 504,
            Self::Unavailable | Self::AdapterUnavailable => 503,
            Self::Unsupported => 501,
            Self::Internal => 500,
        }
    }

    /// Canonical code name matching the serialized JSON string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotFound => "NotFound",
            Self::InvalidArgument => "InvalidArgument",
            Self::InvalidFilter => "InvalidFilter",
            Self::Timeout => "Timeout",
            Self::Unavailable => "Unavailable",
            Self::AdapterUnavailable => "AdapterUnavailable",
            Self::Unauthenticated => "Unauthenticated",
            Self::PermissionDenied => "PermissionDenied",
            Self::LiveDisabled => "LiveDisabled",
            Self::DryRunRequired => "DryRunRequired",
            Self::Rejected => "Rejected",
            Self::InsufficientFunds => "InsufficientFunds",
            Self::LotSize => "LotSize",
            Self::PriceStep => "PriceStep",
            Self::DuplicateClientOrderId => "DuplicateClientOrderId",
            Self::AlreadyFilled => "AlreadyFilled",
            Self::AccountMismatch => "AccountMismatch",
            Self::Unsupported => "Unsupported",
            Self::Internal => "Internal",
        }
    }
}

/// Unified error envelope (§5.4): always carries `isError: true`, `code`,
/// human-readable `message` without secrets/stack traces, and `retryable`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiError {
    pub is_error: bool,
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<BTreeMap<String, String>>,
    pub retryable: bool,
}

impl ApiError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            is_error: true,
            code,
            message: message.into(),
            details: None,
            retryable: code.is_retryable(),
        }
    }

    pub fn with_detail(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.details
            .get_or_insert_with(BTreeMap::new)
            .insert(key.into(), value.into());
        self
    }

    pub const fn http_status(&self) -> u16 {
        self.code.http_status()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retryable_flags_match_spec_section_6() {
        assert!(ErrorCode::Timeout.is_retryable());
        assert!(ErrorCode::Unavailable.is_retryable());
        assert!(ErrorCode::Internal.is_retryable());

        for non_retryable in [
            ErrorCode::NotFound,
            ErrorCode::InvalidArgument,
            ErrorCode::InvalidFilter,
            ErrorCode::AdapterUnavailable,
            ErrorCode::Unauthenticated,
            ErrorCode::PermissionDenied,
            ErrorCode::LiveDisabled,
            ErrorCode::DryRunRequired,
            ErrorCode::Rejected,
            ErrorCode::InsufficientFunds,
            ErrorCode::LotSize,
            ErrorCode::PriceStep,
            ErrorCode::DuplicateClientOrderId,
            ErrorCode::AlreadyFilled,
            ErrorCode::AccountMismatch,
            ErrorCode::Unsupported,
        ] {
            assert!(!non_retryable.is_retryable(), "{non_retryable:?}");
        }
    }

    #[test]
    fn api_error_serializes_as_camel_case_envelope_with_pascal_code() {
        let err = ApiError::new(ErrorCode::NotFound, "Инструмент не найден")
            .with_detail("ticker", "UNKNOWN")
            .with_detail("venue", "MOEX");
        let json = serde_json::to_string(&err).unwrap();
        assert!(json.contains("\"isError\":true"));
        assert!(json.contains("\"code\":\"NotFound\""));
        assert!(json.contains("\"retryable\":false"));
        assert!(json.contains("\"ticker\":\"UNKNOWN\""));
        assert_eq!(err.http_status(), 404);
    }

    #[test]
    fn api_error_omits_details_when_absent() {
        let err = ApiError::new(ErrorCode::Unauthenticated, "Нет токена");
        let json = serde_json::to_string(&err).unwrap();
        assert!(!json.contains("details"));
        assert_eq!(err.http_status(), 401);
    }
}
