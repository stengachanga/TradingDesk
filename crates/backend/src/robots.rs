//! Robot sidecar bridge (P4-1, P4-2). Calls stay inside the engine: preview, place, cancel.
//! Preview and place outside `allowedTickers` or above `maxQtyLots` are `Rejected`.
//! `maxLoss` is stored for the config widget; the kill path is P4-3.
//! Live place or cancel still needs `robotEnabled` and the account live opt-in.
//! Broker tokens are never copied into the sidecar.

use std::sync::{Arc, Weak};

use desk_core::{ApiError, ErrorCode};
use desk_robots::{EngineBridge, EngineFuture, RobotSession};
use serde_json::{json, Value};

use crate::{parse_account_key_value, DeskBackend};

pub struct BackendBridge {
    backend: Weak<DeskBackend>,
}

impl BackendBridge {
    pub fn new(backend: Weak<DeskBackend>) -> Self {
        Self { backend }
    }
}

impl EngineBridge for BackendBridge {
    fn call(&self, session: RobotSession, method: String, params: Value) -> EngineFuture {
        let backend = self.backend.clone();
        Box::pin(async move {
            let Some(backend) = backend.upgrade() else {
                return Err(ApiError::new(
                    ErrorCode::Unavailable,
                    "Движок роботов остановлен.",
                ));
            };
            backend.robot_engine_call(&session, &method, params).await
        })
    }
}

