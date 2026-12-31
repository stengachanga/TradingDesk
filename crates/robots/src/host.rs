//! Host that spawns the sidecar and serves its engine calls.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use desk_core::{ApiError, ErrorCode};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{oneshot, Mutex as AsyncMutex};
use tokio::time::timeout;

use crate::protocol::{
    decode_line, encode_line, hello, result_err, result_ok, shutdown, IpcMessage,
};

pub const BUILTIN_ROBOT_ID: &str = "sidecar";
pub const BUILTIN_ROBOT_NAME: &str = "Сайдкар";

// Windows CI runners can take >5s to cold-start parallel Python sidecars.
const READY_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug)]
pub struct RobotSession {
    pub robot_id: String,
    pub account_key: String,
    pub robot_enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllowedTicker {
    pub ticker: String,
    pub venue: String,
}

#[derive(Clone, Debug)]
pub struct RobotLimits {
    pub allowed_tickers: Vec<AllowedTicker>,
    pub max_qty_lots: u32,
    pub max_loss: Option<String>,
    pub robot_enabled: bool,
}

pub type EngineFuture = Pin<Box<dyn Future<Output = Result<Value, ApiError>> + Send>>;

pub trait EngineBridge: Send + Sync {
    fn call(&self, session: RobotSession, method: String, params: Value) -> EngineFuture;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Stopped,
    Running,
}

struct Slot {
    id: String,
    name: String,
    status: Status,
    account_key: Option<String>,
    robot_enabled: bool,
    allowed_tickers: Vec<AllowedTicker>,
    max_qty_lots: u32,
    max_loss: Option<String>,
    order_ids: Vec<String>,
    loss_check: &'static str,
    child: Option<Child>,
    stdin: Option<Arc<AsyncMutex<ChildStdin>>>,
    stop: Option<oneshot::Sender<()>>,
}

struct Inner {
    slots: BTreeMap<String, Slot>,
    bin: Option<PathBuf>,
    engine: Option<Arc<dyn EngineBridge>>,
    child_env: Vec<(String, String)>,
    events: Vec<Value>,
    started: bool,
}

const MAX_LOG: usize = 200;

pub struct RobotHost {
    inner: Mutex<Inner>,
}

impl RobotHost {
    pub fn new() -> Self {
        let mut slots = BTreeMap::new();
        slots.insert(
            BUILTIN_ROBOT_ID.to_string(),
            Slot {
                id: BUILTIN_ROBOT_ID.to_string(),
                name: BUILTIN_ROBOT_NAME.to_string(),
                status: Status::Stopped,
                account_key: None,
                robot_enabled: false,
                allowed_tickers: Vec::new(),
                max_qty_lots: 1,
                max_loss: None,
                order_ids: Vec::new(),
                loss_check: "idle",
                child: None,
                stdin: None,
                stop: None,
            },
        );
        Self {
            inner: Mutex::new(Inner {
                slots,
                bin: None,
                engine: None,
                child_env: Vec::new(),
                events: Vec::new(),
                started: false,
            }),
        }
    }

    pub fn bind_engine(&self, engine: Arc<dyn EngineBridge>) {
        self.lock().engine = Some(engine);
    }

    pub fn set_bin(&self, bin: PathBuf) {
        self.lock().bin = Some(bin);
    }

    /// Extra environment for the sidecar. Secrets are still stripped.
    pub fn set_child_env(&self, key: &str, value: &str) {
        let mut inner = self.lock();
        inner.child_env.retain(|(existing, _)| existing != key);
        inner.child_env.push((key.to_string(), value.to_string()));
    }

    pub fn log_event(&self, robot_id: &str, kind: &str, message: &str) {
        self.log_detail(robot_id, kind, message, json!({}));
    }

