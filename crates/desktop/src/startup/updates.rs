//! Process lifetime, owned by the native host. No renderer-facing commands.
use super::*;
use crate::tabs::surfaces::Lifetime;
use serde::Serialize;

pub const TRACKER: &str = "rollback-tracker.json";
const WINDOW: u64 = 300_000;

pub trait Store {
    fn now(&self) -> u64;
    fn read(&mut self) -> Option<Vec<u8>>;
    fn write(&mut self, bytes: &[u8]) -> bool;
    fn warn(&mut self, event: &'static str);
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tracker {
    current_version: String,
    crash_count: u64,
    last_crash_timestamp: u64,
    first_crash_timestamp: u64,
    updated_at: u64,
}
pub struct Report {
    pub tracker: Tracker,
    pub reason: String,
    pub rollback_warning: bool,
    pub written: Option<bool>,
}
impl Tracker {
    fn read(s: &mut dyn Store) -> Self {
        let v = s
            .read()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .unwrap_or_default();
        let number = |k: &str| v[k].as_u64().unwrap_or_default();
        Self {
            current_version: v["currentVersion"].as_str().unwrap_or_default().into(),
            crash_count: number("crashCount"),
            last_crash_timestamp: number("lastCrashTimestamp"),
            first_crash_timestamp: number("firstCrashTimestamp"),
            updated_at: if v.is_null() {
                s.now()
            } else {
                number("updatedAt")
            },
        }
    }
    fn save(self, s: &mut dyn Store) -> (Self, bool) {
        let ok = s.write(&serde_json::to_vec_pretty(&self).expect("scalar tracker"));
        (self, ok)
    }
    fn reset(version: &str, s: &mut dyn Store) -> (Self, bool) {
        Self {
            current_version: version.into(),
            crash_count: 0,
            last_crash_timestamp: 0,
            first_crash_timestamp: 0,
            updated_at: s.now(),
        }
        .save(s)
    }
    pub fn record(version: &str, s: &mut dyn Store) -> (Self, bool) {
        let mut t = Self::read(s);
        let now = s.now();
        if t.current_version != version || now.saturating_sub(t.last_crash_timestamp) > WINDOW {
            t.current_version = version.into();
            t.crash_count = 0;
            t.first_crash_timestamp = now;
        }
        t.crash_count = t.crash_count.saturating_add(1);
        t.last_crash_timestamp = now;
        t.updated_at = now;
        t.save(s)
    }
    pub fn decision(&self, version: &str, s: &dyn Store) -> (bool, String) {
        if self.current_version != version {
            return (false, "version-changed".into());
        }
        if self.crash_count < 3 {
            return (false, "crash-threshold-not-met".into());
        }
        if s.now().saturating_sub(self.first_crash_timestamp) < WINDOW {
            return (
                true,
                format!(
                    "crashed {} times within 300s after update",
                    self.crash_count
                ),
            );
        }
        (false, "crash-window-expired".into())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Beta,
    Latest,
}
pub fn channel(version: &str, managed: Option<&str>, preferred: Option<Channel>) -> Channel {
    if let Some(raw) = managed.filter(|v| !v.trim().is_empty()) {
        return if raw.eq_ignore_ascii_case("beta") {
            Channel::Beta
        } else {
            Channel::Latest
        };
    }
    if let Some(c) = preferred {
        return c;
    }
    let v = version.trim().to_ascii_lowercase();
    if let Some((core, suffix)) = v.split_once("-beta") {
        let mut parts = core.split('.');
        if (suffix.is_empty() || suffix.starts_with(['.', '-']))
            && (0..3).all(|_| {
                parts
                    .next()
                    .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            })
            && parts.next().is_none()
        {
            return Channel::Beta;
        }
    }
    Channel::Latest
}

pub struct Config<'a> {
    pub packaged: bool,
    pub disable: Option<&'a str>,
    pub managed: Option<&'a str>,
    /// Current validated updateChannel. None means no preference.
    pub preferred: Option<Channel>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Ticket {
    key: Key,
    owner: Lifetime,
    id: Key,
    channel: Channel,
    fallback: Option<Channel>,
}
#[derive(Clone, Copy)]
pub enum Signal {
    Downloaded,
    Current,
    Available,
    Error,
}
#[derive(Clone, Copy)]
pub enum Operation {
    Channel(Channel),
    AllowPrerelease(bool),
    AutoDownload,
    InstallOnQuit,
    Listen(Signal),
    Once(Signal),
    CheckAndNotify,
    Check,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dialog {
    #[serde(rename = "type")]
    kind: &'static str,
    buttons: &'static [&'static str],
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    default_id: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cancel_id: Option<u8>,
}
fn info(message: &str, detail: &str) -> Dialog {
    Dialog {
        kind: "info",
        buttons: &["OK"],
        message: message.into(),
        detail: Some(detail.into()),
        default_id: None,
        cancel_id: None,
    }
}
fn failure() -> Dialog {
    Dialog {
        kind: "error",
        ..info(
            "Could not check for updates.",
            "Please check your internet connection and try again later.",
        )
    }
}
fn label(v: Option<&str>) -> Option<&str> {
    v.filter(|v| {
        !v.is_empty()
            && v.len() <= 128
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))
    })
}

pub enum UpdateEvent<'a> {
    Downloaded(u64, Option<&'a str>),
    Current(Option<&'a str>),
    Available(Option<&'a str>),
    Error,
    Rejected,
    Reply(Option<u32>),
}
/// Schedule only. Bind callbacks to this ticket, retire partial registrations
/// on failure, and queue early events until publication.
/// Keep each restart tied to the release the user accepted.
pub trait Port {
    fn config(&self) -> Config<'_>;
    fn schedule(&mut self, t: Ticket, op: Operation) -> bool;
    fn dialog(&mut self, d: Dialog, reply: Option<Ticket>) -> bool;
    fn log(&mut self, event: &'static str);
    fn verified(&self, check: Ticket, receipt: u64) -> bool;
    /// Atomically recheck the same verified artifact before requesting restart.
    fn restart(&mut self, check: Ticket, receipt: u64) -> bool;
}
pub trait Bridge: controls::Native {
    fn updater(&mut self) -> (&mut Updates, &mut dyn Port);
}
pub struct Updates {
    version: String,
    closed: bool,
    auto: Option<Ticket>,
    manual: Option<Ticket>,
    prompt: Option<(Ticket, u64)>,
}
impl Updates {
    /// Once before window creation. Evaluate the original count, then carry
    /// forward only a nonzero count. A warning never performs a downgrade.
    pub fn launch(version: &str, s: &mut dyn Store) -> (Self, Report) {
        let prior = Tracker::read(s);
        let (rollback_warning, reason) = prior.decision(version, s);
        let (tracker, written) = if rollback_warning {
            s.warn("rollback_triggered");
            (prior, None)
        } else {
            let (t, ok) = if prior.crash_count > 0 {
                s.warn("previous_session_crashed");
                Tracker::record(version, s)
            } else {
                Tracker::reset(version, s)
            };
            (t, Some(ok))
        };
        (
            Self {
                version: version.into(),
                closed: false,
                auto: None,
                manual: None,
                prompt: None,
            },
            Report {
                tracker,
                reason,
                rollback_warning,
                written,
            },
        )
    }
    /// Only on will-quit, never on a cancellable quit request.
    pub fn clean_exit(&mut self, s: &mut dyn Store) -> bool {
        if self.closed {
            return false;
        }
        self.closed = true;
        self.auto = None;
        self.manual = None;
        self.prompt = None;
        Tracker::reset(&self.version, s).1
    }
    /// From Host::apply. Background failures never abort window startup.
    pub fn step(&mut self, key: Key, owner: Lifetime, step: &Step, p: &mut dyn Port) -> bool {
        let Step::Updates(pref) = step else {
            return false;
        };
        if self.closed {
            return false;
        }
        self.auto = None;
        self.manual = None;
        self.prompt = None;
        let c = p.config();
        if c.packaged && c.disable != Some("1") {
            let fallback = match pref.as_str() {
                "latest" => Some(Channel::Latest),
                "beta" => Some(Channel::Beta),
                _ => None,
            };
            let ch = channel(&self.version, c.managed, c.preferred.or(fallback));
            self.start(key, owner, ch, fallback, false, p);
        }
        true
    }
    /// From the trusted menu adapter after the normal menu guard.
    pub fn menu(&mut self, t: palette::Surface, e: &menu::MenuEffect, p: &mut dyn Port) -> bool {
        if self.closed || !matches!(e, menu::MenuEffect::CheckForUpdates) {
            return false;
        }
        self.manual = None;
        let c = p.config();
        if !c.packaged {
            return p.dialog(
                info(
                    "Updates are only available in the installed app.",
                    "Run the packaged Yosemite Crew PIMS app to receive updates.",
                ),
                None,
            );
        }
        self.start(
            t.key,
            t.owner,
            channel(&self.version, c.managed, c.preferred),
            None,
            true,
            p,
        )
    }
    fn start(
        &mut self,
        key: Key,
        owner: Lifetime,
        ch: Channel,
        fallback: Option<Channel>,
        manual: bool,
        p: &mut dyn Port,
    ) -> bool {
        use Operation::*;
        use Signal::*;
        let t = Ticket {
            key,
            owner,
            id: Key::fresh(),
            channel: ch,
            fallback,
        };
        let tail: &[_] = if manual {
            &[Once(Current), Once(Available), Once(Error), Check]
        } else {
            &[
                AutoDownload,
                InstallOnQuit,
                Listen(Downloaded),
                Listen(Error),
                CheckAndNotify,
            ]
        };
        let ops = [Channel(ch), AllowPrerelease(ch == self::Channel::Beta)];
        if !ops
            .into_iter()
            .chain(tail.iter().copied())
            .all(|o| p.schedule(t, o))
        {
            if manual {
                p.log("manual_update_setup_unavailable");
                return p.dialog(failure(), None);
            }
            p.log("update_setup_unavailable");
            return false;
        }
        if manual {
            self.manual = Some(t)
        } else {
            self.auto = Some(t)
        }
        true
    }
    fn handle(&mut self, t: Ticket, event: UpdateEvent<'_>, p: &mut dyn Port) -> Result {
        use UpdateEvent::*;
        let c = p.config();
        if !c.packaged || channel(&self.version, c.managed, c.preferred.or(t.fallback)) != t.channel
        {
            return Err(super::Error::Stale);
        }
        let ok = if self.manual == Some(t) {
            let dialog = match event {
                Current(v) => Dialog {
                    detail: label(v).map(|v| format!("Version {v}.")),
                    ..info("Yosemite Crew PIMS is up to date.", "")
                },
                Available(v) => info(
                    &format!(
                        "Version{} is available.",
                        label(v).map(|v| format!(" {v}")).unwrap_or_default()
                    ),
                    "It will download in the background and you’ll be prompted to restart when it’s ready.",
                ),
                Error => {
                    p.log("manual_update_check_failed");
                    failure()
                }
                Rejected => {
                    self.manual = None;
                    p.log("manual_update_check_rejected");
                    return Ok(());
                }
                _ => return Err(super::Error::Stale),
            };
            self.manual = None;
            p.dialog(dialog, None)
        } else if self.auto == Some(t) && c.disable != Some("1") {
            match event {
                Error => {
                    p.log("update_background_error");
                    true
                }
                Rejected => {
                    p.log("update_check_failed");
                    true
                }
                Downloaded(receipt, v) => {
                    self.prompt = None;
                    if !p.verified(t, receipt) {
                        return Err(super::Error::Stale);
                    }
                    p.log("update_downloaded");
                    let suffix = label(v).map(|v| format!(" ({v})")).unwrap_or_default();
                    let d = Dialog {
                        buttons: &["Restart Now", "Later"],
                        default_id: Some(0),
                        cancel_id: Some(1),
                        ..info(
                            &format!("A new version of Yosemite Crew PIMS{suffix} is ready."),
                            "Restart the app to finish updating. Your session stays signed in.",
                        )
                    };
                    let reply = Ticket {
                        id: Key::fresh(),
                        ..t
                    };
                    let sent = p.dialog(d, Some(reply));
                    if sent {
                        self.prompt = Some((reply, receipt))
                    } else {
                        p.log("update_restart_prompt_failed")
                    }
                    sent
                }
                _ => return Err(super::Error::Stale),
            }
        } else if let (Some((reply, receipt)), Reply(answer), Some(check)) =
            (self.prompt, event, self.auto)
        {
            if t != reply || c.disable == Some("1") {
                return Err(super::Error::Stale);
            }
            self.prompt = None;
            match answer {
                Some(0) => {
                    if !p.verified(check, receipt) {
                        return Err(super::Error::Stale);
                    }
                    let accepted = p.restart(check, receipt);
                    if !accepted {
                        p.log("update_restart_prompt_failed")
                    }
                    accepted
                }
                Some(_) => true,
                None => {
                    p.log("update_restart_prompt_failed");
                    false
                }
            }
        } else {
            return Err(super::Error::Stale);
        };
        ok.then_some(()).ok_or(super::Error::Host)
    }
}
impl<S: Storage> Desktop<S> {
    pub fn update_event(&self, t: Ticket, event: UpdateEvent<'_>, host: &mut dyn Bridge) -> Result {
        if self.palette_target(t.key, host)?.owner != t.owner {
            return Err(Error::Stale);
        }
        let (agent, port) = host.updater();
        agent.handle(t, event, port)
    }
}
