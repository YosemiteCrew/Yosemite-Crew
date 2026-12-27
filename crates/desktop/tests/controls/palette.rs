use super::*;
use palette::*;
const NOW: u64 = 1200000;
const HISTORY: &str = "yc:get-palette-recents";
const GET: &str = "yc:get-palette-actions";
const EXEC: &str = "yc:execute-command";
const CLOSE: &str = "yc:close-palette";
fn check(name: &str, x: Value, expected: &str) {
    let digest = openssl::sha::sha256(&serde_json::to_vec(&x).unwrap())
        .map(|b| format!("{b:02x}"))
        .join("");
    println!("DIGEST {name} {digest}");
    assert_eq!(digest, expected)
}

#[test]
fn ranking() {
    let s = [
        ("😀c", "😀bc"),
        ("a", "a"),
        ("a", "cat"),
        ("abcdx", "abcd-x"),
        ("", "a"),
        ("a", ""),
        (" A ", "Ab"),
        ("a", "b"),
    ];
    check(
        "scores",
        json!(s.map(|(q, t)| score(q, t))),
        "3f5c8882c0c3c268fd7b0fac5a9c96daedfefe609f9d7bcdb76806cb8ad2e0a3",
    );
    let visits = [
        ACTIONS[2].visit(1110000).unwrap(),
        ACTIONS[5].visit(1300000).unwrap(),
        ACTIONS[0].visit(0).unwrap(),
    ];
    let queries = [
        "", "  ", "a", "APP", "patient", "xzy", "tsk", "t", "home", "go", "tab", "f", "new",
        "clinic", "🪶", "aPpT", "a b",
    ];
    check(
        "search",
        json!(queries.map(|q| {
            search(q, &visits, NOW)
                .into_iter()
                .map(|(a, s)| json!([a.id, (2. * s) as u64]))
                .collect::<Vec<_>>()
        })),
        "35901872bde5e503d86942c42d4889fe53eb2072d97740e204c3bf0cc3e016fe",
    );
    assert_eq!(score("\u{feff}A", "a"), 100);
    assert_eq!(score("\u{85}A", "a"), 0);
}
#[test]
fn accessible_rows() {
    let cases = [
        ("<&\"'>", ""),
        ("Patients", " pT "),
        ("App App", "app"),
        ("Pin current page", "app"),
        ("a😀b", "😀"),
        ("A&B", "&"),
        ("A", "xyz"),
    ];
    check(
        "format",
        json!(cases.map(|(t, q)| highlight(t, q))),
        "d99aa8f6a4d2336d923cca56e67e59f984c21adcd309abead8ef69eb51265d4c",
    );
    assert_eq!(highlight("😀bC", "😀C"), "😀bC");
    assert_eq!(highlight("İ", "i\u{307}"), "İ");
    let mut list = List::render("", &[], NOW);
    assert_eq!(list.announcement, "Type to search commands");
    assert_eq!(list.key("Enter"), None);
    assert_eq!(list.active(), None);
    assert_eq!(list.key("Escape"), Some(Intent::Close));
    assert_eq!(
        List::render(" xyzzy ", &[], NOW).announcement,
        "No results for \"xyzzy\""
    );
    let mut visit = ACTIONS[0].visit(2).unwrap();
    let list = List::render(" ", std::slice::from_ref(&visit), NOW);
    assert!(list.recent_group);
    assert_eq!(list.rows[0].detail_html, "Go to workspace home");
    assert_eq!(list.announcement, "1 result");
    visit.id = "retired";
    assert_eq!(
        List::render("", &[visit], NOW).announcement,
        "No recents yet"
    );
    let mut list = List::render("tab", &[], NOW);
    assert_eq!(list.active(), Some("cp-option-0"));
    assert_eq!(list.rows[0].detail_html, "action");
    assert_eq!(list.rows[0].label_html, "New <mark>tab</mark>");
    assert_eq!(list.announcement, format!("{} results", list.rows.len()));
    list.key("ArrowUp");
    assert_eq!(list.key("Enter"), Some(Intent::Execute("tab:new")));
    list.key("ArrowDown");
    assert_eq!(list.active(), Some("cp-option-1"));
    let last = list.rows.len() - 1;
    list.hover(last);
    list.key("ArrowDown");
    assert_eq!(list.key("Enter"), list.click(last));
    assert_eq!(list.click(last + 1), None);
    assert_eq!(list.key("Tab"), None);
}

