//! Window layout persistence and monitor fallback (V2-4, multi-monitor).
//!
//! `window-layout.json` (`schemaVersion: 1`) describes the main window and every
//! detached native window `desk-win-*`: label, title, role, geometry in logical
//! pixels, the monitor id and `scaleFactor` the geometry was captured with, and
//! the detached widget / workspace the window shows.
//!
//! The module is pure Rust without Tauri so it is unit-tested on every CI runner.
//! Writes are atomic (temp file + rename) and keep the previous file as
//! `window-layout.json.bak` (NFR-REL-7). A corrupt file or an unknown future
//! `schemaVersion` yields the default layout and the file is left untouched
//! (NFR-PERS-1).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const WINDOW_LAYOUT_SCHEMA_VERSION: u32 = 1;
pub const WINDOW_LAYOUT_FILE: &str = "window-layout.json";
pub const MAIN_WINDOW_LABEL: &str = "main";
pub const SECONDARY_LABEL_PREFIX: &str = "desk-win-";
/// Recommended maximum number of WebView windows (NFR-PERF-3).
pub const RECOMMENDED_MAX_WINDOWS: usize = 4;
/// Hard cap on secondary windows kept in the layout.
pub const MAX_SECONDARY_WINDOWS: usize = 16;
/// Minimum visible part of a window (logical px) for it to count as reachable.
pub const MIN_VISIBLE_WIDTH: f64 = 120.0;
pub const MIN_VISIBLE_HEIGHT: f64 = 48.0;
const MIN_WIDTH: f64 = 320.0;
const MIN_HEIGHT: f64 = 240.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl WindowBounds {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    fn is_finite(&self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
    }

    fn right(&self) -> f64 {
        self.x + self.width
    }

    fn bottom(&self) -> f64 {
        self.y + self.height
    }
}

/// A monitor work area in the same logical coordinate space as window bounds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorArea {
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub scale_factor: f64,
    pub primary: bool,
}

