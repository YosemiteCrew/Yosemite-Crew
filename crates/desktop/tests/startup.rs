#![cfg(unix)]
use reqwest::Url;
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
};
use tempfile::TempDir;
use yc_desktop::{
    navigation::Navigation,
    startup::*,
    tabs::{Action, Effect, Event as View, Layout, Orientation},
    window::{Bounds, Position, Rect, Snapshot, WindowState},
};

const HOME: &str = "https://clinic.example/start";
const CHART: &str = "https://clinic.example/chart";
const OFF: &str = "file:///app/offline.html";
const SESSION: &str = "tab-session.json";
const HINT: &str = "auth-hint.json";
const LOCK: &str = "idle-locked";
const DRAFT: &str = ".tab-session.json.new";
const A: &str = "tab_restored_0";
const B: &str = "tab_restored_1";
type App = Desktop<Profile>;

#[derive(Default)]
struct Fake {
    owner: u64,
    locked: bool,
    fail: &'static str,
    log: Vec<String>,
    loads: Vec<(u64, Url)>,
    saved: Vec<WindowState>,
    initial: Option<WindowState>,
    at: Vec<u64>,
    zoom: Vec<f64>,
}
impl Host for Fake {
    fn show_cached(&mut self, _: Key, url: &str) -> bool {
        assert!(policy().allows(url));
        if self.fail == "cache-hit" {
            self.log.push("cache".into());
            true
        } else {
            false
        }
    }
    fn principal(&self) -> u64 {
        self.owner
    }
    fn locked(&self) -> bool {
        self.locked
    }
    fn snapshot(&self) -> Option<Snapshot> {
        Some(Snapshot {
            bounds: area(),
            normal_bounds: None,
            maximized: true,
            zoom: Some(2.),
        })
    }
    fn apply(&mut self, _: Key, policy: &Navigation, s: &Step) -> bool {
        let name = match s {
            Step::ClearSession => "clear",
            Step::Hidden(state) => {
                self.initial = Some(*state);
                "hidden"
            }
            Step::Maximize => "maximize",
            Step::Permissions => {
                assert!(!policy.permits("camera", "https://else.example", HOME));
                "permissions"
            }
            Step::Downloads => "downloads",
            Step::OfflineServe => "serve",
            Step::Manage => "manage",
            Step::VisibleAt(t) => {
                self.at.push(*t);
                "timer"
            }
            Step::NavigationGuards => {
                assert!(!policy.allows("file:///bad"));
                "guards"
            }
            Step::Menu => "menu",
            Step::Local(Page::Welcome) => "welcome",
            Step::Local(Page::WhatsNew) => "whats-new",
            Step::Local(Page::Loading) => "loading",
            Step::Watchdog(t) => {
                self.at.push(*t);
                "watchdog"
            }
            Step::Updates(c) => {
                assert_eq!(c, "stable");
                "updates"
            }
            Step::Publish => "publish",
            Step::Broadcast => "broadcast",
            Step::Cover => "cover",
            Step::TabBar(_) => "bar",
            Step::SeedBar(o) => {
                assert_eq!(*o, Orientation::Vertical);
                "seed"
            }
            Step::Tab(e) => match e {
                Effect::Create { url, .. } => {
                    assert!(policy.allows(url));
                    "create"
                }
                Effect::Attach(_) => "attach",
                Effect::Detach(_) => "detach",
                Effect::Chrome(_) => "chrome",
                Effect::Bounds(..) => "bounds",
                Effect::RaiseChromeAndLock => "raise",
                Effect::Zoom(_, z) => {
                    self.zoom.push(*z);
                    "factor"
                }
                Effect::Save(_) | Effect::LoadError { .. } => panic!("internal effect escaped"),
                _ => "tab",
            },
            Step::Show => "show",
            Step::Focus => "focus",
            Step::Zoom(z) => {
                self.zoom.push(*z);
                "level"
            }
            Step::Load(v, u) => {
                self.loads.push((*v, u.clone()));
                "load"
            }
            Step::Bounds(b) => {
                self.saved.push(*b);
                "save-bounds"
            }
            Step::SignedIn(true) => "in",
            Step::SignedIn(false) => "out",
            Step::DestroyAll => "destroy",
        };
        if self.fail == name {
            return false;
        }
        self.log.push(name.into());
        true
    }
}
fn area() -> Rect {
    Rect {
        origin: Position { x: 0., y: 0. },
        size: Bounds {
            width: 1280.,
            height: 800.,
        },
    }
}
fn fixture(signed: bool) -> TempDir {
    let d = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(std::env::temp_dir().canonicalize().unwrap())
        .unwrap();
    if signed {
        fs::write(d.path().join(HINT), r#"{"signedIn":true}"#).unwrap()
    }
    d
}
fn policy() -> Navigation {
    Navigation::from_settings(|k| (k == "YC_DESKTOP_START_URL").then(|| HOME.into()))
}
fn app(d: &TempDir) -> App {
    Desktop::new(
        Profile::bind(d.path()).unwrap(),
        0,
        policy(),
        Url::parse(OFF).unwrap(),
    )
    .unwrap()
}
fn open(w: &mut App, h: &mut Fake, version: &str) -> Result<Key, Error> {
    w.open(
        Launch {
            saved: &json!({"width":10,"height":3,"x":3000,"y":0,"isMaximized":true,"zoomLevel":9}),
            displays: &[area()],
            version: "2",
            last_seen: version,
            channel: "stable",
            orientation: Orientation::Vertical,
        },
        10,
        h,
    )
}
fn fire(w: &mut App, h: &mut Fake, k: Key, e: Event<'_>) {
    w.handle(k, e, 20, h).unwrap()
}
fn start(d: &TempDir) -> (App, Fake, Key) {
    let mut w = app(d);
    let mut h = Fake::default();
    let k = open(&mut w, &mut h, "2").unwrap();
    fire(&mut w, &mut h, k, Event::Published);
    (w, h, k)
}
fn read(d: &TempDir) -> Value {
    serde_json::from_slice(&fs::read(d.path().join(SESSION)).unwrap()).unwrap()
}
fn session(d: &TempDir) {
    fs::write(d.path().join(SESSION),json!({"tabs":[{"title":"A","url":HOME,"pinned":true},{"title":"B","url":CHART,"zoom":1.5}],"activeId":B}).to_string()).unwrap()
}

#[test]
fn launch_choices_and_deferred_publication() {
    for (signed, version, page) in [
        (false, "1", "welcome"),
        (true, "1", "whats-new"),
        (true, "", "loading"),
        (true, "2", "loading"),
    ] {
        let d = fixture(signed);
        session(&d);
        let mut w = app(&d);
        let mut h = Fake::default();
        let k = open(&mut w, &mut h, version).unwrap();
        assert_eq!(
            h.log,
            [
                "hidden",
                "maximize",
                "permissions",
                "downloads",
                "serve",
                "manage",
                "timer",
                "guards",
                "menu",
                page,
                "watchdog",
                "updates"
            ]
        );
        assert_eq!(h.at, [3010, 6010]);
        assert_eq!(
            h.initial.unwrap(),
            WindowState {
                width: 1024.,
                height: 700.,
                is_maximized: true,
                x: None,
                y: None,
                zoom_level: Some(5.)
            }
        );
        assert_eq!(open(&mut w, &mut h, version), Err(Error::Busy));
        assert_eq!(w.handle(k, Event::Enter, 11, &mut h), Err(Error::Busy));
        fire(&mut w, &mut h, k, Event::Published);
        assert_eq!(&h.log[12..14], ["publish", "broadcast"]);
        assert_eq!(w.state(k, &h).unwrap().tabs.is_empty(), page != "loading");
        assert_eq!(w.handle(k, Event::Published, 22, &mut h), Err(Error::Busy));
        fire(&mut w, &mut h, k, Event::Enter);
        fire(&mut w, &mut h, k, Event::Enter);
        assert_eq!(
            w.state(k, &h).unwrap().tabs.len(),
            if signed { 2 } else { 1 }
        );
        assert_eq!(h.log.iter().filter(|s| *s == "bar").count(), 1);
    }
}

#[test]
fn restart_restores_active_zoom_and_repaints_without_old_split() {
    let d = fixture(true);
    session(&d);
    let (mut w, mut h, k) = start(&d);
    assert_eq!(w.state(k, &h).unwrap().active_id, Some(B));
    assert_eq!(
        &h.log[14..],
        [
            "bar", "create", "create", "attach", "chrome", "bounds", "raise"
        ]
    );
    fire(&mut w, &mut h, k, Event::BarReady(1));
    fire(&mut w, &mut h, k, Event::Loaded("file:///app/loading.html"));
    fire(
        &mut w,
        &mut h,
        k,
        Event::Tab(Action::Event(2, View::Stopped)),
    );
    assert_eq!(h.zoom, [5., 1.5]);
    fire(&mut w, &mut h, k, Event::Tab(Action::Split(Some(A))));
    assert_eq!(w.state(k, &h).unwrap().split_id, Some(A));
    w.close(k, 30, &mut h).unwrap();
    assert_eq!(h.log.last().unwrap(), "destroy");
    assert_eq!(
        read(&d),
        json!({"tabs":[{"title":"A","url":HOME,"pinned":true,"favicon":"","zoom":1},{"title":"B","url":CHART,"pinned":false,"favicon":"","zoom":1.5}],"activeId":B})
    );
    let next = open(&mut w, &mut h, "2").unwrap();
    fire(&mut w, &mut h, next, Event::Ready);
    fire(&mut w, &mut h, next, Event::Published);
    assert_eq!(w.state(next, &h).unwrap().split_id, None);
    assert_eq!(w.state(next, &h).unwrap().active_id, Some(B));
    assert_eq!(
        &h.log[h.log.len() - 5..],
        ["detach", "attach", "chrome", "bounds", "raise"]
    );
    assert_eq!(
        w.handle(
            k,
            Event::Tab(Action::Event(2, View::Title("stale"))),
            40,
            &mut h
        ),
        Err(Error::Stale)
    );
    assert_eq!(w.state(next, &h).unwrap().tabs[1].title, "B");
}

#[test]
fn timer_visibility_and_debounced_geometry() {
    let d = fixture(true);
    let (mut w, mut h, k) = start(&d);
    fire(&mut w, &mut h, k, Event::Move);
    w.handle(
        k,
        Event::Resize(Layout {
            width: 1200,
            height: 800,
            orientation: Orientation::Vertical,
        }),
        100,
        &mut h,
    )
    .unwrap();
    assert_eq!(w.deadline(k, &h), Ok(Some(500)));
    for t in [499, 500, 3009, 3010, 6009, 6010, 8000] {
        w.handle(k, Event::Timer("about:blank"), t, &mut h).unwrap();
        assert_eq!(h.saved.len(), usize::from(t >= 500));
        assert_eq!(h.log.contains(&"show".into()), t >= 3010);
        assert_eq!(h.loads.len(), usize::from(t >= 6010));
    }
    assert_eq!(h.loads[0], (1, Url::parse(HOME).unwrap()));
    fire(&mut w, &mut h, k, Event::Ready);
    assert_eq!(h.log.iter().filter(|s| *s == "show").count(), 1);
    w.close(k, 8100, &mut h).unwrap();
    assert_eq!(h.saved.len(), 2);
}

#[test]
fn crash_budget_retry_and_background_failures() {
    let d = fixture(true);
    session(&d);
    let (mut w, mut h, k) = start(&d);
    let fail = |v| {
        Event::Tab(Action::Event(
            v,
            View::Failed {
                url: HOME,
                code: -105,
                description: "offline",
                main_frame: true,
            },
        ))
    };
    fire(&mut w, &mut h, k, fail(1));
    fire(
        &mut w,
        &mut h,
        k,
        Event::Failed {
            url: OFF,
            code: -1,
            main_frame: true,
            description: "local",
        },
    );
    fire(
        &mut w,
        &mut h,
        k,
        Event::Crash {
            reason: "clean-exit",
            current: CHART,
        },
    );
    assert!(h.loads.is_empty());
    fire(&mut w, &mut h, k, fail(2));
    let local = h.loads[0].1.clone();
    assert_eq!(local.as_str(), "file:///app/offline.html?reason=offline");
    fire(&mut w, &mut h, k, Event::Retry(2, &local));
    assert_eq!(h.loads[1], (2, Url::parse(HOME).unwrap()));
    for _ in 0..4 {
        fire(
            &mut w,
            &mut h,
            k,
            Event::Crash {
                reason: "crashed",
                current: CHART,
            },
        )
    }
    assert!(h.loads[5].1.as_str().starts_with(OFF));
    fire(&mut w, &mut h, k, Event::Retry(2, &local));
    assert_eq!(h.loads[6].1.as_str(), CHART);
    fire(&mut w, &mut h, k, Event::Loaded(CHART));
    fire(
        &mut w,
        &mut h,
        k,
        Event::Crash {
            reason: "crashed",
            current: CHART,
        },
    );
    assert_eq!(h.loads[7].1.as_str(), HOME);
    fire(&mut w, &mut h, k, Event::Tab(Action::Close(B)));
    assert_eq!(
        w.handle(k, Event::Retry(2, &local), 31, &mut h),
        Err(Error::Stale)
    );
}

#[test]
fn private_root_refuses_aliases_and_cross_owner_callbacks() {
    let d = fixture(true);
    let other = fixture(true);
    session(&other);
    assert!(Profile::bind(Path::new(".")).is_err());
    assert!(Profile::bind(&d.path().join("..")).is_err());
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(Profile::bind(d.path()).is_err());
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o700)).unwrap();
    symlink(other.path(), d.path().join("link")).unwrap();
    assert!(Profile::bind(&d.path().join("link")).is_err());
    let mut w = app(&d);
    let mut h = Fake {
        owner: 1,
        ..Fake::default()
    };
    assert!(Profile::bind(d.path()).is_err());
    assert_eq!(open(&mut w, &mut h, "2"), Err(Error::Stale));
    h.owner = 0;
    let k = open(&mut w, &mut h, "2").unwrap();
    let target = other.path().join(SESSION);
    let path = d.path().join(SESSION);
    let bytes = fs::read(&target).unwrap();
    symlink(&target, &path).unwrap();
    assert_eq!(
        w.handle(k, Event::Published, 20, &mut h),
        Err(Error::Storage)
    );
    fs::remove_file(&path).unwrap();
    fs::hard_link(&target, &path).unwrap();
    assert_eq!(
        w.handle(k, Event::Published, 21, &mut h),
        Err(Error::Storage)
    );
    fs::remove_file(&path).unwrap();
    fire(&mut w, &mut h, k, Event::Published);
    assert_eq!(fs::read(target).unwrap(), bytes);
    assert_eq!(read(&d)["tabs"].as_array().unwrap().len(), 1);
    h.owner = 1;
    assert!(w.state(k, &h).is_err());
    assert_eq!(w.close(k, 40, &mut h), Err(Error::Stale));
}

