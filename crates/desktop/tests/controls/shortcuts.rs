use super::*;
use shortcuts::*;
use std::sync::{Arc, Mutex};

fn compare(name: &str, v: Value, expected: &str) {
    let digest = openssl::sha::sha256(&serde_json::to_vec(&v).unwrap())
        .map(|b| format!("{b:02x}"))
        .join("");
    println!("DIGEST {name} {digest}");
    assert_eq!(digest, expected)
}
#[test]
fn definitions() {
    let global:Vec<_>=SHORTCUTS.iter().map(|a|json!({"id":a.id,"label":a.label,"description":a.description,"accelerator":a.accelerator})).collect();
    let links: Settings = SHORTCUTS
        .iter()
        .map(|a| (a.id.to_string(), json!(a.link)))
        .collect();
    compare(
        "catalog",
        json!([global, links, WINDOW_SHORTCUTS]),
        "70f460dd6851e24d008202774b84eee4ddf40e8aca024cdd74b4d403574e0c0e",
    );
}
struct Keys {
    lab: Lab,
    mac: bool,
    focus: Option<u64>,
    log: Arc<Mutex<Vec<Value>>>,
    attempts: Vec<Hotkey>,
    fail: u8,
    ticks: Vec<Blur>,
    dialog: Option<u64>,
    tabs: Vec<String>,
    generation: u64,
    removed: Arc<Mutex<usize>>,
}
impl Keys {
    fn push(&self, v: Value) {
        self.log.lock().unwrap().push(v)
    }
    fn take(&self) -> Vec<Value> {
        std::mem::take(&mut *self.log.lock().unwrap())
    }
    fn fire(&mut self, w: &mut App, i: usize) -> Result<(), Error> {
        let d = w.bind_shortcut(self.attempts[i], self)?;
        w.deliver_shortcut(d, self)
    }
    fn tick(&mut self, w: &mut App) -> Result<(), Error> {
        w.settle_blur(self.ticks.remove(0), self)
    }
    fn registered(&self, w: &App, s: Session) {
        self.push(json!(w.get_registered(s, self).unwrap()))
    }
}
impl Host for Keys {
    fn principal(&self) -> u64 {
        self.lab.owner
    }
    fn locked(&self) -> bool {
        self.lab.locked
    }
    fn snapshot(&self) -> Option<Snapshot> {
        None
    }
    fn show_cached(&mut self, _: Key, _: &str) -> bool {
        false
    }
    fn apply(&mut self, k: Key, p: &Navigation, step: &Step) -> bool {
        let index = |id: &str| self.tabs.iter().position(|v| v == id).unwrap();
        match step {
            Step::Load(view, url) => {
                assert_eq!(Some(view), self.lab.created.last());
                assert!(p.allows(url.as_str()));
                self.push(json!(url.path()));
                if self.lab.fail == "replace" {
                    self.generation += 1
                }
                return self.lab.fail != "load";
            }
            Step::Focus => {
                self.push(json!("focus"));
                return self.lab.fail != "focus";
            }
            Step::Tab(Effect::Create { id, .. }) => self.tabs.push(id.clone()),
            Step::Tab(Effect::Detach(id)) => self.push(json!(format!("detach{}", index(id)))),
            Step::Tab(Effect::Attach(id)) => self.push(json!(format!("attach{}", index(id)))),
            Step::Tab(Effect::Chrome(_)) => self.push(json!("layout")),
            _ => {}
        }
        self.lab.apply(k, p, step)
    }
}
impl Native for Keys {
    fn frame(&self, k: Key, p: &str) -> Option<(Frame, Caller<'_>)> {
        self.lab.frame(k, p)
    }
    fn chrome(&self, k: Key, b: u64) -> Option<u64> {
        self.lab.chrome(k, b)
    }
    fn control(&mut self, _: Binding, _: Control) -> bool {
        panic!()
    }
    fn version(&self) -> Result<String, Error> {
        panic!()
    }
    fn settings(&self, _: bool) -> Result<Option<Settings>, Error> {
        panic!()
    }
    fn replace_settings(&mut self, _: Binding, _: &Settings, _: Settings) -> bool {
        panic!()
    }
    fn palette(&self, key: Key, view: u64) -> Option<(palette::Surface, &str)> {
        (self.lab.fail != "dead").then_some((
            palette::Surface {
                key,
                view,
                owner: self.lab.frame.get().lifetime,
                generation: self.generation,
                navigation: None,
                dialog: self.dialog,
                width: 1200,
                height: 800,
            },
            HOME,
        ))
    }
    fn palette_effect(&mut self, t: palette::Surface, e: palette::Op) -> bool {
        assert!(self.palette(t.key, t.view).unwrap().0 == t);
        match e {
            palette::Op::Open {
                width,
                height,
                top_offset,
            } => {
                self.push(json!([width, height, top_offset]));
                self.dialog = Some(7)
            }
            palette::Op::Focus => self.push(json!("dialog-focus")),
            _ => panic!(),
        }
        true
    }
}
impl Adapter for Keys {
    fn is_mac(&self) -> bool {
        self.mac
    }
    fn listen(&mut self, _: Session) -> Option<Lease> {
        if self.lab.fail == "listen" {
            return None;
        }
        self.push(json!("browser-window-focus"));
        self.push(json!("browser-window-blur"));
        let c = self.removed.clone();
        Some(Lease::new(move || *c.lock().unwrap() += 1))
    }
    fn acquire(&mut self, a: &'static str, hot: Hotkey) -> Option<Lease> {
        let i = self.attempts.len() % 8;
        self.attempts.push(hot);
        self.push(json!(format!("+{a}")));
        if self.lab.fail == "blur" {
            self.focus = None
        }
        if self.lab.fail == "lock" {
            self.lab.locked = true
        }
        if self.fail & (1 << i) != 0 {
            return None;
        }
        let log = self.log.clone();
        Some(Lease::new(move || {
            log.lock().unwrap().push(json!(format!("-{a}")))
        }))
    }
    fn focused(&self, k: Key) -> Option<u64> {
        assert_eq!(self.lab.key, Some(k));
        self.focus
    }
    fn has_tab(&self, k: Key, view: u64) -> bool {
        assert_eq!(self.lab.key, Some(k));
        self.lab.created.contains(&view)
            && !(self.lab.fail == "retired" && Some(&view) == self.lab.created.first())
    }
    fn defer(&mut self, b: Blur) {
        self.push(json!("defer"));
        self.ticks.push(b)
    }
    fn prevent_default(&mut self, focus: u64) {
        assert_eq!(self.focus, Some(focus));
        self.push(json!("prevent"));
        if self.lab.fail == "move" {
            self.focus = None
        }
    }
}
fn fixture() -> (TempDir, App, Keys, Key) {
    let (d, mut w, lab, k) = setup();
    let mut h = Keys {
        lab,
        mac: false,
        focus: Some(1),
        log: Arc::default(),
        attempts: vec![],
        fail: 0,
        ticks: vec![],
        dialog: None,
        tabs: vec![],
        generation: 1,
        removed: Arc::default(),
    };
    w.handle(k, Event::Enter, 2, &mut h).unwrap();
    h.take();
    (d, w, h, k)
}
#[test]
fn handoff() {
    let (_d, mut w, mut h, k) = fixture();
    h.focus = None;
    h.fail = 18;
    let s = w.start_shortcuts(k, &mut h).unwrap();
    assert!(w.get_registered(s, &h).unwrap().is_empty());
    h.focus = Some(1);
    w.shortcut_focus(s, &mut h).unwrap();
    assert_eq!(h.fire(&mut w, 1), Err(Error::Stale));
    h.registered(&w, s);
    w.shortcut_focus(s, &mut h).unwrap();
    h.focus = None;
    w.shortcut_blur(s, &mut h).unwrap();
    assert_eq!(h.fire(&mut w, 0), Err(Error::Stale));
    h.focus = Some(2);
    w.shortcut_focus(s, &mut h).unwrap();
    h.tick(&mut w).unwrap();
    h.registered(&w, s);
    h.focus = None;
    w.shortcut_blur(s, &mut h).unwrap();
    assert_eq!(w.get_registered(s, &h).unwrap().len(), 6);
    h.tick(&mut w).unwrap();
    h.registered(&w, s);
    w.stop_shortcuts(s, &h).unwrap();
    compare(
        "handoff",
        json!(h.take()),
        "5b031749ab5743949efe86691be5562a66d86ce99255e55737f80c0fffec3139",
    );
}
#[test]
fn routes() {
    let (_d, mut w, mut h, k) = fixture();
    let s = w.start_shortcuts(k, &mut h).unwrap();
    assert!(s == w.start_shortcuts(k, &mut h).unwrap());
    assert_eq!(h.attempts.len(), 8);
    h.take();
    for i in 0..8 {
        h.fire(&mut w, i).unwrap()
    }
    h.fire(&mut w, 0).unwrap();
    h.lab.locked = true;
    for i in 0..8 {
        assert_eq!(h.fire(&mut w, i), Err(Error::Stale))
    }
    compare(
        "routes",
        json!(h.take()),
        "dadac246e3a71e37ca9ed7d9766ea094ca3677f1593d2d502f11494c0baf1e2c",
    );
}
fn digit() -> Input<'static> {
    Input {
        kind: "keyDown",
        key: "1",
        meta: true,
        control: true,
        alt: false,
        shift: false,
    }
}
#[test]
fn digits() {
    for mac in [false, true] {
        let (_d, mut w, mut h, k) = fixture();
        h.mac = mac;
        for n in 3..5 {
            w.handle(
                k,
                Event::Tab(yc_desktop::tabs::Action::Open {
                    url: None,
                    title: "",
                    pinned: false,
                }),
                n,
                &mut h,
            )
            .unwrap()
        }
        let first = h.tabs[0].clone();
        w.handle(
            k,
            Event::Tab(yc_desktop::tabs::Action::Select(&first)),
            5,
            &mut h,
        )
        .unwrap();
        let s = w.start_shortcuts(k, &mut h).unwrap();
        h.take();
        let mut all = vec![];
        for kind in ["keyDown", "keyUp"] {
            for key in ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "01", "K"] {
                for m in 0..16 {
                    all.push(json!([kind, key, m]));
                    w.window_input(
                        s,
                        Input {
                            kind,
                            key,
                            control: m & 1 != 0,
                            meta: m & 2 != 0,
                            alt: m & 4 != 0,
                            shift: m & 8 != 0,
                        },
                        6,
                        &mut h,
                    )
                    .unwrap();
                    for v in h.take() {
                        if v == "layout" {
                            let id = w.state(k, &h).unwrap().active_id.unwrap();
                            all.push(json!(format!(
                                "select{}",
                                h.tabs.iter().position(|t| t == id).unwrap()
                            )));
                        }
                        all.push(v);
                    }
                }
            }
        }
        h.lab.locked = true;
        assert_eq!(w.window_input(s, digit(), 7, &mut h), Err(Error::Stale));
        all.extend(h.take());
        if mac {
            compare(
                "darwin",
                json!(all),
                "2f24289d49137bfd83c44a9d99894b7ad790c5a2e10c9d14dba2bc49f608550e",
            )
        } else {
            compare(
                "win32",
                json!(all),
                "59b1712bfed4a3c9f8337cf68b270f788d4487451795cc7af4fd7f38b9a37607",
            )
        }
    }
}