impl MonitorArea {
    fn bounds(&self) -> WindowBounds {
        WindowBounds::new(self.x, self.y, self.width, self.height)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WindowRole {
    #[default]
    Main,
    /// Detached workspace (a preset or the current layout of the source window).
    Workspace,
    /// Detached single widget.
    Widget,
}

/// What a detached window shows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetachedSpec {
    /// `workspace` or `widget`.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widget: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument: Option<serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowRecord {
    pub label: String,
    pub title: String,
    #[serde(default)]
    pub role: WindowRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<WindowBounds>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor_id: Option<String>,
    #[serde(default = "one")]
    pub scale_factor: f64,
    #[serde(default)]
    pub maximized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detached: Option<DetachedSpec>,
}

fn one() -> f64 {
    1.0
}

impl WindowRecord {
    pub fn main_default() -> Self {
        Self {
            label: MAIN_WINDOW_LABEL.into(),
            title: "Desk Terminal".into(),
            role: WindowRole::Main,
            bounds: None,
            monitor_id: None,
            scale_factor: 1.0,
            maximized: false,
            workspace_preset: None,
            detached: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowLayout {
    pub schema_version: u32,
    pub windows: Vec<WindowRecord>,
}

impl Default for WindowLayout {
    fn default() -> Self {
        Self {
            schema_version: WINDOW_LAYOUT_SCHEMA_VERSION,
            windows: vec![WindowRecord::main_default()],
        }
    }
}

impl WindowLayout {
    pub fn main(&self) -> Option<&WindowRecord> {
        self.windows.iter().find(|w| w.label == MAIN_WINDOW_LABEL)
    }

    pub fn secondary(&self) -> impl Iterator<Item = &WindowRecord> {
        self.windows.iter().filter(|w| w.label != MAIN_WINDOW_LABEL)
    }

    pub fn get(&self, label: &str) -> Option<&WindowRecord> {
        self.windows.iter().find(|w| w.label == label)
    }

    /// Insert or replace a record by label. The main window stays first.
    pub fn upsert(&mut self, record: WindowRecord) {
        match self.windows.iter_mut().find(|w| w.label == record.label) {
            Some(existing) => *existing = record,
            None => self.windows.push(record),
        }
        self.windows
            .sort_by_key(|w| if w.label == MAIN_WINDOW_LABEL { 0 } else { 1 });
    }

    pub fn remove(&mut self, label: &str) -> bool {
        if label == MAIN_WINDOW_LABEL {
            return false;
        }
        let before = self.windows.len();
        self.windows.retain(|w| w.label != label);
        before != self.windows.len()
    }

    /// Next free `desk-win-N` label.
    pub fn next_secondary_label(&self) -> String {
        let mut n = 1;
        loop {
            let label = format!("{SECONDARY_LABEL_PREFIX}{n}");
            if self.get(&label).is_none() {
                return label;
            }
            n += 1;
        }
    }
}

pub fn is_secondary_label(label: &str) -> bool {
    match label.strip_prefix(SECONDARY_LABEL_PREFIX) {
        Some(rest) => {
            !rest.is_empty()
                && rest.len() <= 32
                && rest
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        }
        None => false,
    }
}

pub fn is_known_label(label: &str) -> bool {
    label == MAIN_WINDOW_LABEL || is_secondary_label(label)
}

/// Drop records with unknown labels, duplicates and invalid geometry; make sure
/// the main window exists.
pub fn sanitize(mut layout: WindowLayout) -> WindowLayout {
    let mut seen = std::collections::BTreeSet::new();
    layout
        .windows
        .retain(|w| is_known_label(&w.label) && seen.insert(w.label.clone()));
    for w in &mut layout.windows {
        if let Some(b) = w.bounds {
            if !b.is_finite() || b.width <= 0.0 || b.height <= 0.0 {
                w.bounds = None;
            }
        }
        if !(w.scale_factor.is_finite() && w.scale_factor > 0.0) {
            w.scale_factor = 1.0;
        }
        if w.label == MAIN_WINDOW_LABEL {
            w.role = WindowRole::Main;
            w.detached = None;
        } else if w.role == WindowRole::Main {
            w.role = WindowRole::Workspace;
        }
    }
    let secondary: Vec<WindowRecord> = layout
        .windows
        .iter()
        .filter(|w| w.label != MAIN_WINDOW_LABEL)
        .take(MAX_SECONDARY_WINDOWS)
        .cloned()
        .collect();
    let mut main = layout
        .windows
        .iter()
        .find(|w| w.label == MAIN_WINDOW_LABEL)
        .cloned()
        .unwrap_or_else(WindowRecord::main_default);
    main.label = MAIN_WINDOW_LABEL.into();
    layout.windows = std::iter::once(main).chain(secondary).collect();
    layout.schema_version = WINDOW_LAYOUT_SCHEMA_VERSION;
    layout
}

#[derive(Clone, Debug, PartialEq)]
pub struct LoadOutcome {
    pub layout: WindowLayout,
    /// `stored`, `missing`, `corrupt`, `futureVersion`.
    pub source: &'static str,
    pub reason: Option<String>,
}

pub fn parse_layout(text: &str) -> LoadOutcome {
    let value: serde_json::Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(_) => {
            return LoadOutcome {
                layout: WindowLayout::default(),
                source: "corrupt",
                reason: Some("window-layout.json is not valid JSON".into()),
            }
        }
    };
    let version = value.get("schemaVersion").and_then(|v| v.as_u64());
    match version {
        Some(v) if v == u64::from(WINDOW_LAYOUT_SCHEMA_VERSION) => {}
        Some(v) => {
            return LoadOutcome {
                layout: WindowLayout::default(),
                source: "futureVersion",
                reason: Some(format!("unsupported schemaVersion {v}")),
            }
        }
        None => {
            return LoadOutcome {
                layout: WindowLayout::default(),
                source: "corrupt",
                reason: Some("schemaVersion missing".into()),
            }
        }
    }
    match serde_json::from_value::<WindowLayout>(value) {
        Ok(layout) => LoadOutcome {
            layout: sanitize(layout),
            source: "stored",
            reason: None,
        },
        Err(err) => LoadOutcome {
            layout: WindowLayout::default(),
            source: "corrupt",
            reason: Some(format!("window-layout.json schema mismatch: {err}")),
        },
    }
}

pub fn load_layout(path: &Path) -> LoadOutcome {
    match fs::read_to_string(path) {
        Ok(text) => parse_layout(&text),
        Err(err) if err.kind() == io::ErrorKind::NotFound => LoadOutcome {
            layout: WindowLayout::default(),
            source: "missing",
            reason: None,
        },
        Err(err) => LoadOutcome {
            layout: WindowLayout::default(),
            source: "corrupt",
            reason: Some(format!("window-layout.json unreadable: {err}")),
        },
    }
}

pub fn backup_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".bak");
    path.with_file_name(name)
}

/// Atomic write: temp file in the same directory, previous file copied to
/// `.bak`, then rename over the target. On Windows rename does not replace an
/// existing file, so the target is moved aside first and restored on failure.
pub fn save_layout(path: &Path, layout: &WindowLayout) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let clean = sanitize(layout.clone());
    let mut text = serde_json::to_string_pretty(&clean).map_err(io::Error::other)?;
    text.push('\n');
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text.as_bytes())?;
    if path.exists() {
        let _ = fs::copy(path, backup_path(path));
    }
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(_) if path.exists() => {
            let aside = path.with_extension("json.old");
            fs::rename(path, &aside)?;
            match fs::rename(&tmp, path) {
                Ok(()) => {
                    let _ = fs::remove_file(&aside);
                    Ok(())
                }
                Err(err) => {
                    let _ = fs::rename(&aside, path);
                    Err(err)
                }
            }
        }
        Err(err) => Err(err),
    }
}

