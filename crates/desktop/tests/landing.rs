#![cfg(unix)]
use Input::*;
use reqwest::Url;
use serde_json::{Value, json};
use std::path::Path;
use yc_desktop::{
    navigation::Navigation,
    startup::{controls::*, landing::*, *},
    tabs::{Orientation, commands::Caller, surfaces::Lifetime},
    window::Snapshot,
};
const HOME: &str = "https://clinic.example/start";
const OFF: &str = "file:///app/offline.html";
const TARGET: &str = "https://clinic.example/start/2";
struct Memory(bool);
impl Storage for Memory {
    fn read(&self, k: FileKind) -> std::io::Result<Option<Vec<u8>>> {
        Ok((matches!(k, FileKind::Hint) && self.0).then(|| br#"{"signedIn":true}"#.to_vec()))
    }
    fn replace(&self, _: FileKind, _: Option<&[u8]>) -> std::io::Result<()> {
        Ok(())
    }
}
struct Lab {
    key: Option<Key>,
    page: Option<Page>,
    view: u64,
    url: String,
    frame: Frame,
    locked: bool,
    fail: &'static str,
    state: Value,
    labels: Value,
    button: Value,
    status: String,
    pointer: Value,
    detail: String,
    log: Vec<Value>,
    loads: Vec<String>,
    now: u64,
    timers: Vec<(Alarm, u64, u32)>,
    detached: usize,
}
impl Host for Lab {
    fn principal(&self) -> u64 {
        7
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
    fn apply(&mut self, k: Key, _: &Navigation, s: &Step) -> bool {
        if let Some(key) = self.key {
            assert_eq!(k, key)
        }
        match s {
            Step::Local(p) => {
                self.page = Some(*p);
                self.url = format!(
                    "file:///app/{}.html",
                    match p {
                        Page::Welcome => "welcome",
                        Page::Loading => "loading",
                        Page::WhatsNew => "whats-new",
                    }
                )
            }
            Step::Load(view, u) if u.scheme() == "file" => {
                self.view = *view;
                self.url = u.to_string();
                self.frame.document += 1
            }
            Step::Load(view, u) => {
                assert_eq!(self.view, *view);
                self.log.push(json!(["retry", self.state]));
                self.loads.push(u.to_string());
                return self.fail != "load";
            }
            Step::TabBar(_) if self.page == Some(Page::WhatsNew) => self.log.push(json!("dismiss")),
            _ => {}
        }
        true
    }
}
impl Native for Lab {
    fn frame(&self, k: Key, partition: &str) -> Option<(Frame, Caller<'_>)> {
        assert_eq!(partition, "persist:yosemitecrew-pims");
        (self.key == Some(k)).then_some((
            self.frame,
            Caller {
                frame_url: &self.url,
                local_root: Path::new("/app"),
                session: 1,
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
        panic!()
    }
    fn version(&self) -> Result<String, Error> {
        Ok("2".into())
    }
    fn settings(&self, _: bool) -> Result<Option<Settings>, Error> {
        Ok(Some(Settings::new()))
    }
    fn replace_settings(&mut self, _: Binding, _: &Settings, next: Settings) -> bool {
        assert_eq!(next["lastSeenVersion"], "2");
        self.fail != "save"
    }
}
fn button(b: Button) -> Value {
    json!([
        b.label,
        b.shadow_background_ms,
        b.press_transform_ease_ms,
        b.pressed
    ])
}
impl Port for Lab {
    fn view(&self) -> u64 {
        self.view
    }
    fn emit(&mut self, d: Document, e: Effect<'_>) -> bool {
        assert_eq!(Some(d.key), self.key);
        match e {
            Effect::Draw(v) => {
                if self.fail == "draw" {
                    return false;
                }
                self.state = match v.screen {
                    Screen::Welcome {
                        slides,
                        offset_percent,
                        toggle_hidden,
                        aria_pressed,
                        toggle_label,
                        status,
                        signin,
                        pointer,
                    } => {
                        self.status = status.into();
                        self.button = button(signin);
                        if let Some((x, y)) = pointer {
                            self.pointer = json!([format!("{x}px"), format!("{y}px")]);
                        }
                        self.labels = json!([
                            slides
                                .each_ref()
                                .map(|s| json!([s.heading, s.body, s.icon_hidden])),
                            NOTES,
                            WELCOME_TEXT,
                            FOOTER,
                            OFFLINE_TEXT,
                            SYNC_NOTE,
                            BROWSER
                        ]);
                        json!([
                            format!("translateX(-{}%)", -offset_percent),
                            slides
                                .each_ref()
                                .map(|s| json!([s.inert, s.aria_hidden.to_string()])),
                            slides.each_ref().map(|s| json!([
                                if s.active { "dot active" } else { "dot" },
                                s.aria_current.map(|b| b.to_string()),
                                s.dot_label
                            ])),
                            toggle_hidden,
                            aria_pressed.to_string(),
                            toggle_label
                        ])
                    }
                    Screen::Release {
                        version,
                        continue_button,
                    } => {
                        self.button = button(continue_button);
                        json!(version)
                    }
                    Screen::Loading { tip, opaque } => json!([tip, if opaque { "1" } else { "0" }]),
                    Screen::Offline {
                        retry,
                        seconds,
                        detail,
                        countdown,
                    } => {
                        assert_eq!(retry, "Try again");
                        assert_eq!(countdown, format!("Retrying automatically in {seconds}s"));
                        self.detail = detail.into();
                        json!(seconds.to_string())
                    }
                }
            }
            Effect::Every(a, ms) => {
                self.log.push(json!(["every", ms]));
                self.timers.push((a, self.now + ms as u64, ms));
                return self.fail != "timer";
            }
            Effect::After(a, ms) => {
                self.log.push(json!(["after", ms]));
                self.timers.push((a, self.now + ms as u64, 0))
            }
            Effect::Cancel(a) => {
                self.timers.retain(|t| t.0 != a);
                self.log.push(json!("cancel"))
            }
            Effect::Settings => {
                self.log.push(json!("settings"));
                return self.fail != "settings";
            }
            Effect::Version => {
                self.log.push(json!("version"));
                return self.fail != "version";
            }
            Effect::StartSignin => self.log.push(json!(["signin", self.status])),
            Effect::OpenBrowser => self.log.push(json!("browser")),
            Effect::Detach => self.detached += 1,
        }
        true
    }
}
struct Run {
    app: Desktop<Memory>,
    lab: Lab,
    key: Key,
    c: Controller,
}
fn start(page: Page) -> Run {
    let mut lab = Lab {
        key: None,
        page: None,
        view: 0,
        url: String::new(),
        frame: Frame {
            lifetime: Lifetime {
                window: 1,
                user: 1,
                lock: 1,
            },
            contents: 1,
            document: 1,
        },
        locked: false,
        fail: "",
        state: Value::Null,
        labels: Value::Null,
        button: Value::Null,
        status: String::new(),
        pointer: Value::Null,
        detail: String::new(),
        log: vec![],
        loads: vec![],
        now: 0,
        timers: vec![],
        detached: 0,
    };
    let policy =
        Navigation::from_settings(|k| (k == "YC_DESKTOP_START_URL").then(|| HOME.to_owned()));
    let mut app = Desktop::new(
        Memory(page != Page::Welcome),
        7,
        policy,
        Url::parse(OFF).unwrap(),
    )
    .unwrap();
    let key = app
        .open(
            Launch {
                saved: &Value::Null,
                displays: &[],
                version: "2",
                last_seen: if page == Page::WhatsNew { "1" } else { "2" },
                channel: "beta",
                orientation: Orientation::Horizontal,
            },
            0,
            &mut lab,
        )
        .unwrap();
    lab.key = Some(key);
    app.handle(key, Event::Published, 1, &mut lab).unwrap();
    assert_eq!(lab.page, Some(page));
    let c = app
        .mount_landing(key, &Step::Local(lab.page.unwrap()), false, &mut lab)
        .unwrap();
    Run { app, lab, key, c }
}
impl Run {
    fn send(&mut self, e: Input<'_>) -> Result<(), Error> {
        let d = self.c.document();
        self.app
            .landing_event(&mut self.c, d, e, self.lab.now, &mut self.lab)
    }
    fn snap(&mut self) {
        self.lab.log.push(self.lab.state.clone())
    }
    fn tick(&mut self, ms: u64) {
        let end = self.lab.now + ms;
        while let Some((i, &(id, due, period))) =
            self.lab.timers.iter().enumerate().min_by_key(|(_, t)| t.1)
        {
            if due > end {
                break;
            }
            self.lab.now = due;
            if period == 0 {
                self.lab.timers.remove(i);
            } else {
                self.lab.timers[i].1 += period as u64
            }
            self.send(Tick(id)).unwrap();
        }
        self.lab.now = end
    }
    fn offline(&mut self) {
        self.c.detach(&mut self.lab);
        self.lab.log.clear();
        self.app
            .handle(
                self.key,
                Event::Failed {
                    url: TARGET,
                    code: -105,
                    main_frame: true,
                    description: "<test> & text",
                },
                2,
                &mut self.lab,
            )
            .unwrap();
        let load = Step::Load(self.lab.view, Url::parse(&self.lab.url).unwrap());
        self.c = self
            .app
            .mount_landing(self.key, &load, false, &mut self.lab)
            .unwrap();
    }
}
fn compare(group: &str, v: Value, expected: &str) {
    let digest = openssl::sha::sha256(&serde_json::to_vec(&v).unwrap())
        .map(|b| format!("{b:02x}"))
        .join("");
    println!("TRACE {group} {v}");
    assert_eq!(digest, expected, "{group}");
}
#[test]
fn carousel() {
    let mut r = start(Page::Welcome);
    compare(
        "labels",
        r.lab.labels.clone(),
        "f2c871218c5802d30a49d7efcadd331a11d4399560c77dde7b0278b0ae7bb1a7",
    );
    r.snap();
    r.tick(3999);
    r.send(Dot(4)).unwrap();
    r.tick(3999);
    r.snap();
    r.tick(1);
    r.snap();
    for e in [Hover(true), Focus(true), Hover(false)] {
        r.send(e).unwrap()
    }
    r.tick(12000);
    r.snap();
    r.send(Focus(false)).unwrap();
    r.tick(4000);
    r.snap();
    r.send(Toggle).unwrap();
    r.send(Reduced(true)).unwrap();
    r.tick(8000);
    r.snap();
    r.send(Reduced(false)).unwrap();
    r.snap();
    r.send(Toggle).unwrap();
    r.tick(4000);
    r.snap();
    r.send(Reduced(true)).unwrap();
    r.send(Dot(3)).unwrap();
    r.tick(4000);
    r.snap();
    r.send(Reduced(false)).unwrap();
    r.send(Pointer { x: 3., y: 2. }).unwrap();
    r.lab.log.push(r.lab.pointer.clone());
    r.send(Signin).unwrap();
    r.send(Browser).unwrap();
    compare(
        "welcome",
        json!(r.lab.log),
        "3c20f262e6adc6437a8992c372496bafb1615dbcc865c57356365f4494cb9d9e",
    );
}
#[test]
fn motion_and_press() {
    for (page, label) in [
        (Page::Welcome, "Sign in"),
        (Page::WhatsNew, "Got it, continue"),
    ] {
        let mut r = start(page);
        r.send(Press(true)).unwrap();
        assert_eq!(r.lab.button, json!([label, 150, 120, true]));
        r.send(Reduced(true)).unwrap();
        assert_eq!(r.lab.button, json!([label, 150, null, false]));
        assert_eq!(r.send(Toggle), Err(Error::Stale));
        r.send(Press(false)).unwrap();
        r.send(Reduced(false)).unwrap();
        assert_eq!(r.lab.button, json!([label, 150, 120, false]));
    }
}
#[test]
fn tips() {
    let mut r = start(Page::Loading);
    for ms in [0, 2599, 1, 399, 1, 2200, 400, 2200, 400, 2200, 400] {
        r.tick(ms);
        r.snap()
    }
    compare(
        "loading",
        json!(r.lab.log),
        "25d9aa9cc776cf7033263c738c72f3acb3fea6ae7fd6b89a4e29255146d776bb",
    );
    r.tick(2200);
    assert_eq!(r.lab.timers.len(), 2);
    let late = r.lab.timers[1].0;
    r.c.detach(&mut r.lab);
    assert!(r.lab.timers.is_empty());
    assert_eq!(r.send(Tick(late)), Err(Error::Stale));
}
#[test]
fn release_notes() {
    let mut cases = vec![];
    for (v, c) in [
        (Some("2"), Some("beta")),
        (Some("3"), Some("latest")),
        (Some("4"), None),
        (Some("5"), None),
        (None, Some("beta")),
        (Some("6"), Some("other")),
    ] {
        let mut r = start(Page::WhatsNew);
        if v == Some("3") {
            r.send(Channel(c)).unwrap();
            r.send(Version(v)).unwrap()
        } else {
            r.send(Version(v)).unwrap();
            r.send(Channel(c)).unwrap()
        }
        r.snap();
        assert_eq!(r.send(Version(Some("late"))), Err(Error::Stale));
        r.send(Continue).unwrap();
        assert_eq!(r.lab.detached, 1);
        cases.push(r.lab.log);
    }
    compare(
        "release",
        json!(cases),
        "4b0fda449088f7fddf86883e1f63227eda0625fa7625b6337b4ab3edc5b5bc11",
    );
}
#[test]
fn retry_races() {
    let mut cases = vec![];
    for first in [Some(Retry), Some(Online), None] {
        let mut r = start(Page::Loading);
        r.offline();
        r.lab.log.push(json!(r.lab.detail));
        r.send(Browser).unwrap();
        r.tick(19000);
        r.snap();
        if let Some(e) = first {
            r.send(e).unwrap()
        }
        r.tick(1000);
        r.send(Online).unwrap();
        r.send(Retry).unwrap();
        assert_eq!(r.lab.loads, [TARGET]);
        assert!(r.lab.timers.is_empty());
        cases.push(r.lab.log)
    }
    compare(
        "offline",
        json!(cases),
        "1b3ec40dcc568c9e74655c651cf73ebdd3442d9cbc658a1ecefbbe1ef8bd9111",
    );
}
#[test]
fn retry_route() {
    let mut r = start(Page::Welcome);
    r.offline();
    assert_eq!(r.lab.view, 0);
    r.send(Retry).unwrap();
    compare(
        "retry",
        json!(r.lab.loads),
        "2c5342b0eb605429a7ab6c71c6aa10cdda54f14c06e30c5a8c406966751195b6",
    );
    let mut a = start(Page::Loading);
    a.offline();
    assert_ne!(a.lab.view, 0);
    a.lab.fail = "load";
    assert_eq!(a.send(Online), Err(Error::Host));
    assert_eq!(a.send(Retry), Err(Error::Stale));
    assert_eq!(a.lab.loads, [TARGET]);
}
#[test]
fn lifetime() {
    let mut r = start(Page::Welcome);
    let old = r.lab.timers[0].0;
    r.send(Dot(1)).unwrap();
    assert_eq!(r.send(Tick(old)), Err(Error::Stale));
    assert_eq!(r.send(Dot(5)), Err(Error::Stale));
    let d = r.c.document();
    r.lab.frame.document += 1;
    assert_eq!(r.send(Signin), Err(Error::Stale));
    assert!(r.lab.timers.is_empty());
    r.c = r
        .app
        .mount_landing(r.key, &Step::Local(Page::Welcome), true, &mut r.lab)
        .unwrap();
    assert!(r.lab.timers.is_empty());
    assert_eq!(
        r.app.landing_event(&mut r.c, d, Browser, 1, &mut r.lab),
        Err(Error::Stale)
    );
    r.lab.locked = true;
    assert_eq!(r.send(Browser), Err(Error::Stale));
    let mut x = start(Page::Loading);
    x.offline();
    x.lab.view += 1;
    assert_eq!(x.send(Online), Err(Error::Stale));
    assert!(x.lab.loads.is_empty());
    let mut y = start(Page::WhatsNew);
    y.app.close(y.key, 4, &mut y.lab).unwrap();
    assert_eq!(y.send(Version(Some("stale"))), Err(Error::Stale));
}
#[test]
fn host_failures() {
    let mut r = start(Page::Welcome);
    r.c.detach(&mut r.lab);
    for step in [
        Step::Local(Page::Loading),
        Step::Publish,
        Step::Load(0, Url::parse("file:///app/offline.html.bad").unwrap()),
    ] {
        assert!(matches!(
            r.app.mount_landing(r.key, &step, false, &mut r.lab),
            Err(Error::Stale)
        ));
    }
    for fail in ["draw", "timer"] {
        r.lab.fail = fail;
        assert!(matches!(
            r.app
                .mount_landing(r.key, &Step::Local(Page::Welcome), false, &mut r.lab),
            Err(Error::Host)
        ));
        assert!(r.lab.timers.is_empty())
    }
    for fail in ["version", "settings"] {
        let mut r = start(Page::WhatsNew);
        r.c.detach(&mut r.lab);
        r.lab.fail = fail;
        r.c = r
            .app
            .mount_landing(r.key, &Step::Local(Page::WhatsNew), false, &mut r.lab)
            .unwrap();
        if fail == "version" {
            r.send(Channel(Some("beta"))).unwrap();
            assert_eq!(r.lab.state, "")
        } else {
            r.send(Version(Some("2"))).unwrap();
            assert_eq!(r.lab.state, "Version 2")
        }
        r.lab.fail = "save";
        assert_eq!(r.send(Continue), Err(Error::Host))
    }
}