    /// Structured journal row. Only allow-listed fields are stored; request bodies are never copied.
    pub fn log_detail(&self, robot_id: &str, kind: &str, message: &str, detail: Value) {
        let message = redact_log(message);
        let mut row = json!({
            "at": utc_now(),
            "robotId": robot_id,
            "kind": kind,
            "message": message,
        });
        if let Some(map) = row.as_object_mut() {
            if let Some(method) = safe_method(detail.get("method")) {
                map.insert("method".into(), json!(method));
            }
            if let Some(code) = safe_code(detail.get("code")) {
                map.insert("code".into(), json!(code));
            }
            if let Some(ticker) = safe_ticker(detail.get("ticker")) {
                map.insert("ticker".into(), json!(ticker));
            }
            if let Some(qty) = safe_qty(detail.get("qtyLots")) {
                map.insert("qtyLots".into(), json!(qty));
            }
            if let Some(dry) = detail.get("dryRun").and_then(Value::as_bool) {
                map.insert("dryRun".into(), json!(dry));
            }
            if let Some(reason) = safe_reason(detail.get("reason")) {
                map.insert("reason".into(), json!(reason));
            }
        }
        let mut inner = self.lock();
        if kind == "start" {
            inner.started = true;
        }
        inner.events.push(row);
        if inner.events.len() > MAX_LOG {
            let drop = inner.events.len() - MAX_LOG;
            inner.events.drain(0..drop);
        }
    }

    pub fn log_json(&self) -> Value {
        let inner = self.lock();
        if !inner.started {
            return json!({ "items": [] });
        }
        let items: Vec<Value> = inner.events.iter().rev().cloned().collect();
        json!({ "items": items })
    }

    pub fn list_json(&self) -> Value {
        self.reap();
        let inner = self.lock();
        let items: Vec<Value> = inner.slots.values().map(slot_json).collect();
        json!({ "items": items })
    }

    pub async fn start(
        self: &Arc<Self>,
        robot_id: &str,
        account_key: &str,
    ) -> Result<Value, ApiError> {
        self.reap();
        let engine =
            self.lock().engine.clone().ok_or_else(|| {
                ApiError::new(ErrorCode::Unavailable, "Движок роботов не подключён.")
            })?;
        {
            let inner = self.lock();
            let slot = inner
                .slots
                .get(robot_id)
                .ok_or_else(|| unknown_robot(robot_id))?;
            if slot.status == Status::Running {
                return Err(ApiError::new(ErrorCode::Rejected, "Робот уже запущен.")
                    .with_detail("robotId", robot_id));
            }
        }

        let bin = self.bin_path()?;
        let mut command = sidecar_command(&bin);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .env_remove("TINVEST_SANDBOX_TOKEN")
            .env_remove("FINAM_API_TOKEN")
            .env_remove("ALOR_REFRESH_TOKEN")
            .env_remove("ALOR_ACCESS_TOKEN");
        strip_secret_env(&mut command);
        command.env_remove("DESK_ROBOT_MODE");
        for (key, value) in self.lock().child_env.clone() {
            let upper = key.to_ascii_uppercase();
            if upper.contains("TOKEN") || upper.contains("SECRET") {
                continue;
            }
            command.env(key, value);
        }

        let mut child = command.spawn().map_err(|_| {
            ApiError::new(
                ErrorCode::Unavailable,
                "Не удалось запустить процесс робота.",
            )
            .with_detail("robotId", robot_id)
        })?;
        let mut stdin = child.stdin.take().ok_or_else(ipc_broken)?;
        let stdout = child.stdout.take().ok_or_else(ipc_broken)?;

        let hello_line = encode_line(&hello(robot_id, account_key))?;
        if stdin.write_all(hello_line.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
            let _ = child.kill().await;
            return Err(ipc_broken());
        }

        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let ready = timeout(READY_TIMEOUT, reader.read_line(&mut line)).await;
        let ready_ok = matches!(ready, Ok(Ok(n)) if n > 0)
            && matches!(decode_line(&line), Ok(IpcMessage::Ready { .. }));
        if !ready_ok {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(
                ApiError::new(ErrorCode::Unavailable, "Процесс робота не ответил по IPC.")
                    .with_detail("robotId", robot_id),
            );
        }

        let stdin = Arc::new(AsyncMutex::new(stdin));
        let (stop_tx, mut stop_rx) = oneshot::channel();
        {
            let mut inner = self.lock();
            let slot = inner
                .slots
                .get_mut(robot_id)
                .ok_or_else(|| unknown_robot(robot_id))?;
            slot.status = Status::Running;
            slot.account_key = Some(account_key.to_string());
            slot.child = Some(child);
            slot.stdin = Some(stdin.clone());
            slot.stop = Some(stop_tx);
        }

        let host = Arc::clone(self);
        let robot_id_owned = robot_id.to_string();
        let account_owned = account_key.to_string();
        tokio::spawn(async move {
            loop {
                let mut frame = String::new();
                tokio::select! {
                    _ = &mut stop_rx => break,
                    read = reader.read_line(&mut frame) => {
                        match read {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {}
                        }
                    }
                }
                let message = match decode_line(&frame) {
                    Ok(message) => message,
                    Err(_) => break,
                };
                let IpcMessage::Call {
                    id, method, params, ..
                } = message
                else {
                    continue;
                };
                let session = RobotSession {
                    robot_id: robot_id_owned.clone(),
                    account_key: account_owned.clone(),
                    robot_enabled: host.robot_enabled(&robot_id_owned),
                };
                let reply = match engine.call(session, method, params).await {
                    Ok(value) => result_ok(id, value),
                    Err(err) => result_err(id, &err),
                };
                let Ok(encoded) = encode_line(&reply) else {
                    break;
                };
                let mut pipe = stdin.lock().await;
                if pipe.write_all(encoded.as_bytes()).await.is_err() || pipe.flush().await.is_err()
                {
                    break;
                }
            }
            host.mark_stopped(&robot_id_owned);
        });

        Ok(self.one_json(robot_id))
    }

