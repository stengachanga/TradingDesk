//! Native multi-window management for Tauri 2 (V2-4).
//!
//! Secondary windows are created with `WebviewWindowBuilder` and labelled
//! `desk-win-*`. Geometry of every window is stored in `window-layout.json`
//! (schema in `desk_backend::window_layout`) in the app config directory.
//! Saved windows whose monitor is gone or whose title strip is off-screen are
//! moved onto the primary monitor.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use desk_backend::window_layout::{
    bounds_from_physical, cascade_bounds, is_known_label, is_secondary_label, load_layout,
    monitor_area_from_physical, place_window, save_layout, DetachedSpec, MonitorArea, WindowBounds,
    WindowLayout, WindowRecord, WindowRole, MAIN_WINDOW_LABEL, RECOMMENDED_MAX_WINDOWS,
    WINDOW_LAYOUT_FILE,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindow};

pub const LINK_EVENT: &str = "desk-link-channel";
pub const WINDOWS_EVENT: &str = "desk-windows-changed";

pub struct WindowState {
    pub path: PathBuf,
    pub layout: Mutex<WindowLayout>,
    pub shutting_down: AtomicBool,
    save_generation: AtomicU64,
    pub load_note: Mutex<Option<String>>,
}

impl WindowState {
    pub fn new(path: PathBuf) -> Self {
        let loaded = load_layout(&path);
        let note = loaded.reason.clone();
        Self {
            path,
            layout: Mutex::new(loaded.layout),
            shutting_down: AtomicBool::new(false),
            save_generation: AtomicU64::new(0),
            load_note: Mutex::new(note),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, WindowLayout> {
        self.layout.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn persist(&self) {
        let layout = self.lock().clone();
        if let Err(err) = save_layout(&self.path, &layout) {
            eprintln!("window-layout.json: {err}");
        }
    }
}

pub fn layout_path(app: &AppHandle) -> PathBuf {
    if let Ok(dir) = std::env::var("DESK_DATA_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir.trim()).join(WINDOW_LAYOUT_FILE);
        }
    }
    match app.path().app_config_dir() {
        Ok(dir) => dir.join(WINDOW_LAYOUT_FILE),
        Err(_) => desk_engine_data_dir().join(WINDOW_LAYOUT_FILE),
    }
}

fn desk_engine_data_dir() -> PathBuf {
    std::env::temp_dir().join("TradingDesk")
}

fn monitors(app: &AppHandle) -> Vec<MonitorArea> {
    let primary = app.primary_monitor().ok().flatten();
    let primary_key = primary.as_ref().map(|m| (m.position().x, m.position().y));
    let list = app.available_monitors().unwrap_or_default();
    list.iter()
        .enumerate()
        .map(|(index, m)| {
            let id = m.name().cloned().unwrap_or_else(|| {
                format!("monitor-{index}@{},{}", m.position().x, m.position().y)
            });
            let is_primary = primary_key
                .map(|key| key == (m.position().x, m.position().y))
                .unwrap_or(index == 0);
            let area = m.work_area();
            monitor_area_from_physical(
                id,
                (area.position.x, area.position.y),
                (area.size.width, area.size.height),
                m.scale_factor(),
                is_primary,
            )
        })
        .collect()
}

fn monitor_id_of(window: &WebviewWindow, monitors: &[MonitorArea]) -> Option<String> {
    let current = window.current_monitor().ok().flatten()?;
    let name = current.name().cloned();
    if let Some(name) = name {
        if monitors.iter().any(|m| m.id == name) {
            return Some(name);
        }
        return Some(name);
    }
    monitors
        .iter()
        .find(|m| {
            let scale = if m.scale_factor > 0.0 {
                m.scale_factor
            } else {
                1.0
            };
            (m.x * scale).round() as i32 == current.position().x
                && (m.y * scale).round() as i32 == current.position().y
        })
        .map(|m| m.id.clone())
}

/// Read current geometry of an open window into the layout.
fn capture(
    window: &WebviewWindow,
    monitors: &[MonitorArea],
) -> Option<(WindowBounds, Option<String>, f64, bool)> {
    if window.is_minimized().unwrap_or(false) {
        return None;
    }
    let scale = window.scale_factor().unwrap_or(1.0);
    let maximized = window.is_maximized().unwrap_or(false);
    let position = window.outer_position().ok()?;
    let size = window.inner_size().ok()?;
    if size.width == 0 || size.height == 0 {
        return None;
    }
    let bounds = bounds_from_physical((position.x, position.y), (size.width, size.height), scale);
    Some((bounds, monitor_id_of(window, monitors), scale, maximized))
}

fn capture_all(app: &AppHandle, state: &WindowState) {
    let monitors = monitors(app);
    let windows = app.webview_windows();
    let mut layout = state.lock();
    for (label, window) in windows {
        if !is_known_label(&label) {
            continue;
        }
        let Some((bounds, monitor_id, scale, maximized)) = capture(&window, &monitors) else {
            continue;
        };
        let mut record = layout.get(&label).cloned().unwrap_or_else(|| WindowRecord {
            label: label.clone(),
            title: window.title().unwrap_or_else(|_| "Desk Terminal".into()),
            role: if label == MAIN_WINDOW_LABEL {
                WindowRole::Main
            } else {
                WindowRole::Workspace
            },
            bounds: None,
            monitor_id: None,
            scale_factor: 1.0,
            maximized: false,
            workspace_preset: None,
            detached: None,
        });
        if !maximized {
            record.bounds = Some(bounds);
        }
        record.monitor_id = monitor_id.or(record.monitor_id);
        record.scale_factor = scale;
        record.maximized = maximized;
        if let Ok(title) = window.title() {
            record.title = title;
        }
        layout.upsert(record);
    }
}

fn schedule_save(app: &AppHandle) {
    let state = app.state::<WindowState>();
    let generation = state.save_generation.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        let state = app.state::<WindowState>();
        if state.save_generation.load(Ordering::SeqCst) != generation {
            return;
        }
        capture_all(&app, &state);
        state.persist();
    });
}

