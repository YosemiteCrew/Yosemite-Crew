//! Preferences share the profile's pinned, single-writer storage. Native
//! implementations must serialize callbacks and check the exact target at use.
use super::{
    controls::{Binding, Frame, Native, Settings},
    *,
};
use crate::tabs::surfaces::Lifetime;
use serde_json::json;

pub(super) const GET: &str = "yc:get-settings";
pub(super) const SET: &str = "yc:set-settings";
pub(super) const APPLY: &str = "yc:apply-theme";
pub const CHANNELS: &[&str] = &[GET, SET, APPLY];

const KEYS: [&str; 13] = [
    "updateChannel",
    "idleLockMinutes",
    "telemetryOptIn",
    "theme",
    "openAtLogin",
    "notificationsEnabled",
    "dndStart",
    "dndEnd",
    "biometricLockEnabled",
    "accentColor",
    "fontScale",
    "telehealthProvider",
    "lastSeenVersion",
];
pub const PALETTE: [&str; 10] = [
    "#3b87ec", "#6c5ce7", "#e74c3c", "#e67e22", "#f39c12", "#27ae60", "#1abc9c", "#3498db",
    "#9b59b6", "#34495e",
];
fn defaults() -> Settings {
    KEYS.into_iter()
        .zip([
            json!("beta"),
            json!(0),
            json!(false),
            json!("system"),
            json!(false),
            json!(true),
            json!("22:00"),
            json!("07:00"),
            json!(false),
            json!(PALETTE[0]),
            json!(1),
            json!("getstream"),
            json!(""),
        ])
        .map(|(k, v)| (k.to_owned(), v))
        .collect()
}
fn time(s: &str) -> bool {
    matches!(
        s.as_bytes(),
        [b'0'..=b'1', b'0'..=b'9', b':', b'0'..=b'5', b'0'..=b'9']
            | [b'2', b'0'..=b'3', b':', b'0'..=b'5', b'0'..=b'9']
    )
}
pub fn clamp_scale(n: f64) -> f64 {
    (n * 4.).round().clamp(2., 8.) / 4.
}
pub fn valid_scale(n: f64) -> bool {
    (0.5..=2.).contains(&n)
}
fn checked(k: &str, v: &Value) -> Option<Value> {
    let valid = match k {
        "updateChannel" => matches!(v.as_str(), Some("latest" | "beta")),
        "theme" => matches!(v.as_str(), Some("system" | "light" | "dark")),
        "telehealthProvider" => v == "getstream",
        "lastSeenVersion" => v.is_string(),
        "dndStart" | "dndEnd" => v.as_str().is_some_and(time),
        "accentColor" => v
            .as_str()
            .and_then(|s| s.strip_prefix('#'))
            .is_some_and(|s| s.len() == 6 && s.bytes().all(|c| c.is_ascii_hexdigit())),
        "idleLockMinutes" => {
            let n = v.as_f64()?;
            return (n >= 0.).then(|| json!(n.round().min(1440.) as u32));
        }
        "fontScale" => {
            let n = v.as_f64()?;
            return valid_scale(n).then(|| json!(clamp_scale(n)));
        }
        _ => v.is_boolean(),
    };
    valid.then(|| v.clone())
}
// Normalize after the partial overwrites the cached fields. A refused key
// explicitly present in the patch falls back to its default, not its old value.
fn merge(previous: Settings, partial: &Settings) -> (Settings, Vec<&'static str>) {
    let mut rejected = Vec::new();
    let mut values = defaults();
    for k in KEYS {
        if let Some(value) = partial.get(k).or_else(|| previous.get(k)) {
            if let Some(v) = checked(k, value) {
                values.insert(k.into(), v);
            } else if partial.contains_key(k) {
                rejected.push(k)
            }
        }
    }
    (values, rejected)
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    System,
    Light,
    Dark,
}
impl Mode {
    pub fn background(self, system_dark: bool) -> &'static str {
        if self == Self::Dark || (self == Self::System && system_dark) {
            "#2f271e"
        } else {
            "#f7f3ec"
        }
    }
}
pub fn theme_css(color: &str) -> String {
    let safe = PALETTE
        .into_iter()
        .find(|c| *c == color)
        .unwrap_or(PALETTE[0]);
    format!(":root {{\n  --yc-accent: {safe};\n}}")
}
/// Native owner and active contents are resolved separately from the sender.
/// None means there is no live main target. Rotate on document replacement.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Context {
    pub owner: Lifetime,
    pub ready: bool,
    pub target: Option<Frame>,
}
pub enum Effect<'a> {
    Apply {
        values: &'a Settings,
        mode: Mode,
        background: &'static str,
    },
    Zoom(f64),
    Accent(&'a str),
}
pub trait Appearance {
    fn context(&self, key: Key, active_view: u64) -> Context;
    fn system_dark(&self) -> bool;
    /// False means synchronous refusal. CSS insertion alone is best effort.
    fn deliver(&self, source: Binding, target: Frame, effect: Effect<'_>) -> bool;
}

struct Snapshot {
    bytes: Option<Vec<u8>>,
    values: Settings,
}
impl<S: Storage> Desktop<S> {
    fn snapshot_settings(&self) -> Result<Snapshot> {
        let bytes = read(&self.storage, FileKind::Settings)?;
        let raw = bytes
            .as_deref()
            .and_then(|v| serde_json::from_slice::<Settings>(v).ok())
            .unwrap_or_default();
        Ok(Snapshot {
            bytes,
            values: merge(Settings::new(), &raw).0,
        })
    }
    fn persist_settings(
        &self,
        b: Binding,
        h: &dyn Native,
        old: Snapshot,
        values: &Settings,
    ) -> Result {
        let bytes = serde_json::to_vec_pretty(values).map_err(|_| Error::Storage)?;
        self.guard_control(b, h)?;
        if read(&self.storage, FileKind::Settings)? != old.bytes {
            return Err(Error::Storage);
        }
        self.replace(FileKind::Settings, Some(&bytes))?;
        if read(&self.storage, FileKind::Settings)?.as_deref() != Some(&bytes) {
            return Err(Error::Storage);
        }
        self.guard_control(b, h)
    }
    pub(super) fn version_read(&self) -> Result<Value> {
        Ok(self.snapshot_settings()?.values["lastSeenVersion"].clone())
    }
    pub(super) fn version_save(&self, b: Binding, h: &dyn Native, version: &str) -> Result {
        let old = self.snapshot_settings()?;
        let mut next = old.values.clone();
        next.insert("lastSeenVersion".into(), json!(version));
        self.persist_settings(b, h, old, &next)
    }
    pub(super) fn settings_request(
        &self,
        b: Binding,
        id: &str,
        args: &[Value],
        h: &dyn Native,
    ) -> Result<Value> {
        let fail = |e: &str| json!({"ok":false,"error":e});
        let Some(c) = b.context else {
            return Ok(fail(if id == APPLY {
                "no-window"
            } else {
                "settings-not-ready"
            }));
        };
        if id != APPLY && !c.ready {
            return Ok(fail("settings-not-ready"));
        }
        if id == GET {
            return Ok(json!({"ok":true,"settings":self.snapshot_settings()?.values}));
        }
        let partial = if id == SET {
            let Some(input) = args.first().and_then(Value::as_object) else {
                return Ok(fail("invalid-settings"));
            };
            Some(input)
        } else {
            None
        };
        let Some(target) = c.target else {
            return Ok(fail("no-window"));
        };
        let native = h.appearance().ok_or(Error::Stale)?;
        if let Some(partial) = partial {
            let old = self.snapshot_settings()?;
            let (values, rejected) = merge(old.values.clone(), partial);
            let mode = match values["theme"].as_str() {
                Some("dark") => Mode::Dark,
                Some("light") => Mode::Light,
                _ => Mode::System,
            };
            let background = mode.background(native.system_dark());
            self.persist_settings(b, h, old, &values)?;
            if !native.deliver(
                b,
                target,
                Effect::Apply {
                    values: &values,
                    mode,
                    background,
                },
            ) {
                return Err(Error::Host);
            }
            return Ok(json!({"ok":true,"settings":values,"rejected":rejected}));
        }
        let values = if c.ready {
            self.snapshot_settings()?.values
        } else {
            defaults()
        };
        let css = theme_css(values["accentColor"].as_str().unwrap());
        let zoom = values["fontScale"].as_f64().unwrap() - 1.;
        self.guard_control(b, h)?;
        if !native.deliver(b, target, Effect::Zoom(zoom)) {
            return Err(Error::Host);
        }
        self.guard_control(b, h)?;
        let _ = native.deliver(b, target, Effect::Accent(&css));
        Ok(json!({"ok":true}))
    }
}