    pub fn robot_enabled(&self, robot_id: &str) -> bool {
        self.lock()
            .slots
            .get(robot_id)
            .map(|slot| slot.robot_enabled)
            .unwrap_or(false)
    }

    pub fn remember_order(&self, robot_id: &str, order_id: &str) {
        let order_id = order_id.trim();
        if order_id.is_empty() {
            return;
        }
        let mut inner = self.lock();
        if let Some(slot) = inner.slots.get_mut(robot_id) {
            if !slot.order_ids.iter().any(|known| known == order_id) {
                slot.order_ids.push(order_id.to_string());
            }
        }
    }

    pub fn pending_orders(&self, robot_id: &str) -> Vec<String> {
        self.lock()
            .slots
            .get(robot_id)
            .map(|slot| slot.order_ids.clone())
            .unwrap_or_default()
    }

    pub fn forget_order(&self, robot_id: &str, order_id: &str) {
        let mut inner = self.lock();
        if let Some(slot) = inner.slots.get_mut(robot_id) {
            slot.order_ids.retain(|known| known != order_id);
        }
    }

    pub fn set_loss_check(&self, robot_id: &str, state: &'static str) {
        let mut inner = self.lock();
        if let Some(slot) = inner.slots.get_mut(robot_id) {
            slot.loss_check = state;
        }
    }

    pub fn disable(&self, robot_id: &str) {
        let mut inner = self.lock();
        if let Some(slot) = inner.slots.get_mut(robot_id) {
            slot.robot_enabled = false;
        }
    }

    pub fn robot_ids(&self) -> Vec<String> {
        self.lock().slots.keys().cloned().collect()
    }

    pub fn account_key(&self, robot_id: &str) -> Option<String> {
        self.lock()
            .slots
            .get(robot_id)
            .and_then(|slot| slot.account_key.clone())
    }

