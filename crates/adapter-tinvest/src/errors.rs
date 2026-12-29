//! Mapping broker/transport/token errors into the unified `ApiError` envelope (§5.4 & §6).

use desk_core::{ApiError, ErrorCode};
use tonic::{Code, Status};

/// Convert a gRPC `tonic::Status` into a safe, user-facing `ApiError`.
/// Never includes tokens or raw stack traces.
pub fn map_tonic_status(status: &Status, op: &str) -> ApiError {
    match status.code() {
        Code::Unauthenticated => ApiError::new(
            ErrorCode::Unauthenticated,
            "Токен песочницы не задан или отклонён брокером. Проверьте TINVEST_SANDBOX_TOKEN в локальном .env.",
        )
        .with_detail("operation", op),
        Code::PermissionDenied => ApiError::new(
            ErrorCode::PermissionDenied,
            "Недостаточно прав токена для выполнения операции в песочнице.",
        )
        .with_detail("operation", op),
        Code::NotFound => ApiError::new(
            ErrorCode::NotFound,
            "Запрошенный ресурс не найден у брокера.",
        )
        .with_detail("operation", op),
        Code::InvalidArgument => ApiError::new(
            ErrorCode::InvalidArgument,
            "Некорректные параметры запроса.",
        )
        .with_detail("operation", op),
        Code::DeadlineExceeded => ApiError::new(
            ErrorCode::Timeout,
            "Брокер не ответил вовремя. Повторите запрос.",
        )
        .with_detail("operation", op),
        Code::Unavailable | Code::ResourceExhausted => ApiError::new(
            ErrorCode::Unavailable,
            "Сервис песочницы временно недоступен. Повторите запрос позже.",
        )
        .with_detail("operation", op),
        Code::FailedPrecondition => ApiError::new(
            ErrorCode::Rejected,
            "Брокер отклонил операцию из-за текущего состояния инструмента или счёта.",
        )
        .with_detail("operation", op),
        _ => ApiError::new(
            ErrorCode::Internal,
            "Внутренняя ошибка адаптера при обращении к песочнице.",
        )
        .with_detail("operation", op),
    }
}

/// Classify legacy `String` adapter errors into structured `ApiError`.
pub fn classify_adapter_error(err: &str, op: &str) -> ApiError {
    let lower = err.to_ascii_lowercase();
    if err == "InvalidArgument" || lower.contains("invalidargument") {
        return ApiError::new(
            ErrorCode::InvalidArgument,
            "Некорректные параметры запроса.",
        )
        .with_detail("operation", op);
    }
    if err == "LiveDisabled" {
        return ApiError::new(
            ErrorCode::LiveDisabled,
            "Live песочницы выключен. Запустите quote_feed с TINVEST_SANDBOX_LIVE=1.",
        )
        .with_detail("operation", op);
    }
    if err == "ProductionDisabled" {
        return ApiError::new(
            ErrorCode::PermissionDenied,
            "Боевой контур закрыт в MVP. Разрешена только песочница.",
        )
        .with_detail("operation", op);
    }
    // tonic renders `Code::Unauthenticated` as "... valid authentication credentials".
    if lower.contains("tinvest_sandbox_token")
        || lower.contains("unauthenticated")
        || lower.contains("authentication credentials")
    {
        return ApiError::new(
            ErrorCode::Unauthenticated,
            "Токен песочницы не задан или отклонён. Укажите TINVEST_SANDBOX_TOKEN в локальном .env.",
        )
        .with_detail("operation", op);
    }
    if lower.contains("notfound") || lower.contains("not found") || lower.contains("missing") {
        return ApiError::new(
            ErrorCode::NotFound,
            "Запрошенный инструмент, счёт или заявка не найдены.",
        )
        .with_detail("operation", op);
    }
    if lower.contains("deadline") || lower.contains("timeout") {
        return ApiError::new(
            ErrorCode::Timeout,
            "Истекло время ожидания ответа песочницы.",
        )
        .with_detail("operation", op);
    }
    if lower.contains("permission") {
        return ApiError::new(
            ErrorCode::PermissionDenied,
            "Недостаточно прав для выполнения операции.",
        )
        .with_detail("operation", op);
    }
    ApiError::new(
        ErrorCode::Unavailable,
        "Песочница брокера временно недоступна. Проверьте подключение и локальный quote_feed.",
    )
    .with_detail("operation", op)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tonic_unauthenticated_maps_to_non_retryable_unauthenticated() {
        let status = Status::unauthenticated("missing bearer");
        let err = map_tonic_status(&status, "get_instrument");
        assert!(err.is_error);
        assert_eq!(err.code, ErrorCode::Unauthenticated);
        assert!(!err.retryable);
        assert_eq!(err.http_status(), 401);
    }

    #[test]
    fn tonic_timeout_and_unavailable_are_retryable() {
        let timeout = map_tonic_status(&Status::deadline_exceeded("slow"), "candles");
        assert_eq!(timeout.code, ErrorCode::Timeout);
        assert!(timeout.retryable);

        let unavail = map_tonic_status(&Status::unavailable("down"), "orders");
        assert_eq!(unavail.code, ErrorCode::Unavailable);
        assert!(unavail.retryable);
    }

    #[test]
    fn classify_adapter_error_recognizes_token_and_live_gate() {
        let tok = classify_adapter_error("TINVEST_SANDBOX_TOKEN is empty.", "accounts");
        assert_eq!(tok.code, ErrorCode::Unauthenticated);
        assert!(!tok.retryable);

        let rejected = format!("broker {}: 40003", Code::Unauthenticated);
        let rejected = classify_adapter_error(&rejected, "accounts");
        assert_eq!(rejected.code, ErrorCode::Unauthenticated);
        assert!(!rejected.retryable);

        let live = classify_adapter_error("LiveDisabled", "cancel");
        assert_eq!(live.code, ErrorCode::LiveDisabled);
        assert!(!live.retryable);
    }
}