struct Driver {
    lab: Lab,
    dialog: Option<u64>,
    generation: u64,
    load: Option<Load>,
    commit: Option<Key>,
    file: std::path::PathBuf,
    events: Vec<Value>,
    overlay: bool,
}
impl Host for Driver {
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
            Step::Focus => {
                self.events.push(json!("focus"));
                if self.lab.fail == "navigated" {
                    self.generation += 1;
                    self.commit = None
                }
            }
            Step::Tab(Effect::SetOrientation(o)) => self.events.push(json!(o)),
            _ => {}
        }
        self.lab.apply(k, p, s) && !(matches!(s, Step::Focus) && self.lab.fail == "focus")
    }
}
impl Native for Driver {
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
        (self.lab.fail != "missing").then_some((
            Surface {
                key,
                view,
                owner: self.lab.frame.get().lifetime,
                generation: self.generation,
                navigation: self.commit,
                dialog: self.dialog,
                width: 1200,
                height: 800,
            },
            if self.lab.fail == "external" {
                "https://other.invalid/"
            } else {
                HOME
            },
        ))
    }
    fn palette_effect(&mut self, t: Surface, e: Op) -> bool {
        assert!(Some(t) == self.palette(t.key, t.view).map(|p| p.0));
        let v = match e {
            Op::Open {
                width,
                height,
                top_offset,
            } => {
                self.dialog = Some(4);
                json!([width, height, top_offset])
            }
            Op::Show => {
                if self.lab.fail == "retire" {
                    self.dialog = None
                }
                json!("show")
            }
            Op::Focus => json!("focus"),
            Op::Dismiss => {
                if self.lab.fail != "dismiss" {
                    self.dialog = None
                }
                if self.lab.fail == "replace" {
                    self.generation += 1
                }
                json!("dismiss")
            }
            Op::Overlay(v) => {
                assert_eq!(self.lab.chrome, Some(v));
                self.overlay = true;
                if self.lab.fail == "swap" {
                    self.lab.chrome = Some(9)
                }
                return self.lab.fail != "overlay";
            }
            Op::Search(v) => {
                assert_eq!(Some(v), self.lab.chrome);
                assert!(self.overlay);
                json!("search")
            }
            Op::Settings => {
                if self.lab.fail == "retire-reply" {
                    self.lab.retire()
                }
                json!("settings")
            }
            Op::Pin(url, title) => {
                assert_eq!(url.as_str(), HOME);
                json!(title)
            }
            Op::Navigate(url, load) => {
                assert_eq!(url.origin().ascii_serialization(), "https://clinic.example");
                let path = &url[url::Position::BeforePath..];
                if self.lab.fail != "storage" {
                    let rows: Value =
                        serde_json::from_slice(&fs::read(&self.file).unwrap()).unwrap();
                    assert_eq!(rows[0]["url"], format!("yosemitecrew:/{path}"));
                    self.events.push(json!("visit"));
                }
                if self.lab.fail != "load" {
                    self.load = Some(load)
                }
                self.events.push(json!(path));
                return self.lab.fail != "load";
            }
            Op::PageAction(id) => json!(["intent", id]),
        };
        let success = v != self.lab.fail;
        self.events.push(v);
        success
    }
}
fn start() -> (TempDir, App, Driver, Key) {
    let (d, w, mut lab, k) = setup();
    lab.url = "file:///app/command-palette.html";
    let file = d.path().join("command-palette-recents.json");
    (
        d,
        w,
        Driver {
            lab,
            dialog: None,
            generation: 1,
            load: None,
            commit: None,
            file,
            events: vec![],
            overlay: false,
        },
        k,
    )
}
impl Driver {
    fn request(&mut self, w: &mut App, id: &str, args: &[Value]) -> Value {
        let b = w.bind_controls(self.lab.key.unwrap(), self).unwrap();
        w.invoke_control(b, id, args, NOW, self).unwrap()
    }
    fn exec(&mut self, w: &mut App, id: &str) -> Value {
        self.request(w, EXEC, &[json!(id), json!(42)])
    }
    fn finish(&mut self, w: &App, k: Key) {
        let load = self.load.take().unwrap();
        self.commit = Some(load.token());
        self.generation += 1;
        w.palette_loaded(load, w.palette_target(k, self).unwrap(), self)
            .unwrap()
    }
}

