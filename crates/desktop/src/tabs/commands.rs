//! Tab IPC. Register only these channels, leaving other services with their owner.
use super::{Action, Error, Host, Orientation, Workspace};
use reqwest::Url;
use serde_json::{Value, json};
use std::path::Path;

pub const CHANNELS: &[&str] = &[
    "yc:tabs-get",
    "yc:tab-new",
    "yc:tab-close",
    "yc:tab-activate",
    "yc:tab-move",
    "yc:tab-pin",
    "yc:tab-duplicate",
    "yc:tab-reopen-closed",
    "yc:tab-set-split",
    "yc:tab-set-orientation",
    "yc:tab-set-zoom",
    "yc:tab-toggle-mute",
];

/// Read from the current host window and invoking frame on each invocation.
/// Bind the session at frame creation. Never take these fields from a message.
pub struct Caller<'a> {
    pub frame_url: &'a str,
    pub local_root: &'a Path,
    pub session: u64,
    pub locked: bool,
    pub manager_ready: bool,
    pub views_ready: bool,
    pub window_ready: bool,
}

pub trait CommandHost: Host {
    /// Return None for a missing, destroyed or foreign frame.
    fn caller(&self) -> Option<Caller<'_>>;
    fn has_view(&self, id: &str) -> bool;
}

fn local_page(url: &Url, root: &Path) -> bool {
    let path = url.path().to_ascii_lowercase();
    if !root.is_absolute()
        || root.parent().is_none()
        || path
            .split('%')
            .skip(1)
            .any(|s| s.len() < 2 || !s.as_bytes()[..2].iter().all(u8::is_ascii_hexdigit))
        || path.contains("%2f")
        || path.contains("%5c")
        || path.contains("%00")
    {
        return false;
    }
    url.to_file_path()
        .ok()
        .and_then(|p| p.strip_prefix(root).ok().map(Path::to_owned))
        .is_some_and(|p| {
            !p.as_os_str().is_empty()
                && p.to_str().is_some_and(|s| !s.starts_with(".."))
                && p.components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
        })
}

impl Workspace {
    pub fn session(&self) -> u64 {
        self.session
    }

    pub(crate) fn trusted(&self, caller: &Caller<'_>) -> bool {
        if caller.locked || caller.session != self.session {
            return false;
        }
        let Ok(url) = Url::parse(caller.frame_url) else {
            return false;
        };
        match url.scheme() {
            "file" => caller.frame_url.starts_with("file:") && local_page(&url, caller.local_root),
            "yosemitecrew-desktop" => {
                matches!(url.host_str(), Some("loading" | "offline" | "welcome"))
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.port().is_none()
            }
            _ => self.allows(caller.frame_url),
        }
    }

    /// An unsuccessful host callback leaves the batch available to Workspace::flush.
    pub fn invoke(
        &mut self,
        channel: &str,
        args: &[Value],
        now: i64,
        host: &mut dyn CommandHost,
    ) -> Value {
        self.request(channel, args, now, host)
            .unwrap_or_else(|error| json!({"ok":false,"error":error}))
    }

    fn request(
        &mut self,
        channel: &str,
        args: &[Value],
        now: i64,
        host: &mut dyn CommandHost,
    ) -> Result<Value, &'static str> {
        if !CHANNELS.contains(&channel) {
            return Err("unknown-channel");
        }
        if channel == "yc:tabs-get" && !args.is_empty() {
            return Err("unexpected-args");
        }
        let caller = host
            .caller()
            .filter(|c| self.trusted(c))
            .ok_or("untrusted-sender")?;
        if !self.pending.is_empty() {
            return Err("handler-failed");
        }
        let manager = caller.manager_ready;
        let views = caller.views_ready;
        match channel {
            "yc:tab-new"
            | "yc:tab-close"
            | "yc:tab-activate"
            | "yc:tab-duplicate"
            | "yc:tab-reopen-closed"
                if !manager || !views || !caller.window_ready =>
            {
                return Err("not-ready");
            }
            "yc:tabs-get" | "yc:tab-move" | "yc:tab-pin" if !manager => {
                return Err("tabs-not-ready");
            }
            "yc:tab-set-split" | "yc:tab-set-zoom" if !manager || !views => {
                return Err("tabs-not-ready");
            }
            "yc:tab-toggle-mute" if !views => return Err("invalid-args"),
            _ => {}
        }
        let first = args.first().unwrap_or(&Value::Null);
        let id = first.as_str();
        let other = args.get(1).unwrap_or(&Value::Null);
        let start;
        let action = match channel {
            "yc:tabs-get" => return Ok(json!(self.state())),
            "yc:tab-new" => {
                start = self.policy.start().to_string();
                Action::Open {
                    url: Some(id.unwrap_or(&start)),
                    title: "",
                    pinned: false,
                }
            }
            "yc:tab-close" => Action::Close(id.ok_or("invalid-id")?),
            "yc:tab-activate" => Action::Select(id.ok_or("invalid-id")?),
            "yc:tab-duplicate" => Action::Duplicate(id.ok_or("invalid-id")?),
            "yc:tab-reopen-closed" => Action::Reopen,
            "yc:tab-move" => {
                let index = other
                    .as_f64()
                    .filter(|x| x.fract() == 0.0)
                    .ok_or("invalid-args")?;
                Action::Move(id.ok_or("invalid-args")?, index as i64)
            }
            "yc:tab-pin" => Action::Pin(
                id.ok_or("invalid-args")?,
                other.as_bool().ok_or("invalid-args")?,
            ),
            "yc:tab-set-zoom" => Action::Zoom(
                id.ok_or("invalid-args")?,
                other.as_f64().ok_or("invalid-args")?,
            ),
            "yc:tab-toggle-mute" => {
                let id = id.ok_or("invalid-args")?;
                if !host.has_view(id) {
                    return Ok(json!({"ok":false}));
                }
                Action::ToggleMute(id)
            }
            "yc:tab-set-orientation" => {
                let mut layout = self.layout;
                layout.orientation = match id {
                    Some("horizontal") => Orientation::Horizontal,
                    Some("vertical") => Orientation::Vertical,
                    _ => return Err("invalid-mode"),
                };
                Action::Resize(layout)
            }
            "yc:tab-set-split" => {
                if !first.is_null() && !id.is_some_and(|i| host.has_view(i)) {
                    return Err("invalid-tab");
                }
                Action::Split(id)
            }
            _ => return Err("unknown-channel"),
        };
        match self.apply_action(action, now, host, true) {
            Ok(())
                if matches!(
                    channel,
                    "yc:tab-new" | "yc:tab-duplicate" | "yc:tab-reopen-closed"
                ) =>
            {
                Ok(json!({"ok":true,"id":self.active}))
            }
            Ok(()) => Ok(json!({"ok":true})),
            Err(Error::UnknownTab | Error::PinnedBoundary)
                if matches!(channel, "yc:tab-pin" | "yc:tab-move" | "yc:tab-toggle-mute") =>
            {
                Ok(json!({"ok":false}))
            }
            Err(Error::UnknownTab) if channel == "yc:tab-set-split" => Err("invalid-tab"),
            Err(Error::UnknownTab) => Err("tab-not-found"),
            Err(Error::NothingClosed) => Err("nothing-to-reopen"),
            Err(Error::Forbidden) => Err("url-not-allowed"),
            Err(_) => Err("handler-failed"),
        }
    }
}
