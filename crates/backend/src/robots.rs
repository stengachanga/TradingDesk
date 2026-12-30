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

fn call_detail(method: &str, params: &Value) -> Value {
    let mut detail = json!({ "method": method });
    if let Some(ticker) = params.get("ticker").and_then(Value::as_str) {
        detail["ticker"] = json!(ticker);
    }
    if let Some(qty) = params.get("qtyLots") {
        detail["qtyLots"] = qty.clone();
    }
    if method == "place" || method == "cancel" {
        detail["dryRun"] = json!(dry_run_flag(params));
    }
    detail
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
        match self
            .robots
            .start(robot_id, &key.to_canonical_string())
            .await
        {
            Ok(view) => {
                self.robots.log_detail(
                    robot_id,
                    "start",
                    "Робот запущен.",
                    json!({ "method": "start" }),
                );
                Ok(view)
            }
            Err(err) => {
                let reason = if err.message.contains("уже запущен") {
                    "alreadyRunning"
                } else {
                    ""
                };
                let mut detail = json!({
                    "method": "start",
                    "code": err.code.as_str(),
                });
                if !reason.is_empty() {
                    detail["reason"] = json!(reason);
                }
                self.robots
                    .log_detail(robot_id, "reject", "Запуск робота отклонён.", detail);
                Err(err)
            }
        }
    }

    pub fn robot_log_json(&self) -> Value {
        self.robots.log_json()
    }

    pub async fn robots_snapshot(&self) -> Value {
        for robot_id in self.robots.robot_ids() {
            let _ = self.enforce_max_loss(&robot_id).await;
        }
        self.robots.list_json()
    }

    pub async fn kill_robots(&self) -> Result<Value, ApiError> {
        let mut items = Vec::new();
        for robot_id in self.robots.robot_ids() {
            items.push(self.halt_robot(&robot_id, "kill").await?);
        }
        Ok(json!({ "items": items }))
    }

    async fn enforce_max_loss(&self, robot_id: &str) -> Result<(), ApiError> {
        let limits = self.robots.limits(robot_id)?;
        let Some(max_loss) = limits.max_loss.as_deref() else {
            return Ok(());
        };
        let Some(account_key) = self.robots.account_key(robot_id) else {
            return Ok(());
        };
        let key = desk_core::AccountKey::parse(&account_key)?;
        let portfolio = match self.portfolio(Some(&key), None).await {
            Ok(value) => value,
            Err(_) => {
                self.robots.set_loss_check(robot_id, "unavailable");
                return Ok(());
            }
        };
        let Some(expected) = account_expected_yield(&portfolio) else {
            self.robots.set_loss_check(robot_id, "unavailable");
            return Ok(());
        };
        self.robots.set_loss_check(robot_id, "ok");
        if loss_reached(&expected, max_loss) {
            self.halt_robot(robot_id, "maxLoss").await?;
        }
        Ok(())
    }

    async fn halt_robot(&self, robot_id: &str, reason: &str) -> Result<Value, ApiError> {
        let (_, stopped) = self.robots.stop_changed(robot_id).await?;
        self.robots.disable(robot_id);
        if stopped {
            self.robots.log_detail(
                robot_id,
                "stop",
                "Робот остановлен.",
                json!({ "method": "stop", "reason": reason }),
            );
        }
        let account_key = self.robots.account_key(robot_id);
        let live = account_key
            .as_deref()
            .and_then(|raw| desk_core::AccountKey::parse(raw).ok())
            .map(|key| self.manager.live_allowed(&key))
            .unwrap_or(false);
        let mut cancelled = Vec::new();
        let mut skipped = Vec::new();
        for order_id in self.robots.pending_orders(robot_id) {
            if !live {
                skipped.push(order_id);
                continue;
            }
            let body = json!({
                "orderId": order_id,
                "accountKey": account_key,
                "dryRun": false,
            });
            let noop = |_: &str| {};
            let lookup = |_: &str| None;
            match self.cancel(&body, &noop, &lookup).await {
                Ok(_) => {
                    self.robots.forget_order(robot_id, &order_id);
                    cancelled.push(order_id);
                }
                Err(_) => skipped.push(order_id),
            }
        }
        let mut view = self
            .robots
            .list_json()
            .get("items")
            .and_then(Value::as_array)
            .and_then(|items| {
                items
                    .iter()
                    .find(|item| item.get("id").and_then(Value::as_str) == Some(robot_id))
                    .cloned()
            })
            .unwrap_or(Value::Null);
        if let Some(map) = view.as_object_mut() {
            map.insert("reason".into(), json!(reason));
            map.insert("cancelled".into(), json!(cancelled));
            map.insert("cancelDryRun".into(), json!(skipped));
            map.insert("dryRun".into(), json!(!live));
        }
        Ok(view)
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
            .trim()
            .to_string();
        let (stopped, changed) = self.robots.stop_changed(&robot_id).await?;
        if changed {
            self.robots.log_detail(
                &robot_id,
                "stop",
                "Робот остановлен.",
                json!({ "method": "stop", "reason": "manual" }),
            );
        }
        Ok(stopped)
    }

    pub async fn robot_engine_call(
        &self,
        session: &RobotSession,
        method: &str,
        params: Value,
    ) -> Result<Value, ApiError> {
        self.enforce_max_loss(&session.robot_id).await?;
        let detail = call_detail(method, &params);
        let result = self.robot_engine_call_inner(session, method, params).await;
        match (&result, method) {
            (Ok(_), "preview") => {
                self.robots.log_detail(
                    &session.robot_id,
                    "preview",
                    "Проверка заявки робота.",
                    detail,
                );
            }
            (Ok(value), "place") => {
                let mut row = detail;
                if let Some(dry) = value.get("dryRun").and_then(Value::as_bool) {
                    row["dryRun"] = json!(dry);
                }
                self.robots.log_detail(
                    &session.robot_id,
                    "place",
                    "Заявка робота обработана.",
                    row,
                );
            }
            (Ok(value), "cancel") => {
                let mut row = detail;
                if let Some(dry) = value.get("dryRun").and_then(Value::as_bool) {
                    row["dryRun"] = json!(dry);
                }
                self.robots
                    .log_detail(&session.robot_id, "cancel", "Снятие заявки робота.", row);
            }
            (Err(err), "preview" | "place" | "cancel") => {
                let mut row = detail;
                row["code"] = json!(err.code.as_str());
                self.robots
                    .log_detail(&session.robot_id, "reject", "Вызов робота отклонён.", row);
            }
            _ => {}
        }
        result
    }

    async fn robot_engine_call_inner(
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
                let placed = self.place(&body).await?;
                if let Some(order_id) = placed.get("orderId").and_then(Value::as_str) {
                    self.robots.remember_order(&session.robot_id, order_id);
                }
                self.enforce_max_loss(&session.robot_id).await?;
                Ok(placed)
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
                let cancelled = self.cancel(&body, &noop, &lookup).await?;
                self.robots.forget_order(&session.robot_id, &order_id);
                Ok(cancelled)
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

fn account_expected_yield(portfolio: &Value) -> Option<String> {
    let positions = portfolio.get("positions")?.as_array()?;
    let mut sum = rust_decimal::Decimal::ZERO;
    let mut seen = false;
    for position in positions {
        let Some(raw) = position.get("expectedYield").and_then(Value::as_str) else {
            continue;
        };
        let Ok(value) = raw.parse::<rust_decimal::Decimal>() else {
            continue;
        };
        sum += value;
        seen = true;
    }
    seen.then(|| sum.normalize().to_string())
}

fn loss_reached(expected_yield: &str, max_loss: &str) -> bool {
    let Ok(expected) = expected_yield.parse::<rust_decimal::Decimal>() else {
        return false;
    };
    let Ok(limit) = max_loss.parse::<rust_decimal::Decimal>() else {
        return false;
    };
    expected < rust_decimal::Decimal::ZERO && -expected >= limit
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