#[test]
fn registry() {
    let (_d, mut w, mut h, _) = start();
    check(
        "actions",
        h.request(&mut w, GET, &[]),
        "e152421ee439df72b4437983b461d0cfe63dfd72d26451f6624fcf2707980c88",
    );
    h.dialog = Some(3);
    let mut replies = vec![
        h.request(&mut w, EXEC, &[]),
        h.request(&mut w, EXEC, &[json!({"id":"tab:new"})]),
        h.exec(&mut w, "tab:bad"),
        h.request(&mut w, HISTORY, &[]),
        h.request(&mut w, CLOSE, &[json!(2)]),
    ];
    h.lab.url = "https://other.invalid/";
    replies.push(h.request(&mut w, GET, &[]));
    h.lab.url = HOME;
    replies.push(h.request(&mut w, CLOSE, &[]));
    replies.push(json!(h.events));
    check(
        "ipc",
        json!(replies),
        "cef9bda6c59378c9ea96747c59a123814cb537f5b857175150f1c0bfce369a86",
    );
    assert_eq!(h.request(&mut w, CLOSE, &[]), ok());
    h.lab.session += 1;
    assert_eq!(
        h.exec(&mut w, "tab:new"),
        json!({"ok":false,"error":"untrusted-sender"})
    );
}
#[test]
fn dispatch() {
    let (_d, mut w, mut h, k) = start();
    w.handle(k, Event::Enter, 0, &mut h).unwrap();
    let mut routes = vec![];
    for (i, a) in ACTIONS.iter().enumerate() {
        h.dialog = Some(i as u64);
        h.overlay = false;
        let reply = h.exec(&mut w, a.id);
        if a.url.is_some() {
            h.finish(&w, k);
        }
        let state = w.state(k, &h).unwrap();
        match a.id {
            "tab:new" => {
                assert_eq!(state.tabs.len(), 2);
                h.events.push(json!("new"))
            }
            "tab:close" => {
                assert_eq!(state.closed_stack.len(), 1);
                h.events.push(json!("close"))
            }
            "tab:reopen" => {
                assert_eq!(state.tabs.len(), 2);
                assert!(state.closed_stack.is_empty());
                h.events.push(json!("reopen"))
            }
            "tab:toggle-vertical" => assert_eq!(state.orientation, Orientation::Vertical),
            "tab:toggle-split" => {
                assert_eq!(state.split_id, Some(state.tabs[0].id.as_str()));
                h.events.push(json!("a"))
            }
            _ => {}
        }
        if a.id.starts_with("action-") {
            assert_eq!(h.events.pop().unwrap(), json!(["intent", a.id]))
        }
        routes.push(json!([reply, h.events]));
        h.events.clear();
    }
    check(
        "routes",
        json!(routes),
        "e283acf441141d6891c51d627136a8c0171e37195f5c39c91e7ec53de7cc091b",
    );
    check(
        "history",
        h.request(&mut w, HISTORY, &[]),
        "28bd9f3e35e75eaf0a8c5c09a3090fdfc1ba6e4e0ed5731b10420763b22f43fc",
    );
    h.exec(&mut w, "tab:toggle-split");
    h.exec(&mut w, "tab:toggle-vertical");
    let state = w.state(k, &h).unwrap();
    assert_eq!(state.orientation, Orientation::Horizontal);
    assert!(state.split_id.is_none());
}
#[test]
fn failures() {
    let (_d, mut w, mut h, _) = start();
    h.dialog = Some(1);
    h.lab.fail = "load";
    let reply = h.exec(&mut w, "go-chat");
    assert!(h.load.is_none());
    h.lab.fail = "dismiss";
    h.dialog = Some(2);
    let mut r = json!([reply, h.events]);
    r.as_array_mut()
        .unwrap()
        .extend([h.exec(&mut w, "tab:new"), h.request(&mut w, CLOSE, &[])]);
    check(
        "failure",
        r,
        "ede5ec5a5e7e027e5262ae12df3e4e331dfb41aa3aa166c8e5c879cb7d964b07",
    );
}