    pub fn limits(&self, robot_id: &str) -> Result<RobotLimits, ApiError> {
        let inner = self.lock();
        let slot = inner
            .slots
            .get(robot_id)
            .ok_or_else(|| unknown_robot(robot_id))?;
        Ok(RobotLimits {
            allowed_tickers: slot.allowed_tickers.clone(),
            max_qty_lots: slot.max_qty_lots,
            max_loss: slot.max_loss.clone(),
            robot_enabled: slot.robot_enabled,
        })
    }

    pub fn set_config(&self, robot_id: &str, body: &Value) -> Result<Value, ApiError> {
        let allowed = body.get("allowedTickers").map(parse_allowed).transpose()?;
        let max_qty = body.get("maxQtyLots").map(parse_max_qty).transpose()?;
        let max_loss = body.get("maxLoss").map(parse_max_loss).transpose()?;
        let enabled = match body.get("robotEnabled") {
            Some(value) => Some(value.as_bool().ok_or_else(|| {
                ApiError::new(
                    ErrorCode::InvalidArgument,
                    "robotEnabled должен быть boolean.",
                )
                .with_detail("field", "robotEnabled")
            })?),
            None => None,
        };
        let mut inner = self.lock();
        let slot = inner
            .slots
            .get_mut(robot_id)
            .ok_or_else(|| unknown_robot(robot_id))?;
        if let Some(allowed) = allowed {
            slot.allowed_tickers = allowed;
        }
        if let Some(max_qty) = max_qty {
            slot.max_qty_lots = max_qty;
        }
        if let Some(max_loss) = max_loss {
            slot.max_loss = max_loss;
        }
        if let Some(enabled) = enabled {
            slot.robot_enabled = enabled;
        }
        Ok(slot_json(slot))
    }

    pub async fn stop(&self, robot_id: &str) -> Result<Value, ApiError> {
        Ok(self.stop_changed(robot_id).await?.0)
    }

