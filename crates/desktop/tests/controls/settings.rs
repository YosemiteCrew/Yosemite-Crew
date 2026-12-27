use openssl::sha::sha256;
use reqwest::Url;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
};
use tempfile::TempDir;
use yc_desktop::{
    navigation::Navigation,
    startup::{
        controls::{Binding, Control, Frame, Native, Settings},
        settings::*,
        *,
    },
    tabs::{Orientation, commands::Caller, surfaces::Lifetime},
    window::Snapshot,
};
const GET: &str = "yc:get-settings";
const SET: &str = "yc:set-settings";
const APPLY: &str = "yc:apply-theme";
struct Lab {
    path: PathBuf,
    key: Option<Key>,
    sender: Frame,
    state: Cell<Context>,
    session: u64,
    locked: bool,
    owner: u64,
    fail: &'static str,
    log: RefCell<Vec<Value>>,
    dark: bool,
}
impl Lab {
    fn rotate(&self) {
        let mut c = self.state.get();
        c.target.as_mut().unwrap().document += 1;
        self.state.set(c);
    }
    fn disk(&self) -> Value {
        serde_json::from_slice(&fs::read(&self.path).unwrap()).unwrap()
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
    fn apply(&mut self, _: Key, _: &Navigation, _: &Step) -> bool {
        true
    }
}
impl Native for Lab {
    fn frame(&self, key: Key, partition: &str) -> Option<(Frame, Caller<'_>)> {
        if self.key != Some(key) || self.fail == "gone" {
            return None;
        }
        assert_eq!(partition, "persist:yosemitecrew-pims");
        Some((
            self.sender,
            Caller {
                frame_url: if self.fail == "foreign" {
                    "https://foreign.invalid"
                } else {
                    "file:///app/settings.html"
                },
                local_root: Path::new("/app"),
                session: self.session,
                locked: self.locked,
                manager_ready: true,
                views_ready: true,
                window_ready: true,
            },
        ))
    }
    fn chrome(&self, _: Key, _: u64) -> Option<u64> {
        None
    }
    fn control(&mut self, _: Binding, _: Control) -> bool {
        unreachable!()
    }
    fn version(&self) -> Result<String, Error> {
        Ok("4".into())
    }
    fn settings(&self, _: bool) -> Result<Option<Settings>, Error> {
        unreachable!()
    }
    fn replace_settings(&mut self, _: Binding, _: &Settings, _: Settings) -> bool {
        unreachable!()
    }
    fn appearance(&self) -> Option<&dyn Appearance> {
        if self.fail == "absent" {
            None
        } else {
            Some(self)
        }
    }
}
impl Appearance for Lab {
    fn context(&self, key: Key, view: u64) -> Context {
        assert_eq!(self.key, Some(key));
        assert_ne!(view, 0);
        self.state.get()
    }
    fn system_dark(&self) -> bool {
        if self.fail == "retire" {
            self.rotate()
        }
        if self.fail == "conflict" {
            fs::write(&self.path, b"{}").unwrap()
        }
        self.dark
    }
    fn deliver(&self, source: Binding, target: Frame, e: Effect<'_>) -> bool {
        assert!(source.target().1 == self.sender && Some(target) == self.state.get().target);
        let (op, record) = match e {
            Effect::Apply {
                values,
                mode,
                background,
            } => {
                assert!(self.disk() == Value::Object(values.clone()));
                assert!(match mode {
                    Mode::System => values["theme"] == "system",
                    Mode::Light => values["theme"] == "light",
                    Mode::Dark => values["theme"] == "dark",
                });
                assert_eq!(background, mode.background(self.dark));
                ("apply", json!(["apply", values]))
            }
            Effect::Zoom(n) => {
                if self.fail == "between" {
                    self.rotate()
                }
                ("zoom", json!(["zoom", n]))
            }
            Effect::Accent(css) => ("css", json!(["css", css])),
        };
        self.log.borrow_mut().push(record);
        self.fail != op
    }
}
type App = Desktop<Profile>;
fn fixture() -> TempDir {
    let d = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    fs::write(d.path().join("auth-hint.json"), br#"{"signedIn":true}"#).unwrap();
    d
}
fn start(d: &TempDir) -> (App, Lab, Key) {
    let owner = Lifetime {
        window: 1,
        user: 1,
        lock: 1,
    };
    let sender = Frame {
        lifetime: owner,
        contents: 1,
        document: 1,
    };
    let mut h = Lab {
        path: d.path().join("settings.json"),
        key: None,
        sender,
        state: Cell::new(Context {
            owner,
            ready: true,
            target: Some(Frame {
                contents: 2,
                ..sender
            }),
        }),
        session: 1,
        locked: false,
        owner: 7,
        fail: "",
        log: RefCell::default(),
        dark: true,
    };
    let mut w = Desktop::new(
        Profile::bind(d.path()).unwrap(),
        7,
        Navigation::from_settings(|k| {
            (k == "YC_DESKTOP_START_URL").then(|| "https://clinic.example/start".into())
        }),
        Url::parse("file:///app/offline.html").unwrap(),
    )
    .unwrap();
    let k = w
        .open(
            Launch {
                saved: &Value::Null,
                displays: &[],
                version: "2",
                last_seen: "2",
                channel: "stable",
                orientation: Orientation::Horizontal,
            },
            0,
            &mut h,
        )
        .unwrap();
    h.key = Some(k);
    w.handle(k, Event::Published, 1, &mut h).unwrap();
    (w, h, k)
}
fn call(w: &mut App, h: &mut Lab, k: Key, id: &str, args: &[Value]) -> Value {
    let b = w.bind_controls(k, h).unwrap();
    w.invoke_control(b, id, args, 2, h).unwrap()
}
fn sample(w: &mut App, h: &mut Lab, k: Key, id: &str, args: &[Value]) -> Value {
    let reply = call(w, h, k, id, args);
    json!([h.log.take(), reply])
}
fn canonical(v: &mut Value) {
    match v {
        Value::Array(a) => a.iter_mut().for_each(canonical),
        Value::Object(m) => m.values_mut().for_each(canonical),
        Value::Number(n) if n.is_f64() && n.as_f64().unwrap().fract() == 0. => {
            *v = json!(n.as_f64().unwrap() as i64)
        }
        _ => {}
    }
}
fn compare(group: &str, mut rows: Vec<Value>, expected: &str) {
    rows.iter_mut().for_each(canonical);
    let digest = sha256(&serde_json::to_vec(&rows).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    println!("DIGEST {group} {} {digest}", rows.len());
    assert_eq!(digest, expected)
}

#[test]
fn original_merge_order_and_effective_values() {
    let d = fixture();
    let (mut w, mut h, k) = start(&d);
    let mut r = |id, a: &[Value]| sample(&mut w, &mut h, k, id, a);
    let rows = vec![
        r(GET, &[]),
        r(
            SET,
            &[
                json!({"updateChannel":"latest","idleLockMinutes":4.5,"theme":"dark","telemetryOptIn":true,"openAtLogin":true,"notificationsEnabled":false,"dndStart":"23:59","dndEnd":"00:00","biometricLockEnabled":true,"accentColor":"#6c5ce7","fontScale":1.125,"telehealthProvider":"getstream","lastSeenVersion":"2","unknown":true}),
            ],
        ),
        r(APPLY, &[]),
        r(
            SET,
            &[
                json!({"dndEnd":"12:60","dndStart":"24:00","theme":"light","idleLockMinutes":1500,"accentColor":"#Ab12Cd","fontScale":2}),
            ],
        ),
        r(APPLY, &[]),
        r(
            SET,
            &[
                json!({"lastSeenVersion":1,"telehealthProvider":"other","fontScale":0.49,"accentColor":"#123456;","biometricLockEnabled":1,"dndEnd":"12:3","dndStart":"2:00","notificationsEnabled":0,"openAtLogin":null,"theme":"auto","telemetryOptIn":0,"idleLockMinutes":-1,"updateChannel":"dev"}),
            ],
        ),
        r(GET, &[]),
    ];
    compare(
        "merge",
        rows,
        "04acecaf2b0f31eb675954738e9bdca200fd4589fa7a6c7f43974c520e9a2814",
    );
}
#[test]
fn invalid_arguments_and_optional_services() {
    let d = fixture();
    let (mut w, mut h, k) = start(&d);
    let mut rows = vec![];
    for (id, a) in [
        (SET, vec![]),
        (SET, vec![Value::Null]),
        (SET, vec![json!([])]),
        (GET, vec![json!(1)]),
        (APPLY, vec![json!(1)]),
    ] {
        rows.push(sample(&mut w, &mut h, k, id, &a))
    }
    h.state.get_mut().ready = false;
    rows.push(sample(&mut w, &mut h, k, GET, &[]));
    rows.push(sample(&mut w, &mut h, k, SET, &[json!([])]));
    rows.push(sample(&mut w, &mut h, k, APPLY, &[]));
    h.state.get_mut().target = None;
    rows.push(sample(&mut w, &mut h, k, APPLY, &[]));
    compare(
        "absent",
        rows,
        "836160c1e68eaac793f27814d510e0581220ef6a8bff27fc8e15facec1747b8a",
    );
    assert!(call(&mut w, &mut h, k, "yc:get-last-seen-version", &[]) == "");
    call(&mut w, &mut h, k, "yc:set-last-seen-version", &[json!("x")]);
    h.fail = "absent";
    for (id, e) in [(GET, "settings-not-ready"), (APPLY, "no-window")] {
        assert!(call(&mut w, &mut h, k, id, &[])["error"] == e)
    }
    assert!(!h.path.exists());
}
#[test]
fn original_apply_and_css_failure_order() {
    let d = fixture();
    let (mut w, mut h, k) = start(&d);
    h.fail = "apply";
    let mut rows = vec![
        sample(&mut w, &mut h, k, SET, &[json!({"fontScale":0.5})]),
        sample(&mut w, &mut h, k, GET, &[]),
    ];
    h.fail = "css";
    rows.push(sample(&mut w, &mut h, k, APPLY, &[]));
    compare(
        "failures",
        rows,
        "3e8932ff2ba54fe5ac43f8f0a0b0a6a1f5249d080d9b9437f2da7968422ff83f",
    );
    h.fail = "zoom";
    assert!(call(&mut w, &mut h, k, APPLY, &[])["error"] == "handler-failed");
    assert_eq!(h.log.borrow().len(), 1)
}
#[test]
fn theme_palette_scaling_and_system_mode() {
    let mut rows = PALETTE.map(|c| json!(theme_css(c))).to_vec();
    rows.push(json!(theme_css("x")));
    for dark in [false, true] {
        rows.push(json!(Mode::System.background(dark)))
    }
    for x in [0., 0.5, 1.125, 1.875, 2., 3.] {
        rows.push(json!([valid_scale(x), clamp_scale(x)]))
    }
    compare(
        "theme",
        rows,
        "f69fcd2f8cb66a7b66ab8fbadd05da9e093053f04b154b6dd739f2d505a996f8",
    );
    assert_eq!(Mode::Dark.background(false), "#2f271e");
    assert_eq!(Mode::Light.background(true), "#f7f3ec");
    assert!(!valid_scale(f64::NAN) && !valid_scale(f64::INFINITY));
    assert_eq!(theme_css("#fff;} body{"), theme_css(PALETTE[0]));
}
#[test]
fn reopen_preserves_version_and_notifications() {
    let d = fixture();
    {
        let (mut w, mut h, k) = start(&d);
        let r = call(
            &mut w,
            &mut h,
            k,
            SET,
            &[
                json!({"notificationsEnabled":false,"dndStart":"21:44","theme":"dark","sender":"ignored","path":"ignored"}),
            ],
        );
        assert!(r["ok"] == true && r["rejected"] == json!([]));
        assert!(call(&mut w, &mut h, k, "yc:set-last-seen-version", &[json!("3")])["ok"] == true);
        assert!(call(&mut w, &mut h, k, "yc:get-last-seen-version", &[]) == "3");
        assert!(call(&mut w, &mut h, k, "yc:dismiss-whats-new", &[])["ok"] == true);
        assert_eq!(
            fs::metadata(&h.path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let (mut w, mut h, k) = start(&d);
    let r = call(&mut w, &mut h, k, SET, &[json!({"openAtLogin":true})]);
    let v = &r["settings"];
    assert!(
        v["lastSeenVersion"] == "4"
            && v["notificationsEnabled"] == false
            && v["dndStart"] == "21:44"
            && v["theme"] == "dark"
            && v["openAtLogin"] == true
    );
    assert!(v.get("sender").is_none() && v.get("path").is_none());
}
#[test]
fn corrupt_primary_and_abandoned_draft() {
    let d = fixture();
    let (mut w, mut h, k) = start(&d);
    let draft = d.path().join(".settings.json.new");
    fs::write(&draft, b"unfinished").unwrap();
    fs::write(&h.path, b"{").unwrap();
    let r = call(&mut w, &mut h, k, GET, &[]);
    assert!(r["settings"]["theme"] == "system" && r["settings"]["notificationsEnabled"] == true);
    assert!(fs::read(&h.path).unwrap() == b"{");
    let r = call(
        &mut w,
        &mut h,
        k,
        SET,
        &[
            json!({"theme":"light","fontScale":false,"idleLockMinutes":null,"accentColor":"#abcdef"}),
        ],
    );
    assert!(r["rejected"] == json!(["idleLockMinutes", "fontScale"]));
    assert!(!draft.exists() && h.disk()["theme"] == "light");
    h.fail = "conflict";
    let r = call(&mut w, &mut h, k, SET, &[json!({"theme":"dark"})]);
    assert!(r["error"] == "handler-failed" && h.disk() == json!({}));
}
#[test]
fn unsafe_links_and_blocked_writes_do_not_apply() {
    let d = fixture();
    let (mut w, mut h, k) = start(&d);
    let other = d.path().join("unrelated");
    fs::write(&other, b"untouched").unwrap();
    symlink(&other, &h.path).unwrap();
    assert!(call(&mut w, &mut h, k, GET, &[])["error"] == "handler-failed");
    assert!(call(&mut w, &mut h, k, APPLY, &[])["error"] == "handler-failed");
    fs::remove_file(&h.path).unwrap();
    fs::hard_link(&other, &h.path).unwrap();
    assert!(call(&mut w, &mut h, k, SET, &[json!({})])["error"] == "handler-failed");
    fs::remove_file(&h.path).unwrap();
    fs::create_dir(d.path().join(".settings.json.new")).unwrap();
    let r = call(&mut w, &mut h, k, SET, &[json!({"openAtLogin":true})]);
    assert!(r["error"] == "handler-failed");
    assert!(
        h.log.borrow().is_empty() && !h.path.exists() && fs::read(&other).unwrap() == b"untouched"
    );
}
#[test]
fn account_lock_and_target_must_remain_current() {
    let d = fixture();
    let (mut w, mut h, k) = start(&d);
    let b = w.bind_controls(k, &h).unwrap();
    let args = [json!({"theme":"dark","session":1})];
    h.session = 2;
    assert!(w.invoke_control(b, SET, &args, 3, &mut h).unwrap()["error"] == "untrusted-sender");
    h.session = 1;
    h.fail = "foreign";
    assert!(call(&mut w, &mut h, k, SET, &args)["error"] == "untrusted-sender");
    h.fail = "gone";
    assert!(w.invoke_control(b, SET, &args, 3, &mut h).is_err());
    h.fail = "";
    h.locked = true;
    assert!(w.invoke_control(b, SET, &args, 3, &mut h).is_err());
    h.locked = false;
    h.owner = 8;
    assert!(w.invoke_control(b, SET, &args, 3, &mut h).is_err());
    h.owner = 7;
    h.state.get_mut().owner.user += 1;
    assert!(w.bind_controls(k, &h).is_err());
    h.state.get_mut().owner.user -= 1;
    h.state.get_mut().target.as_mut().unwrap().lifetime.user += 1;
    assert!(w.bind_controls(k, &h).is_err());
    h.state.get_mut().target.as_mut().unwrap().lifetime.user -= 1;
    h.rotate();
    assert!(w.invoke_control(b, SET, &args, 3, &mut h).is_err());
    h.fail = "retire";
    let fresh = w.bind_controls(k, &h).unwrap();
    assert!(w.invoke_control(fresh, SET, &args, 3, &mut h).is_err());
    assert!(!h.path.exists() && h.log.borrow().is_empty());
}
#[test]
fn revalidate_between_zoom_and_css() {
    let d = fixture();
    let (mut w, mut h, k) = start(&d);
    let b = w.bind_controls(k, &h).unwrap();
    h.fail = "between";
    assert!(w.invoke_control(b, APPLY, &[], 3, &mut h).is_err());
    assert_eq!(h.log.borrow().len(), 1);
    h.state.get_mut().target = None;
    assert!(call(&mut w, &mut h, k, SET, &[json!({})])["error"] == "no-window");
    assert!(!h.path.exists());
}
