use super::*;
use displays::*;
use palette::Surface;
const TWO: &str = "https://clinic.example/start/2";
const FOREIGN: &str = "https://other.invalid/";
const AREA: Area = Area {
    x: -1200.,
    y: 20.,
    width: 1200.,
    height: 800.,
};
const OTHER: Area = Area {
    x: 0.,
    y: -40.,
    width: 800.,
    height: 500.,
};
fn displays() -> Vec<Display> {
    vec![
        Display {
            id: 0,
            bounds: AREA,
            primary: true,
            scale: 1.,
        },
        Display {
            id: 1,
            bounds: OTHER,
            primary: false,
            scale: 1.,
        },
    ]
}
fn compare(name: &str, v: Value, expected: &str) {
    let digest = openssl::sha::sha256(&serde_json::to_vec(&v).unwrap())
        .map(|b| format!("{b:02x}"))
        .join("");
    println!("DIGEST {name} {digest}");
    assert_eq!(digest, expected, "{name}");
}
fn coords(a: Area) -> Value {
    json!({"x":a.x as i64,"y":a.y as i64,"width":a.width as i64,"height":a.height as i64})
}
#[test]
fn pin_geometry() {
    let cases = [
        pin_bounds(AREA, None),
        pin_bounds(OTHER, None),
        pin_bounds(OTHER, Some((960., 100.))),
        pin_bounds(
            Area {
                x: -1.5,
                y: -25.5,
                width: 900.,
                height: 900.,
            },
            None,
        ),
    ];
    compare(
        "bounds",
        json!(cases.map(|a| coords(a.unwrap()))),
        "79f1ba40471ed785debb5e1076c8c75524eb86e30963fb5ea1daaee7c1f06d61",
    );
    for v in [0., -1., f64::NAN, f64::INFINITY] {
        assert!(pin_bounds(AREA, Some((1., v))).is_none());
        assert!(pin_bounds(Area { width: v, ..AREA }, None).is_none());
    }
}
#[test]
fn monitor_selection() {
    let mut d = displays();
    compare(
        "selection",
        json!(
            [select(&d, 0), select(&d, 1), select(&d, 5), select(&[], 1)]
                .map(|a| coords(a.unwrap()))
        ),
        "669a7191e57a0613ffdea346350672223cbaeef75a48f4fd50a5a6dc60c35162",
    );
    d[0].scale = 0.;
    assert!(select(&d, 0).is_none());
    d[1].bounds.y = f64::NAN;
    assert!(select(&d, 1).is_none());
}
#[test]
fn inert_labels() {
    use markup::*;
    let b = Label {
        name: "B",
        owner: "",
        status: "in-treatment",
        reason: "",
        wait: 0,
    };
    let c = Label {
        name: "C",
        status: "waiting",
        ..b
    };
    let a = Label {
        name: "<&\">",
        owner: "A&B",
        status: "checked-in",
        reason: "<>",
        wait: 5,
    };
    compare(
        "markup",
        json!([html("Day", &[]), html("Day", &[a, b, c])]),
        "c114dd179371995f99c3bfc739521c8356e5db32cd6233922b0f91650f71b666",
    );
    let output = html(
        "<D>",
        &[Label {
            name: "N",
            status: "\"><tag>",
            reason: "",
            owner: "",
            wait: 0,
        }],
    );
    assert!(output.contains("status-waiting\">&quot;&gt;&lt;tag&gt;"));
    assert!(output.contains("&lt;D&gt;"));
}
struct Sink {
    log: Vec<Value>,
    native: u64,
    live: Vec<(Id, u64)>,
    covered: Vec<Id>,
    list: Option<Vec<Display>>,
    fail: &'static str,
}
impl Port for Sink {
    fn work_area(&self, _: Key) -> Option<Area> {
        (self.fail != "area").then_some(AREA)
    }
    fn screens(&self) -> Option<Vec<Display>> {
        self.list.clone()
    }
    fn info(&mut self, title: &'static str, detail: &'static str, button: &'static str) -> bool {
        self.log
            .push(json!({"type":"info","message":title,"detail":detail,"buttons":[button]}));
        self.fail != "info"
    }
    fn create_hidden(
        &mut self,
        _: Surface,
        id: Id,
        bounds: Area,
        style: Style,
        policy: &Navigation,
    ) -> Option<u64> {
        if self.fail == "create" {
            return None;
        }
        assert_eq!(policy.partition(), "persist:yosemitecrew-pims");
        let mut v = coords(bounds);
        v["webPreferences"] = json!("secure");
        match style {
            Style::Floating {
                title,
                min_width,
                min_height,
            } => {
                v["title"] = json!(title);
                v["minWidth"] = json!(min_width);
                v["minHeight"] = json!(min_height);
                v["alwaysOnTop"] = json!(true)
            }
            Style::Fullscreen => v["fullscreen"] = json!(true),
        }
        self.log.push(v);
        self.native += 1;
        self.live.push((id, self.native));
        Some(self.native)
    }
    fn alive(&self, id: Id, n: u64) -> bool {
        self.live.contains(&(id, n))
    }
    fn floating(&mut self, _: Id) -> bool {
        self.log.push(json!([true, "floating"]));
        self.fail != "floating"
    }
    fn guard(&mut self, _: Id, g: Guard) -> bool {
        let s = match g {
            Guard::Navigate => "will-navigate",
            Guard::Redirect => "will-redirect",
        };
        self.log.push(json!(s));
        self.fail != s
    }
    fn load(&mut self, _: Id, url: &Url) -> bool {
        self.log.push(json!(url.as_str()));
        self.fail != "load"
    }
    fn focus(&mut self, id: Id, n: u64) -> bool {
        assert!(self.alive(id, n));
        self.log.push(json!(["focus", n]));
        self.fail != "focus"
    }
    fn conceal(&mut self, id: Id, _: u64) {
        self.covered.push(id)
    }
    fn close(&mut self, id: Id, n: u64) -> bool {
        assert!(self.covered.contains(&id));
        self.log.push(json!(["close", n]));
        if self.fail == "close" {
            return false;
        }
        self.live.retain(|pair| pair != &(id, n));
        true
    }
}
struct Shell {
    lab: Lab,
    active: &'static str,
    click: Option<menu::Click>,
    queue: Option<Request>,
    manager: Manager,
    sink: Sink,
}
impl Bridge for Shell {
    fn displays(&mut self) -> (&mut Manager, &mut dyn Port) {
        (&mut self.manager, &mut self.sink)
    }
}
impl Host for Shell {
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
        if matches!(s, Step::DestroyAll) {
            return self.manager.close_all(&mut self.sink);
        }
        self.lab.apply(k, p, s)
    }
}
impl Native for Shell {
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
    fn palette(&self, key: Key, view: u64) -> Option<(Surface, &str)> {
        (self.lab.fail != "dead").then_some((
            Surface {
                key,
                view,
                owner: self.lab.frame.get().lifetime,
                generation: 1,
                navigation: None,
                dialog: None,
                width: 1200,
                height: 800,
            },
            self.active,
        ))
    }
    fn palette_effect(&mut self, t: Surface, e: palette::Op) -> bool {
        self.queue = Request::palette(t, e);
        self.queue.is_some()
    }
}
impl menu::Adapter for Shell {
    fn config(&self) -> menu::Config<'_> {
        menu::Config {
            platform: menu::Platform::Linux,
            packaged: true,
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
            .find(|i| i.label.as_deref() == Some("Open on Second Screen"))
            .unwrap()
            .click
            .clone();
        true
    }
    fn has_view(&self, _: Key, _: u64) -> bool {
        false
    }
    fn request(&mut self, t: Surface, e: menu::MenuEffect) -> bool {
        self.queue = Request::menu(t, e);
        self.queue.is_some()
    }
}
impl idle::Native for Shell {
    fn platform(&self) -> idle::Platform {
        idle::Platform::Other
    }
    fn sample(&self) -> idle::Sample<'_> {
        idle::Sample {
            minutes: 1.,
            managed: None,
            biometric: false,
            idle_seconds: 60,
        }
    }
    fn others(&self) -> Vec<idle::Auxiliary> {
        vec![]
    }
    fn main_minimized(&self) -> bool {
        false
    }
    fn perform(&mut self, _: Key, op: idle::Operation) -> bool {
        self.manager.idle(&op, &mut self.sink)
    }
}
fn start() -> (TempDir, App, Shell, Key) {
    let (d, mut w, mut lab, k) = setup();
    lab.url = "file:///app/command-palette.html";
    let mut h = Shell {
        lab,
        active: HOME,
        queue: None,
        click: None,
        manager: Manager::default(),
        sink: Sink {
            log: vec![],
            native: 10,
            live: vec![],
            covered: vec![],
            list: Some(displays()),
            fail: "",
        },
    };
    w.install_menu(k, &mut h).unwrap();
    (d, w, h, k)
}
impl Shell {
    fn pin(&mut self, w: &mut App) -> Result<Option<Id>, Error> {
        let b = w.bind_controls(self.lab.key.unwrap(), self)?;
        assert_eq!(
            w.invoke_control(
                b,
                "yc:execute-command",
                &[json!("pin-current"), json!(FOREIGN)],
                2,
                self
            )?,
            json!({"ok":true})
        );
        self.queue.take().map_or(Ok(None), |r| w.display(r, self))
    }
    fn second(&mut self, w: &mut App) -> Result<Option<Id>, Error> {
        w.menu_click(&self.click.clone().unwrap(), 2, self)?;
        w.display(self.queue.take().unwrap(), self)
    }
    fn probe(&mut self, w: &App, k: Key, id: Id, urls: [&str; 4]) {
        let checks = [Guard::Navigate, Guard::Redirect]
            .map(|_| urls.map(|u| w.display_allows(k, id, u, self)));
        self.sink.log.push(json!(checks));
    }
}
#[test]
fn palette_pin() {
    let (_d, mut w, mut h, k) = start();
    let id = h.pin(&mut w).unwrap().unwrap();
    assert_eq!(h.pin(&mut w), Ok(Some(id)));
    h.active = FOREIGN;
    assert_eq!(h.pin(&mut w), Ok(None));
    h.active = TWO;
    h.lab.locked = true;
    assert!(h.pin(&mut w).is_err());
    h.lab.locked = false;
    let other = h.pin(&mut w).unwrap().unwrap();
    assert_ne!(id, other);
    h.probe(
        &w,
        k,
        id,
        [
            HOME,
            FOREIGN,
            "file:///bad",
            "https://clinic.example/developers",
        ],
    );
    let list = w.display_list(k, &mut h).unwrap();
    h.sink.log.push(json!(
        list.iter().map(|e| e.url.as_str()).collect::<Vec<_>>()
    ));
    h.sink
        .log
        .push(json!(list.iter().any(|e| e.url.as_str() == HOME)));
    let closed = h.manager.close(id, &mut h.sink);
    h.sink.log.push(json!(closed));
    let again = h.manager.close(id, &mut h.sink);
    h.sink.log.push(json!(again));
    assert!(h.manager.close_all(&mut h.sink));
    compare(
        "pins",
        json!(h.sink.log),
        "90d851b8d3654d3737436e448b0267e432d3ae59227a6fe73bddeeb5f7619d0e",
    );
}
#[test]
fn second_screen() {
    let (_d, mut w, mut h, k) = start();
    h.sink.native = 12;
    for list in [None, Some(vec![]), Some(vec![displays()[0]])] {
        h.sink.list = list;
        assert_eq!(h.second(&mut w), Ok(None))
    }
    h.sink.list = Some(displays());
    h.active = "";
    let id = h.second(&mut w).unwrap().unwrap();
    h.active = TWO;
    let next = h.second(&mut w).unwrap().unwrap();
    assert_ne!(id, next);
    h.probe(&w, k, id, [HOME, FOREIGN, "not-url", "file:///bad"]);
    let list = w.display_list(k, &mut h).unwrap();
    h.sink.log.push(json!(
        list.iter()
            .map(|e| json!([e.config(), e.status()]))
            .collect::<Vec<_>>()
    ));
    assert!(h.manager.close_all(&mut h.sink));
    compare(
        "screens",
        json!(h.sink.log),
        "45c5ea22dae285e24991fd988785e94baf1aeb5692f01cfbe5f2b6ed95d9cf5d",
    );
}
#[test]
fn destroyed_and_replaced() {
    let (_d, mut w, mut h, k) = start();
    let old = h.pin(&mut w).unwrap().unwrap();
    h.sink.live.clear();
    h.sink.native = 10;
    let fresh = h.pin(&mut w).unwrap().unwrap();
    assert_ne!(fresh, old);
    h.manager.destroyed(old);
    assert!(!w.display_allows(k, old, HOME, &mut h));
    assert!(w.display_allows(k, fresh, HOME, &mut h));
    h.manager.destroyed(fresh);
    assert!(w.display_list(k, &mut h).unwrap().is_empty());
    let second = h.second(&mut w).unwrap().unwrap();
    assert!(!w.display_allows(k, second, "https://www.yosemitecrew.com/", &mut h));
    let pin = h.pin(&mut w).unwrap().unwrap();
    assert!(w.display_allows(k, pin, "https://www.yosemitecrew.com/", &mut h));
    let mut f = h.lab.frame.get();
    f.lifetime.user += 1;
    h.lab.frame.set(f);
    assert!(!w.display_allows(k, pin, HOME, &mut h));
    h.sink.fail = "close";
    assert!(matches!(w.display_list(k, &mut h), Err(Error::Host)));
    assert_eq!(h.sink.covered, vec![second, pin]);
    assert!(w.display_list(k, &mut h).unwrap().is_empty());
}
#[test]
fn sealed_and_stale() {
    let (_d, mut w, mut h, k) = start();
    let id = h.pin(&mut w).unwrap().unwrap();
    let second = h.second(&mut w).unwrap().unwrap();
    let t = w.palette_target(k, &h).unwrap();
    assert!(Request::palette(t, palette::Op::Settings).is_none());
    assert!(Request::menu(t, menu::MenuEffect::Next).is_none());
    let wrong = Request::palette(t, palette::Op::Pin(Url::parse(TWO).unwrap(), "ignored")).unwrap();
    assert_eq!(w.display(wrong, &mut h), Err(Error::Stale));
    w.menu_click(&h.click.clone().unwrap(), 3, &mut h).unwrap();
    let r = h.queue.take().unwrap();
    w.handle(k, Event::Enter, 4, &mut h).unwrap();
    assert_eq!(w.display(r, &mut h), Err(Error::Stale));
    w.install_menu(k, &mut h).unwrap();
    w.menu_click(&h.click.clone().unwrap(), 5, &mut h).unwrap();
    let pending = h.queue.take().unwrap();
    w.poll_idle(k, &mut h).unwrap();
    assert!(w.idle_locked());
    assert_eq!(h.sink.covered, vec![id, second]);
    assert!(h.sink.live.is_empty());
    assert_eq!(w.display(pending, &mut h), Err(Error::Stale));
    assert!(!w.display_allows(k, id, HOME, &mut h));
    assert_eq!(h.second(&mut w), Err(Error::Stale));
}
#[test]
fn denied_and_failed() {
    let (_d, mut w, mut h, k) = start();
    for url in [
        FOREIGN,
        "https://guest@clinic.example/",
        "not-url",
        "file:///bad",
        "https://clinic.example/developers",
    ] {
        h.active = url;
        assert_eq!(h.second(&mut w), Err(Error::Stale));
    }
    assert!(h.sink.log.is_empty());
    h.active = HOME;
    for fail in [
        "area",
        "create",
        "floating",
        "will-navigate",
        "will-redirect",
        "load",
    ] {
        h.sink.fail = fail;
        assert_eq!(h.pin(&mut w), Err(Error::Host));
        assert!(h.sink.live.is_empty());
    }
    h.sink.fail = "info";
    h.sink.list = None;
    assert_eq!(h.second(&mut w), Err(Error::Host));
    h.sink.fail = "focus";
    let id = h.pin(&mut w).unwrap().unwrap();
    assert_eq!(h.pin(&mut w), Err(Error::Host));
    h.lab.fail = "dead";
    assert!(!w.display_allows(k, id, HOME, &mut h));
    w.close(k, 9, &mut h).unwrap();
    assert!(h.sink.live.is_empty());
}