fn percent_encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn window_url(label: &str, role: WindowRole, detached: Option<&DetachedSpec>) -> WebviewUrl {
    let role_text = match role {
        WindowRole::Main => "main",
        WindowRole::Workspace => "workspace",
        WindowRole::Widget => "widget",
    };
    let mut query = format!(
        "deskWindow={}&deskRole={}",
        percent_encode(label),
        role_text
    );
    if let Some(spec) = detached {
        if let Ok(text) = serde_json::to_string(spec) {
            query.push_str("&deskDetached=");
            query.push_str(&percent_encode(&text));
        }
    }
    WebviewUrl::App(format!("index.html?{query}").into())
}

fn apply_placement(
    window: &WebviewWindow,
    record: &WindowRecord,
    monitors: &[MonitorArea],
    cascade: usize,
) {
    if let Some(placement) = place_window(record, monitors, cascade) {
        let b = placement.bounds;
        let _ = window.set_size(LogicalSize::new(b.width, b.height));
        let _ = window.set_position(LogicalPosition::new(b.x, b.y));
        if placement.relocated {
            eprintln!(
                "window {}: moved onto the primary monitor ({})",
                record.label,
                placement.reason.unwrap_or("relocated")
            );
        }
    }
    if record.maximized {
        let _ = window.maximize();
    }
}

fn build_secondary(
    app: &AppHandle,
    record: &WindowRecord,
    bounds: Option<WindowBounds>,
) -> Result<WebviewWindow, String> {
    let mut builder = WebviewWindow::builder(
        app,
        record.label.clone(),
        window_url(&record.label, record.role, record.detached.as_ref()),
    )
    .title(record.title.clone())
    .min_inner_size(480.0, 320.0);
    if let Some(b) = bounds {
        builder = builder.inner_size(b.width, b.height).position(b.x, b.y);
    } else {
        builder = builder.inner_size(960.0, 680.0);
    }
    let window = builder.build().map_err(|err| err.to_string())?;
    if record.maximized {
        let _ = window.maximize();
    }
    Ok(window)
}

/// Restore saved geometry of the main window and reopen saved secondary windows.
pub fn restore_on_startup(app: &AppHandle) {
    let state = app.state::<WindowState>();
    let monitors = monitors(app);
    let layout = state.lock().clone();
    if let (Some(main), Some(record)) = (app.get_webview_window(MAIN_WINDOW_LABEL), layout.main()) {
        apply_placement(&main, record, &monitors, 0);
    }
    let mut cascade = 0;
    let mut relocated_records = Vec::new();
    for record in layout.secondary() {
        if app.get_webview_window(&record.label).is_some() {
            continue;
        }
        let placement = place_window(record, &monitors, cascade);
        let bounds = placement
            .as_ref()
            .map(|p| p.bounds)
            .or_else(|| cascade_bounds(&monitors, None, cascade));
        cascade += 1;
        match build_secondary(app, record, bounds) {
            Ok(_) => {
                if let Some(p) = placement {
                    if p.relocated {
                        relocated_records.push((record.label.clone(), p));
                    }
                }
            }
            Err(err) => eprintln!("restore {}: {err}", record.label),
        }
    }
    if !relocated_records.is_empty() {
        let mut layout = state.lock();
        for (label, p) in relocated_records {
            if let Some(mut record) = layout.get(&label).cloned() {
                record.bounds = Some(p.bounds);
                record.monitor_id = p.monitor_id;
                layout.upsert(record);
            }
        }
        drop(layout);
        state.persist();
    }
}