#[test]
fn keyboard() {
    let recents = [
        ACTIONS[2].visit(1110000).unwrap(),
        ACTIONS[5].visit(1300000).unwrap(),
        ACTIONS[0].visit(0).unwrap(),
    ];
    let mut output = vec![];
    let mut chosen = vec![];
    for q in ["", "tab", "patient", "xyzzy"] {
        let mut list = List::render(q, &recents, NOW);
        for key in ["ArrowUp", "ArrowDown", "Enter", "Escape"] {
            match list.key(key) {
                Some(Intent::Execute(id)) => chosen.push(id),
                Some(Intent::Close) => chosen.push("escape"),
                None => {}
            }
            output.push(json!([
                list.announcement,
                list.active(),
                list.active().is_some().to_string()
            ]));
        }
    }
    check(
        "keyboard",
        json!([output, chosen]),
        "8cf2364fac4db6f6df95edc5e9125b6238131286f7c1d2e3d85abff324876796",
    );
}
#[test]
fn popup() {
    let (_d, w, mut h, k) = start();
    let before = w.palette_target(k, &h).unwrap();
    assert_eq!(
        w.palette_event(before, DialogEvent::Ready, &mut h),
        Err(Error::Stale)
    );
    w.open_palette(before, &mut h).unwrap();
    let visible = w.palette_target(k, &h).unwrap();
    w.palette_event(visible, DialogEvent::Ready, &mut h)
        .unwrap();
    w.open_palette(visible, &mut h).unwrap();
    w.palette_event(visible, DialogEvent::Blur, &mut h).unwrap();
    check(
        "dialog",
        json!(h.events),
        "89443ee6c244c16472982341287f7294bc8328841a4c439f41f0a3e07b1aeb2c",
    );
    h.events.clear();
    h.dialog = Some(5);
    assert_eq!(
        w.palette_event(visible, DialogEvent::Blur, &mut h),
        Err(Error::Stale)
    );
    h.lab.fail = "show";
    assert_eq!(
        w.palette_event(w.palette_target(k, &h).unwrap(), DialogEvent::Ready, &mut h),
        Err(Error::Host)
    );
    assert_eq!(h.events, vec![json!("show")]);
    h.events.clear();
    h.lab.fail = "retire";
    assert_eq!(
        w.palette_event(w.palette_target(k, &h).unwrap(), DialogEvent::Ready, &mut h),
        Err(Error::Stale)
    );
    assert_eq!(h.events, vec![json!("show")]);
    h.lab.locked = true;
    assert_eq!(w.open_palette(before, &mut h), Err(Error::Stale));
}
#[test]
fn stale() {
    let (d, mut w, mut h, k) = start();
    h.dialog = Some(2);
    let invoke =
        |w: &mut App, h: &mut Driver, b| w.invoke_control(b, EXEC, &[json!("go-chat")], NOW, h);
    let b = w.bind_controls(k, &h).unwrap();
    h.dialog = Some(3);
    assert_eq!(invoke(&mut w, &mut h, b), Err(Error::Stale));
    let b = w.bind_controls(k, &h).unwrap();
    h.lab.owner += 1;
    assert_eq!(invoke(&mut w, &mut h, b), Err(Error::Stale));
    h.lab.owner -= 1;
    h.lab.retire();
    assert_eq!(invoke(&mut w, &mut h, b), Err(Error::Stale));
    let b = w.bind_controls(k, &h).unwrap();
    h.lab.fail = "missing";
    assert_eq!(invoke(&mut w, &mut h, b), Err(Error::Stale));
    h.lab.fail = "dead";
    assert_eq!(
        invoke(&mut w, &mut h, b).unwrap()["error"],
        "untrusted-sender"
    );
    h.lab.fail = "gone";
    assert_eq!(invoke(&mut w, &mut h, b), Err(Error::Stale));
    assert!(h.events.is_empty());
    h.lab.fail = "replace";
    assert_eq!(invoke(&mut w, &mut h, b), Err(Error::Stale));
    assert_eq!(h.events, vec![json!("dismiss")]);
    assert!(!h.file.exists());
    h.lab.fail = "";
    h.exec(&mut w, "tab:new");
    h.exec(&mut w, "tab:toggle-split");
    assert_eq!(w.state(k, &h).unwrap().tabs.len(), 1);
    h.lab.fail = "swap";
    let b = w.bind_controls(k, &h).unwrap();
    assert_eq!(
        w.invoke_control(b, EXEC, &[json!("tab:search")], NOW, &mut h),
        Err(Error::Stale)
    );
    h.lab.fail = "";
    h.exec(&mut w, "go-chat");
    let old = h.load.take().unwrap();
    h.exec(&mut w, "go-tasks");
    h.finish(&w, k);
    let t = w.palette_target(k, &h).unwrap();
    h.events.clear();
    assert_eq!(w.palette_loaded(old, t, &mut h), Err(Error::Stale));
    h.exec(&mut w, "action-new-invoice");
    let load = h.load.take().unwrap();
    h.commit = Some(load.token());
    h.generation += 1;
    let t = w.palette_target(k, &h).unwrap();
    h.events.clear();
    h.lab.locked = true;
    assert_eq!(w.palette_loaded(load, t, &mut h), Err(Error::Stale));
    h.lab.locked = false;
    fs::write(d.path().join("idle-locked"), []).unwrap();
    assert!(w.palette_target(k, &h).is_err());
    assert!(h.events.is_empty());
}
fn reopen(d: &TempDir, h: &mut Driver) -> (App, Key) {
    let policy = Navigation::from_settings(|k| (k == "YC_DESKTOP_START_URL").then(|| HOME.into()));
    let mut w = Desktop::new(
        Profile::bind(d.path()).unwrap(),
        7,
        policy,
        Url::parse("file:///app/offline.html").unwrap(),
    )
    .unwrap();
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
            h,
        )
        .unwrap();
    h.lab.key = Some(k);
    w.handle(k, Event::Published, 1, h).unwrap();
    (w, k)
}
#[test]
fn persistence() {
    let (d, mut w, mut h, k) = start();
    let empty = json!({"ok":true,"recents":[]});
    fs::write(&h.file, b"{").unwrap();
    assert_eq!(h.request(&mut w, HISTORY, &[]), empty);
    let edited = json!([
    null,{"id":"go-chat","url":"other","label":"other","visitedAt":3},
    {"id":"go-chat","url":"x","label":"y","visitedAt":2},
    {"id":"tab:new","url":"x","label":"y","visitedAt":2},{"id":"retired"}
    ]);
    fs::write(&h.file, serde_json::to_vec(&edited).unwrap()).unwrap();
    assert_eq!(
        h.request(&mut w, HISTORY, &[])["recents"],
        json!([ACTIONS[3].visit(3)])
    );
    h.exec(&mut w, "go-tasks");
    h.exec(&mut w, "go-chat");
    let expected = json!([ACTIONS[3].visit(NOW), ACTIONS[5].visit(NOW)]);
    assert_eq!(h.request(&mut w, HISTORY, &[])["recents"], expected);
    assert_eq!(
        fs::metadata(&h.file).unwrap().permissions().mode() & 0o077,
        0
    );
    let (_d2, mut other, mut second, _) = start();
    assert_eq!(second.request(&mut other, HISTORY, &[]), empty);
    let old = w.bind_controls(k, &h).unwrap();
    w.close(k, NOW, &mut h).unwrap();
    drop(w);
    let (mut w, k) = reopen(&d, &mut h);
    assert_eq!(
        w.invoke_control(old, HISTORY, &[], NOW, &mut h),
        Err(Error::Stale)
    );
    assert_eq!(h.request(&mut w, HISTORY, &[])["recents"], expected);
    let draft = d.path().join(".command-palette-recents.json.new");
    fs::create_dir(&draft).unwrap();
    h.lab.fail = "storage";
    assert_eq!(h.exec(&mut w, "go-forms"), ok());
    assert_eq!(h.request(&mut w, HISTORY, &[])["recents"], expected);
    fs::remove_dir(draft).unwrap();
    fs::hard_link(&h.file, d.path().join("alias")).unwrap();
    assert_eq!(h.request(&mut w, HISTORY, &[]), empty);
    assert_eq!(w.sign_out(k, NOW, &mut h), Err(Error::Storage));
    assert!(d.path().join("idle-locked").exists());
    drop(w);
    fs::remove_file(d.path().join("alias")).unwrap();
    let (mut w, k) = reopen(&d, &mut h);
    assert!(!h.file.exists());
    let b = w.bind_controls(k, &h).unwrap();
    assert_eq!(
        w.invoke_control(b, HISTORY, &[], NOW, &mut h),
        Err(Error::Stale)
    );
    assert_eq!(
        w.invoke_control(b, EXEC, &[json!("tab:new")], NOW, &mut h),
        Err(Error::Stale)
    );
}
#[test]
fn revoked() {
    let (_d, mut w, mut h, k) = start();
    h.exec(&mut w, "go-chat");
    let b = w.bind_controls(k, &h).unwrap();
    w.handle(
        k,
        Event::Navigated("https://clinic.example/signin"),
        NOW,
        &mut h,
    )
    .unwrap();
    assert!(!h.file.exists());
    assert_eq!(
        w.invoke_control(b, HISTORY, &[], NOW, &mut h),
        Err(Error::Stale)
    );
    w.handle(k, Event::Navigated(HOME), NOW, &mut h).unwrap();
    assert_eq!(
        w.invoke_control(b, HISTORY, &[], NOW, &mut h),
        Err(Error::Stale)
    );
    h.exec(&mut w, "go-chat");
    w.sign_out(k, NOW, &mut h).unwrap();
    assert!(!h.file.exists());
}

