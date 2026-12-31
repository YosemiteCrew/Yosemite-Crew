//! Window placement, persistence and renderer recovery.
use serde::Serialize;
use serde_json::{Value, value::RawValue};
use std::{collections::BTreeMap, fs, io, path::Path};
use tempfile::NamedTempFile;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub width: f64,
    pub height: f64,
}

pub const DEFAULT_BOUNDS: Bounds = Bounds {
    width: 1440.,
    height: 960.,
};
pub const MIN_WIDTH: f64 = 1024.;
pub const MIN_HEIGHT: f64 = 700.;
pub const MIN_VISIBLE_DRAG_PX: f64 = 80.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Position {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub origin: Position,
    pub size: Bounds,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowState {
    pub width: f64,
    pub height: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    pub is_maximized: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zoom_level: Option<f64>,
}

impl Default for WindowState {
    fn default() -> Self {
        normalize_window_state(&Value::Null, DEFAULT_BOUNDS)
    }
}

// Half-pixel ties go toward positive infinity, including negative zero.
fn pixel(v: f64) -> f64 {
    if v.fract() == -0.5 {
        v.ceil()
    } else {
        v.round()
    }
}

pub fn normalize_window_state(saved: &Value, defaults: Bounds) -> WindowState {
    let number = |key: &str| saved[key].as_f64().filter(|v| v.is_finite());
    let position = number("x").zip(number("y"));
    WindowState {
        width: number("width").map_or(defaults.width, |v| pixel(v).max(MIN_WIDTH)),
        height: number("height").map_or(defaults.height, |v| pixel(v).max(MIN_HEIGHT)),
        x: position.map(|(x, _)| pixel(x)),
        y: position.map(|(_, y)| pixel(y)),
        is_maximized: saved["isMaximized"] == true,
        zoom_level: number("zoomLevel").map(|v| v.clamp(-5., 5.)),
    }
}

/// Discard an unreachable origin while keeping the saved size and zoom.
pub fn clamp_to_visible_displays(mut state: WindowState, areas: &[Rect]) -> WindowState {
    if let (Some(x), Some(y)) = (state.x, state.y)
        && x.is_finite()
        && y.is_finite()
        && !areas.iter().any(|a| {
            x < a.origin.x + a.size.width
                && x + state.width > a.origin.x
                && y < a.origin.y + a.size.height
                && y + state.height > a.origin.y
        })
    {
        state.x = None;
        state.y = None;
    }
    state
}

/// Use the outer edges so a drag can cross a display seam.
pub fn clamp_position_to_work_area(
    p: Position,
    size: Bounds,
    areas: &[Rect],
    margin: Option<f64>,
) -> Position {
    let Some(first) = areas.first() else { return p };
    let margin = margin.unwrap_or(MIN_VISIBLE_DRAG_PX);
    let Position {
        x: mut left,
        y: mut top,
    } = first.origin;
    let mut right = left + first.size.width;
    let mut bottom = top + first.size.height;
    for a in &areas[1..] {
        left = left.min(a.origin.x);
        top = top.min(a.origin.y);
        right = right.max(a.origin.x + a.size.width);
        bottom = bottom.max(a.origin.y + a.size.height);
    }
    Position {
        x: p.x.max(left + margin - size.width).min(right - margin),
        y: p.y.max(top).min(top.max(bottom - margin)),
    }
}

pub fn restore_position_under_cursor(
    maximized: Rect,
    restored: Bounds,
    cursor: Position,
) -> Position {
    let fraction = if maximized.size.width > 0. {
        ((cursor.x - maximized.origin.x) / maximized.size.width).clamp(0., 1.)
    } else {
        0.5
    };
    let offset = (cursor.y - maximized.origin.y).clamp(0., (restored.height - 1.).max(0.));
    Position {
        x: pixel(cursor.x - fraction * restored.width),
        y: pixel(cursor.y - offset),
    }
}

type Fields = BTreeMap<String, Box<RawValue>>;
const KEYS: [&str; 6] = ["width", "height", "x", "y", "isMaximized", "zoomLevel"];

/// A single writer owns this path. Unknown fields retain their original JSON values.
pub struct WindowStateStore<'a> {
    pub path: &'a Path,
    pub warn: fn(&str, &io::Error),
}

