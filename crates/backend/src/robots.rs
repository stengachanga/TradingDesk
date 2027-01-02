//! Robot sidecar bridge (P4-1, P4-2). Calls stay inside the engine: preview, place, cancel.
//! Preview and place outside `allowedTickers` or above `maxQtyLots` are `Rejected`.
//! `maxLoss` stops the robot when the account loss reaches the configured limit.
//! Live place or cancel still needs `robotEnabled` and the account live opt-in.
//! Broker tokens are never copied into the sidecar.

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use desk_core::{ApiError, BrokerId, BrokerOperation, ErrorCode, OperationsProvider};
use desk_robots::{EngineBridge, EngineFuture, RobotSession};
use rust_decimal::Decimal;
use serde_json::{json, Value};

use crate::{parse_account_key_value, DeskBackend};

const COST_RETRY: Duration = Duration::from_secs(30);

pub(crate) struct CostCache {
    fingerprint: String,
    averages: HashMap<String, Decimal>,
    fetched_at: Instant,
    complete: bool,
}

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
        let expected = match self.resolved_yield(&key, &portfolio).await {
            Some(value) => value,
            None => {
                if let Some(known) = known_loss(&portfolio) {
                    if loss_reached(&known, max_loss) {
                        self.robots.set_loss_check(robot_id, "ok");
                        self.halt_robot(robot_id, "maxLoss").await?;
                        return Ok(());
                    }
                }
                self.robots.set_loss_check(robot_id, "unavailable");
                return Ok(());
            }
        };
        self.robots.set_loss_check(robot_id, "ok");
        if loss_reached(&expected, max_loss) {
            self.halt_robot(robot_id, "maxLoss").await?;
        }
        Ok(())
    }

    async fn resolved_yield(
        &self,
        key: &desk_core::AccountKey,
        portfolio: &Value,
    ) -> Option<String> {
        match account_yield(portfolio, None) {
            AccountYield::Ready(value) => Some(value),
            AccountYield::NeedCosts => self.yield_from_operations(key, portfolio).await,
            AccountYield::Unavailable => None,
        }
    }

    async fn yield_from_operations(
        &self,
        key: &desk_core::AccountKey,
        portfolio: &Value,
    ) -> Option<String> {
        let fingerprint = cost_fingerprint(portfolio);
        let cache_key = key.to_canonical_string();
        if let Some(cached) = self.cached_averages(&cache_key, &fingerprint) {
            return match account_yield(portfolio, Some(&cached)) {
                AccountYield::Ready(value) => Some(value),
                _ => None,
            };
        }
        let operations = self.load_account_operations(key).await.ok()?;
        let averages = average_costs(&operations);
        let yielded = account_yield(portfolio, Some(&averages));
        let complete = matches!(yielded, AccountYield::Ready(_));
        self.store_averages(&cache_key, fingerprint, averages, complete);
        match yielded {
            AccountYield::Ready(value) => Some(value),
            _ => None,
        }
    }

    async fn load_account_operations(
        &self,
        key: &desk_core::AccountKey,
    ) -> Result<Vec<BrokerOperation>, ApiError> {
        if key.broker_id() == BrokerId::TInvest {
            let token = self.token_for(key.connection_id().as_str())?;
            return desk_adapter_tinvest::with_sandbox_token(
                token,
                desk_adapter_tinvest::load_sandbox_operations(key, None),
            )
            .await;
        }
        if key.broker_id() == BrokerId::Alor {
            return self
                .alor_adapter(key.connection_id().as_str())?
                .list_operations(key)
                .await;
        }
        if key.broker_id() == BrokerId::Transaq {
            return self
                .transaq_adapter(key.connection_id().as_str())?
                .list_operations(key)
                .await;
        }
        if key.broker_id() == BrokerId::Ccxt {
            return self
                .ccxt_adapter(key.connection_id().as_str())?
                .list_operations(key)
                .await;
        }
        if key.broker_id() == BrokerId::Quik {
            return self
                .quik_adapter(key.connection_id().as_str())?
                .list_operations(key)
                .await;
        }
        self.finam_adapter(key.connection_id().as_str())?
            .list_operations(key)
            .await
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

enum AccountYield {
    Ready(String),
    NeedCosts,
    Unavailable,
}

enum PositionYield {
    Skip,
    Known(Decimal),
    NeedCost,
}

fn account_yield(portfolio: &Value, averages: Option<&HashMap<String, Decimal>>) -> AccountYield {
    let Some((sum, need_costs)) = known_yield(portfolio, averages) else {
        return AccountYield::Unavailable;
    };
    if need_costs {
        AccountYield::NeedCosts
    } else {
        AccountYield::Ready(sum.normalize().to_string())
    }
}

fn known_loss(portfolio: &Value) -> Option<String> {
    let (sum, _) = known_yield(portfolio, None)?;
    Some(sum.normalize().to_string())
}

fn known_yield(
    portfolio: &Value,
    averages: Option<&HashMap<String, Decimal>>,
) -> Option<(Decimal, bool)> {
    let positions = portfolio.get("positions")?.as_array()?;
    let account_currency = account_currency(portfolio);
    let mut sum = Decimal::ZERO;
    let mut need_costs = false;
    for position in positions {
        match position_yield(position, averages, &account_currency) {
            PositionYield::Skip => {}
            PositionYield::Known(value) => sum += value,
            PositionYield::NeedCost => need_costs = true,
        }
    }
    Some((sum, need_costs))
}

fn position_yield(
    position: &Value,
    averages: Option<&HashMap<String, Decimal>>,
    account_currency: &str,
) -> PositionYield {
    let qty = json_decimal(position.get("qty")).unwrap_or(Decimal::ZERO);
    if qty.is_zero() {
        return PositionYield::Skip;
    }
    if let Some(value) = json_decimal(position.get("expectedYield"))
        .or_else(|| json_decimal(position.get("expectedYieldFifo")))
    {
        return PositionYield::Known(value);
    }
    if is_currency(position) && position_currency(position).as_deref() == Some(account_currency) {
        return PositionYield::Known(Decimal::ZERO);
    }
    if skips_price_fallback(position) {
        return PositionYield::NeedCost;
    }
    let current = json_decimal(position.get("currentPrice"));
    let avg = nonzero_decimal(position.get("avgPrice"))
        .or_else(|| nonzero_decimal(position.get("avgPriceFifo")))
        .or_else(|| {
            let ticker = position_ticker(position)?;
            averages.and_then(|map| map.get(&ticker).copied())
        });
    match (current, avg) {
        (Some(current), Some(avg)) => PositionYield::Known((current - avg) * qty),
        _ => PositionYield::NeedCost,
    }
}

fn is_currency(position: &Value) -> bool {
    position
        .get("kind")
        .and_then(Value::as_str)
        .is_some_and(|kind| kind.eq_ignore_ascii_case("currency"))
}

fn skips_price_fallback(position: &Value) -> bool {
    position
        .get("kind")
        .and_then(Value::as_str)
        .is_some_and(|kind| {
            matches!(
                kind.to_ascii_lowercase().as_str(),
                "bond" | "future" | "futures"
            )
        })
}

fn account_currency(portfolio: &Value) -> String {
    portfolio
        .get("valuationCurrency")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("RUB")
        .to_ascii_uppercase()
}

fn position_currency(position: &Value) -> Option<String> {
    position
        .get("currency")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_ascii_uppercase)
        .or_else(|| position_ticker(position))
}