fn dry_run_flag(params: &Value) -> bool {
    params
        .get("dryRun")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

fn bind_account(session: &RobotSession, params: &Value) -> Result<Value, ApiError> {
    let mut body = params.clone();
    if !body.is_object() {
        body = json!({});
    }
    if let Some(requested) = parse_account_key_value(body.get("accountKey"))? {
        if requested.to_canonical_string() != session.account_key {
            return Err(ApiError::new(
                ErrorCode::AccountMismatch,
                "Робот может торговать только на счёте, к которому он привязан.",
            )
            .with_detail("accountKey", &session.account_key));
        }
    }
    body["accountKey"] = json!(session.account_key);
    // A robot never supplies a broker token.
    if let Some(map) = body.as_object_mut() {
        map.remove("token");
        map.remove("secret");
    }
    Ok(body)
}

fn require_robot_live(session: &RobotSession, dry_run: bool) -> Result<(), ApiError> {
    if dry_run {
        return Ok(());
    }
    if !session.robot_enabled {
        return Err(ApiError::new(
            ErrorCode::DryRunRequired,
            "Робот не выставляет и не снимает заявки, пока выключен robotEnabled.",
        )
        .with_detail("robotEnabled", "false")
        .with_detail("dryRun", "false")
        .with_detail("accountKey", &session.account_key));
    }
    Ok(())
}

impl DeskBackend {
    pub fn bind_robot_engine(self: &Arc<Self>) {
        self.robots
            .bind_engine(Arc::new(BackendBridge::new(Arc::downgrade(self))));
    }

    pub fn robots_json(&self) -> Value {
        self.robots.list_json()
    }

    pub async fn start_robot(&self, body: &str) -> Result<Value, ApiError> {
        let value = parse_robot_body(body)?;
        let robot_id = value
            .get("robotId")
            .and_then(Value::as_str)
            .unwrap_or(desk_robots::BUILTIN_ROBOT_ID)
            .trim();
        let key = parse_account_key_value(value.get("accountKey"))?.ok_or_else(|| {
            ApiError::new(
                ErrorCode::InvalidArgument,
                "Для запуска робота обязателен accountKey.",
            )
            .with_detail("field", "accountKey")
        })?;
        self.manager.route_read(Some(&key))?;
        self.robots
            .start(robot_id, &key.to_canonical_string())
            .await
    }

    pub fn configure_robot(&self, body: &str) -> Result<Value, ApiError> {
        let value = parse_robot_body(body)?;
        let robot_id = value
            .get("robotId")
            .and_then(Value::as_str)
            .unwrap_or(desk_robots::BUILTIN_ROBOT_ID)
            .trim();
        self.robots.set_config(robot_id, &value)
    }

    pub async fn stop_robot(&self, body: &str) -> Result<Value, ApiError> {
        let value = parse_robot_body(body)?;
        let robot_id = value
            .get("robotId")
            .and_then(Value::as_str)
            .unwrap_or(desk_robots::BUILTIN_ROBOT_ID)
            .trim();
        self.robots.stop(robot_id).await
    }

    pub async fn robot_engine_call(
        &self,
        session: &RobotSession,
        method: &str,
        params: Value,
    ) -> Result<Value, ApiError> {
        match method {
            "get_status" => {
                let key = desk_core::AccountKey::parse(&session.account_key)?;
                let limits = self.robots.limits(&session.robot_id)?;
                Ok(json!({
                    "product": "Desk Terminal",
                    "accountKey": session.account_key,
                    "robotEnabled": limits.robot_enabled,
                    "liveTrading": self.manager.live_allowed(&key),
                    "allowedTickers": limits.allowed_tickers.iter().map(|item| json!({
                        "ticker": item.ticker,
                        "venue": item.venue,
                    })).collect::<Vec<_>>(),
                    "maxQtyLots": limits.max_qty_lots,
                }))
            }
            "preview" => {
                let body = bind_account(session, &params)?;
                self.check_robot_order(session, &body)?;
                self.preview(&body).await
            }
            "place" => {
                let dry_run = dry_run_flag(&params);
                let limits = self.robots.limits(&session.robot_id)?;
                let mut live_session = session.clone();
                live_session.robot_enabled = limits.robot_enabled;
                require_robot_live(&live_session, dry_run)?;
                let body = bind_account(session, &params)?;
                self.check_robot_order(session, &body)?;
                if dry_run {
                    let mut preview = self.preview(&body).await?;
                    if let Some(map) = preview.as_object_mut() {
                        map.insert("dryRun".into(), json!(true));
                    }
                    return Ok(preview);
                }
                self.place(&body).await
            }
            "cancel" => {
                let dry_run = dry_run_flag(&params);
                let limits = self.robots.limits(&session.robot_id)?;
                let mut live_session = session.clone();
                live_session.robot_enabled = limits.robot_enabled;
                require_robot_live(&live_session, dry_run)?;
                let body = bind_account(session, &params)?;
                let order_id = body
                    .get("orderId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if order_id.is_empty() {
                    return Err(
                        ApiError::new(ErrorCode::InvalidArgument, "Не указан orderId.")
                            .with_detail("field", "orderId"),
                    );
                }
                if dry_run {
                    return Ok(json!({
                        "ok": true,
                        "dryRun": true,
                        "orderId": order_id,
                        "accountKey": session.account_key,
                        "message": "Dry-run: заявка не отменена.",
                    }));
                }
                let noop = |_: &str| {};
                let lookup = |_: &str| None;
                self.cancel(&body, &noop, &lookup).await
            }
            _ => Err(ApiError::new(
                ErrorCode::InvalidArgument,
                "Робот может вызывать только методы engine.",
            )
            .with_detail("method", method)),
        }
    }

    fn check_robot_order(&self, session: &RobotSession, body: &Value) -> Result<(), ApiError> {
        let limits = self.robots.limits(&session.robot_id)?;
        let ticker = body
            .get("ticker")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_uppercase();
        let venue =
            desk_robots::normalize_venue(body.get("venue").and_then(Value::as_str).unwrap_or(""));
        if venue.is_empty() {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                "Для заявки робота обязателен venue.",
            )
            .with_detail("field", "venue")
            .with_detail("robotId", &session.robot_id));
        }
        let allowed = limits
            .allowed_tickers
            .iter()
            .any(|item| item.ticker == ticker && item.venue == venue);
        if !allowed {
            return Err(ApiError::new(
                ErrorCode::Rejected,
                "Заявка робота вне белого списка allowedTickers.",
            )
            .with_detail("ticker", &ticker)
            .with_detail("venue", &venue)
            .with_detail("robotId", &session.robot_id));
        }
        let qty = crate::parse_qty(body.get("qtyLots"))?;
        if qty == 0 {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                "qtyLots должен быть больше нуля.",
            )
            .with_detail("field", "qtyLots"));
        }
        if qty > limits.max_qty_lots {
            return Err(ApiError::new(
                ErrorCode::Rejected,
                "Размер заявки робота больше maxQtyLots.",
            )
            .with_detail("qtyLots", qty.to_string())
            .with_detail("maxQtyLots", limits.max_qty_lots.to_string())
            .with_detail("robotId", &session.robot_id));
        }
        Ok(())
    }
}

fn parse_robot_body(body: &str) -> Result<Value, ApiError> {
    if body.trim().is_empty() {
        return Ok(json!({}));
    }
    let value: Value = serde_json::from_str(body).map_err(|_| {
        ApiError::new(
            ErrorCode::InvalidArgument,
            "Некорректное тело запроса: ожидается JSON-объект.",
        )
    })?;
    if !value.is_object() {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "Некорректное тело запроса: ожидается JSON-объект.",
        ));
    }
    Ok(value)
}