impl WindowStateStore<'_> {
    fn read(&self) -> io::Result<Fields> {
        let bytes = fs::read(self.path)?;
        let raw: Box<RawValue> = serde_json::from_slice(&bytes)?;
        if raw.get().starts_with('{') {
            // Do not replace valid JSON if a field name cannot be decoded.
            serde_json::from_str(raw.get()).map_err(io::Error::other)
        } else {
            Ok(Fields::new())
        }
    }

    pub fn load(&self, defaults: Bounds) -> WindowState {
        let mut saved = Value::Null;
        match self.read() {
            Ok(fields) => {
                for key in KEYS {
                    if let Some(raw) = fields.get(key) {
                        saved[key] = serde_json::from_str(raw.get()).unwrap_or_default();
                    }
                }
            }
            Err(e) => (self.warn)("window_state_load_failed", &e),
        }
        normalize_window_state(&saved, defaults)
    }

    pub fn save(&self, state: &WindowState) -> bool {
        self.save_partial(&serde_json::json!(state))
    }

    /// Missing dimensions use the standard size. Omitted position and zoom are cleared.
    pub fn save_partial(&self, state: &Value) -> bool {
        if let Err(e) = self.write(normalize_window_state(state, DEFAULT_BOUNDS)) {
            (self.warn)("window_state_save_failed", &e);
            return false;
        }
        true
    }

    fn write(&self, state: WindowState) -> io::Result<()> {
        let dir = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(dir)?;
        let mut fields = match self.read() {
            Ok(fields) => fields,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::InvalidData
                ) =>
            {
                Fields::new()
            }
            Err(e) => return Err(e),
        };
        for key in KEYS {
            fields.remove(key);
        }
        #[derive(Serialize)]
        struct Document {
            #[serde(flatten)]
            state: WindowState,
            #[serde(flatten)]
            extra: Fields,
        }
        let document = Document {
            state,
            extra: fields,
        };
        let mut tmp = NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut tmp, &document)?;
        tmp.as_file().sync_all()?;
        tmp.persist(self.path)?;
        #[cfg(unix)]
        fs::File::open(dir)?.sync_all()?;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
pub enum WindowEvent {
    Resize,
    Move,
    Close,
    Timer,
}

/// Read at save time. Return no snapshot for a destroyed window and no zoom
/// when the renderer cannot supply it.
pub struct Snapshot {
    pub bounds: Rect,
    pub normal_bounds: Option<Rect>,
    pub maximized: bool,
    pub zoom: Option<f64>,
}

#[derive(Default)]
pub struct WindowManager {
    pending: Option<u64>,
    debounce_ms: Option<u64>,
}

impl WindowManager {
    pub fn new(debounce_ms: u64) -> Self {
        Self {
            pending: None,
            debounce_ms: Some(debounce_ms),
        }
    }

    pub fn deadline(&self) -> Option<u64> {
        self.pending
    }

    /// Dispatch timer events at the pending deadline, using milliseconds.
    /// A returned state is ready to pass to the store.
    pub fn handle(
        &mut self,
        event: WindowEvent,
        now: u64,
        read: impl FnOnce() -> Option<Snapshot>,
    ) -> Option<WindowState> {
        match event {
            WindowEvent::Resize | WindowEvent::Move => {
                self.pending = Some(now.saturating_add(self.debounce_ms.unwrap_or(400)));
                return None;
            }
            WindowEvent::Timer if now < self.pending? => return None,
            WindowEvent::Timer | WindowEvent::Close => self.pending = None,
        }
        let window = read()?;
        let Rect { origin, size } = window.normal_bounds.unwrap_or(window.bounds);
        Some(WindowState {
            width: size.width,
            height: size.height,
            x: Some(origin.x),
            y: Some(origin.y),
            is_maximized: window.maximized,
            zoom_level: window.zoom,
        })
    }
}

pub struct ReloadGuard {
    limit: usize,
    window_ms: i64,
    attempts: Vec<i64>,
}

impl Default for ReloadGuard {
    fn default() -> Self {
        Self::new(3, 30_000)
    }
}

impl ReloadGuard {
    pub fn new(limit: usize, window_ms: i64) -> Self {
        Self {
            limit,
            window_ms,
            attempts: Vec::new(),
        }
    }

    pub fn should_reload(&mut self, mut now: impl FnMut() -> i64) -> bool {
        let cutoff = i128::from(now()) - i128::from(self.window_ms);
        self.attempts.retain(|&t| i128::from(t) > cutoff);
        if self.attempts.len() >= self.limit {
            return false;
        }
        self.attempts.push(now());
        true
    }

    pub fn reset(&mut self) {
        self.attempts.clear();
    }
}

pub fn should_retry_cold_start(url: &str, retried: bool) -> bool {
    !retried && matches!(url, "" | "about:blank")
}

#[derive(Default)]
enum Timer {
    #[default]
    Idle,
    Armed(u64),
    Fired,
}

#[derive(Default)]
pub struct ColdStartWatchdog {
    timer: Timer,
    timeout_ms: Option<u64>,
    retried: bool,
}

impl ColdStartWatchdog {
    pub fn new(timeout_ms: u64) -> Self {
        Self {
            timeout_ms: Some(timeout_ms),
            ..Self::default()
        }
    }

    /// Returns a new deadline only when the shell should schedule a timer.
    pub fn start(&mut self, now: u64) -> Option<u64> {
        if !matches!(self.timer, Timer::Idle) {
            return None;
        }
        let deadline = now.saturating_add(self.timeout_ms.unwrap_or(6000));
        self.timer = Timer::Armed(deadline);
        Some(deadline)
    }

    /// Permit another start without replenishing the one retry.
    pub fn cancel(&mut self) {
        self.timer = Timer::Idle;
    }

    pub fn tick(
        &mut self,
        now: u64,
        mut url: impl FnMut() -> String,
        info: Option<fn(&str, &str)>,
        retry: impl FnOnce(),
    ) {
        if !matches!(self.timer,Timer::Armed(t) if now>=t) {
            return;
        }
        self.timer = Timer::Fired;
        if should_retry_cold_start(&url(), self.retried) {
            self.retried = true;
            if let Some(log) = info {
                log("cold_start_recovered", &url());
            }
            retry();
        }
    }
}