#[test]
fn acquisition() {
    let (_d, mut w, mut h, k) = fixture();
    h.lab.fail = "listen";
    assert!(matches!(w.start_shortcuts(k, &mut h), Err(Error::Host)));
    for reason in ["blur", "lock"] {
        h.focus = Some(1);
        h.lab.fail = reason;
        assert!(matches!(w.start_shortcuts(k, &mut h), Err(Error::Stale)));
        assert_eq!(h.take().last(), Some(&json!("-CommandOrControl+K")));
        h.lab.locked = false;
    }
    h.lab.fail = "";
    h.attempts.clear();
    h.fail = 255;
    let s = w.start_shortcuts(k, &mut h).unwrap();
    assert_eq!(h.attempts.len(), 8);
    assert!(w.get_registered(s, &h).unwrap().is_empty());
    h.fail = 0;
    w.shortcut_focus(s, &mut h).unwrap();
    let mut copy = w.get_registered(s, &h).unwrap();
    copy.clear();
    assert_eq!(w.get_registered(s, &h).unwrap().len(), 8);
    assert_eq!(h.fire(&mut w, 0), Err(Error::Stale));
    h.take();
    w.close(k, 8, &mut h).unwrap();
    assert_eq!(h.take().len(), 8);
    assert_eq!(*h.removed.lock().unwrap(), 3);
    assert_eq!(w.shortcut_focus(s, &mut h), Err(Error::Stale));
}
#[test]
fn generations() {
    let (_d, mut w, mut h, k) = fixture();
    let s = w.start_shortcuts(k, &mut h).unwrap();
    h.take();
    let capture = |w: &App, h: &Keys| w.bind_shortcut(h.attempts[2], h).unwrap();
    let first = capture(&w, &h);
    h.generation += 1;
    assert_eq!(w.deliver_shortcut(first, &mut h), Err(Error::Stale));
    let second = capture(&w, &h);
    h.focus = Some(4);
    assert_eq!(w.deliver_shortcut(second, &mut h), Err(Error::Stale));
    h.lab.owner += 1;
    assert_eq!(h.fire(&mut w, 2), Err(Error::Stale));
    h.lab.owner -= 1;
    h.lab.fail = "dead";
    assert_eq!(h.fire(&mut w, 2), Err(Error::Stale));
    assert_eq!(w.window_input(s, digit(), 9, &mut h), Err(Error::Stale));
    assert!(h.take().is_empty());
    h.lab.fail = "move";
    assert_eq!(w.window_input(s, digit(), 9, &mut h), Err(Error::Stale));
    assert_eq!(h.take(), vec![json!("prevent")]);
    h.lab.fail = "";
    h.focus = Some(5);
    let pending = capture(&w, &h);
    w.shortcut_blur(s, &mut h).unwrap();
    assert_eq!(w.deliver_shortcut(pending, &mut h), Err(Error::Stale));
    w.shortcut_blur(s, &mut h).unwrap();
    h.focus = None;
    h.tick(&mut w).unwrap();
    assert_eq!(w.get_registered(s, &h).unwrap().len(), 8);
    h.tick(&mut w).unwrap();
    h.focus = Some(6);
    w.shortcut_focus(s, &mut h).unwrap();
    assert_eq!(h.fire(&mut w, 2), Err(Error::Stale));
    let mut f = h.lab.frame.get();
    f.lifetime.lock += 1;
    h.lab.frame.set(f);
    assert_eq!(h.fire(&mut w, 10), Err(Error::Stale));
    assert_eq!(w.window_input(s, digit(), 10, &mut h), Err(Error::Stale));
    let next = w.start_shortcuts(k, &mut h).unwrap();
    assert!(s != next);
    assert_eq!(w.stop_shortcuts(s, &h), Err(Error::Stale));
    assert_eq!(w.get_registered(next, &h).unwrap().len(), 8);
}
#[test]
fn shutdown() {
    let (_d, mut w, mut h, k) = fixture();
    let old = w.start_shortcuts(k, &mut h).unwrap();
    let pending = w.bind_shortcut(h.attempts[0], &h).unwrap();
    w.shortcut_blur(old, &mut h).unwrap();
    w.stop_shortcuts(old, &h).unwrap();
    assert_eq!(w.shortcut_focus(old, &mut h), Err(Error::Stale));
    assert_eq!(w.window_input(old, digit(), 9, &mut h), Err(Error::Stale));
    let next = w.start_shortcuts(k, &mut h).unwrap();
    assert_eq!(h.tick(&mut w), Err(Error::Stale));
    assert_eq!(w.deliver_shortcut(pending, &mut h), Err(Error::Stale));
    assert_eq!(w.get_registered(next, &h).unwrap().len(), 8);
    h.take();
    w.handle(
        k,
        Event::Navigated("https://clinic.example/signin"),
        10,
        &mut h,
    )
    .unwrap();
    assert_eq!(h.take().len(), 8);
    assert!(w.start_shortcuts(k, &mut h).is_err());
    w.handle(k, Event::Navigated(HOME), 11, &mut h).unwrap();
    w.start_shortcuts(k, &mut h).unwrap();
    h.take();
    assert_eq!(h.fire(&mut w, 8), Err(Error::Stale));
    w.sign_out(k, 12, &mut h).unwrap();
    assert_eq!(h.take().len(), 8);
    assert_eq!(*h.removed.lock().unwrap(), 3);
}
#[test]
fn routing_failures() {
    let (d, mut w, mut h, k) = fixture();
    w.start_shortcuts(k, &mut h).unwrap();
    for (fail, err, focus) in [
        ("load", Error::Host, false),
        ("replace", Error::Stale, false),
        ("focus", Error::Host, true),
    ] {
        h.lab.fail = fail;
        h.take();
        assert_eq!(h.fire(&mut w, 5), Err(err));
        w.flush(k, &mut h).unwrap();
        assert_eq!(
            h.take(),
            if focus {
                vec![json!("/chat"), json!("focus")]
            } else {
                vec![json!("/chat")]
            }
        );
    }
    w.close(k, 11, &mut h).unwrap();
    drop(w);
    let policy = Navigation::from_settings(|k| match k {
        "YC_DESKTOP_START_URL" => Some(HOME.into()),
        "YC_DESKTOP_BLOCKED_PATH_PREFIXES" => Some("/chat".into()),
        _ => None,
    });
    let mut w = Desktop::new(
        Profile::bind(d.path()).unwrap(),
        7,
        policy,
        Url::parse("file:///app/offline.html").unwrap(),
    )
    .unwrap();
    h.lab.fail = "";
    h.lab.key = None;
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
    h.lab.key = Some(k);
    w.handle(k, Event::Published, 1, &mut h).unwrap();
    w.start_shortcuts(k, &mut h).unwrap();
    h.take();
    assert_eq!(
        h.fire(&mut w, 13),
        Err(Error::Tab(yc_desktop::tabs::Error::Forbidden))
    );
    assert!(h.take().is_empty());
}

