use super::*;
use menu::*;
use palette::Surface;
use yc_desktop::tabs::Action;
fn compare(name: &str, v: Value, expected: &str) {
    let digest = openssl::sha::sha256(&serde_json::to_vec(&v).unwrap())
        .map(|b| format!("{b:02x}"))
        .join("");
    println!("DIGEST {name} {digest}");
    assert_eq!(digest, expected)
}
struct Shell {
    lab: Lab,
    platform: Platform,
    packaged: bool,
    locale: Option<&'static str>,
    help: &'static [(&'static str, &'static str)],
    items: Vec<Item>,
    events: Vec<Value>,
    overlay: bool,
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
        match s {
            Step::Load(_, url) => {
                assert_eq!(url.as_str(), HOME);
                self.events.push(json!("loadStartUrl"))
            }
            Step::Tab(Effect::SetOrientation(o)) => self.events.push(json!(o)),
            _ => {}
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
            self.lab.url,
        ))
    }
    fn palette_effect(&mut self, t: Surface, e: palette::Op) -> bool {
        assert!(self.palette(t.key, t.view).unwrap().0 == t);
        match e {
            palette::Op::Open { .. } => self.events.push(json!("openCommandPalette")),
            palette::Op::Settings => self.events.push(json!("createSettingsWindow")),
            palette::Op::Overlay(v) => {
                assert_eq!(self.lab.chrome, Some(v));
                self.overlay = true;
                if self.lab.fail == "swap" {
                    self.lab.chrome = None
                }
            }
            palette::Op::Search(v) => {
                assert!(self.overlay);
                assert_eq!(self.lab.chrome, Some(v));
                self.events.push(json!("openTabSearch"))
            }
            _ => panic!(),
        }
        true
    }
}
impl Adapter for Shell {
    fn config(&self) -> Config<'_> {
        Config {
            platform: self.platform,
            packaged: self.packaged,
            locale: self.locale,
            app_name: "Yosemite Crew PIMS",
            provider: "Test provider",
            help: self.help,
        }
    }
    fn install(&mut self, k: Key, tree: Vec<Item>) -> bool {
        assert_eq!(self.lab.key, Some(k));
        if self.lab.fail == "install" {
            return false;
        }
        self.items = tree;
        true
    }
    fn has_view(&self, _: Key, v: u64) -> bool {
        self.lab.created.contains(&v) && self.lab.fail != "missing"
    }
    fn request(&mut self, t: Surface, e: MenuEffect) -> bool {
        use MenuEffect::*;
        assert!(self.palette(t.key, t.view).unwrap().0 == t);
        assert!(!self.locked() || matches!(e, Quit));
        if self.lab.fail == "reject" {
            return false;
        }
        let name = match e {
            External(u) => {
                self.events
                    .push(json!(format!("{}:{}", u.scheme(), u.path())));
                return true;
            }
            Find | Next | Previous => {
                let key = match e {
                    Find => "find-in-page",
                    Next => "find-next",
                    _ => "find-previous",
                };
                self.events.push(json!(["yc:shortcut", key]));
                return true;
            }
            Cheatsheet(v) => {
                assert_eq!(Some(v), self.lab.chrome);
                "showCheatsheet"
            }
            Quit => "quit",
            CheckForUpdates => "checkForUpdates",
            Print => "print",
            DeveloperTools => "tools",
            Back => "back",
            Forward => "forward",
            VerifyAuditTrail => "verifyAuditTrail",
            ExportCsDailyLog => "exportCsDailyLog",
            ShowDeaStatus => "showDeaStatus",
            GenerateDeaReportAction => "generateDeaReportAction",
            ShowPmpStatus => "showPmpStatus",
            OpenVaultWindow => "openVaultWindow",
            ShowVaultInfo => "showVaultInfo",
            BackUpNow => "backUpNow",
            SavePageAsPdf => "savePageAsPdf",
            OpenOnSecondScreen => "openOnSecondScreen",
            ShowPrintStatus => "showPrintStatus",
            StartTelehealth => "startTelehealth",
            ExportDiagnostics => "exportDiagnostics",
        };
        self.events.push(json!(name));
        true
    }
}
fn fixture() -> (TempDir, App, Shell, Key) {
    let (d, w, mut lab, k) = setup();
    lab.url = HOME;
    (
        d,
        w,
        Shell {
            lab,
            platform: Platform::Mac,
            packaged: false,
            locale: None,
            help: &[
                ("Docs", "https://help.example/guide"),
                ("Email", "mailto:help@example.invalid"),
            ],
            items: vec![],
            events: vec![],
            overlay: false,
        },
        k,
    )
}
impl Shell {
    fn clicks(&self) -> Vec<(String, Click)> {
        self.items
            .iter()
            .flat_map(|i| i.submenu.as_ref().unwrap())
            .filter_map(|i| Some((i.label.clone()?, i.click.clone()?)))
            .collect()
    }
    fn get(&self, name: &str) -> Click {
        self.clicks()
            .into_iter()
            .find(|(n, _)| n == name)
            .unwrap()
            .1
    }
    fn fire(&mut self, w: &mut App, name: &str) -> Result<(), Error> {
        w.menu_click(&self.get(name), 8, self)
    }
    fn tabs(&mut self, w: &mut App, k: Key) {
        w.handle(k, Event::Enter, 2, self).unwrap();
        for n in 3..5 {
            w.handle(
                k,
                Event::Tab(Action::Open {
                    url: None,
                    title: "",
                    pinned: false,
                }),
                n,
                self,
            )
            .unwrap()
        }
        self.select(w, k, 1)
    }
    fn select(&mut self, w: &mut App, k: Key, i: usize) {
        let id = w.state(k, self).unwrap().tabs[i].id.clone();
        w.handle(k, Event::Tab(Action::Select(&id)), 6, self)
            .unwrap();
    }
    fn split(&mut self, w: &App, k: Key) {
        let s = w.state(k, self).unwrap();
        self.events.push(json!(s.split_id.map(
            |id| ["a", "b", "c"][s.tabs.iter().position(|t| t.id == id).unwrap()]
        )))
    }
}
fn shape(items: &[Item]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|i| {
                json!([
                    i.label,
                    i.role,
                    i.accelerator,
                    i.separator,
                    i.click.is_some(),
                    i.submenu.as_deref().map(shape)
                ])
            })
            .collect(),
    )
}
#[test]
fn templates() {
    let (_d, mut w, mut h, k) = fixture();
    h.tabs(&mut w, k);
    let mut all = vec![];
    for p in [Platform::Mac, Platform::Windows, Platform::Linux] {
        h.platform = p;
        for packaged in [true, false] {
            h.packaged = packaged;
            for locale in [
                None,
                Some("en-US"),
                Some("ES_mX"),
                Some("es-AR"),
                Some("fr-FR"),
                Some("español"),
                Some(" es"),
                Some(""),
            ] {
                h.locale = locale;
                for _ in 0..2 {
                    w.install_menu(k, &mut h).unwrap();
                    all.push(shape(&h.items));
                    w.handle(k, Event::Tab(Action::ToggleSplit), 7, &mut h)
                        .unwrap();
                }
            }
        }
    }
    compare(
        "templates",
        json!(all),
        "eca6e78837603f6dbf7b9669028bb15a83c4819cba0c740ac8ffc2183fa1a1a3",
    )
}
#[test]
fn callbacks() {
    for (platform, locked, name, expected) in [
        (
            Platform::Mac,
            false,
            "darwin",
            "52917dfcc1aaedb050b1d23eed451fa5774f5f71e6bac6f62caa17f6a80ece07",
        ),
        (
            Platform::Mac,
            true,
            "darwin_locked",
            "5c587ce902db062461e2a131d97fbe1d733f6da554464d61e5f4b9a55c79766f",
        ),
        (
            Platform::Windows,
            false,
            "win32",
            "80275e9a40dc190ea74e19333e6d31e6a6d8c3a3077768098ec79c8aabcc4e30",
        ),
        (
            Platform::Windows,
            true,
            "win32_locked",
            "ca69e417b3351040835f2d3151f03209ed6dacfb0421d1027996f9d7048a263a",
        ),
    ] {
        let (_d, mut w, mut h, k) = fixture();
        h.platform = platform;
        h.tabs(&mut w, k);
        w.install_menu(k, &mut h).unwrap();
        h.lab.locked = locked;
        let mut out = vec![];
        for (label, click) in h.clicks() {
            let r = w.menu_click(&click, 7, &mut h);
            if locked && !label.starts_with("Quit ") {
                assert_eq!(r, Err(Error::Stale))
            } else {
                r.unwrap();
                let s = w.state(k, &h);
                if !locked {
                    let state = s.unwrap();
                    match label.as_str() {
                        "New Tab" => {
                            assert_eq!(state.tabs.len(), 4);
                            h.events.push(json!("newTab"))
                        }
                        "Close Tab" => {
                            assert_eq!(state.closed_stack.len(), 1);
                            h.events.push(json!("closeActiveTab"))
                        }
                        "Reopen Closed Tab" => {
                            assert_eq!(state.tabs.len(), 4);
                            assert!(state.closed_stack.is_empty());
                            h.events.push(json!("reopenClosedTab"))
                        }
                        "Split View" => h.split(&w, k),
                        _ => {}
                    }
                }
            }
            out.push(std::mem::take(&mut h.events))
        }
        compare(name, json!(out), expected)
    }
}
#[test]
fn changes() {
    let (_d, mut w, mut h, k) = fixture();
    h.tabs(&mut w, k);
    w.install_menu(k, &mut h).unwrap();
    for i in [1, 1, 0] {
        h.select(&mut w, k, i);
        h.fire(&mut w, "Split View").unwrap();
        h.split(&w, k);
        h.fire(&mut w, "Toggle Vertical Tabs").unwrap();
    }
    h.lab.fail = "dead";
    for name in ["Find…", "Toggle Developer Tools"] {
        assert_eq!(h.fire(&mut w, name), Err(Error::Stale))
    }
    h.lab.fail = "";
    h.lab.url = "";
    h.fire(&mut w, "Open in Browser").unwrap();
    h.lab.url = "file:///blocked";
    assert_eq!(
        h.fire(&mut w, "Open in Browser"),
        Err(Error::Tab(yc_desktop::tabs::Error::Forbidden))
    );
    h.lab.fail = "reject";
    assert_eq!(h.fire(&mut w, "Check for Updates..."), Err(Error::Host));
    h.events.push(json!("error"));
    compare(
        "changes",
        json!(h.events),
        "7d407dec8aff053c286374f0479e5474203f3a0712aab7a51eb1d093793874fe",
    )
}
#[test]
fn stale() {
    let (_d, mut w, mut h, k) = fixture();
    h.lab.fail = "dead";
    assert_eq!(w.install_menu(k, &mut h), Err(Error::Stale));
    h.lab.fail = "";
    w.install_menu(k, &mut h).unwrap();
    let quit = h.get("Quit Yosemite Crew PIMS");
    h.lab.fail = "install";
    assert_eq!(w.install_menu(k, &mut h), Err(Error::Host));
    h.lab.fail = "";
    w.install_menu(k, &mut h).unwrap();
    assert_eq!(w.menu_click(&quit, 6, &mut h), Err(Error::Stale));
    h.lab.owner += 1;
    assert_eq!(h.fire(&mut w, "Home"), Err(Error::Stale));
    h.lab.owner -= 1;
    let mut f = h.lab.frame.get();
    f.lifetime.user += 1;
    h.lab.frame.set(f);
    assert_eq!(h.fire(&mut w, "Quit Yosemite Crew PIMS"), Err(Error::Stale));
    assert!(h.events.is_empty());
    w.install_menu(k, &mut h).unwrap();
    for name in [
        "Search Tabs…",
        "Close Tab",
        "Reopen Closed Tab",
        "Split View",
    ] {
        h.fire(&mut w, name).unwrap()
    }
    h.fire(&mut w, "New Tab").unwrap();
    h.fire(&mut w, "Split View").unwrap();
    assert!(w.state(k, &h).unwrap().split_id.is_none());
    h.lab.url = "https://other.invalid/";
    h.fire(&mut w, "New Tab").unwrap();
    assert_eq!(w.state(k, &h).unwrap().tabs[1].url, HOME);
    h.lab.fail = "missing";
    assert_eq!(h.fire(&mut w, "Split View"), Err(Error::Stale));
    h.lab.fail = "swap";
    assert_eq!(h.fire(&mut w, "Search Tabs…"), Err(Error::Stale));
    assert!(h.events.is_empty());
    w.handle(
        k,
        Event::Navigated("https://clinic.example/signin"),
        7,
        &mut h,
    )
    .unwrap();
    assert_eq!(h.fire(&mut w, "Home"), Err(Error::Stale));
    w.close(k, 8, &mut h).unwrap();
    assert_eq!(h.fire(&mut w, "Quit Yosemite Crew PIMS"), Err(Error::Stale));
}
#[test]
fn links() {
    let (_d, mut w, mut h, k) = fixture();
    h.help = &[
        ("Custom", "yosemitecrew://chat"),
        ("Invalid", "bad"),
        ("Script", "javascript:void(0)"),
        ("Local", "file:///tmp"),
        ("Plain", "http://help.example/info"),
    ];
    w.install_menu(k, &mut h).unwrap();
    for name in ["Custom", "Invalid", "Script", "Local"] {
        assert_eq!(
            h.fire(&mut w, name),
            Err(Error::Tab(yc_desktop::tabs::Error::Forbidden))
        );
    }
    h.fire(&mut w, "Plain").unwrap();
    assert_eq!(h.events, vec![json!("http:/info")]);
}
