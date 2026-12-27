use super::*;
use menu::{Adapter, Config, Item, MenuEffect, Platform};
use palette::Surface;
use printing::*;
const PRINT: &str = "Print...";
const PDF: &str = "Save Page as PDF...";
const STATUS: &str = "Printing & Label Status";
struct Shell {
    lab: Lab,
    items: Vec<Item>,
    calls: Vec<Value>,
    request: Option<(Surface, MenuEffect)>,
    choice: Option<Choice>,
    render: Option<Render<Key>>,
    refresh: Option<Enumeration>,
    mode: &'static str,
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
        panic!()
    }
    fn apply(&mut self, k: Key, p: &Navigation, s: &Step) -> bool {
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
        let f = self.lab.frame.get();
        (self.mode != "disposed").then_some((
            Surface {
                key,
                view,
                owner: f.lifetime,
                generation: f.document,
                navigation: None,
                dialog: None,
                width: 800,
                height: 600,
            },
            HOME,
        ))
    }
}
impl Adapter for Shell {
    fn config(&self) -> Config<'_> {
        Config {
            platform: Platform::Linux,
            packaged: true,
            locale: None,
            app_name: "Synthetic",
            provider: "",
            help: &[],
        }
    }
    fn install(&mut self, _: Key, v: Vec<Item>) -> bool {
        self.items = v;
        true
    }
    fn has_view(&self, _: Key, v: u64) -> bool {
        self.mode != "fallback" && self.lab.created.contains(&v)
    }
    fn request(&mut self, t: Surface, e: MenuEffect) -> bool {
        assert!(self.request.replace((t, e)).is_none());
        true
    }
}
fn active(t: Target) -> &'static str {
    match t.contents.unwrap() {
        Contents::Main => "main",
        Contents::Tab(v) => {
            assert_eq!(t.surface.view, v);
            "tab"
        }
    }
}
impl Port for Shell {
    type Grant = Key;
    type Document = u64;
    fn has_parent(&self) -> bool {
        self.mode != "missing"
    }
    fn main_alive(&self) -> bool {
        self.mode != "none"
    }
    fn print_defaults(&mut self, t: Target) -> Result<(), Error> {
        self.calls.push(json!(["print", active(t), {}]));
        if self.mode == "failed" {
            Err(Error::Host)
        } else {
            Ok(())
        }
    }
    fn choose(&mut self, c: Choice, o: Chooser) -> Result<(), Error> {
        assert_eq!(c.target().surface.key, self.lab.key.unwrap());
        self.calls.push(json!(["choose",{"defaultPath":o.default_path,"filters":[{"name":o.filter,"extensions":[o.extension]}]}]));
        self.choice = Some(c);
        Ok(())
    }
    fn selection(&mut self, c: &Choice) -> Result<Option<Key>, Error> {
        match self.mode {
            "cancel" | "empty" => Ok(None),
            "reject" => {
                self.calls.push(json!(["reject", "Error: chooser"]));
                Err(Error::Host)
            }
            "swap" => {
                self.lab.retire();
                Ok(Some(c.id()))
            }
            _ => Ok(Some(c.id())),
        }
    }
    fn render_defaults(&mut self, t: Target, r: Render<Key>) -> Result<(), Error> {
        self.calls.push(json!(["pdf", active(t), {}]));
        self.render = Some(r);
        Ok(())
    }
    fn write(&mut self, _: Target, _: Key, n: u64) -> Result<(u64, String), String> {
        self.calls.push(json!(["write", "chosen", n]));
        if self.mode == "write" {
            return Err("Error: write".into());
        }
        if self.mode == "retire" {
            self.lab.retire()
        }
        Ok((n, "chosen".into()))
    }
    fn info(&mut self, _: Target, m: &str, d: &str) -> Result<(), Error> {
        self.calls
            .push(json!(["info",{"type":"info","message":m,"detail":d,"buttons":["OK"]}]));
        Ok(())
    }
    fn refresh(&mut self, t: Target, c: Enumeration) {
        self.calls.push(json!(["refresh", active(t)]));
        self.refresh = Some(c)
    }
}
fn start(mode: &'static str) -> (TempDir, App, Shell, Key) {
    let (d, mut w, lab, k) = setup();
    let mut h = Shell {
        lab,
        mode,
        items: vec![],
        calls: vec![],
        choice: None,
        render: None,
        request: None,
        refresh: None,
    };
    if matches!(mode, "tab" | "switch" | "fallback") {
        w.handle(k, Event::Enter, 2, &mut h).unwrap();
        assert_ne!(w.palette_target(k, &h).unwrap().view, 0)
    }
    w.install_menu(k, &mut h).unwrap();
    (d, w, h, k)
}
fn click(w: &mut App, h: &mut Shell, label: &str) -> Result<(), Error> {
    let (parent, item) = h
        .items
        .iter()
        .find_map(|p| {
            p.submenu
                .as_ref()?
                .iter()
                .find(|i| i.label.as_deref() == Some(label))
                .map(|i| (p, i))
        })
        .unwrap();
    h.calls
        .push(json!([parent.label, item.label, item.accelerator]));
    let c = item.click.clone().unwrap();
    w.menu_click(&c, 5, h)?;
    let (t, e) = h.request.take().unwrap();
    w.print_request(t, e, h)
}
fn finish(w: &App, h: &mut Shell) -> Result<(), Error> {
    h.choice.take().unwrap().finish(w, h)
}
fn trace(mode: &str, v: Value) {
    println!("PRINT {}", json!([mode, v]));
}
fn check(rows: Value, expected: &str) {
    let digest = openssl::sha::sha256(&serde_json::to_vec(&rows).unwrap())
        .map(|x| format!("{x:02x}"))
        .join("");
    assert_eq!(digest, expected)
}
#[test]
fn menu_to_native() {
    let mut rows = vec![];
    for mode in [
        "main", "tab", "fallback", "locked", "missing", "none", "cancel", "empty", "reject",
        "render", "write", "511", "512", "1536",
    ] {
        let (_d, mut w, mut h, _) = start(mode);
        h.lab.locked = mode == "locked";
        for label in [PRINT, PDF] {
            let outcome = click(&mut w, &mut h, label);
            if h.lab.locked {
                assert!(outcome.is_err())
            } else {
                outcome.unwrap()
            }
        }
        if h.choice.is_some() {
            let result = finish(&w, &mut h);
            if mode == "reject" {
                assert_eq!(result, Err(Error::Host))
            } else {
                result.unwrap()
            }
        }
        if let Some(render) = h.render.take() {
            let receipt = if mode == "render" {
                Err("Error: render".into())
            } else {
                Ok(mode.parse().unwrap_or(1024))
            };
            render.finish(&w, &mut h, receipt).unwrap()
        }
        trace(mode, json!(h.calls));
        rows.push(h.calls);
    }
    check(
        json!(rows),
        "bb1a26158d84606176d0f32516fc12bcd595b50da5465a0c522c1d374aedc468",
    );
}
#[test]
fn delayed_native_callbacks() {
    for mode in [
        "switch",
        "dispose",
        "swap",
        "parent",
        "locked",
        "reinstall",
        "retire",
        "closed",
        "owner",
        "gone",
    ] {
        let (_d, mut w, mut h, k) = start(mode);
        if matches!(mode, "switch" | "dispose") {
            click(&mut w, &mut h, PRINT).unwrap();
        }
        click(&mut w, &mut h, PDF).unwrap();
        let late = matches!(
            mode,
            "locked" | "reinstall" | "retire" | "closed" | "owner" | "gone"
        );
        if late {
            finish(&w, &mut h).unwrap()
        }
        match mode {
            "switch" => w
                .handle(
                    k,
                    Event::Tab(yc_desktop::tabs::Action::Open {
                        url: Some(HOME),
                        title: "",
                        pinned: false,
                    }),
                    9,
                    &mut h,
                )
                .unwrap(),
            "dispose" => h.mode = "none",
            "parent" => h.mode = "missing",
            "locked" => h.lab.locked = true,
            "reinstall" => w.install_menu(k, &mut h).unwrap(),
            "closed" => w.close(k, 8, &mut h).unwrap(),
            "owner" => h.lab.owner += 1,
            "gone" => h.mode = "disposed",
            _ => {}
        }
        let count = h.calls.len();
        let outcome = if late {
            h.render.take().unwrap().finish(&w, &mut h, Ok(1))
        } else {
            finish(&w, &mut h)
        };
        assert!(outcome.is_err(), "{mode}");
        assert_eq!(
            h.calls.len(),
            count + usize::from(mode == "retire"),
            "{mode}"
        );
        if matches!(mode, "switch" | "dispose") {
            trace(mode, json!(h.calls))
        }
    }
    let (_d, mut w, mut h, k) = start("failed");
    assert_eq!(click(&mut w, &mut h, PRINT), Err(Error::Host));
    let s = w.palette_target(k, &h).unwrap();
    assert_eq!(
        w.print_request(s, MenuEffect::Quit, &mut h),
        Err(Error::Stale)
    );
    h.lab.retire();
    assert_eq!(
        w.print_request(s, MenuEffect::Print, &mut h),
        Err(Error::Stale)
    );
}
fn job(id: &str) -> Job {
    Job {
        id: id.into(),
        template: "synthetic".into(),
        data: Default::default(),
        options: None,
    }
}
struct Random(bool);
impl Source for Random {
    fn now_ms(&self) -> u64 {
        42
    }
    fn random_bytes(&mut self) -> Result<[u8; 4], Error> {
        if self.0 {
            Ok([0, 10, 188, 255])
        } else {
            Err(Error::Host)
        }
    }
}
#[test]
fn jobs_and_labels() {
    let mut q = Queue::default();
    let ids = ["", "fixed", "fixed", ""].map(|s| q.enqueue(job(s), || default_id(42)));
    let removed = q.cancel("fixed");
    let missing = q.cancel("absent");
    let pending = q
        .pending()
        .iter()
        .map(|j| j.id.as_str())
        .collect::<Vec<_>>();
    assert!(q.completed().is_empty());
    let custom = Queue::default().enqueue(job(""), || "custom-id".into());
    let results = labels(vec!["custom", "vial"], &mut Random(true))
        .unwrap()
        .into_iter()
        .map(|r| json!({"id":r.id,"label":r.label,"success":r.success}))
        .collect::<Vec<_>>();
    assert!(matches!(
        labels(vec![()], &mut Random(false)),
        Err(Error::Host)
    ));
    let mut l = Labels::new(Ok(&["One".into(), "Two".into()]));
    let values = [
        Ok(vec![]),
        Err(Error::Host),
        Ok(vec![String::new()]),
        Ok(vec!["Last".into()]),
    ]
    .map(|r| {
        l.status(r.as_deref().map_err(|_| Error::Host))
            .map(str::to_owned)
    });
    let row = json!([
        ids,
        removed,
        missing,
        pending,
        [],
        custom,
        TYPES,
        results,
        values
    ]);
    trace("services", row.clone());
    check(
        row,
        "2cdc660d2982c5166bca3dd1d3671f23b8ce9b2db7ca8bfa022821227d373832",
    );
    assert_eq!(
        detail(Some(&q), Some((&mut l, Ok(&[String::new()])))),
        "Pending print jobs: 3\nLabel printer: available\nSupported label types: cage-card, vaccine, folder, vial"
    );
    assert!(detail(None, Some((&mut l, Ok(&["One".into()])))).contains("Label printer: One\n"));
}
#[test]
fn startup_captures_absent_services() {
    let (_d, mut w, mut h, k) = start("main");
    let s = w.palette_target(k, &h).unwrap();
    let mut native = Services::start(&w, s, vec![], &mut h).unwrap();
    let first = h.refresh.take().unwrap();
    native
        .enumerated(&w, &h, first, Ok(vec!["One".into()]))
        .unwrap();
    native.jobs.enqueue(job("fixed"), || panic!());
    click(&mut w, &mut h, STATUS).unwrap();
    let status = native.status();
    assert_eq!(
        status,
        "Pending print jobs: 1\nLabel printer: not detected\nSupported label types: cage-card, vaccine, folder, vial"
    );
    h.calls.push(json!([
        native.names(),
        !status.contains("not detected"),
        native.jobs.pending().len()
    ]));
    trace("startup", json!(h.calls));
    check(
        json!(h.calls),
        "06ff936e690ec5bcf9742de0a0183627e982f0185eb681235701935dce6388b7",
    );
    let callback = h.refresh.take().unwrap();
    assert_eq!(
        native.enumerated(&w, &h, callback, Err(Error::Host)),
        Err(Error::Host)
    );
    assert_eq!(native.names(), ["One"]);
    click(&mut w, &mut h, STATUS).unwrap();
    let callback = h.refresh.take().unwrap();
    h.lab.retire();
    assert_eq!(
        native.enumerated(&w, &h, callback, Ok(vec![])),
        Err(Error::Stale)
    );
    let (_d2, w2, mut h2, k2) = start("main");
    let s2 = w2.palette_target(k2, &h2).unwrap();
    let _ = Services::start(&w2, s2, vec![], &mut h2).unwrap();
    let cb = h2.refresh.take().unwrap();
    assert_eq!(
        native.enumerated(&w2, &h2, cb, Ok(vec![])),
        Err(Error::Stale)
    );
    h.mode = "none";
    h.refresh = None;
    click(&mut w, &mut h, STATUS).unwrap();
    assert!(h.refresh.is_none());
}