/// Window events: persist geometry, keep secondary records on shutdown, and
/// close secondary windows when the main window closes.
pub fn handle_window_event(app: &AppHandle, label: &str, event: &tauri::WindowEvent) {
    if !is_known_label(label) {
        return;
    }
    let state = app.state::<WindowState>();
    match event {
        tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_) => {
            schedule_save(app);
        }
        tauri::WindowEvent::CloseRequested { .. } => {
            if label == MAIN_WINDOW_LABEL {
                state.shutting_down.store(true, Ordering::SeqCst);
                capture_all(app, &state);
                state.persist();
                for (other, window) in app.webview_windows() {
                    if other != MAIN_WINDOW_LABEL {
                        let _ = window.close();
                    }
                }
            } else {
                capture_all(app, &state);
                if !state.shutting_down.load(Ordering::SeqCst) {
                    state.lock().remove(label);
                }
                state.persist();
                let _ = app.emit(WINDOWS_EVENT, json!({ "closed": label }));
            }
        }
        tauri::WindowEvent::Destroyed => {
            if label != MAIN_WINDOW_LABEL && !state.shutting_down.load(Ordering::SeqCst) {
                if state.lock().remove(label) {
                    state.persist();
                }
                let _ = app.emit(WINDOWS_EVENT, json!({ "closed": label }));
            }
        }
        _ => {}
    }
}

