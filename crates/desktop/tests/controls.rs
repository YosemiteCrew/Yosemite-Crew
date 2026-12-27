#![cfg(unix)]
use reqwest::Url;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
};
use tempfile::TempDir;
use yc_desktop::{
    navigation::Navigation,
    startup::{controls::*, *},
    tabs::{Effect, Orientation, commands::Caller, surfaces::Lifetime},
    window::Snapshot,
};
const HOME: &str = "https://clinic.example/start";
const LOCAL: &str = "file:///app/whats-new.html";
type App = Desktop<Profile>;

fn compare(name: &str, mut rows: Value, expected: &str) {
    // The reference sorts object keys and preserves array order and serialized text.
    rows.sort_all_objects();
    let digest = openssl::sha::sha256(&serde_json::to_vec(&rows).unwrap())
        .map(|b| format!("{b:02x}"))
        .join("");
    println!("DIGEST {name} {digest}");
    assert_eq!(digest, expected, "{name}");
}

struct Lab {
    key: Option<Key>,
    owner: u64,
    locked: bool,
    session: u64,
    url: &'static str,
    frame: Cell<Frame>,
    chrome: Option<u64>,
    log: RefCell<Vec<Value>>,
    store: Option<Settings>,
    fail: &'static str,
    loaded: Option<u64>,
    created: Vec<u64>,
}
impl Lab {
    fn record(&self, v: Value) -> bool {
        let ok = v != self.fail;
        self.log.borrow_mut().push(v);
        ok
    }
    fn retire(&self) {
        let mut f = self.frame.get();
        f.document += 1;
        self.frame.set(f);
    }
    fn trace(&self, name: &str, replies: Vec<Value>, expected: Value) {
        let observed = json!([replies, self.log.take()]);
        println!("TRACE {}", json!({(name):observed}));
        assert_eq!(observed, expected);
    }
}
impl Host for Lab {
    fn principal(&self) -> u64 {
        self.owner
    }
    fn locked(&self) -> bool {
        self.locked
    }
    fn snapshot(&self) -> Option<Snapshot> {
        None
    }
    fn show_cached(&mut self, _: Key, _: &str) -> bool {
        false
    }
    fn apply(&mut self, k: Key, _: &Navigation, step: &Step) -> bool {
        if let Some(key) = self.key {
            assert_eq!(k, key)
        }
        match step {
            Step::TabBar(bar) => {
                self.chrome = Some(*bar);
                self.record(json!("enter"))
            }
            Step::Tab(Effect::Create { view, .. }) => {
                self.created.push(*view);
                true
            }
            Step::Load(view, url) => {
                assert_eq!(url.as_str(), HOME);
                self.loaded = Some(*view);
                self.record(json!("reload"))
            }
            _ => true,
        }
    }
}
impl Native for Lab {
    fn frame(&self, key: Key, partition: &str) -> Option<(Frame, Caller<'_>)> {
        assert_eq!(partition, "persist:yosemitecrew-pims");
        if self.key != Some(key) || self.fail == "gone" {
            return None;
        }
        Some((
            self.frame.get(),
            Caller {
                frame_url: self.url,
                local_root: Path::new("/app"),
                session: self.session,
                locked: self.locked,
                manager_ready: true,
                views_ready: true,
                window_ready: self.fail != "dead",
            },
        ))
    }
    fn chrome(&self, k: Key, bar: u64) -> Option<u64> {
        assert_eq!(self.key, Some(k));
        assert_eq!(bar, 1);
        self.chrome
    }
    fn control(&mut self, b: Binding, op: Control) -> bool {
        let (key, f) = b.target();
        assert_eq!(Some(key), self.key);
        assert!(f == self.frame.get());
        let event = match op {
            Control::Move(x, y) => json!([x, y]),
            Control::Minimize => json!("min"),
            Control::Close => json!("close"),
            Control::ToggleMaximize => json!("max"),
            Control::Overlay(v) => {
                assert_eq!(Some(v), self.chrome);
                if self.fail == "swap" {
                    self.chrome = Some(2)
                }
                json!("overlay")
            }
            Control::OpenSheet(v) => {
                assert_eq!(Some(v), self.chrome);
                json!("sheet")
            }
        };
        self.record(event)
    }
    fn version(&self) -> Result<String, Error> {
        if self.fail == "navigation" {
            self.retire()
        }
        self.record(json!("version"))
            .then(|| "2".to_owned())
            .ok_or(Error::Host)
    }
    fn settings(&self, refresh: bool) -> Result<Option<Settings>, Error> {
        if self.fail == "switch" {
            self.retire()
        }
        if refresh && self.store.is_some() && !self.record(json!("read")) {
            return Err(Error::Host);
        }
        Ok(self.store.clone())
    }
    fn replace_settings(&mut self, b: Binding, old: &Settings, next: Settings) -> bool {
        assert_eq!(b.target().0, self.key.unwrap());
        assert_eq!(self.store.as_ref(), Some(old));
        if !self.record(json!("save")) {
            return false;
        }
        self.record(json!([next["lastSeenVersion"], next["theme"]]));
        self.store = Some(next);
        if self.fail == "after-save" {
            self.retire()
        }
        true
    }
}
fn setup() -> (TempDir, App, Lab, Key) {
    let d = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(std::env::temp_dir().canonicalize().unwrap())
        .unwrap();
    fs::write(d.path().join("auth-hint.json"), r#"{"signedIn":true}"#).unwrap();
    let policy = Navigation::from_settings(|k| (k == "YC_DESKTOP_START_URL").then(|| HOME.into()));
    let mut w = Desktop::new(
        Profile::bind(d.path()).unwrap(),
        7,
        policy,
        Url::parse("file:///app/offline.html").unwrap(),
    )
    .unwrap();
    let mut h = Lab {
        key: None,
        owner: 7,
        locked: false,
        session: 1,
        url: LOCAL,
        frame: Cell::new(Frame {
            lifetime: Lifetime {
                window: 1,
                user: 1,
                lock: 1,
            },
            contents: 5,
            document: 2,
        }),
        chrome: None,
        log: RefCell::default(),
        store: json!({"theme":"dark","lastSeenVersion":"1"})
            .as_object()
            .cloned(),
        fail: "",
        loaded: None,
        created: vec![],
    };
    let k = w
        .open(
            Launch {
                saved: &Value::Null,
                displays: &[],
                version: "2",
                last_seen: "1",
                channel: "stable",
                orientation: Orientation::Horizontal,
            },
            0,
            &mut h,
        )
        .unwrap();
    h.key = Some(k);
    assert!(w.bind_controls(k, &h).is_err());
    w.handle(k, Event::Published, 1, &mut h).unwrap();
    (d, w, h, k)
}
fn call(w: &mut App, h: &mut Lab, k: Key, id: &str, args: &[Value]) -> Value {
    let b = w.bind_controls(k, h).unwrap();
    w.invoke_control(b, id, args, 2, h).unwrap()
}
fn ok() -> Value {
    json!({"ok":true})
}
fn failed() -> Value {
    json!({"ok":false,"error":"handler-failed"})
}

#[test]
fn caption_and_drag() {
    let (_d, w, mut h, k) = setup();
    let b = w.bind_controls(k, &h).unwrap();
    for a in [
        json!([1.5, -2, 7]),
        json!(["x", 5]),
        json!([3, f64::NAN]),
        json!([f64::INFINITY, 1]),
        json!([0, 0]),
        json!([1]),
        json!([null, 1]),
        json!([-1, 0]),
    ] {
        w.send_control(b, "yc:window-drag-by", a.as_array().unwrap(), &mut h)
            .unwrap();
    }
    for id in [
        "yc:window-minimize",
        "yc:window-toggle-maximize",
        "yc:window-close",
    ] {
        w.send_control(b, id, &[json!(1)], &mut h).unwrap();
        w.send_control(b, id, &[], &mut h).unwrap();
    }
    h.trace(
        "caption",
        vec![],
        json!([[], [[1.5, -2.0], [-1.0, 0.0], "min", "max", "close"]]),
    );
    h.fail = "close";
    assert_eq!(w.send_control(b, SEND[3], &[], &mut h), Err(Error::Host));
}

#[test]
fn versions_merge_and_default() {
    let (_d, mut w, mut h, k) = setup();
    let [help, get, last, set, _] = *INVOKE else {
        panic!()
    };
    let mut run = |id, args: &[Value]| call(&mut w, &mut h, k, id, args);
    let r = vec![
        run(get, &[]),
        run(last, &[]),
        run(set, &[json!("3"), json!("x")]),
        run(last, &[]),
        run(set, &[json!(4)]),
        run(last, &[]),
        run(set, &[]),
        run(help, &[]),
    ];
    h.trace(
        "versions",
        r,
        json!([
            ["2", "1", ok(), "3", ok(), "", ok(), ok()],
            [
                "version",
                "read",
                "save",
                ["3", "dark"],
                "read",
                "save",
                ["", "dark"],
                "read",
                "save",
                ["", "dark"]
            ]
        ]),
    );
}

#[test]
fn dismiss_enters_then_reloads_active_view() {
    let (_d, mut w, mut h, k) = setup();
    let mut r = vec![];
    for id in [
        "yc:dismiss-whats-new",
        "yc:show-cheatsheet",
        "yc:dismiss-whats-new",
    ] {
        r.push(call(&mut w, &mut h, k, id, &[]))
    }
    h.trace(
        "transition",
        r,
        json!([
            [ok(), ok(), ok()],
            [
                "version",
                "save",
                ["2", "dark"],
                "enter",
                "overlay",
                "sheet",
                "version",
                "save",
                ["2", "dark"],
                "reload"
            ]
        ]),
    );
    let state = w.state(k, &h).unwrap();
    assert_eq!(h.created.len(), 1);
    assert_eq!(h.loaded, Some(h.created[0]));
    assert_eq!(state.tabs[0].url, HOME);
    h.chrome = None;
    h.store = None;
    let r = [2, 3, 0, 4].map(|i| {
        call(
            &mut w,
            &mut h,
            k,
            INVOKE[i],
            if i == 3 { &[Value::Null] } else { &[] },
        )
    });
    h.trace(
        "absent",
        r.into(),
        json!([["", ok(), ok(), ok()], ["reload"]]),
    );
}
#[test]
fn failure_order_and_partial_entry() {
    let (_d, mut w, mut h, k) = setup();
    h.fail = "enter";
    assert_eq!(call(&mut w, &mut h, k, INVOKE[4], &[]), failed());
    assert!(matches!(w.bind_controls(k, &h), Err(Error::Busy)));
    h.fail = "";
    w.flush(k, &mut h).unwrap();
    h.log.take();
    let mut r = vec![];
    for (f, i) in [
        ("version", 1),
        ("read", 2),
        ("save", 4),
        ("overlay", 0),
        ("sheet", 0),
        ("async", 0),
        ("reload", 4),
    ] {
        h.fail = f;
        r.push(call(&mut w, &mut h, k, INVOKE[i], &[]));
    }
    h.trace(
        "failures",
        r,
        json!([
            [
                failed(),
                failed(),
                failed(),
                failed(),
                failed(),
                ok(),
                failed()
            ],
            [
                "version",
                "read",
                "version",
                "save",
                "overlay",
                "overlay",
                "sheet",
                "overlay",
                "sheet",
                "version",
                "save",
                ["2", "dark"],
                "reload"
            ]
        ]),
    );
}
#[test]
fn registry_rejects_bad_origins_before_effects() {
    let (_d, mut w, mut h, k) = setup();
    let mut r = vec![];
    let mut expected = vec![];
    for (i, url) in [
        "https://evil.invalid",
        "file:///app2/a",
        "https://clinic.example/developers",
        "yosemitecrew-desktop://bad",
        "file:///app/a",
        "https://clinic.example/chart",
        "yosemitecrew-desktop://offline",
    ]
    .into_iter()
    .enumerate()
    {
        h.url = url;
        w.send_control(w.bind_controls(k, &h).unwrap(), SEND[3], &[], &mut h)
            .unwrap();
        r.push(call(&mut w, &mut h, k, INVOKE[1], &[json!(1)]));
        r.push(call(&mut w, &mut h, k, INVOKE[1], &[]));
        expected.push(json!({"ok":false,"error":"unexpected-args"}));
        expected.push(if i < 4 {
            json!({"ok":false,"error":"untrusted-sender"})
        } else {
            json!("2")
        });
    }
    h.trace(
        "trust",
        r,
        json!([
            expected,
            ["close", "version", "close", "version", "close", "version"]
        ]),
    );
    assert_eq!(
        call(&mut w, &mut h, k, SEND[3], &[])["error"],
        "unknown-channel"
    );
}
#[test]
fn revoked_or_wrong_session_has_no_effect() {
    let (d, mut w, mut h, k) = setup();
    let b = w.bind_controls(k, &h).unwrap();
    h.session = 2;
    assert_eq!(
        w.invoke_control(b, INVOKE[3], &[json!("x")], 1, &mut h)
            .unwrap()["error"],
        "untrusted-sender"
    );
    h.session = 1;
    h.fail = "dead";
    w.send_control(b, SEND[3], &[], &mut h).unwrap();
    h.fail = "gone";
    assert!(w.bind_controls(k, &h).is_err());
    h.fail = "";
    h.locked = true;
    assert_eq!(w.send_control(b, SEND[3], &[], &mut h), Err(Error::Stale));
    h.locked = false;
    h.owner = 8;
    assert!(w.bind_controls(k, &h).is_err());
    h.owner = 7;
    h.retire();
    assert_eq!(w.send_control(b, SEND[3], &[], &mut h), Err(Error::Stale));
    let b = w.bind_controls(k, &h).unwrap();
    fs::write(d.path().join("idle-locked"), []).unwrap();
    assert_eq!(w.send_control(b, SEND[3], &[], &mut h), Err(Error::Stale));
    assert!(h.log.borrow().is_empty());
    w.sign_out(k, 4, &mut h).unwrap();
    assert!(w.bind_controls(k, &h).is_err());
}
#[test]
fn generations_fence_delayed_callbacks() {
    let (_d, mut w, mut h, k) = setup();
    for (f, i) in [("switch", 3), ("navigation", 1), ("after-save", 4)] {
        let b = w.bind_controls(k, &h).unwrap();
        h.fail = f;
        assert_eq!(
            w.invoke_control(b, INVOKE[i], &[], 2, &mut h),
            Err(Error::Stale)
        );
    }
    assert_eq!(
        h.log.take(),
        vec![
            json!("version"),
            json!("version"),
            json!("save"),
            json!(["2", "dark"])
        ]
    );
    assert!(w.state(k, &h).unwrap().tabs.is_empty());
    h.fail = "swap";
    w.handle(k, Event::Enter, 3, &mut h).unwrap();
    h.log.take();
    let b = w.bind_controls(k, &h).unwrap();
    assert_eq!(
        w.invoke_control(b, INVOKE[0], &[], 4, &mut h),
        Err(Error::Stale)
    );
    assert_eq!(h.log.take(), vec![json!("overlay")]);
    w.handle(
        k,
        Event::Navigated("https://clinic.example/signin"),
        5,
        &mut h,
    )
    .unwrap();
    w.handle(k, Event::Navigated(HOME), 6, &mut h).unwrap();
    assert_eq!(w.send_control(b, SEND[3], &[], &mut h), Err(Error::Stale));
    w.close(k, 7, &mut h).unwrap();
    assert!(w.bind_controls(k, &h).is_err());
}

#[test]
fn damaged_markers_block_queued_dismissal() {
    for name in ["idle-locked", "auth-hint.json"] {
        let (d, mut w, mut h, k) = setup();
        let b = w.bind_controls(k, &h).unwrap();
        let marker = d.path().join(name);
        if marker.exists() {
            fs::rename(&marker, d.path().join("original")).unwrap()
        }
        fs::create_dir(&marker).unwrap();
        assert_eq!(
            w.invoke_control(b, INVOKE[4], &[], 4, &mut h),
            Err(Error::Storage)
        );
        assert!(h.log.borrow().is_empty());
        assert_eq!(h.created.len(), 0);
    }
}
#[test]
fn missing_version_and_failed_dismissal_leave_settings_intact() {
    let (_d, mut w, mut h, k) = setup();
    h.store.as_mut().unwrap().remove("lastSeenVersion");
    assert_eq!(call(&mut w, &mut h, k, INVOKE[2], &[]), json!(""));
    h.fail = "version";
    assert_eq!(call(&mut w, &mut h, k, INVOKE[4], &[]), failed());
    assert_eq!(h.log.take(), vec![json!("read"), json!("version")]);
    assert_eq!(h.store.as_ref().unwrap().len(), 1);
    assert!(w.state(k, &h).unwrap().tabs.is_empty());
    let b = w.bind_controls(k, &h).unwrap();
    w.handle(
        k,
        Event::Navigated("https://clinic.example/signin"),
        5,
        &mut h,
    )
    .unwrap();
    assert_eq!(
        w.invoke_control(b, INVOKE[4], &[], 6, &mut h),
        Err(Error::Stale)
    );
    assert!(h.log.borrow().is_empty());
}

#[path = "controls/settings.rs"]
mod preferences;

#[path = "controls/palette.rs"]
mod palette_cases;

#[path = "controls/shortcuts.rs"]
mod shortcut_cases;

#[path = "controls/menu.rs"]
mod menu_cases;

#[path = "controls/updates.rs"]
mod update_cases;

#[path = "controls/displays.rs"]
mod display_cases;

#[path = "startup/printing.rs"]
mod print_cases;