#[test]
fn live_contents() {
    let (_d, mut w, mut h, k) = start();
    h.exec(&mut w, "tab:new");
    h.lab.fail = "Pinned · Yosemite Crew";
    assert_eq!(h.exec(&mut w, "pin-current"), ok());
    assert_eq!(h.events, vec![json!("Pinned · Yosemite Crew")]);
    h.events.clear();
    h.lab.fail = "search";
    assert_eq!(h.exec(&mut w, "tab:search"), ok());
    assert_eq!(h.events, vec![json!("search")]);
    h.events.clear();
    h.overlay = false;
    h.lab.fail = "external";
    assert_eq!(h.exec(&mut w, "pin-current"), ok());
    assert!(h.events.is_empty());
    h.exec(&mut w, "tab:new");
    assert_eq!(w.state(k, &h).unwrap().tabs[1].url, HOME);
    h.lab.fail = "overlay";
    assert_eq!(h.exec(&mut w, "tab:search"), ok());
    assert!(h.overlay && h.events.is_empty());
    h.lab.fail = "retire-reply";
    let b = w.bind_controls(k, &h).unwrap();
    assert_eq!(
        w.invoke_control(b, EXEC, &[json!("open-settings")], NOW, &mut h),
        Err(Error::Stale)
    );
    assert_eq!(h.events, vec![json!("settings")]);
    h.lab.fail = "focus";
    h.exec(&mut w, "action-check-in");
    let load = h.load.take().unwrap();
    h.commit = Some(load.token());
    h.generation += 1;
    assert_eq!(
        w.palette_loaded(load, w.palette_target(k, &h).unwrap(), &mut h),
        Err(Error::Host)
    );
    assert_eq!(h.events.last(), Some(&json!("focus")));
}

#[test]
fn intent_lifetime() {
    let (_d, mut w, mut h, k) = start();
    for fail in ["navigated", "closed"] {
        h.exec(&mut w, "action-check-in");
        let load = h.load.take().unwrap();
        h.commit = Some(load.token());
        h.generation += 1;
        let committed = w.palette_target(k, &h).unwrap();
        h.events.clear();
        h.lab.fail = fail;
        if fail == "closed" {
            w.close(k, NOW, &mut h).unwrap()
        }
        assert_eq!(w.palette_loaded(load, committed, &mut h), Err(Error::Stale));
        if fail == "closed" {
            assert!(h.events.is_empty())
        } else {
            assert_eq!(h.events, vec![json!("focus")])
        }
    }
}
