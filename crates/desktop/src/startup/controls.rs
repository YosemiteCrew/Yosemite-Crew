//! Host-only dispatch. Never deserialize the target, binding or caller.
use super::*;
use crate::tabs::{commands::Caller, surfaces::Lifetime};
use serde_json::{Map, json};

const DRAG: &str = "yc:window-drag-by";
const MIN: &str = "yc:window-minimize";
const MAX: &str = "yc:window-toggle-maximize";
const CLOSE: &str = "yc:window-close";
const HELP: &str = "yc:show-cheatsheet";
const GET: &str = "yc:get-app-version";
const LAST: &str = "yc:get-last-seen-version";
const SET: &str = "yc:set-last-seen-version";
const DISMISS: &str = "yc:dismiss-whats-new";
pub const SEND: &[&str] = &[DRAG, MIN, MAX, CLOSE];
pub const INVOKE: &[&str] = &[HELP, GET, LAST, SET, DISMISS];

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    pub lifetime: Lifetime,
    pub contents: u64,
    pub document: u64,
}
/// Capture at message receipt, before queuing it. Advance the document
/// even for same-URL reloads. Bind the caller to the original partition.
#[derive(Clone, Copy)]
pub struct Binding {
    key: Key,
    frame: Frame,
    epoch: Key,
    trusted: bool,
    pub(super) palette: Option<palette::Surface>,
    pub(super) context: Option<settings::Context>,
}
impl Binding {
    pub fn target(self) -> (Key, Frame) {
        (self.key, self.frame)
    }
}
#[derive(Debug, PartialEq)]
pub enum Control {
    Move(f64, f64),
    Minimize,
    ToggleMaximize,
    Close,
    Overlay(u64),
    OpenSheet(u64),
}
pub type Settings = Map<String, Value>;
/// Serialize on the window owner. Resolve only the originating live frame.
/// Revalidate the binding atomically at native effects and settings commit.
/// OpenSheet queues a fixed native message. Never evaluate renderer code.
pub trait Native: Host {
    /// Return the original live main surface and current active URL.
    /// No adapter means no palette access. Never derive either from IPC.
    fn palette(&self, _key: Key, _view: u64) -> Option<(palette::Surface, &str)> {
        None
    }
    fn palette_effect(&mut self, _target: palette::Surface, _effect: palette::Op) -> bool {
        false
    }
    /// Stable for this registration. A mounted adapter shares the profile
    /// settings store with version commands, including during startup.
    fn appearance(&self) -> Option<&dyn settings::Appearance> {
        None
    }
    fn frame(&self, key: Key, partition: &str) -> Option<(Frame, Caller<'_>)>;
    fn control(&mut self, source: Binding, op: Control) -> bool;
    fn version(&self) -> Result<String>;
    /// None means no store. Refresh for reads, use normalized cached values
    /// (loading if absent) for partial saves. Preserve unrelated preferences.
    fn settings(&self, refresh: bool) -> Result<Option<Settings>>;
    fn replace_settings(&mut self, source: Binding, old: &Settings, next: Settings) -> bool;
    /// Return the live chrome generation for this window's current bar.
    fn chrome(&self, key: Key, bar: u64) -> Option<u64>;
}
pub(super) fn failure(reason: &str) -> Value {
    json!({"ok":false,"error":reason})
}
fn applied(ok: bool) -> Result {
    ok.then_some(()).ok_or(Error::Host)
}
impl<S: Storage> Desktop<S> {
    pub fn bind_controls(&self, key: Key, h: &dyn Native) -> Result<Binding> {
        if !self.live(key, h)?.batch.steps.is_empty() {
            return Err(Error::Busy);
        }
        self.inspect_control(key, h)
    }
    fn inspect_control(&self, key: Key, h: &dyn Native) -> Result<Binding> {
        let w = self.live(key, h)?;
        if self.revoked
            || self.closing
            || self.idle.is_some()
            || h.locked()
            || !w.published
            || (!self.signed_in && w.page != Page::Welcome)
            || read(&self.storage, FileKind::Locked)?.is_some()
            || self.signed_in
                != read(&self.storage, FileKind::Hint)?
                    .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                    .is_some_and(|v| v["signedIn"] == true)
        {
            return Err(Error::Stale);
        }
        let (frame, caller) = h.frame(key, self.policy.partition()).ok_or(Error::Stale)?;
        let context = h
            .appearance()
            .map(|a| a.context(key, w.active().map_or(0, |t| t.view)));
        if context.is_some_and(|c| {
            c.owner != frame.lifetime || c.target.is_some_and(|t| t.lifetime != c.owner)
        }) {
            return Err(Error::Stale);
        }
        Ok(Binding {
            palette: h
                .palette(key, w.active().map_or(0, |t| t.view))
                .map(|pair| pair.0),
            context,
            key,
            frame,
            epoch: w.control_epoch,
            trusted: caller.window_ready && w.tabs.trusted(&caller),
        })
    }
    fn current_control(&self, b: Binding, h: &dyn Native) -> Result<bool> {
        let now = self.bind_controls(b.key, h)?;
        if now.frame != b.frame || now.epoch != b.epoch || now.context != b.context {
            return Err(Error::Stale);
        }
        Ok(b.trusted && now.trusted)
    }
    /// Fire and forget. A local host failure is observable only by the adapter.
    pub fn send_control(&self, b: Binding, id: &str, args: &[Value], h: &mut dyn Native) -> Result {
        if !self.current_control(b, h)? {
            return Ok(());
        }
        let op = match (id, args) {
            (DRAG, [x, y, ..]) => {
                let (Some(dx), Some(dy)) = (x.as_f64(), y.as_f64()) else {
                    return Ok(());
                };
                if !dx.is_finite() || !dy.is_finite() || (dx == 0. && dy == 0.) {
                    return Ok(());
                }
                Control::Move(dx, dy)
            }
            (MIN, []) => Control::Minimize,
            (MAX, []) => Control::ToggleMaximize,
            (CLOSE, []) => Control::Close,
            _ => return Ok(()),
        };
        applied(h.control(b, op))
    }
    /// Err suppresses delivery to a stale document. The adapter must not
    /// redirect a reply to the current frame after navigation.
    pub fn invoke_control(
        &mut self,
        b: Binding,
        id: &str,
        args: &[Value],
        now: u64,
        h: &mut dyn Native,
    ) -> Result<Value> {
        let trusted = self.current_control(b, h)?;
        if palette::CHANNELS.contains(&id) {
            let reply = self.palette_request(b, id, args, now, h, trusted)?;
            // The action may have intentionally changed the active tab or
            // closed its sender. Only the original document can receive a reply.
            if trusted {
                let after = self.inspect_control(b.key, h)?;
                if !after.trusted || after.frame != b.frame || after.epoch != b.epoch {
                    return Err(Error::Stale);
                }
            }
            return Ok(reply);
        }
        if !INVOKE.contains(&id) && !settings::CHANNELS.contains(&id) {
            return Ok(failure("unknown-channel"));
        }
        if id != SET && id != settings::SET && !args.is_empty() {
            return Ok(failure("unexpected-args"));
        }
        if !trusted {
            return Ok(failure("untrusted-sender"));
        }
        let result = self.run_control(b, id, args, now, h);
        let after = self.inspect_control(b.key, h)?;
        if !after.trusted
            || after.frame != b.frame
            || after.epoch != b.epoch
            || (id != DISMISS && after.context != b.context)
        {
            return Err(Error::Stale);
        }
        match result {
            Err(Error::Stale) => Err(Error::Stale),
            Err(_) => Ok(failure("handler-failed")),
            ok => ok,
        }
    }
    pub(super) fn guard_control(&self, b: Binding, h: &dyn Native) -> Result {
        self.current_control(b, h)?
            .then_some(())
            .ok_or(Error::Stale)
    }
    fn run_control(
        &mut self,
        b: Binding,
        id: &str,
        args: &[Value],
        now: u64,
        h: &mut dyn Native,
    ) -> Result<Value> {
        let key = b.key;
        match id {
            settings::GET | settings::SET | settings::APPLY => {
                return self.settings_request(b, id, args, h);
            }
            GET => return h.version().map(Value::String),
            LAST => {
                if let Some(c) = b.context {
                    return if c.ready {
                        self.version_read()
                    } else {
                        Ok(json!(""))
                    };
                }
                return Ok(Value::String(
                    h.settings(true)?
                        .and_then(|s| s.get("lastSeenVersion")?.as_str().map(str::to_owned))
                        .unwrap_or_default(),
                ));
            }
            HELP => {
                let w = self.live(key, h)?;
                let bar = w.bar;
                if w.entered
                    && let Some(view) = h.chrome(key, bar)
                {
                    self.guard_control(b, h)?;
                    applied(h.control(b, Control::Overlay(view)))?;
                    self.guard_control(b, h)?;
                    if h.chrome(key, bar) != Some(view) {
                        return Err(Error::Stale);
                    }
                    applied(h.control(b, Control::OpenSheet(view)))?;
                }
            }
            _ => {
                if let Some(c) = b.context {
                    if c.ready {
                        let version = if id == DISMISS {
                            h.version()?
                        } else {
                            args.first()
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .into()
                        };
                        self.version_save(b, h, &version)?;
                    }
                } else if let Some(old) = h.settings(false)? {
                    let value = if id == DISMISS {
                        h.version()?
                    } else {
                        args.first()
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .into()
                    };
                    let mut next = old.clone();
                    next.insert("lastSeenVersion".into(), Value::String(value));
                    self.guard_control(b, h)?;
                    applied(h.replace_settings(b, &old, next))?;
                }
                if id == DISMISS {
                    self.guard_control(b, h)?;
                    self.pending_page = None;
                    if let Some(tab) = self.live(key, h)?.active() {
                        applied(h.apply(
                            key,
                            &self.policy,
                            &Step::Load(tab.view, self.policy.start().clone()),
                        ))?;
                    } else {
                        self.handle(key, Event::Enter, now, h)?;
                    }
                }
            }
        }
        Ok(json!({"ok":true}))
    }
}
