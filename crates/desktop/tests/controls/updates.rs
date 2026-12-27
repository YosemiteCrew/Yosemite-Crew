use super::*;
use UpdateEvent::{Available, Current, Downloaded, Rejected, Reply};
use updates::*;
const V: &str = "1.2.3-beta.1";
fn compare(name: &str, v: Value, expected: &str) {
    let digest = openssl::sha::sha256(&serde_json::to_vec(&v).unwrap())
        .map(|b| format!("{b:02x}"))
        .join("");
    println!("DIGEST {name} {digest}");
    assert_eq!(digest, expected, "{name}");
}
#[derive(Default)]
struct Memory {
    trace: Vec<Value>,
    raw: Option<Vec<u8>>,
    clock: u64,
    fail: bool,
}
impl Store for Memory {
    fn now(&self) -> u64 {
        self.clock
    }
    fn read(&mut self) -> Option<Vec<u8>> {
        self.trace.push(json!("read"));
        self.raw.clone()
    }
    fn write(&mut self, b: &[u8]) -> bool {
        if self.fail {
            return false;
        }
        self.trace.push(json!(std::str::from_utf8(b).unwrap()));
        self.raw = Some(b.to_vec());
        true
    }
    fn warn(&mut self, s: &'static str) {
        self.trace.push(json!(s))
    }
}
#[test]
fn launch_and_exit() {
    let mut m = Memory::default();
    let mut cases = vec![
        "{".into(),
        "null".into(),
        "{}".into(),
        r#"{"currentVersion":3,"crashCount":"3"}"#.into(),
    ];
    for (v, n, age) in [
        (V, 1, 1),
        (V, 2, 299999),
        (V, 3, 299999),
        (V, 3, 300000),
        (V, 4, 300001),
        ("old", 4, 1),
    ] {
        cases.push(json!({"currentVersion":v,"crashCount":n,"firstCrashTimestamp":900000-age,"lastCrashTimestamp":900000-age,"updatedAt":2}).to_string());
    }
    for data in cases {
        m.raw = Some(data.into_bytes());
        m.clock = 900000;
        let (mut u, r) = Updates::launch(V, &mut m);
        m.trace.push(json!(r.tracker));
        assert_eq!(r.written, (!r.rollback_warning).then_some(true));
        m.clock += 10;
        assert!(u.clean_exit(&mut m));
    }
    compare(
        "tracker",
        json!(m.trace),
        "ecc52215017575465860f16e7840e93bb67f3f6171563574ed154bdfc269eb5a",
    );
    m.fail = true;
    let (mut u, r) = Updates::launch(V, &mut m);
    assert_eq!(r.written, Some(false));
    assert!(!u.clean_exit(&mut m));
}
#[test]
fn rolling_window() {
    let mut m = Memory {
        raw: Some(b"{}".to_vec()),
        ..Default::default()
    };
    for clock in [100, 300100, 300101, 600102] {
        m.clock = clock;
        let (t, ok) = Tracker::record(V, &mut m);
        assert!(ok);
        m.trace.push(json!(t.decision(V, &m).1));
    }
    compare(
        "clock",
        json!(m.trace),
        "d5221d5a0442be8a2279d3da7abe6c23a6e4e2fb5677f3e82b0b01fd3fdb4da2",
    )
}
fn name(c: Channel) -> &'static str {
    match c {
        Channel::Beta => "beta",
        Channel::Latest => "latest",
    }
}
#[test]
fn managed_channels() {
    let mut table = vec![];
    for v in [
        "1.2.3",
        "1.2.3-beta",
        " 01.2.3-BETA.1 ",
        "0.0.0-beta-x",
        "1.2.3-betax",
        "1.2.3-beta+1",
        "v1.2.3-beta",
        "1..3-beta",
        "1.2.3.4-beta",
        "",
    ] {
        for env in [
            None,
            Some(""),
            Some(" \t"),
            Some("BETA"),
            Some("beta "),
            Some("latest"),
            Some("x"),
        ] {
            for pref in [None, Some(Channel::Latest), Some(Channel::Beta)] {
                let c = channel(v, env, pref);
                table.push(json!([name(c), c == Channel::Beta]));
            }
        }
    }
    compare(
        "channels",
        json!(table),
        "93e4653fcc11cd528ba66e936a88fb26cc919eabc1f334c585049b31b2baa8eb",
    )
}
#[derive(Default)]
struct Sink {
    packaged: bool,
    disable: Option<&'static str>,
    managed: Option<&'static str>,
    preferred: Option<Channel>,
    fail: &'static str,
    trace: Vec<Value>,
    auto: Option<Ticket>,
    manual: Option<Ticket>,
    prompt: Option<Ticket>,
}
impl Port for Sink {
    fn config(&self) -> Config<'_> {
        Config {
            packaged: self.packaged,
            disable: self.disable,
            managed: self.managed,
            preferred: self.preferred,
        }
    }
    fn schedule(&mut self, t: Ticket, o: Operation) -> bool {
        if self.fail == "setup" {
            return false;
        }
        use Operation::*;
        self.trace.push(match o {
            Channel(c) => json!(name(c)),
            AllowPrerelease(v) => json!(v),
            AutoDownload | InstallOnQuit => json!(true),
            Listen(Signal::Downloaded) => json!("update-downloaded"),
            Listen(Signal::Error) | Once(Signal::Error) => json!("error"),
            Once(Signal::Current) => json!("update-not-available"),
            Once(Signal::Available) => json!("update-available"),
            Check => {
                self.manual = Some(t);
                json!("check")
            }
            CheckAndNotify => {
                self.auto = Some(t);
                json!("notify")
            }
            _ => panic!(),
        });
        true
    }
    fn dialog(&mut self, d: Dialog, r: Option<Ticket>) -> bool {
        self.prompt = r;
        self.trace.push(json!(d));
        self.fail != "dialog"
    }
    fn log(&mut self, s: &'static str) {
        self.trace.push(json!(s))
    }
    fn verified(&self, t: Ticket, r: u64) -> bool {
        Some(t) == self.auto && r == 17 && self.fail != "verify"
    }
    fn restart(&mut self, t: Ticket, r: u64) -> bool {
        assert!(self.verified(t, r));
        self.trace.push(json!("restart"));
        self.fail != "restart"
    }
}
struct Fake {
    lab: Lab,
    engine: Updates,
    port: Sink,
    click: Option<menu::Click>,
}
impl Host for Fake {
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
    fn apply(&mut self, k: Key, p: &Navigation, s: &Step) -> bool {
        if matches!(s, Step::Updates(_)) {
            return self
                .engine
                .step(k, self.lab.frame.get().lifetime, s, &mut self.port);
        }
        self.lab.apply(k, p, s)
    }
}
impl Native for Fake {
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
        Some((
            palette::Surface {
                key,
                view,
                owner: self.lab.frame.get().lifetime,
                generation: 1,
                navigation: None,
                dialog: None,
                width: 1200,
                height: 800,
            },
            HOME,
        ))
    }
}
impl menu::Adapter for Fake {
    fn config(&self) -> menu::Config<'_> {
        menu::Config {
            platform: menu::Platform::Linux,
            packaged: self.port.packaged,
            locale: None,
            app_name: "Test",
            provider: "",
            help: &[],
        }
    }
    fn install(&mut self, _: Key, tree: Vec<menu::Item>) -> bool {
        self.click = tree
            .iter()
            .flat_map(|i| i.submenu.as_ref().unwrap())
            .find(|i| i.label.as_deref() == Some("Check for Updates..."))
            .unwrap()
            .click
            .clone();
        true
    }
    fn has_view(&self, _: Key, _: u64) -> bool {
        false
    }
    fn request(&mut self, t: palette::Surface, e: menu::MenuEffect) -> bool {
        self.engine.menu(t, &e, &mut self.port)
    }
}
impl Bridge for Fake {
    fn updater(&mut self) -> (&mut Updates, &mut dyn Port) {
        (&mut self.engine, &mut self.port)
    }
}
fn boot(port: Sink) -> (TempDir, App, Fake, Key) {
    let (d, mut w, mut lab, k) = setup();
    w.close(k, 0, &mut lab).unwrap();
    lab.key = None;
    let mut h = Fake {
        lab,
        engine: Updates::launch(V, &mut Memory::default()).0,
        port,
        click: None,
    };
    let k = w
        .open(
            Launch {
                saved: &Value::Null,
                displays: &[],
                version: V,
                last_seen: "1",
                channel: "stable",
                orientation: Orientation::Horizontal,
            },
            0,
            &mut h,
        )
        .unwrap();
    h.lab.key = Some(k);
    w.handle(k, Event::Published, 1, &mut h).unwrap();
    w.install_menu(k, &mut h).unwrap();
    (d, w, h, k)
}
fn click(w: &mut App, h: &mut Fake) {
    w.menu_click(&h.click.clone().unwrap(), 2, h).unwrap();
}
fn packaged() -> Sink {
    Sink {
        packaged: true,
        ..Default::default()
    }
}
#[test]
fn ready_prompt() {
    let (_d, w, mut h, _) = boot(packaged());
    for (v, r) in [
        (Some("2.0.0"), Some(1)),
        (None, None),
        (Some("3.1"), Some(0)),
    ] {
        w.update_event(h.port.auto.unwrap(), Downloaded(17, v), &mut h)
            .unwrap();
        assert_eq!(
            w.update_event(h.port.prompt.unwrap(), Reply(r), &mut h),
            r.map(|_| ()).ok_or(Error::Host)
        );
    }
    compare(
        "ready",
        json!(h.port.trace),
        "ef2e6fb37f6e2117548595508de80c5e30fbf97954096cd5fdeeb299c1cba474",
    )
}
#[test]
fn manual_menu() {
    let (_d, mut w, mut h, _) = boot(Sink {
        preferred: Some(Channel::Latest),
        disable: Some("1"),
        ..packaged()
    });
    for e in [
        Current(Some("1.2.3")),
        Available(Some("2.0")),
        Current(None),
        Available(None),
        UpdateEvent::Error,
    ] {
        click(&mut w, &mut h);
        w.update_event(h.port.manual.unwrap(), e, &mut h).unwrap();
    }
    compare(
        "manual",
        json!(h.port.trace),
        "e466d65937d1aaac105b8e9f28a886a1439d356bea24c4c7cd52c75e725882c3",
    )
}
#[test]
fn unavailable_and_rejected() {
    let (_d, mut w, mut h, k) = boot(Sink::default());
    click(&mut w, &mut h);
    h.port.packaged = true;
    h.port.fail = "setup";
    let owner = h.lab.frame.get().lifetime;
    assert!(
        h.engine
            .step(k, owner, &Step::Updates("beta".into()), &mut h.port)
    );
    click(&mut w, &mut h);
    h.port.fail = "";
    h.port.managed = Some("beta");
    assert!(
        h.engine
            .step(k, owner, &Step::Updates("latest".into()), &mut h.port)
    );
    for e in [Rejected, UpdateEvent::Error] {
        w.update_event(h.port.auto.unwrap(), e, &mut h).unwrap()
    }
    click(&mut w, &mut h);
    w.update_event(h.port.manual.unwrap(), Rejected, &mut h)
        .unwrap();
    compare(
        "failures",
        json!(h.port.trace),
        "ef6efe6c803e5f9a88653eb6cfd2e5cf6776550347b30cb083cbed61135b4e35",
    )
}
#[test]
fn receipt_binding() {
    let (_d, w, mut h, _) = boot(packaged());
    let a = h.port.auto.unwrap();
    assert_eq!(
        w.update_event(a, Downloaded(3, None), &mut h),
        Err(Error::Stale)
    );
    h.port.fail = "dialog";
    assert_eq!(
        w.update_event(a, Downloaded(17, None), &mut h),
        Err(Error::Host)
    );
    for failure in ["verify", "restart"] {
        h.port.fail = "";
        w.update_event(a, Downloaded(17, None), &mut h).unwrap();
        let old = h.port.prompt.unwrap();
        w.update_event(a, Downloaded(17, Some("bad\nname")), &mut h)
            .unwrap();
        assert_eq!(
            h.port.trace.last().unwrap()["message"],
            "A new version of Yosemite Crew PIMS is ready."
        );
        assert_eq!(
            w.update_event(old, Reply(Some(0)), &mut h),
            Err(Error::Stale)
        );
        h.port.fail = failure;
        let p = h.port.prompt.unwrap();
        assert_eq!(
            w.update_event(p, Reply(Some(0)), &mut h),
            Err(if failure == "verify" {
                Error::Stale
            } else {
                Error::Host
            })
        );
        assert_eq!(w.update_event(p, Reply(Some(0)), &mut h), Err(Error::Stale));
    }
}
#[test]
fn retire_callbacks() {
    let (_d, mut w, mut h, k) = boot(packaged());
    let a = h.port.auto.unwrap();
    let t = w.palette_target(k, &h).unwrap();
    assert!(!h.engine.step(k, t.owner, &Step::DestroyAll, &mut h.port));
    assert!(!h.engine.menu(t, &menu::MenuEffect::Next, &mut h.port));
    click(&mut w, &mut h);
    let m = h.port.manual.unwrap();
    click(&mut w, &mut h);
    let n = h.port.manual.unwrap();
    let count = h.port.trace.len();
    assert_eq!(w.update_event(m, Current(None), &mut h), Err(Error::Stale));
    assert_eq!(
        w.update_event(n, Downloaded(17, None), &mut h),
        Err(Error::Stale)
    );
    assert_eq!(w.update_event(a, Current(None), &mut h), Err(Error::Stale));
    h.port.preferred = Some(Channel::Latest);
    assert_eq!(
        w.update_event(a, Downloaded(17, None), &mut h),
        Err(Error::Stale)
    );
    h.port.preferred = None;
    h.lab.locked = true;
    assert_eq!(
        w.update_event(a, Downloaded(17, None), &mut h),
        Err(Error::Stale)
    );
    h.lab.locked = false;
    let mut f = h.lab.frame.get();
    f.lifetime.lock += 1;
    h.lab.frame.set(f);
    assert_eq!(
        w.update_event(n, Available(None), &mut h),
        Err(Error::Stale)
    );
    assert_eq!(h.port.trace.len(), count);
    assert!(
        h.engine
            .step(k, f.lifetime, &Step::Updates("latest".into()), &mut h.port)
    );
    let b = h.port.auto.unwrap();
    assert_eq!(h.port.trace[h.port.trace.len() - 7], "latest");
    w.update_event(b, UpdateEvent::Error, &mut h).unwrap();
    let mut mem = Memory::default();
    assert!(h.engine.clean_exit(&mut mem));
    assert!(!h.engine.clean_exit(&mut mem));
    assert!(
        !h.engine
            .step(k, f.lifetime, &Step::Updates("beta".into()), &mut h.port)
    );
    assert_eq!(
        w.update_event(b, Downloaded(17, None), &mut h),
        Err(Error::Stale)
    );
    w.close(k, 3, &mut h).unwrap();
    assert_eq!(
        w.update_event(b, UpdateEvent::Error, &mut h),
        Err(Error::Stale)
    );
}
