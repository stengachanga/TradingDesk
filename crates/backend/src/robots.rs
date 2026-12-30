//! Robot sidecar bridge (P4-1). Calls stay inside the engine: preview, place, cancel.
//! `robotEnabled` stays false until P4-2, so a live place or cancel from the robot
//! is `DryRunRequired`. Broker tokens are never copied into the sidecar.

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
                Ok(json!({
                    "product": "Desk Terminal",
                    "accountKey": session.account_key,
                    "robotEnabled": session.robot_enabled,
                    "liveTrading": self.manager.live_allowed(&key),
                }))
            }
            "preview" => {
                let body = bind_account(session, &params)?;
                self.preview(&body).await
            }
            "place" => {
                let dry_run = dry_run_flag(&params);
                require_robot_live(session, dry_run)?;
                let body = bind_account(session, &params)?;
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
                require_robot_live(session, dry_run)?;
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