#[test]
fn split_target() {
    use yc_desktop::tabs::Action;
    let (_d, mut w, mut h, k) = fixture();
    w.handle(
        k,
        Event::Tab(Action::Open {
            url: None,
            title: "",
            pinned: false,
        }),
        3,
        &mut h,
    )
    .unwrap();
    w.handle(k, Event::Tab(Action::ToggleSplit), 4, &mut h)
        .unwrap();
    let s = w.start_shortcuts(k, &mut h).unwrap();
    h.take();
    h.lab.fail = "retired";
    assert_eq!(w.window_input(s, digit(), 5, &mut h), Err(Error::Stale));
    assert_eq!(h.take(), vec![json!("prevent")]);
    let state = w.state(k, &h).unwrap();
    assert_eq!(state.active_id, Some(h.tabs[1].as_str()));
    assert_eq!(state.split_id, Some(h.tabs[0].as_str()));
    h.lab.fail = "";
    w.window_input(s, digit(), 6, &mut h).unwrap();
    let state = w.state(k, &h).unwrap();
    assert_eq!(state.active_id, Some(h.tabs[0].as_str()));
    assert!(state.split_id.is_none());
    assert_eq!(
        h.take(),
        vec![
            json!("prevent"),
            json!("detach1"),
            json!("attach0"),
            json!("layout")
        ]
    );
}