fn position_ticker(position: &Value) -> Option<String> {
    position
        .get("ticker")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|ticker| !ticker.is_empty())
        .map(|ticker| ticker.to_ascii_uppercase())
}

fn json_decimal(value: Option<&Value>) -> Option<Decimal> {
    match value {
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else {
                trimmed.parse().ok()
            }
        }
        Some(Value::Number(raw)) => raw.to_string().parse().ok(),
        _ => None,
    }
}

fn nonzero_decimal(value: Option<&Value>) -> Option<Decimal> {
    json_decimal(value).filter(|value| !value.is_zero())
}

fn cost_fingerprint(portfolio: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(positions) = portfolio.get("positions").and_then(Value::as_array) {
        for position in positions {
            if matches!(
                position_yield(position, None, &account_currency(portfolio)),
                PositionYield::NeedCost
            ) {
                let ticker = position_ticker(position).unwrap_or_default();
                let qty = json_decimal(position.get("qty")).unwrap_or(Decimal::ZERO);
                parts.push(format!("{ticker}:{qty}"));
            }
        }
    }
    parts.sort();
    parts.join("|")
}

impl DeskBackend {
    fn cached_averages(
        &self,
        cache_key: &str,
        fingerprint: &str,
    ) -> Option<HashMap<String, Decimal>> {
        let cache = self.robot_costs.lock().unwrap_or_else(|p| p.into_inner());
        let entry = cache.get(cache_key)?;
        if entry.fingerprint != fingerprint {
            return None;
        }
        if entry.complete || entry.fetched_at.elapsed() < COST_RETRY {
            Some(entry.averages.clone())
        } else {
            None
        }
    }

