#![cfg(unix)]
use reqwest::Url;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt};
use tempfile::TempDir;
use yc_desktop::{
    navigation::Navigation,
    startup::{idle::*, *},
    tabs::{Action, Effect, Event as View, Orientation},
    window::Snapshot,
};

const HOME: &str = "https://clinic.example/start";
const OLD: &str = "https://clinic.example/previous";
const LOCK: &str = "idle-locked";
const SESSION: &str = "tab-session.json";
const HINT: &str = "auth-hint.json";
type App = Desktop<Profile>;

struct Fake {
    view: u64,
    epoch: Option<u64>,
    online: bool,
    owner: u64,
    external: bool,
    platform: Platform,
    minutes: f64,
    cap: Option<&'static str>,
    seconds: u64,
    bio: bool,
    dock: bool,
    screen: Option<Screen>,
    prompt: Option<Ticket>,
    clear: Option<Ticket>,
    paint: Option<Ticket>,
    log: Vec<&'static str>,
    fail: &'static str,
    restore: Vec<(u64, bool)>,
    restored_minimized: bool,
    loads: Vec<String>,
    covered: bool,
}
impl Host for Fake {
    fn principal(&self) -> u64 {
        self.owner
    }
    fn locked(&self) -> bool {
        self.external
    }
    fn apply(&mut self, _: Key, _: &Navigation, op: &Step) -> bool {
        let name = match op {
            Step::ClearSession => "cold-clear",
            Step::Load(_, url) => {
                self.loads.push(url.to_string());
                "load"
            }
            Step::Focus => "focus",
            Step::Cover => "cover",
            Step::Show => "show",
            Step::DestroyAll => "destroy",
            Step::Tab(Effect::Reset) => "reset",
            Step::Tab(Effect::Welcome) => "welcome",
            Step::Tab(Effect::Create { view, .. }) => {
                self.view = *view;
                "create"
            }
            Step::TabBar(_) => "bar",
            _ => return true,
        };
        self.log.push(name);
        self.fail != name
    }
    fn snapshot(&self) -> Option<Snapshot> {
        None
    }
    fn show_cached(&mut self, _: Key, _: &str) -> bool {
        false
    }
}
impl Native for Fake {
    fn platform(&self) -> Platform {
        self.platform
    }
    fn sample(&self) -> Sample<'_> {
        Sample {
            minutes: self.minutes,
            managed: self.cap,
            biometric: self.bio,
            idle_seconds: self.seconds,
        }
    }
    fn others(&self) -> Vec<Auxiliary> {
        vec![
            aux(1, false),
            aux(2, true),
            Auxiliary {
                id: 3,
                visible: false,
                minimized: false,
            },
        ]
    }
    fn main_minimized(&self) -> bool {
        self.dock
    }
    fn perform(&mut self, _: Key, op: Operation) -> bool {
        let name = match op {
            Operation::Seal => {
                self.covered = true;
                "seal"
            }
            Operation::Hide(_) => "hide",
            Operation::DockHide(Some(_)) => "dock-other",
            Operation::DockHide(None) => "dock-main",
            Operation::CloseTools => "tools",
            Operation::Mount(s) => {
                self.screen = Some(s);
                "mount"
            }
            Operation::RaiseAndFocus(s) => {
                assert_eq!(self.screen, Some(s));
                "raise"
            }
            Operation::Uncover => "uncover",
            Operation::Unmount(_) => "unmount",
            Operation::Prompt(t) => {
                self.prompt = Some(t);
                "prompt"
            }
            Operation::CancelPrompt(_) => "cancel",
            Operation::Failed(_) => "failed",
            Operation::CloseOthers => "close-others",
            Operation::Clear(t) => {
                self.clear = Some(t);
                "clear"
            }
            Operation::AwaitPaint(t) => {
                self.paint = Some(t);
                "paint"
            }
            Operation::Release {
                restore,
                main_minimized,
                ..
            } => {
                if self.fail != "release" {
                    self.restore = restore;
                    self.restored_minimized = main_minimized;
                    self.covered = false;
                }
                "release"
            }
        };
        self.log.push(name);
        self.fail != name
    }
}
fn aux(id: u64, minimized: bool) -> Auxiliary {
    Auxiliary {
        id,
        visible: !minimized,
        minimized,
    }
}
fn fake() -> Fake {
    Fake {
        owner: 5,
        view: 0,
        epoch: Some(1),
        online: false,
        external: false,
        platform: Platform::Mac { available: true },
        minutes: 5.,
        cap: None,
        seconds: 300,
        bio: true,
        dock: false,
        screen: None,
        prompt: None,
        clear: None,
        paint: None,
        log: vec![],
        fail: "",
        restore: vec![],
        restored_minimized: false,
        loads: vec![],
        covered: false,
    }
}
fn fixture() -> TempDir {
    let d = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(std::env::temp_dir().canonicalize().unwrap())
        .unwrap();
    fs::write(d.path().join(HINT), r#"{"signedIn":true}"#).unwrap();
    fs::write(
        d.path().join(SESSION),
        json!({"tabs":[{"title":"old","url":OLD}]}).to_string(),
    )
    .unwrap();
    d
}
fn app(d: &TempDir) -> App {
    let policy = Navigation::from_settings(|k| (k == "YC_DESKTOP_START_URL").then(|| HOME.into()));
    Desktop::new(
        Profile::bind(d.path()).unwrap(),
        5,
        policy,
        Url::parse("file:///app/offline.html").unwrap(),
    )
    .unwrap()
}
fn open(w: &mut App, h: &mut Fake) -> Key {
    w.open(
        Launch {
            saved: &Value::Null,
            displays: &[],
            version: "2",
            last_seen: "2",
            channel: "stable",
            orientation: Orientation::Horizontal,
        },
        10,
        h,
    )
    .unwrap()
}
fn ready() -> (TempDir, App, Fake, Key) {
    let d = fixture();
    let mut w = app(&d);
    let mut h = fake();
    let k = open(&mut w, &mut h);
    w.handle(k, Event::Published, 20, &mut h).unwrap();
    h.log.clear();
    (d, w, h, k)
}
fn locked() -> (TempDir, App, Fake, Key) {
    let (d, mut w, mut h, k) = ready();
    w.poll_idle(k, &mut h).unwrap();
    (d, w, h, k)
}
fn password(w: &mut App, h: &mut Fake, k: Key) -> Ticket {
    w.verified(k, h.prompt.unwrap(), Verification::Cancelled, h)
        .unwrap();
    w.request(k, h.screen.unwrap(), "password", h).unwrap();
    h.clear.unwrap()
}
fn marker(d: &TempDir) -> bool {
    d.path().join(LOCK).exists()
}

#[test]
fn live_cap_applies_at_the_exact_idle_boundary() {
    let (d, mut w, mut h, k) = ready();
    assert_eq!(POLL_MS, 30000);
    for (minutes, cap, expected) in [
        (0., None, 0),
        (0., Some("0"), 0),
        (0., Some("0x10"), 16),
        (2., Some("0b11"), 2),
        (2.6, Some("0o4"), 3),
        (0., Some(" 1.01 "), 2),
        (0., Some("2000"), 1440),
        (1., Some("bad"), 1),
        (f64::NAN, Some("Infinity"), 0),
    ] {
        h.minutes = minutes;
        h.cap = cap;
        assert_eq!(h.sample().limit(), expected);
    }
    h.minutes = 0.;
    h.cap = None;
    w.poll_idle(k, &mut h).unwrap();
    h.cap = Some("1.2");
    h.seconds = 119;
    w.poll_idle(k, &mut h).unwrap();
    assert!(!w.idle_locked());
    h.seconds = 120;
    w.poll_idle(k, &mut h).unwrap();
    assert!(marker(&d));
    h.cap = None;
    h.seconds = 0;
    w.poll_idle(k, &mut h).unwrap();
    assert!(w.idle_locked());
    assert_eq!(
        h.log,
        [
            "seal",
            "hide",
            "dock-other",
            "tools",
            "mount",
            "raise",
            "prompt"
        ]
    );
}

#[test]
fn single_prompt_denial_cancel_error_retry_and_held_link() {
    let (d, mut w, mut h, k) = locked();
    let s = h.screen.unwrap();
    let first = h.prompt.unwrap();
    assert_eq!(w.request(k, s, "password", &mut h), Err(Error::Busy));
    assert_eq!(w.request(k, s, "biometric", &mut h), Err(Error::Busy));
    assert_eq!(h.log.iter().filter(|x| **x == "prompt").count(), 1);
    assert_eq!(
        w.handle(k, Event::DeepLink(HOME), 30, &mut h),
        Err(Error::Tab(yc_desktop::tabs::Error::Forbidden))
    );
    for link in ["yosemitecrew://old", "yosemitecrew://chart"] {
        w.handle(k, Event::DeepLink(link), 33, &mut h).unwrap()
    }
    for result in [
        Verification::Denied,
        Verification::Cancelled,
        Verification::Error,
    ] {
        w.verified(k, h.prompt.unwrap(), result, &mut h).unwrap();
        assert_eq!(h.log.last(), Some(&"failed"));
        assert_eq!(w.request(k, s, "approve", &mut h), Err(Error::Stale));
        assert!(h.covered && marker(&d) && h.loads.is_empty());
        w.request(k, s, "biometric", &mut h).unwrap();
    }
    assert_eq!(
        w.verified(k, first, Verification::Verified, &mut h),
        Err(Error::Stale)
    );
    w.verified(k, h.prompt.unwrap(), Verification::Verified, &mut h)
        .unwrap();
    assert_eq!(h.loads, ["https://clinic.example/chart"]);
    assert!(!marker(&d) && !w.idle_locked());
    assert_eq!(w.state(k, &h).unwrap().tabs[0].url, OLD);
    assert_eq!(w.request(k, s, "password", &mut h), Err(Error::Stale));
}

#[test]
fn dock_resize_restow_and_activation_preserve_original_minimized_state() {
    for activate in [false, true] {
        let (_d, mut w, mut h, k) = ready();
        h.dock = true;
        w.poll_idle(k, &mut h).unwrap();
        assert!(h.log.contains(&"dock-main"));
        w.hold(k, aux(2, false), &mut h).unwrap();
        w.hold(k, aux(4, true), &mut h).unwrap();
        w.layout_lock(k, false, &mut h).unwrap();
        w.layout_lock(k, activate, &mut h).unwrap();
        assert_eq!(h.log.last(), Some(&"raise"));
        assert_eq!(h.log.contains(&"uncover"), activate);
        w.verified(k, h.prompt.unwrap(), Verification::Verified, &mut h)
            .unwrap();
        assert_eq!(h.restore, [(1, false), (2, true), (4, true)]);
        assert_eq!(h.restored_minimized, !activate);
    }
}

#[test]
fn renderer_crashes_retire_the_prompt_and_stop_after_three_remounts() {
    let (d, mut w, mut h, k) = locked();
    let stale = h.prompt.unwrap();
    for _ in 0..4 {
        let page = h.screen.unwrap();
        w.renderer_lost(k, page, &mut h).unwrap();
        assert_eq!(w.request(k, page, "biometric", &mut h), Err(Error::Stale));
        assert_eq!(w.renderer_lost(k, page, &mut h), Err(Error::Stale));
    }
    assert_eq!(h.log.iter().filter(|s| **s == "mount").count(), 4);
    assert_eq!(
        w.verified(k, stale, Verification::Verified, &mut h),
        Err(Error::Stale)
    );
    assert_eq!(w.layout_lock(k, false, &mut h), Err(Error::Stale));
    assert!(marker(&d) && h.covered);
    w.recover_locked(k, &mut h).unwrap();
    assert!(h.clear.is_some());
}

#[test]
fn password_clears_session_and_waits_for_paint_before_rebinding() {
    let (d, mut w, mut h, k) = locked();
    w.handle(k, Event::DeepLink("yosemitecrew://chart"), 21, &mut h)
        .unwrap();
    let t = password(&mut w, &mut h, k);
    assert!(marker(&d) && h.covered);
    assert_eq!(w.cleared(k, t, true, 30, &mut h), Ok(Quit::Wait));
    assert!(
        h.log
            .ends_with(&["clear", "reset", "welcome", "bar", "create", "paint"])
    );
    assert_eq!(w.cleared(k, t, true, 32, &mut h), Err(Error::Stale));
    assert_eq!(w.painted(k, t, true, &mut h), Err(Error::Stale));
    assert!(h.covered && marker(&d));
    let next = w.painted(k, h.paint.unwrap(), true, &mut h).unwrap();
    assert_ne!(k, next);
    assert!(!marker(&d) && !h.covered && h.loads.is_empty());
    assert!(h.log.ends_with(&["close-others", "release"]));
    assert_eq!(w.state(next, &h).unwrap().tabs[0].url, HOME);
    assert_eq!(w.handle(k, Event::Ready, 33, &mut h), Err(Error::Stale));
    assert_eq!(
        w.handle(
            next,
            Event::Tab(Action::Event(1, View::Started)),
            34,
            &mut h
        ),
        Err(Error::Tab(yc_desktop::tabs::Error::StaleView))
    );
    assert!(
        !fs::read_to_string(d.path().join(SESSION))
            .unwrap()
            .contains(OLD)
    );
    assert_eq!(
        fs::read_to_string(d.path().join(HINT)).unwrap(),
        r#"{"signedIn":false}"#
    );
}

#[test]
fn unavailable_or_disabled_uses_direct_signout_and_cold_recovery() {
    for (platform, bio) in [
        (Platform::Mac { available: false }, true),
        (Platform::Other, true),
        (Platform::Mac { available: true }, false),
    ] {
        let (d, mut w, mut h, k) = ready();
        h.platform = platform;
        h.bio = bio;
        w.poll_idle(k, &mut h).unwrap();
        assert_eq!(h.log, ["seal", "close-others", "clear"]);
        assert_eq!(
            w.cleared(k, h.clear.unwrap(), false, 30, &mut h),
            Err(Error::Host)
        );
        assert!(h.covered && marker(&d));
        drop(w);
        let mut next = app(&d);
        h.log.clear();
        let next_key = open(&mut next, &mut h);
        assert_eq!(h.log.first(), Some(&"cold-clear"));
        next.handle(next_key, Event::Published, 31, &mut h).unwrap();
        assert!(next.state(next_key, &h).unwrap().tabs.is_empty());
        assert!(!d.path().join(SESSION).exists() && !marker(&d));
    }
}

#[test]
fn quit_timeout_and_cancelled_quit_keep_the_workspace_inaccessible() {
    let (d, mut w, mut h, k) = ready();
    assert_eq!(w.before_quit(k, 0, &mut h), Ok(Quit::Allow));
    w.poll_idle(k, &mut h).unwrap();
    assert_eq!(w.before_quit(k, 100, &mut h), Ok(Quit::Wait));
    let first = h.clear.unwrap();
    assert!(!d.path().join(SESSION).exists());
    assert_eq!(w.before_quit(k, 200, &mut h), Ok(Quit::Wait));
    assert_eq!(h.clear, Some(first));
    assert_eq!(w.quit_timeout(k, 3099, &h), Ok(Quit::Wait));
    assert_eq!(w.quit_timeout(k, 3100, &h), Ok(Quit::Retry));
    assert_eq!(w.cleared(k, first, true, 3101, &mut h), Err(Error::Stale));
    assert_eq!(w.before_quit(k, 3102, &mut h), Ok(Quit::Allow));
    assert!(marker(&d) && h.covered);
    assert_eq!(w.before_quit(k, 3200, &mut h), Ok(Quit::Wait));
    assert_ne!(h.clear, Some(first));
    assert_eq!(
        w.cleared(k, h.clear.unwrap(), true, 3250, &mut h),
        Ok(Quit::Retry)
    );
    assert_eq!(w.before_quit(k, 3251, &mut h), Ok(Quit::Allow));
    assert!(!marker(&d) && h.covered);
    assert_eq!(w.quit_timeout(k, 3300, &h), Err(Error::Stale));
    w.close(k, 3400, &mut h).unwrap();
    assert!(!d.path().join(SESSION).exists());
}

#[test]
fn quit_adopts_pending_clear_and_keeps_marker_on_refusal() {
    let (d, mut w, mut h, k) = locked();
    let t = password(&mut w, &mut h, k);
    w.renderer_lost(k, h.screen.unwrap(), &mut h).unwrap();
    assert_eq!(w.before_quit(k, 50, &mut h), Ok(Quit::Wait));
    assert_eq!(h.log.iter().filter(|x| **x == "clear").count(), 1);
    assert_eq!(w.cleared(k, t, false, 55, &mut h), Ok(Quit::Retry));
    assert!(h.covered && marker(&d));
    w.close(k, 56, &mut h).unwrap();
    let next = open(&mut w, &mut h);
    w.reattach(next, &mut h).unwrap();
    assert!(h.log.ends_with(&["clear", "show"]));
}

#[test]
fn protected_reopen_retires_frame_window_and_prompt_capabilities() {
    let (d, mut w, mut h, k) = locked();
    let screen = h.screen.unwrap();
    let t = h.prompt.unwrap();
    assert_eq!(w.sign_out(k, 21, &mut h), Err(Error::Busy));
    assert_eq!(w.flush(k, &mut h), Err(Error::Busy));
    assert_eq!(w.handle(k, Event::Ready, 22, &mut h), Err(Error::Stale));
    assert_eq!(w.recover_locked(k, &mut h), Err(Error::Busy));
    assert_eq!(w.reattach(k, &mut h), Err(Error::Stale));
    assert!(w.state(k, &h).is_err());
    h.owner = 7;
    assert_eq!(
        w.verified(k, t, Verification::Verified, &mut h),
        Err(Error::Stale)
    );
    assert_eq!(w.poll_idle(k, &mut h), Err(Error::Stale));
    h.owner = 5;
    w.close(k, 30, &mut h).unwrap();
    h.log.clear();
    let new = open(&mut w, &mut h);
    w.reattach(new, &mut h).unwrap();
    assert_eq!(h.log, ["cover", "seal", "cover", "mount", "raise", "show"]);
    assert_eq!(
        w.request(new, screen, "password", &mut h),
        Err(Error::Stale)
    );
    assert_eq!(
        w.verified(k, t, Verification::Verified, &mut h),
        Err(Error::Stale)
    );
    assert_eq!(
        w.verified(new, t, Verification::Verified, &mut h),
        Err(Error::Stale)
    );
    assert!(marker(&d));
    w.request(new, h.screen.unwrap(), "biometric", &mut h)
        .unwrap();
    w.verified(new, h.prompt.unwrap(), Verification::Verified, &mut h)
        .unwrap();
    assert_eq!(w.state(new, &h).unwrap().tabs[0].url, OLD);
}

#[test]
fn native_failures_and_external_lock_never_authorize_release() {
    for failure in [
        "seal",
        "hide",
        "tools",
        "dock-main",
        "mount",
        "raise",
        "close-others",
        "clear",
    ] {
        let (d, mut w, mut h, k) = ready();
        h.dock = true;
        h.fail = failure;
        h.bio = !matches!(failure, "close-others" | "clear");
        assert_eq!(w.poll_idle(k, &mut h), Err(Error::Host), "{failure}");
        assert!(marker(&d) && h.covered && w.idle_locked());
        h.fail = "";
        w.recover_locked(k, &mut h).unwrap();
        assert!(h.clear.is_some());
    }
    let (d, mut w, mut h, k) = locked();
    h.external = true;
    w.verified(k, h.prompt.unwrap(), Verification::Verified, &mut h)
        .unwrap();
    let page = h.screen.unwrap();
    h.external = false;
    h.platform = Platform::Other;
    w.request(k, page, "biometric", &mut h).unwrap();
    h.platform = Platform::Mac { available: true };
    h.fail = "prompt";
    w.request(k, page, "biometric", &mut h).unwrap();
    assert!(h.log.ends_with(&["failed", "failed", "prompt", "failed"]));
    h.fail = "release";
    w.request(k, page, "biometric", &mut h).unwrap();
    let t = h.prompt.unwrap();
    assert_eq!(
        w.verified(k, t, Verification::Verified, &mut h),
        Err(Error::Host)
    );
    assert_eq!(
        w.verified(k, t, Verification::Verified, &mut h),
        Err(Error::Stale)
    );
    assert!(w.idle_locked() && marker(&d) && h.covered);
}

#[test]
fn failed_storage_or_paint_never_exposes_prior_content() {
    for failure in [
        "hint",
        "session",
        "welcome",
        "paint",
        "delayed",
        "close-others",
        "release",
        "draft",
    ] {
        let (d, mut w, mut h, k) = locked();
        let t = password(&mut w, &mut h, k);
        h.fail = failure;
        if matches!(failure, "hint" | "session") {
            let entry = d
                .path()
                .join(if failure == "hint" { HINT } else { SESSION });
            fs::remove_file(&entry).unwrap();
            fs::create_dir(entry).unwrap();
        }
        if failure == "draft" {
            fs::create_dir(d.path().join(".idle-locked.new")).unwrap();
        }
        let result = w.cleared(k, t, true, 30, &mut h);
        match failure {
            "hint" | "session" => assert_eq!(result, Err(Error::Storage)),
            "welcome" | "paint" => assert_eq!(result, Err(Error::Host)),
            "draft" => {
                assert_eq!(
                    w.painted(k, h.paint.unwrap(), true, &mut h),
                    Err(Error::Storage)
                );
            }
            _ => assert_eq!(
                w.painted(k, h.paint.unwrap(), failure != "delayed", &mut h),
                Err(Error::Host)
            ),
        }
        assert!(w.idle_locked() && h.covered && marker(&d));
        assert_eq!(
            w.handle(k, Event::Tab(Action::Reopen), 40, &mut h),
            Err(Error::Stale)
        );
    }
}

#[test]
fn direct_signout_stays_latched_until_system_activity() {
    let (d, mut w, mut h, k) = ready();
    h.bio = false;
    w.poll_idle(k, &mut h).unwrap();
    let t = h.clear.unwrap();
    assert_eq!(
        w.handle(k, Event::DeepLink("yosemitecrew://old"), 31, &mut h),
        Err(Error::Stale)
    );
    w.cleared(k, t, true, 32, &mut h).unwrap();
    let next = w.painted(k, h.paint.unwrap(), true, &mut h).unwrap();
    w.poll_idle(next, &mut h).unwrap();
    assert!(!w.idle_locked());
    h.seconds = 0;
    w.poll_idle(next, &mut h).unwrap();
    h.seconds = 300;
    w.poll_idle(next, &mut h).unwrap();
    assert!(marker(&d) && w.idle_locked());
    assert_ne!(h.clear, Some(t));
}

#[test]
fn resize_restacks_lock_and_rejects_retired_callbacks() {
    let (_d, mut w, mut h, k) = locked();
    let page = h.screen.unwrap();
    let t = h.prompt.unwrap();
    let layout = yc_desktop::tabs::Layout {
        width: 1250,
        height: 850,
        orientation: Orientation::Vertical,
    };
    w.resize_lock(k, layout, 50, &mut h).unwrap();
    assert_eq!(w.deadline(k, &h), Ok(Some(450)));
    assert_eq!(h.log.last(), Some(&"raise"));
    w.verified(k, t, Verification::Verified, &mut h).unwrap();
    assert_eq!(w.state(k, &h).unwrap().orientation, Orientation::Vertical);
    w.close(k, 100, &mut h).unwrap();
    assert_eq!(w.resize_lock(k, layout, 110, &mut h), Err(Error::Stale));
    assert_eq!(w.reattach(k, &mut h), Err(Error::Stale));
    assert_eq!(w.layout_lock(k, false, &mut h), Err(Error::Stale));
    assert_eq!(w.hold(k, aux(4, true), &mut h), Err(Error::Stale));
    assert_eq!(w.renderer_lost(k, page, &mut h), Err(Error::Stale));
    assert_eq!(w.recover_locked(k, &mut h), Err(Error::Stale));
    assert_eq!(w.cleared(k, t, true, 115, &mut h), Err(Error::Stale));
    assert_eq!(w.painted(k, t, true, &mut h), Err(Error::Stale));
    assert_eq!(w.before_quit(k, 116, &mut h), Err(Error::Stale));
    assert_eq!(w.quit_timeout(k, 117, &h), Err(Error::Stale));
}

#[test]
fn last_window_quit_only_accepts_cleanup_on_retired_key() {
    let (d, mut w, mut h, k) = locked();
    w.close(k, 25, &mut h).unwrap();
    h.owner = 4;
    assert_eq!(w.before_quit(k, 30, &mut h), Err(Error::Stale));
    h.owner = 5;
    assert_eq!(w.before_quit(k, 35, &mut h), Ok(Quit::Wait));
    assert_eq!(
        w.verified(k, h.prompt.unwrap(), Verification::Verified, &mut h),
        Err(Error::Stale)
    );
    assert_eq!(
        w.cleared(k, h.clear.unwrap(), true, 40, &mut h),
        Ok(Quit::Retry)
    );
    assert!(!marker(&d) && !d.path().join(SESSION).exists());
    assert_eq!(w.before_quit(k, 41, &mut h), Ok(Quit::Allow));
}

#[test]
fn failed_marker_write_invalidates_saved_identity_and_requires_cleanup() {
    let (d, mut w, mut h, k) = ready();
    let draft = d.path().join(".idle-locked.new");
    fs::create_dir(&draft).unwrap();
    assert_eq!(w.poll_idle(k, &mut h), Err(Error::Storage));
    assert!(h.covered && w.idle_locked());
    assert!(!d.path().join(SESSION).exists());
    assert_eq!(
        fs::read_to_string(d.path().join(HINT)).unwrap(),
        r#"{"signedIn":false}"#
    );
    assert_eq!(w.recover_locked(k, &mut h), Err(Error::Storage));
    assert_eq!(w.before_quit(k, 30, &mut h), Err(Error::Storage));
    fs::remove_dir(draft).unwrap();
    h.fail = "seal";
    assert_eq!(w.recover_locked(k, &mut h), Err(Error::Host));
    h.fail = "";
    w.recover_locked(k, &mut h).unwrap();
    assert!(marker(&d));
}

#[test]
fn quit_cleanup_failures_leave_marker_and_deny_access() {
    for failed in ["cancel", "clear", "hint", "late-hint", "marker"] {
        let (d, mut w, mut h, k) = locked();
        h.fail = failed;
        let hint = d.path().join(".auth-hint.json.new");
        if failed == "hint" {
            fs::create_dir(&hint).unwrap()
        }
        let result = w.before_quit(k, 20, &mut h);
        match failed {
            "cancel" | "clear" => assert_eq!(result, Err(Error::Host)),
            "hint" => assert_eq!(result, Err(Error::Storage)),
            _ => {
                let entry = if failed == "marker" {
                    d.path().join(".idle-locked.new")
                } else {
                    hint
                };
                fs::create_dir(entry).unwrap();
                assert_eq!(
                    w.cleared(k, h.clear.unwrap(), true, 30, &mut h),
                    Err(Error::Storage)
                );
                assert_eq!(w.quit_timeout(k, 3020, &h), Ok(Quit::Retry));
            }
        }
        assert!(marker(&d) && h.covered && w.state(k, &h).is_err());
    }
}

#[test]
fn failed_native_remount_or_reopen_leaves_a_sealed_window() {
    for failure in [
        "cancel", "unmount", "mount", "seal", "cover", "raise", "clear",
    ] {
        let (d, mut w, mut h, k) = locked();
        let result = if matches!(failure, "cancel" | "unmount" | "mount") {
            h.fail = failure;
            w.renderer_lost(k, h.screen.unwrap(), &mut h)
        } else {
            if failure == "clear" {
                password(&mut w, &mut h, k);
            }
            w.close(k, 40, &mut h).unwrap();
            let next = open(&mut w, &mut h);
            h.fail = failure;
            w.reattach(next, &mut h)
        };
        assert_eq!(result, Err(Error::Host), "{failure}");
        assert!(w.idle_locked() && marker(&d) && h.covered);
    }
}

#[test]
fn reopened_attachments_finish_under_cover_before_release() {
    let (d, mut w, mut h, k) = locked();
    w.close(k, 45, &mut h).unwrap();
    let next = open(&mut w, &mut h);
    w.reattach(next, &mut h).unwrap();
    let page = h.screen.unwrap();
    w.request(next, page, "biometric", &mut h).unwrap();
    h.fail = "create";
    assert_eq!(
        w.verified(next, h.prompt.unwrap(), Verification::Verified, &mut h),
        Err(Error::Host)
    );
    assert!(marker(&d) && h.covered && w.idle_locked());
    h.fail = "";
    w.request(next, page, "biometric", &mut h).unwrap();
    w.verified(next, h.prompt.unwrap(), Verification::Verified, &mut h)
        .unwrap();
    assert!(h.log.ends_with(&["create", "release"]));
}

#[path = "pages.rs"]
mod pages;