    /// Stops the sidecar. The flag is true only when the robot was running.
    pub async fn stop_changed(&self, robot_id: &str) -> Result<(Value, bool), ApiError> {
        self.reap();
        let (mut child, stdin, stop) = {
            let mut inner = self.lock();
            let slot = inner
                .slots
                .get_mut(robot_id)
                .ok_or_else(|| unknown_robot(robot_id))?;
            if slot.status == Status::Stopped && slot.child.is_none() {
                return Ok((slot_json(slot), false));
            }
            slot.status = Status::Stopped;
            (slot.child.take(), slot.stdin.take(), slot.stop.take())
        };
        if let Some(stop) = stop {
            let _ = stop.send(());
        }
        if let Some(stdin) = stdin {
            let mut pipe = stdin.lock().await;
            if let Ok(line) = encode_line(&shutdown()) {
                let _ = pipe.write_all(line.as_bytes()).await;
                let _ = pipe.flush().await;
            }
        }
        if let Some(child) = child.as_mut() {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        Ok((self.one_json(robot_id), true))
    }

    fn mark_stopped(&self, robot_id: &str) {
        let crashed = {
            let mut inner = self.lock();
            let Some(slot) = inner.slots.get_mut(robot_id) else {
                return;
            };
            let crashed = slot.status == Status::Running;
            slot.status = Status::Stopped;
            slot.stdin = None;
            if let Some(mut child) = slot.child.take() {
                let _ = child.start_kill();
            }
            slot.stop = None;
            crashed
        };
        if crashed {
            self.log_detail(
                robot_id,
                "stop",
                "Процесс робота завершился.",
                json!({ "reason": "crash" }),
            );
        }
    }

    fn reap(&self) {
        let mut crashed = Vec::new();
        {
            let mut inner = self.lock();
            for slot in inner.slots.values_mut() {
                let exited = slot
                    .child
                    .as_mut()
                    .and_then(|child| child.try_wait().ok().flatten())
                    .is_some();
                if exited {
                    if slot.status == Status::Running {
                        crashed.push(slot.id.clone());
                    }
                    slot.status = Status::Stopped;
                    slot.child = None;
                    slot.stdin = None;
                    slot.stop = None;
                }
            }
        }
        for robot_id in crashed {
            self.log_detail(
                &robot_id,
                "stop",
                "Процесс робота завершился.",
                json!({ "reason": "crash" }),
            );
        }
    }

    fn one_json(&self, robot_id: &str) -> Value {
        self.lock()
            .slots
            .get(robot_id)
            .map(slot_json)
            .unwrap_or(Value::Null)
    }

    fn bin_path(&self) -> Result<PathBuf, ApiError> {
        if let Some(bin) = self.lock().bin.clone() {
            if bin.is_file() {
                return Ok(bin);
            }
        }
        resolve_robot_bin()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|err| err.into_inner())
    }
}

impl Default for RobotHost {
    fn default() -> Self {
        Self::new()
    }
}

fn slot_json(slot: &Slot) -> Value {
    json!({
        "id": slot.id,
        "name": slot.name,
        "status": match slot.status {
            Status::Running => "running",
            Status::Stopped => "stopped",
        },
        "accountKey": slot.account_key,
        "robotEnabled": slot.robot_enabled,
        "allowedTickers": slot.allowed_tickers.iter().map(|item| json!({
            "ticker": item.ticker,
            "venue": item.venue,
        })).collect::<Vec<_>>(),
        "maxQtyLots": slot.max_qty_lots,
        "maxLoss": slot.max_loss,
        "lossCheck": slot.loss_check,
    })
}

fn parse_allowed(value: &Value) -> Result<Vec<AllowedTicker>, ApiError> {
    let items = value.as_array().ok_or_else(|| {
        ApiError::new(
            ErrorCode::InvalidArgument,
            "allowedTickers должен быть массивом {ticker, venue}.",
        )
        .with_detail("field", "allowedTickers")
    })?;
    let mut out = Vec::new();
    for item in items {
        let ticker = item
            .get("ticker")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_uppercase();
        let venue = normalize_venue(item.get("venue").and_then(Value::as_str).unwrap_or(""));
        if ticker.is_empty() || venue.is_empty() {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                "В allowedTickers нужны ticker и venue.",
            )
            .with_detail("field", "allowedTickers"));
        }
        if !out
            .iter()
            .any(|known: &AllowedTicker| known.ticker == ticker && known.venue == venue)
        {
            out.push(AllowedTicker { ticker, venue });
        }
    }
    Ok(out)
}

fn parse_max_qty(value: &Value) -> Result<u32, ApiError> {
    let raw = value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|n| u64::try_from(n).ok()));
    let Some(raw) = raw else {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "maxQtyLots должен быть целым числом.",
        )
        .with_detail("field", "maxQtyLots"));
    };
    let qty = u32::try_from(raw).map_err(|_| {
        ApiError::new(ErrorCode::InvalidArgument, "maxQtyLots слишком большой.")
            .with_detail("field", "maxQtyLots")
    })?;
    if qty == 0 {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "maxQtyLots должен быть больше нуля.",
        )
        .with_detail("field", "maxQtyLots"));
    }
    Ok(qty)
}

/// `TQBR` and Finam `MISX` are the public venue `MOEX`.
pub fn normalize_venue(venue: &str) -> String {
    let venue = venue.trim().to_ascii_uppercase();
    if venue == "TQBR" || venue == "MISX" {
        "MOEX".to_string()
    } else {
        venue
    }
}

fn parse_max_loss(value: &Value) -> Result<Option<String>, ApiError> {
    if value.is_null() {
        return Ok(None);
    }
    let Some(text) = value.as_str() else {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "maxLoss должен быть десятичной строкой или null.",
        )
        .with_detail("field", "maxLoss"));
    };
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if text.starts_with('-') {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "maxLoss не может быть отрицательным.",
        )
        .with_detail("field", "maxLoss"));
    }
    desk_core::DecimalString::parse(text).map_err(|_| {
        ApiError::new(
            ErrorCode::InvalidArgument,
            "maxLoss должен быть десятичной строкой.",
        )
        .with_detail("field", "maxLoss")
    })?;
    Ok(Some(text.to_string()))
}