fn intersection(a: &WindowBounds, b: &WindowBounds) -> (f64, f64) {
    let w = a.right().min(b.right()) - a.x.max(b.x);
    let h = a.bottom().min(b.bottom()) - a.y.max(b.y);
    (w.max(0.0), h.max(0.0))
}

/// Visible part of the window title strip: the top `MIN_VISIBLE_HEIGHT` px.
fn title_visible(window: &WindowBounds, monitors: &[MonitorArea]) -> bool {
    let strip = WindowBounds::new(
        window.x,
        window.y,
        window.width,
        window.height.min(MIN_VISIBLE_HEIGHT),
    );
    monitors.iter().any(|m| {
        let (w, h) = intersection(&strip, &m.bounds());
        w >= MIN_VISIBLE_WIDTH.min(window.width) && h >= MIN_VISIBLE_HEIGHT.min(strip.height)
    })
}

pub fn primary_monitor(monitors: &[MonitorArea]) -> Option<&MonitorArea> {
    monitors
        .iter()
        .find(|m| m.primary)
        .or_else(|| monitors.first())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub bounds: WindowBounds,
    pub monitor_id: Option<String>,
    /// True when the saved geometry was moved or resized to stay reachable.
    pub relocated: bool,
    pub reason: Option<&'static str>,
}

fn fit_into(window: &WindowBounds, area: &MonitorArea, cascade: usize) -> WindowBounds {
    let width = window.width.max(MIN_WIDTH).min(area.width.max(MIN_WIDTH));
    let height = window
        .height
        .max(MIN_HEIGHT)
        .min(area.height.max(MIN_HEIGHT));
    let offset = 32.0 * (cascade % 6) as f64;
    let mut x = area.x + ((area.width - width) / 2.0).max(0.0) + offset;
    let mut y = area.y + ((area.height - height) / 2.0).max(0.0) + offset;
    if x + width > area.x + area.width {
        x = area.x + (area.width - width).max(0.0);
    }
    if y + height > area.y + area.height {
        y = area.y + (area.height - height).max(0.0);
    }
    WindowBounds::new(x.round(), y.round(), width.round(), height.round())
}