#[test]
fn interrupted_and_failed_saves_keep_the_latest_snapshot() {
    let d = fixture(true);
    session(&d);
    let draft = d.path().join(DRAFT);
    fs::write(&draft, b"{").unwrap();
    let (mut w, mut h, k) = start(&d);
    assert!(!draft.exists());
    assert_eq!(
        fs::metadata(d.path().join(SESSION))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let good = read(&d);
    fs::create_dir(&draft).unwrap();
    for title in ["first", "latest"] {
        fire(
            &mut w,
            &mut h,
            k,
            Event::Tab(Action::Event(2, View::Title(title))),
        );
    }
    assert!(w.unsaved());
    assert_eq!(w.save(), Err(Error::Storage));
    assert_eq!(read(&d), good);
    w.close(k, 21, &mut h).unwrap();
    let next = open(&mut w, &mut h, "2").unwrap();
    fire(&mut w, &mut h, next, Event::Published);
    assert_eq!(w.state(next, &h).unwrap().tabs[1].title, "latest");
    fs::remove_dir(&draft).unwrap();
    w.save().unwrap();
    assert!(!w.unsaved());
    drop(w);
    let (w, h, k) = start(&d);
    assert_eq!(w.state(k, &h).unwrap().tabs[1].title, "latest");
}

#[test]
fn corrupt_sessions_and_filtered_restoration_restart_safely() {
    for broken in [
        b"{".as_slice(),
        b"\xff",
        br#"{"tabs":[{"url":"file:///x"},{"url":"https://bad.example"}]}"#,
    ] {
        let d = fixture(true);
        fs::write(d.path().join(SESSION), broken).unwrap();
        let (mut w, mut h, k) = start(&d);
        assert_eq!(w.state(k, &h).unwrap().tabs[0].url, HOME);
        assert_eq!(read(&d)["tabs"][0]["url"], HOME);
        let id = w.state(k, &h).unwrap().active_id.unwrap().to_string();
        fire(&mut w, &mut h, k, Event::Tab(Action::Close(&id)));
        assert_eq!(read(&d), json!({"tabs":[],"activeId":null}));
        fire(&mut w, &mut h, k, Event::Enter);
        assert_eq!(
            w.handle(k, Event::BarReady(1), 30, &mut h),
            Err(Error::Stale)
        );
        assert_eq!(w.state(k, &h).unwrap().tabs.len(), 1);
    }
}

#[test]
fn locked_recovery_clears_before_launch_and_rejects_stale_events() {
    let d = fixture(true);
    session(&d);
    fs::write(d.path().join(LOCK), "").unwrap();
    let mut w = app(&d);
    let mut h = Fake {
        fail: "clear",
        ..Fake::default()
    };
    assert_eq!(open(&mut w, &mut h, "2"), Err(Error::Host));
    assert!(d.path().join(LOCK).exists());
    h.fail = "";
    let k = open(&mut w, &mut h, "2").unwrap();
    assert_eq!(&h.log[..2], ["clear", "hidden"]);
    assert!(h.log.contains(&"welcome".into()));
    assert!(!d.path().join(SESSION).exists());
    assert!(!d.path().join(LOCK).exists());
    fire(&mut w, &mut h, k, Event::Published);
    fire(&mut w, &mut h, k, Event::Enter);
    w.sign_out(k, 30, &mut h).unwrap();
    assert!(!d.path().join(SESSION).exists());
    assert_eq!(w.handle(k, Event::Ready, 31, &mut h), Err(Error::Stale));
    h.locked = true;
    let next = open(&mut w, &mut h, "2").unwrap();
    fire(&mut w, &mut h, next, Event::Published);
    assert_eq!(h.log.last().unwrap(), "cover");
    assert_eq!(w.handle(next, Event::Enter, 40, &mut h), Err(Error::Stale));
    assert!(w.state(next, &h).is_err());
}

#[test]
fn rejected_native_steps_stop_loading_and_resume_at_failure() {
    let d = fixture(true);
    let mut w = app(&d);
    let mut h = Fake {
        fail: "permissions",
        ..Fake::default()
    };
    assert_eq!(open(&mut w, &mut h, "2"), Err(Error::Host));
    assert_eq!(h.log, ["hidden", "maximize", "save-bounds", "destroy"]);
    h.fail = "attach";
    let k = open(&mut w, &mut h, "2").unwrap();
    assert_eq!(w.handle(k, Event::Published, 20, &mut h), Err(Error::Host));
    assert_eq!(w.handle(k, Event::Ready, 21, &mut h), Err(Error::Busy));
    h.locked = true;
    assert_eq!(w.flush(k, &mut h), Err(Error::Busy));
    h.locked = false;
    h.fail = "";
    w.flush(k, &mut h).unwrap();
    assert_eq!(h.log.iter().filter(|s| *s == "create").count(), 1);
    assert!(d.path().join(SESSION).exists());
    h.fail = "destroy";
    assert_eq!(w.close(k, 30, &mut h), Err(Error::Host));
    assert!(w.state(k, &h).is_err());
    h.fail = "";
    open(&mut w, &mut h, "2").unwrap();
    assert_eq!(h.log.iter().filter(|s| *s == "destroy").count(), 2);
}

#[test]
fn auth_transitions_and_pending_link_follow_the_trusted_view() {
    let d = fixture(false);
    assert!(
        Desktop::new(
            Profile::bind(d.path()).unwrap(),
            0,
            policy(),
            Url::parse(HOME).unwrap()
        )
        .is_err()
    );
    let (mut w, mut h, k) = start(&d);
    assert_eq!(
        w.handle(k, Event::Tab(Action::ToggleSplit), 15, &mut h),
        Err(Error::Busy)
    );
    fire(&mut w, &mut h, k, Event::DeepLink("yosemitecrew://chart"));
    fire(&mut w, &mut h, k, Event::Loaded(OFF));
    assert!(h.loads.is_empty());
    fire(&mut w, &mut h, k, Event::Enter);
    assert_eq!(h.loads, [(1, Url::parse(CHART).unwrap())]);
    fire(
        &mut w,
        &mut h,
        k,
        Event::Tab(Action::Event(
            1,
            View::Navigated {
                url: CHART,
                status: 200,
            },
        )),
    );
    fire(
        &mut w,
        &mut h,
        k,
        Event::Navigated("https://else.example/signin"),
    );
    fire(&mut w, &mut h, k, Event::Navigated(CHART));
    assert_eq!(
        fs::read_to_string(d.path().join(HINT)).unwrap(),
        r#"{"signedIn":true}"#
    );
    fire(
        &mut w,
        &mut h,
        k,
        Event::Navigated("https://clinic.example/SignIn/reset/"),
    );
    assert_eq!(
        fs::read_to_string(d.path().join(HINT)).unwrap(),
        r#"{"signedIn":false}"#
    );
    assert_eq!(h.log.iter().filter(|s| *s == "in").count(), 1);
    fire(
        &mut w,
        &mut h,
        k,
        Event::Failed {
            url: "https://bad.example",
            code: -105,
            main_frame: true,
            description: "offline",
        },
    );
    let current = h.loads.last().unwrap().1.clone();
    fire(&mut w, &mut h, k, Event::Retry(1, &current));
    assert_eq!(h.loads.last().unwrap().1.as_str(), CHART);
}

#[test]
fn base_page_retry_rejects_foreign_navigation_and_retired_callbacks() {
    let d = fixture(false);
    let invalid = Navigation::from_settings(|k| {
        (k == "YC_DESKTOP_START_URL").then(|| "https://fake@clinic.example/".into())
    });
    assert!(
        Desktop::new(
            Profile::bind(d.path()).unwrap(),
            0,
            invalid,
            Url::parse(OFF).unwrap()
        )
        .is_err()
    );
    let (mut w, mut h, k) = start(&d);
    fire(
        &mut w,
        &mut h,
        k,
        Event::Failed {
            url: CHART,
            code: -105,
            main_frame: true,
            description: "offline",
        },
    );
    let local = h.loads[0].1.clone();
    fire(&mut w, &mut h, k, Event::Retry(0, &local));
    assert_eq!(h.loads[1], (0, Url::parse(CHART).unwrap()));
    fire(&mut w, &mut h, k, Event::Loaded(HOME));
    fire(
        &mut w,
        &mut h,
        k,
        Event::Crash {
            reason: "crash",
            current: "https://bad.example",
        },
    );
    assert_eq!(h.loads[2], (0, Url::parse(HOME).unwrap()));
    fire(&mut w, &mut h, k, Event::Enter);
    assert_eq!(
        w.handle(k, Event::DeepLink(HOME), 30, &mut h),
        Err(Error::Tab(yc_desktop::tabs::Error::Forbidden))
    );
    assert_eq!(
        w.handle(k, Event::Tab(Action::Event(99, View::Started)), 30, &mut h),
        Err(Error::Tab(yc_desktop::tabs::Error::StaleView))
    );
    assert_eq!(
        w.handle(k, Event::Retry(0, &local), 31, &mut h),
        Err(Error::Stale)
    );
    w.close(k, 40, &mut h).unwrap();
    assert_eq!(w.deadline(k, &h), Err(Error::Stale));
    assert_eq!(w.sign_out(k, 41, &mut h), Err(Error::Stale));
    assert_eq!(w.flush(k, &mut h), Err(Error::Stale));
}

#[test]
fn unsafe_profile_entries_block_recovery_until_cleanup_is_durable() {
    let d = fixture(true);
    session(&d);
    let mut w = app(&d);
    let mut h = Fake::default();
    let marker = d.path().join(LOCK);
    let hint = d.path().join(HINT);
    let file = d.path().join(SESSION);
    fs::create_dir(&marker).unwrap();
    assert_eq!(open(&mut w, &mut h, "2"), Err(Error::Storage));
    fs::remove_dir(&marker).unwrap();
    fs::remove_file(&hint).unwrap();
    fs::create_dir(&hint).unwrap();
    assert_eq!(open(&mut w, &mut h, "2"), Err(Error::Storage));
    fs::write(&marker, b"").unwrap();
    assert_eq!(open(&mut w, &mut h, "2"), Err(Error::Storage));
    assert!(marker.exists());
    fs::remove_dir(&hint).unwrap();
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert_eq!(open(&mut w, &mut h, "2"), Err(Error::Storage));
    assert!(marker.exists());
    fs::remove_dir(&file).unwrap();
    fs::write(d.path().join(DRAFT), "incomplete").unwrap();
    let k = open(&mut w, &mut h, "2").unwrap();
    assert!(!d.path().join(DRAFT).exists());
    assert!(!marker.exists());
    let blocked = d.path().join(".idle-locked.new");
    fs::create_dir(&blocked).unwrap();
    assert_eq!(w.sign_out(k, 21, &mut h), Err(Error::Storage));
    fs::remove_dir(blocked).unwrap();
    h.fail = "destroy";
    assert_eq!(w.sign_out(k, 22, &mut h), Err(Error::Host));
    assert!(marker.exists());
    assert_eq!(open(&mut w, &mut h, "2"), Err(Error::Host));
    h.fail = "";
    open(&mut w, &mut h, "2").unwrap();
    assert!(!marker.exists());
}

#[test]
fn covered_reopen_waits_for_unlock_and_retries_hint_publication() {
    let d = fixture(true);
    session(&d);
    let mut w = app(&d);
    let mut h = Fake {
        locked: true,
        ..Fake::default()
    };
    let k = open(&mut w, &mut h, "2").unwrap();
    assert_eq!(&h.log[..2], ["hidden", "cover"]);
    fire(&mut w, &mut h, k, Event::Published);
    fire(&mut w, &mut h, k, Event::Ready);
    assert!(!h.log.contains(&"bar".into()));
    h.locked = false;
    fire(&mut w, &mut h, k, Event::Enter);
    let draft = d.path().join(".auth-hint.json.new");
    fs::create_dir(&draft).unwrap();
    assert_eq!(
        w.handle(
            k,
            Event::Navigated("https://clinic.example/signin"),
            35,
            &mut h
        ),
        Err(Error::Storage)
    );
    fs::remove_dir(draft).unwrap();
    h.fail = "out";
    assert_eq!(w.flush(k, &mut h), Err(Error::Host));
    h.fail = "";
    w.flush(k, &mut h).unwrap();
    assert_eq!(h.log.last().unwrap(), "out");
}

#[test]
fn main_failure_uses_only_trusted_cache_hits_before_offline() {
    let d = fixture(false);
    let (mut w, mut h, k) = start(&d);
    h.fail = "cache-hit";
    for (url, code, main_frame) in [
        (HOME, -3, true),
        (HOME, -105, false),
        (OFF, -105, true),
        (HOME, -105, true),
    ] {
        fire(
            &mut w,
            &mut h,
            k,
            Event::Failed {
                url,
                code,
                main_frame,
                description: "offline",
            },
        );
    }
    assert_eq!(h.log.iter().filter(|s| *s == "cache").count(), 1);
    assert!(h.loads.is_empty());
    fire(
        &mut w,
        &mut h,
        k,
        Event::Failed {
            url: "https://bad.example",
            code: -105,
            main_frame: true,
            description: "offline",
        },
    );
    assert_eq!(h.loads[0].0, 0);
    let local = h.loads[0].1.clone();
    fire(&mut w, &mut h, k, Event::Retry(0, &local));
    assert_eq!(h.loads[1].1.as_str(), HOME);
}

#[path = "startup/idle.rs"]
mod idle;