fn redact_log(message: &str) -> String {
    let lower = message.to_ascii_lowercase();
    if lower.contains("token") || lower.contains("secret") {
        return "событие скрыто: в тексте было похожее на секрет".to_string();
    }
    message.to_string()
}

fn utc_now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn safe_method(value: Option<&Value>) -> Option<String> {
    let method = value?.as_str()?.trim();
    matches!(
        method,
        "preview" | "place" | "cancel" | "get_status" | "start" | "stop"
    )
    .then(|| method.to_string())
}

fn safe_code(value: Option<&Value>) -> Option<String> {
    let code = value?.as_str()?.trim();
    if code.is_empty() || code.len() > 40 {
        return None;
    }
    code.chars()
        .all(|ch| ch.is_ascii_alphanumeric())
        .then(|| code.to_string())
}

fn safe_ticker(value: Option<&Value>) -> Option<String> {
    let ticker = value?.as_str()?.trim().to_ascii_uppercase();
    if ticker.is_empty() || ticker.len() > 32 {
        return None;
    }
    ticker
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | '@' | ':'))
        .then_some(ticker)
}

fn safe_qty(value: Option<&Value>) -> Option<u32> {
    match value? {
        Value::Number(number) => number.as_u64().and_then(|qty| u32::try_from(qty).ok()),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn safe_reason(value: Option<&Value>) -> Option<String> {
    let reason = value?.as_str()?.trim();
    matches!(
        reason,
        "manual" | "kill" | "maxLoss" | "crash" | "alreadyRunning"
    )
    .then(|| reason.to_string())
}

fn unknown_robot(robot_id: &str) -> ApiError {
    ApiError::new(ErrorCode::NotFound, "Робот не найден.").with_detail("robotId", robot_id)
}

fn ipc_broken() -> ApiError {
    ApiError::new(ErrorCode::Unavailable, "Канал IPC робота оборвался.")
}

fn strip_secret_env(command: &mut Command) {
    for (key, _) in std::env::vars() {
        let upper = key.to_ascii_uppercase();
        if upper.contains("TOKEN") || upper.contains("SECRET") || upper.starts_with("DESK_TOKEN_") {
            command.env_remove(key);
        }
    }
}

/// Find `desk-robot` next to the current executable or under `target/{debug,release}`.
pub fn resolve_robot_bin() -> Result<PathBuf, ApiError> {
    if let Ok(explicit) = std::env::var("DESK_ROBOT_BIN") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Ok(path);
        }
    }
    let name = robot_bin_name();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Ok(candidate);
            }
            if let Some(parent) = dir.parent() {
                let candidate = parent.join(name);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
        let mut dir = exe.parent().map(Path::to_path_buf);
        while let Some(current) = dir {
            for profile in ["debug", "release"] {
                let candidate = current.join("target").join(profile).join(name);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
            dir = current.parent().map(Path::to_path_buf);
        }
    }
    Err(ApiError::new(
        ErrorCode::Unavailable,
        "Бинарник desk-robot не найден. Соберите cargo build -p desk-robots.",
    ))
}

fn robot_bin_name() -> &'static str {
    if cfg!(windows) {
        "desk-robot.exe"
    } else {
        "desk-robot"
    }
}

fn sidecar_command(bin: &Path) -> Command {
    if bin
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("py"))
    {
        let mut command = Command::new(python_launcher());
        command
            .arg("-u")
            .arg("-B")
            .arg(bin)
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8");
        command
    } else {
        Command::new(bin)
    }
}

fn python_launcher() -> &'static str {
    if cfg!(windows) {
        "python"
    } else {
        "python3"
    }
}