/// Decide where a saved window opens given the monitors attached now.
///
/// * No saved geometry → keep default (caller uses OS placement).
/// * Saved monitor id is set but that monitor is gone → move to primary.
/// * Title strip not reachable on any attached monitor → move to primary.
/// * Otherwise keep the saved geometry.
pub fn place_window(
    record: &WindowRecord,
    monitors: &[MonitorArea],
    cascade: usize,
) -> Option<Placement> {
    let saved = record.bounds?;
    let Some(primary) = primary_monitor(monitors) else {
        return Some(Placement {
            bounds: saved,
            monitor_id: record.monitor_id.clone(),
            relocated: false,
            reason: None,
        });
    };
    let monitor_missing = record
        .monitor_id
        .as_deref()
        .map(|id| !monitors.iter().any(|m| m.id == id))
        .unwrap_or(false);
    if monitor_missing {
        return Some(Placement {
            bounds: fit_into(&saved, primary, cascade),
            monitor_id: Some(primary.id.clone()),
            relocated: true,
            reason: Some("monitorDisconnected"),
        });
    }
    if !title_visible(&saved, monitors) {
        return Some(Placement {
            bounds: fit_into(&saved, primary, cascade),
            monitor_id: Some(primary.id.clone()),
            relocated: true,
            reason: Some("offScreen"),
        });
    }
    // Reachable, but clamp a window that is larger than every monitor it touches
    // or whose body hangs far outside, so resize handles stay reachable.
    let host = monitors
        .iter()
        .max_by(|a, b| {
            let ia = intersection(&saved, &a.bounds());
            let ib = intersection(&saved, &b.bounds());
            (ia.0 * ia.1)
                .partial_cmp(&(ib.0 * ib.1))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .unwrap_or(primary);
    let mut bounds = saved;
    let mut relocated = false;
    if bounds.width > host.width && host.width >= MIN_WIDTH {
        bounds.width = host.width;
        relocated = true;
    }
    if bounds.height > host.height && host.height >= MIN_HEIGHT {
        bounds.height = host.height;
        relocated = true;
    }
    if relocated {
        if bounds.x < host.x {
            bounds.x = host.x;
        }
        if bounds.y < host.y {
            bounds.y = host.y;
        }
    }
    Some(Placement {
        bounds,
        monitor_id: record.monitor_id.clone().or_else(|| Some(host.id.clone())),
        relocated,
        reason: if relocated { Some("tooLarge") } else { None },
    })
}

/// Geometry for a freshly detached window: cascade on the monitor of the source
/// window, or on the primary monitor.
pub fn cascade_bounds(
    monitors: &[MonitorArea],
    source: Option<&str>,
    cascade: usize,
) -> Option<WindowBounds> {
    let target = source
        .and_then(|id| monitors.iter().find(|m| m.id == id))
        .or_else(|| primary_monitor(monitors))?;
    let base = WindowBounds::new(
        0.0,
        0.0,
        (target.width * 0.6).max(640.0),
        (target.height * 0.7).max(480.0),
    );
    Some(fit_into(&base, target, cascade + 1))
}

/// Convert a physical monitor rectangle to logical coordinates using the
/// monitor's own scale factor (position and size).
pub fn monitor_area_from_physical(
    id: String,
    position: (i32, i32),
    size: (u32, u32),
    scale_factor: f64,
    primary: bool,
) -> MonitorArea {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    MonitorArea {
        id,
        x: f64::from(position.0) / scale,
        y: f64::from(position.1) / scale,
        width: f64::from(size.0) / scale,
        height: f64::from(size.1) / scale,
        scale_factor: scale,
        primary,
    }
}

/// Convert a physical window rectangle to logical coordinates.
pub fn bounds_from_physical(
    position: (i32, i32),
    size: (u32, u32),
    scale_factor: f64,
) -> WindowBounds {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    WindowBounds::new(
        f64::from(position.0) / scale,
        f64::from(position.1) / scale,
        f64::from(size.0) / scale,
        f64::from(size.1) / scale,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn primary() -> MonitorArea {
        MonitorArea {
            id: "primary".into(),
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1040.0,
            scale_factor: 1.0,
            primary: true,
        }
    }

    fn secondary() -> MonitorArea {
        MonitorArea {
            id: "second".into(),
            x: 1920.0,
            y: 0.0,
            width: 2560.0,
            height: 1400.0,
            scale_factor: 1.0,
            primary: false,
        }
    }

    fn record(label: &str, bounds: WindowBounds, monitor: Option<&str>) -> WindowRecord {
        WindowRecord {
            label: label.into(),
            title: label.into(),
            role: if label == MAIN_WINDOW_LABEL {
                WindowRole::Main
            } else {
                WindowRole::Widget
            },
            bounds: Some(bounds),
            monitor_id: monitor.map(str::to_string),
            scale_factor: 1.0,
            maximized: false,
            workspace_preset: None,
            detached: None,
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "desk-window-layout-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn round_trip_and_backup() {
        let dir = temp_dir("roundtrip");
        let path = dir.join(WINDOW_LAYOUT_FILE);
        assert_eq!(load_layout(&path).source, "missing");
        let mut layout = WindowLayout::default();
        let mut chart = record(
            "desk-win-1",
            WindowBounds::new(2000.0, 40.0, 900.0, 600.0),
            Some("second"),
        );
        chart.detached = Some(DetachedSpec {
            kind: "widget".into(),
            widget: Some("W-chart".into()),
            link: Some("blue".into()),
            ..Default::default()
        });
        layout.upsert(chart);
        save_layout(&path, &layout).unwrap();
        let loaded = load_layout(&path);
        assert_eq!(loaded.source, "stored");
        assert_eq!(loaded.layout, layout);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"schemaVersion\": 1"));
        assert!(text.contains("\"monitorId\": \"second\""));

        layout.windows[0].maximized = true;
        save_layout(&path, &layout).unwrap();
        assert!(backup_path(&path).exists());
        let bak = parse_layout(&fs::read_to_string(backup_path(&path)).unwrap());
        assert!(!bak.layout.windows[0].maximized);
        assert!(load_layout(&path).layout.windows[0].maximized);
        assert!(!path.with_extension("json.tmp").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_and_future_versions_fall_back_without_touching_file() {
        let dir = temp_dir("corrupt");
        let path = dir.join(WINDOW_LAYOUT_FILE);
        fs::write(&path, "{not json").unwrap();
        let out = load_layout(&path);
        assert_eq!(out.source, "corrupt");
        assert_eq!(out.layout, WindowLayout::default());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{not json");

        fs::write(&path, "{\"schemaVersion\": 7, \"windows\": []}").unwrap();
        let out = load_layout(&path);
        assert_eq!(out.source, "futureVersion");
        assert_eq!(out.layout, WindowLayout::default());

        fs::write(&path, "{\"windows\": []}").unwrap();
        assert_eq!(load_layout(&path).source, "corrupt");

        fs::write(&path, "{\"schemaVersion\": 1, \"windows\": \"x\"}").unwrap();
        assert_eq!(load_layout(&path).source, "corrupt");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_drops_unknown_labels_and_duplicates() {
        let text = r#"{"schemaVersion":1,"windows":[
            {"label":"evil","title":"x"},
            {"label":"desk-win-1","title":"a","role":"widget","bounds":{"x":0,"y":0,"width":-5,"height":10}},
            {"label":"desk-win-1","title":"dup"},
            {"label":"main","title":"Desk Terminal","scaleFactor":0}
        ]}"#;
        let out = parse_layout(text);
        assert_eq!(out.source, "stored");
        let labels: Vec<_> = out
            .layout
            .windows
            .iter()
            .map(|w| w.label.as_str())
            .collect();
        assert_eq!(labels, vec!["main", "desk-win-1"]);
        assert!(out.layout.windows[1].bounds.is_none());
        assert_eq!(out.layout.windows[0].scale_factor, 1.0);
        assert_eq!(out.layout.next_secondary_label(), "desk-win-2");
    }

    #[test]
    fn labels() {
        assert!(is_secondary_label("desk-win-1"));
        assert!(is_secondary_label("desk-win-chart_2"));
        assert!(!is_secondary_label("desk-win-"));
        assert!(!is_secondary_label("desk-win-../x"));
        assert!(!is_secondary_label("main"));
        assert!(is_known_label("main"));
    }

    #[test]
    fn window_on_attached_second_monitor_is_kept() {
        let r = record(
            "desk-win-1",
            WindowBounds::new(2100.0, 100.0, 900.0, 600.0),
            Some("second"),
        );
        let p = place_window(&r, &[primary(), secondary()], 0).unwrap();
        assert!(!p.relocated);
        assert_eq!(p.bounds, r.bounds.unwrap());
    }

    #[test]
    fn window_on_disconnected_monitor_moves_to_primary() {
        let r = record(
            "desk-win-1",
            WindowBounds::new(2100.0, 100.0, 900.0, 600.0),
            Some("second"),
        );
        let p = place_window(&r, &[primary()], 0).unwrap();
        assert!(p.relocated);
        assert_eq!(p.reason, Some("monitorDisconnected"));
        assert_eq!(p.monitor_id.as_deref(), Some("primary"));
        assert!(p.bounds.x >= 0.0 && p.bounds.x + p.bounds.width <= 1920.0);
        assert!(p.bounds.y >= 0.0 && p.bounds.y + p.bounds.height <= 1040.0);
    }

    #[test]
    fn disconnected_monitor_moves_even_if_coordinates_overlap_primary() {
        // Second monitor used to be on the left at negative coordinates; after
        // unplug the OS may remap, but the saved id is gone and geometry is off.
        let r = record(
            "desk-win-2",
            WindowBounds::new(-1800.0, 50.0, 800.0, 600.0),
            Some("left"),
        );
        let p = place_window(&r, &[primary()], 1).unwrap();
        assert!(p.relocated);
        assert!(title_visible(&p.bounds, &[primary()]));
    }

    #[test]
    fn off_screen_window_without_monitor_id_moves_to_primary() {
        let r = record(
            "main",
            WindowBounds::new(5000.0, 5000.0, 1200.0, 800.0),
            None,
        );
        let p = place_window(&r, &[primary(), secondary()], 0).unwrap();
        assert!(p.relocated);
        assert_eq!(p.reason, Some("offScreen"));
        assert!(title_visible(&p.bounds, &[primary()]));
    }

    #[test]
    fn window_with_title_above_screen_moves_to_primary() {
        let r = record(
            "desk-win-1",
            WindowBounds::new(100.0, -400.0, 800.0, 600.0),
            None,
        );
        let p = place_window(&r, &[primary()], 0).unwrap();
        assert!(p.relocated);
        assert!(p.bounds.y >= 0.0);
    }

    #[test]
    fn partially_visible_window_is_kept() {
        let r = record(
            "desk-win-1",
            WindowBounds::new(1700.0, 900.0, 800.0, 600.0),
            Some("primary"),
        );
        let p = place_window(&r, &[primary()], 0).unwrap();
        assert!(!p.relocated);
    }

    #[test]
    fn oversized_window_is_shrunk_to_monitor() {
        let r = record(
            "desk-win-1",
            WindowBounds::new(0.0, 0.0, 3000.0, 2000.0),
            Some("primary"),
        );
        let p = place_window(&r, &[primary()], 0).unwrap();
        assert!(p.relocated);
        assert_eq!(p.reason, Some("tooLarge"));
        assert_eq!(p.bounds.width, 1920.0);
        assert_eq!(p.bounds.height, 1040.0);
    }

    #[test]
    fn left_monitor_with_negative_coordinates_is_valid() {
        let left = MonitorArea {
            id: "left".into(),
            x: -1920.0,
            y: 0.0,
            width: 1920.0,
            height: 1040.0,
            scale_factor: 1.0,
            primary: false,
        };
        let r = record(
            "desk-win-1",
            WindowBounds::new(-1800.0, 20.0, 800.0, 600.0),
            Some("left"),
        );
        let p = place_window(&r, &[primary(), left], 0).unwrap();
        assert!(!p.relocated);
    }

    #[test]
    fn no_monitors_keeps_saved_geometry() {
        let r = record("main", WindowBounds::new(10.0, 10.0, 800.0, 600.0), None);
        let p = place_window(&r, &[], 0).unwrap();
        assert!(!p.relocated);
    }

    #[test]
    fn cascaded_windows_do_not_stack_exactly() {
        let a = cascade_bounds(&[primary()], None, 0).unwrap();
        let b = cascade_bounds(&[primary()], None, 1).unwrap();
        assert_ne!(a, b);
        for bounds in [a, b] {
            assert!(bounds.x >= 0.0 && bounds.x + bounds.width <= 1920.0);
            assert!(bounds.y >= 0.0 && bounds.y + bounds.height <= 1040.0);
        }
    }

    #[test]
    fn physical_to_logical_uses_scale_factor() {
        let m = monitor_area_from_physical("hidpi".into(), (3840, 0), (3840, 2160), 2.0, false);
        assert_eq!(m.x, 1920.0);
        assert_eq!(m.width, 1920.0);
        let b = bounds_from_physical((3840, 200), (1600, 1200), 2.0);
        assert_eq!(b, WindowBounds::new(1920.0, 100.0, 800.0, 600.0));
        let z = bounds_from_physical((10, 10), (100, 100), 0.0);
        assert_eq!(z.x, 10.0);
    }

    #[test]
    fn remove_never_drops_main() {
        let mut layout = WindowLayout::default();
        layout.upsert(record(
            "desk-win-1",
            WindowBounds::new(0.0, 0.0, 500.0, 500.0),
            None,
        ));
        assert!(!layout.remove("main"));
        assert!(layout.remove("desk-win-1"));
        assert_eq!(layout.windows.len(), 1);
    }
}