pub fn save_on_exit(app: &AppHandle) {
    let state = app.state::<WindowState>();
    state.shutting_down.store(true, Ordering::SeqCst);
    capture_all(app, &state);
    state.persist();
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenWindowRequest {
    /// `workspace` or `widget`.
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub widget: Option<String>,
    #[serde(default)]
    pub panel_id: Option<String>,
    #[serde(default)]
    pub link: Option<String>,
    #[serde(default)]
    pub preset_id: Option<String>,
    #[serde(default)]
    pub interval: Option<String>,
    #[serde(default)]
    pub instrument: Option<Value>,
    #[serde(default)]
    pub title: Option<String>,
    /// Optional target monitor id.
    #[serde(default)]
    pub monitor_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WindowInfo {
    label: String,
    title: String,
    role: WindowRole,
    open: bool,
    bounds: Option<WindowBounds>,
    monitor_id: Option<String>,
    detached: Option<DetachedSpec>,
}

fn windows_json(app: &AppHandle) -> Value {
    let state = app.state::<WindowState>();
    let open = app.webview_windows();
    let layout = state.lock();
    let mut list: Vec<WindowInfo> = layout
        .windows
        .iter()
        .map(|w| WindowInfo {
            label: w.label.clone(),
            title: w.title.clone(),
            role: w.role,
            open: open.contains_key(&w.label),
            bounds: w.bounds,
            monitor_id: w.monitor_id.clone(),
            detached: w.detached.clone(),
        })
        .collect();
    for label in open.keys() {
        if is_known_label(label) && layout.get(label).is_none() {
            list.push(WindowInfo {
                label: label.clone(),
                title: open[label].title().unwrap_or_default(),
                role: if label == MAIN_WINDOW_LABEL {
                    WindowRole::Main
                } else {
                    WindowRole::Workspace
                },
                open: true,
                bounds: None,
                monitor_id: None,
                detached: None,
            });
        }
    }
    let open_count = open.keys().filter(|l| is_known_label(l)).count();
    let note = state
        .load_note
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    json!({
        "windows": list,
        "openCount": open_count,
        "recommendedMax": RECOMMENDED_MAX_WINDOWS,
        "monitors": monitors(app),
        "layoutPath": state.path.to_string_lossy(),
        "loadNote": note,
    })
}

#[tauri::command]
pub fn windows_list(app: AppHandle) -> Value {
    windows_json(&app)
}

#[tauri::command]
pub fn window_context(window: WebviewWindow, app: AppHandle) -> Value {
    let label = window.label().to_string();
    let state = app.state::<WindowState>();
    let record = state.lock().get(&label).cloned();
    let role = if label == MAIN_WINDOW_LABEL {
        WindowRole::Main
    } else {
        record
            .as_ref()
            .map(|r| r.role)
            .unwrap_or(WindowRole::Workspace)
    };
    json!({
        "native": true,
        "label": label,
        "role": role,
        "detached": record.and_then(|r| r.detached),
    })
}

/// Creating a window from a synchronous command deadlocks on Windows
/// (WebView2), so this command is async and runs off the main thread path.
#[tauri::command]
pub async fn window_open_detached(
    app: AppHandle,
    request: OpenWindowRequest,
) -> Result<Value, String> {
    let state = app.state::<WindowState>();
    let open_secondary = app
        .webview_windows()
        .keys()
        .filter(|l| is_secondary_label(l))
        .count();
    if open_secondary + 1 >= desk_backend::window_layout::MAX_SECONDARY_WINDOWS {
        return Err("Достигнут предел числа дополнительных окон.".into());
    }
    let kind = request.kind.clone().unwrap_or_else(|| "workspace".into());
    let role = if kind == "widget" {
        WindowRole::Widget
    } else {
        WindowRole::Workspace
    };
    let detached = DetachedSpec {
        kind: if kind == "widget" {
            "widget".into()
        } else {
            "workspace".into()
        },
        widget: request.widget.clone(),
        panel_id: request.panel_id.clone(),
        link: request.link.clone(),
        preset_id: request.preset_id.clone(),
        interval: request.interval.clone(),
        instrument: request.instrument.clone(),
    };
    let label = state.lock().next_secondary_label();
    let title = request
        .title
        .clone()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| format!("Desk Terminal · {label}"));
    let monitors = monitors(&app);
    let source_monitor = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .and_then(|w| monitor_id_of(&w, &monitors));
    let target = request.monitor_id.clone().or(source_monitor);
    let bounds = cascade_bounds(&monitors, target.as_deref(), open_secondary);
    let record = WindowRecord {
        label: label.clone(),
        title,
        role,
        bounds,
        monitor_id: target,
        scale_factor: 1.0,
        maximized: false,
        workspace_preset: request.preset_id.clone(),
        detached: Some(detached),
    };
    build_secondary(&app, &record, bounds)?;
    state.lock().upsert(record);
    state.persist();
    let _ = app.emit(WINDOWS_EVENT, json!({ "opened": label }));
    Ok(windows_json(&app))
}

#[tauri::command]
pub fn window_focus(app: AppHandle, label: String) -> Result<Value, String> {
    if !is_known_label(&label) {
        return Err("Неизвестная метка окна.".into());
    }
    match app.get_webview_window(&label) {
        Some(window) => {
            let _ = window.unminimize();
            window.set_focus().map_err(|e| e.to_string())?;
            Ok(windows_json(&app))
        }
        None => Err("Окно не открыто.".into()),
    }
}

#[tauri::command]
pub fn window_close(app: AppHandle, label: String) -> Result<Value, String> {
    if !is_secondary_label(&label) {
        return Err("Закрыть можно только дополнительное окно desk-win-*.".into());
    }
    if let Some(window) = app.get_webview_window(&label) {
        window.close().map_err(|e| e.to_string())?;
    }
    app.state::<WindowState>().lock().remove(&label);
    app.state::<WindowState>().persist();
    Ok(windows_json(&app))
}

/// Close all secondary windows and forget their saved geometry.
#[tauri::command]
pub fn windows_reset_layout(app: AppHandle) -> Value {
    let state = app.state::<WindowState>();
    for (label, window) in app.webview_windows() {
        if is_secondary_label(&label) {
            let _ = window.close();
        }
    }
    {
        let mut layout = state.lock();
        let labels: Vec<String> = layout.secondary().map(|w| w.label.clone()).collect();
        for label in labels {
            layout.remove(&label);
        }
    }
    state.persist();
    let _ = app.emit(WINDOWS_EVENT, json!({ "reset": true }));
    windows_json(&app)
}

#[tauri::command]
pub fn windows_save_layout(app: AppHandle) -> Value {
    let state = app.state::<WindowState>();
    capture_all(&app, &state);
    state.persist();
    windows_json(&app)
}

/// Relay a colour-channel change to every window. Receivers ignore their own
/// origin, so there is no feedback loop.
#[tauri::command]
pub fn links_publish(app: AppHandle, message: Value) -> Result<(), String> {
    app.emit(LINK_EVENT, message).map_err(|e| e.to_string())
}