    fn store_averages(
        &self,
        cache_key: &str,
        fingerprint: String,
        averages: HashMap<String, Decimal>,
        complete: bool,
    ) {
        let mut cache = self.robot_costs.lock().unwrap_or_else(|p| p.into_inner());
        cache.insert(
            cache_key.to_string(),
            CostCache {
                fingerprint,
                averages,
                fetched_at: Instant::now(),
                complete,
            },
        );
    }
}

fn average_costs(operations: &[BrokerOperation]) -> HashMap<String, Decimal> {
    let mut ordered: Vec<&BrokerOperation> = operations.iter().collect();
    ordered.sort_by(|a, b| {
        a.time
            .cmp(&b.time)
            .then(a.operation_id.cmp(&b.operation_id))
    });
    let mut books: HashMap<String, (Decimal, Decimal)> = HashMap::new();
    for op in ordered {
        let signed = match op.kind.as_str() {
            "buy" => Decimal::ONE,
            "sell" => -Decimal::ONE,
            _ => continue,
        };
        let ticker = op.ticker.trim();
        if ticker.is_empty() {
            continue;
        }
        let ticker = ticker.to_ascii_uppercase();
        let Some(qty) = op
            .quantity
            .parse::<Decimal>()
            .ok()
            .filter(|qty| !qty.is_zero())
        else {
            continue;
        };
        let Some(price) = operation_price(op, qty) else {
            continue;
        };
        let book = books
            .entry(ticker)
            .or_insert((Decimal::ZERO, Decimal::ZERO));
        apply_fill(book, signed * qty.abs(), price);
    }
    books
        .into_iter()
        .filter_map(|(ticker, (qty, cost))| {
            if qty.is_zero() {
                None
            } else {
                Some((ticker, cost / qty.abs()))
            }
        })
        .collect()
}

fn operation_price(op: &BrokerOperation, qty: Decimal) -> Option<Decimal> {
    if let Some(price) = op
        .price
        .as_deref()
        .and_then(|raw| raw.parse::<Decimal>().ok())
        .filter(|price| !price.is_zero())
    {
        return Some(price);
    }
    let payment = op.payment.parse::<Decimal>().ok()?;
    let qty = qty.abs();
    if qty.is_zero() {
        None
    } else {
        Some(payment.abs() / qty)
    }
}

fn apply_fill(book: &mut (Decimal, Decimal), trade_qty: Decimal, price: Decimal) {
    let (pos, cost) = book;
    if pos.is_zero() || pos.is_sign_positive() == trade_qty.is_sign_positive() {
        *cost += trade_qty.abs() * price;
        *pos += trade_qty;
        return;
    }
    let close = trade_qty.abs().min(pos.abs());
    let remain = pos.abs() - close;
    if pos.abs() > Decimal::ZERO {
        *cost *= remain / pos.abs();
    }
    *pos += trade_qty;
    let leftover = trade_qty.abs() - close;
    if leftover > Decimal::ZERO {
        *cost = leftover * price;
    }
}

fn loss_reached(expected_yield: &str, max_loss: &str) -> bool {
    let Ok(expected) = expected_yield.parse::<Decimal>() else {
        return false;
    };
    let Ok(limit) = max_loss.parse::<Decimal>() else {
        return false;
    };
    expected < Decimal::ZERO && -expected >= limit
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

#[cfg(test)]
mod tests {
    use super::*;
    use desk_core::AccountKey;
    use serde_json::json;

    fn ready_sum(portfolio: &Value) -> String {
        match account_yield(portfolio, None) {
            AccountYield::Ready(value) => value,
            AccountYield::NeedCosts => panic!("expected a complete yield"),
            AccountYield::Unavailable => panic!("expected positions"),
        }
    }

    #[test]
    fn empty_portfolio_is_zero_loss() {
        assert_eq!(ready_sum(&json!({ "positions": [] })), "0");
    }

    #[test]
    fn missing_expected_yield_uses_prices() {
        let portfolio = json!({
            "positions": [
                {
                    "ticker": "RUB",
                    "kind": "currency",
                    "qty": "100000",
                    "expectedYield": null
                },
                {
                    "ticker": "LKOH",
                    "kind": "share",
                    "qty": "2",
                    "avgPrice": "7000",
                    "currentPrice": "6900",
                    "expectedYield": null
                }
            ]
        });
        assert_eq!(ready_sum(&portfolio), "-200");
        assert!(loss_reached("-200", "0.01"));
    }

    #[test]
    fn missing_prices_need_operations_cost() {
        let portfolio = json!({
            "positions": [{
                "ticker": "LKOH",
                "kind": "share",
                "qty": "2",
                "currentPrice": "6900",
                "expectedYield": null,
                "avgPrice": null
            }]
        });
        assert!(matches!(
            account_yield(&portfolio, None),
            AccountYield::NeedCosts
        ));
        let mut averages = HashMap::new();
        averages.insert("LKOH".into(), Decimal::from(7000));
        match account_yield(&portfolio, Some(&averages)) {
            AccountYield::Ready(value) => assert_eq!(value, "-200"),
            _ => panic!("operations average should complete the yield"),
        }
    }

    #[test]
    fn known_loss_trips_even_if_another_position_cannot_be_priced() {
        let portfolio = json!({
            "valuationCurrency": "RUB",
            "positions": [
                {
                    "ticker": "LKOH",
                    "kind": "share",
                    "qty": "12",
                    "avgPrice": "5325",
                    "currentPrice": "5083.5",
                    "expectedYield": null
                },
                {
                    "ticker": "GAZP",
                    "kind": "share",
                    "qty": "1",
                    "expectedYield": null,
                    "avgPrice": null,
                    "currentPrice": null
                }
            ]
        });
        assert!(matches!(
            account_yield(&portfolio, None),
            AccountYield::NeedCosts
        ));
        let known = known_loss(&portfolio).expect("known share loss");
        assert!(loss_reached(&known, "0.01"));
    }

    #[test]
    fn bond_and_future_do_not_use_price_fallback() {
        let bond = json!({
            "positions": [{
                "ticker": "SU26238",
                "kind": "bond",
                "qty": "10",
                "avgPrice": "98.5",
                "currentPrice": "97.1",
                "expectedYield": null
            }]
        });
        assert!(matches!(
            account_yield(&bond, None),
            AccountYield::NeedCosts
        ));
        let future = json!({
            "positions": [{
                "ticker": "SiH7",
                "kind": "futures",
                "qty": "1",
                "avgPrice": "90000",
                "currentPrice": "89000",
                "expectedYield": null
            }]
        });
        assert!(matches!(
            account_yield(&future, None),
            AccountYield::NeedCosts
        ));
    }

    #[test]
    fn foreign_currency_without_yield_is_not_zero() {
        let portfolio = json!({
            "valuationCurrency": "RUB",
            "positions": [{
                "ticker": "USD",
                "kind": "currency",
                "currency": "USD",
                "qty": "100",
                "expectedYield": null
            }]
        });
        assert!(matches!(
            account_yield(&portfolio, None),
            AccountYield::NeedCosts
        ));
    }

    #[test]
    fn average_costs_from_buy_and_partial_sell() {
        let key = AccountKey::parse("tinvest-sandbox-default:tinvest:acc-1").unwrap();
        let ops = vec![
            op(
                &key,
                "1",
                "2026-12-30T10:00:00Z",
                "buy",
                "LKOH",
                "2",
                "7000",
            ),
            op(
                &key,
                "2",
                "2026-12-30T11:00:00Z",
                "sell",
                "LKOH",
                "1",
                "7100",
            ),
        ];
        let averages = average_costs(&ops);
        assert_eq!(averages.get("LKOH").copied(), Some(Decimal::from(7000)));
    }

    fn op(
        key: &AccountKey,
        id: &str,
        time: &str,
        kind: &str,
        ticker: &str,
        quantity: &str,
        price: &str,
    ) -> BrokerOperation {
        BrokerOperation {
            operation_id: id.into(),
            account_key: key.clone(),
            kind: kind.into(),
            time: time.into(),
            broker_type: kind.into(),
            currency: "RUB".into(),
            payment: "0".into(),
            price: Some(price.into()),
            commission: None,
            quantity: quantity.into(),
            ticker: ticker.into(),
            venue: "MOEX".into(),
            instrument_type: "share".into(),
            figi: String::new(),
        }
    }
}
