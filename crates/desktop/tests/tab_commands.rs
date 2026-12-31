use serde_json::{Value, json};
use std::path::Path;
use yc_desktop::{
    navigation::Navigation,
    tabs::{
        Action, Effect, Host, Layout, Orientation, Workspace,
        commands::{Caller, CommandHost},
    },
};

const START: &str = "https://clinic.example/start";
const OTHER: &str = "https://clinic.example/visit";
const GET: &str = "yc:tabs-get";
const NEW: &str = "yc:tab-new";
const CLOSE: &str = "yc:tab-close";
const SPLIT: &str = "yc:tab-set-split";
const REOPEN: &str = "yc:tab-reopen-closed";
const MODE: &str = "yc:tab-set-orientation";
const ZOOM: &str = "yc:tab-set-zoom";
const MUTE: &str = "yc:tab-toggle-mute";
const PIN: &str = "yc:tab-pin";
const MOVE: &str = "yc:tab-move";
const SELECT: &str = "yc:tab-activate";
const COPY: &str = "yc:tab-duplicate";
const A: &str = "tab_1_100";
const B: &str = "tab_2_100";
const C: &str = "tab_3_100";

struct Window {
    sender: Option<&'static str>,
    session: u64,
    locked: bool,
    manager: bool,
    views: bool,
    window: bool,
    missing: Option<&'static str>,
    fail: bool,
    log: Vec<Effect>,
}
impl Host for Window {
    fn apply(&mut self, op: &Effect) -> Result<(), String> {
        if self.fail && matches!(op, Effect::Attach(_)) {
            return Err("private detail".into());
        }
        self.log.push(op.clone());
        Ok(())
    }
}
impl CommandHost for Window {
    fn caller(&self) -> Option<Caller<'_>> {
        Some(Caller {
            frame_url: self.sender?,
            local_root: Path::new("/app"),
            session: self.session,
            locked: self.locked,
            manager_ready: self.manager,
            views_ready: self.views,
            window_ready: self.window,
        })
    }
    fn has_view(&self, id: &str) -> bool {
        self.missing != Some(id)
    }
}
fn setup() -> (Workspace, Window) {
    let policy = Navigation::from_settings(|k| (k == "YC_DESKTOP_START_URL").then(|| START.into()));
    let w = Workspace::new(
        policy,
        Layout {
            width: 900,
            height: 600,
            orientation: Orientation::Horizontal,
        },
    );
    let h = Window {
        sender: Some(START),
        session: w.session(),
        locked: false,
        manager: true,
        views: true,
        window: true,
        missing: None,
        fail: false,
        log: vec![],
    };
    (w, h)
}
fn call(w: &mut Workspace, h: &mut Window, name: &str, args: Value) -> Value {
    h.log.clear();
    w.invoke(name, args.as_array().unwrap(), 100, h)
}
fn denied(w: &mut Workspace, h: &mut Window, name: &str, args: Value, reason: &str) {
    let before = json!(w.state());
    let reply = call(w, h, name, args);
    assert_eq!(reply, json!({"ok":false,"error":reason}), "{name} {reason}");
    assert!(h.log.is_empty());
    assert_eq!(before, json!(w.state()));
}

#[test]
fn the_invoking_frame_controls_access_even_when_arguments_claim_trust() {
    let (mut w, mut h) = setup();
    for url in [
        None,
        Some(""),
        Some("not a url"),
        Some("https://else.example"),
        Some("https://clinic.example/developers/tools"),
        Some("https://me@clinic.example"),
        Some("file:///app"),
        Some("file:///app2/tab.html"),
        Some("file:///app/%2e%2e/tab.html"),
        Some("file:///app/..bad/page"),
        Some("file:///app/a%2fb"),
        Some("file:///app/a%5cb"),
        Some("file:///app/a%00b"),
        Some("file:///app/%ZZ"),
        Some("file:///app/%"),
        Some("file:///app/%FF"),
        Some("yosemitecrew-desktop://resources/x"),
        Some("yosemitecrew-desktop://welcome:81/"),
    ] {
        h.sender = url;
        denied(
            &mut w,
            &mut h,
            NEW,
            json!([START,{"senderFrame":{"url":START}}]),
            "untrusted-sender",
        );
    }
    denied(&mut w, &mut h, GET, json!([1]), "unexpected-args");
    for channel in [
        "yc:tab-new ",
        "yc:tab-get-preview",
        "yc:tab-detach",
        "yc:tab-context-menu",
        "yc:tab-unknown",
    ] {
        denied(&mut w, &mut h, channel, json!([]), "unknown-channel");
    }
    for sender in [
        OTHER,
        "file:///app/pages/tabbar.html?v=1",
        "yosemitecrew-desktop://offline/",
        "yosemitecrew-desktop://welcome/",
        "yosemitecrew-desktop://loading/",
    ] {
        h.sender = Some(sender);
        assert_eq!(
            call(&mut w, &mut h, GET, json!([])),
            json!({"ok":true,"tabs":[],"closedStack":[],"activeId":null,"splitId":null,"orientation":"horizontal"})
        );
    }
}

#[test]
fn readiness_is_checked_before_the_command_arguments() {
    let (mut w, mut h) = setup();
    h.manager = false;
    for name in [GET, MOVE, PIN, ZOOM, SPLIT] {
        denied(&mut w, &mut h, name, json!([]), "tabs-not-ready");
    }
    for name in [NEW, CLOSE, SELECT, COPY, REOPEN] {
        denied(&mut w, &mut h, name, json!([]), "not-ready");
    }
    h.manager = true;
    h.views = false;
    denied(&mut w, &mut h, NEW, json!([]), "not-ready");
    denied(&mut w, &mut h, MUTE, json!([A]), "invalid-args");
    denied(&mut w, &mut h, SPLIT, json!([null]), "tabs-not-ready");
    h.views = true;
    h.window = false;
    denied(&mut w, &mut h, NEW, json!([]), "not-ready");
    h.window = true;
    for name in [SELECT, CLOSE, COPY] {
        denied(&mut w, &mut h, name, json!([7]), "invalid-id");
    }
    for (name, args) in [
        (MOVE, json!([A, 1.2])),
        (MOVE, json!([null, 1])),
        (PIN, json!([A, 1])),
        (PIN, json!([null, true])),
        (ZOOM, json!([A, "large"])),
        (ZOOM, json!([])),
        (MUTE, json!([false])),
    ] {
        denied(&mut w, &mut h, name, args, "invalid-args");
    }
    denied(&mut w, &mut h, MODE, json!(["wide"]), "invalid-mode");
    denied(&mut w, &mut h, REOPEN, json!([]), "nothing-to-reopen");
    denied(&mut w, &mut h, SPLIT, json!([7]), "invalid-tab");
    denied(&mut w, &mut h, SPLIT, json!([A]), "invalid-tab");
    denied(&mut w, &mut h, SELECT, json!([A]), "tab-not-found");
    denied(&mut w, &mut h, COPY, json!([A]), "tab-not-found");
    for url in [
        "/visit",
        "https://else.example",
        "file:///app/secret",
        "https://clinic.example/dev-docs",
    ] {
        denied(&mut w, &mut h, NEW, json!([url]), "url-not-allowed");
    }
}

#[test]
fn tab_bar_creation_uses_start_and_exposes_the_saved_order() {
    let (mut w, mut h) = setup();
    assert_eq!(
        call(&mut w, &mut h, NEW, json!([OTHER])),
        json!({"ok":true,"id":A})
    );
    assert_eq!(
        call(&mut w, &mut h, NEW, json!([])),
        json!({"ok":true,"id":B})
    );
    assert_eq!(w.state().tabs[1].url, START);
    let bounds = Effect::Bounds(
        B.into(),
        Layout {
            width: 900,
            height: 600,
            orientation: Orientation::Horizontal,
        }
        .panes(false)
        .0,
    );
    assert_eq!(
        h.log[1..4],
        [Effect::Detach(A.into()), Effect::Attach(B.into()), bounds]
    );
    assert_eq!(h.log.last(), Some(&Effect::Save(w.persist())));
    assert_eq!(
        call(&mut w, &mut h, MOVE, json!([B, 0.0])),
        json!({"ok":true})
    );
    assert_eq!(w.state().tabs[0].id, B);
    assert_eq!(
        call(&mut w, &mut h, PIN, json!([A, true])),
        json!({"ok":true})
    );
    assert_eq!(
        call(&mut w, &mut h, MOVE, json!([B, 0])),
        json!({"ok":false})
    );
    assert!(h.log.is_empty());
    assert_eq!(
        call(&mut w, &mut h, PIN, json!(["gone", true])),
        json!({"ok":false})
    );
    assert_eq!(
        call(&mut w, &mut h, COPY, json!([A])),
        json!({"ok":true,"id":C})
    );
    assert_eq!(call(&mut w, &mut h, SELECT, json!([B])), json!({"ok":true}));
    assert_eq!(h.log.last(), Some(&Effect::RaiseChromeAndLock));
    assert_eq!(
        call(&mut w, &mut h, ZOOM, json!([A, 9])),
        json!({"ok":true})
    );
    assert_eq!(
        h.log,
        [Effect::Zoom(A.into(), 5.), Effect::Save(w.persist())]
    );
    assert_eq!(call(&mut w, &mut h, MUTE, json!([A])), json!({"ok":true}));
    assert_eq!(
        h.log,
        [Effect::Mute(A.into(), true), Effect::Save(w.persist())]
    );
    let state = call(&mut w, &mut h, GET, json!([]));
    assert_eq!(state["activeId"], B);
    assert_eq!(state["tabs"][0]["muted"], true);
    assert_eq!(state["tabs"][2]["url"], OTHER);
    assert_eq!(state["tabs"][2]["pinned"], false);
    assert!(h.log.is_empty());
    h.missing = Some(A);
    assert_eq!(call(&mut w, &mut h, MUTE, json!([A])), json!({"ok":false}));
    denied(&mut w, &mut h, SPLIT, json!([A]), "invalid-tab");
}

#[test]
fn closing_from_the_strip_keeps_the_split_and_uses_manager_order() {
    let (mut w, mut h) = setup();
    for _ in 0..3 {
        call(&mut w, &mut h, NEW, json!([]));
    }
    call(&mut w, &mut h, SELECT, json!([B]));
    call(&mut w, &mut h, SPLIT, json!([A]));
    assert_eq!(
        call(&mut w, &mut h, MODE, json!(["vertical"])),
        json!({"ok":true})
    );
    assert_eq!(h.log[0], Effect::SetOrientation(Orientation::Vertical));
    assert_eq!(call(&mut w, &mut h, CLOSE, json!([B])), json!({"ok":true}));
    assert_eq!(w.state().active_id, Some(C));
    assert_eq!(w.state().split_id, Some(A));
    assert_eq!(
        &h.log[..3],
        &[
            Effect::Detach(B.into()),
            Effect::Destroy(B.into()),
            Effect::Attach(C.into())
        ]
    );
    assert_eq!(
        call(&mut w, &mut h, GET, json!([]))["orientation"],
        "vertical"
    );
    call(&mut w, &mut h, SELECT, json!([A]));
    assert_eq!(w.state().split_id, Some(A));
    assert!(!h.log.contains(&Effect::Detach(A.into())));
    call(&mut w, &mut h, SPLIT, json!([null]));
    assert!(!h.log.contains(&Effect::Detach(A.into())));
    call(&mut w, &mut h, MODE, json!(["horizontal"]));
    call(&mut w, &mut h, SPLIT, json!([C]));
    call(&mut w, &mut h, CLOSE, json!([C]));
    assert_eq!(w.state().split_id, None);
    assert!(matches!(h.log[0], Effect::Chrome(_)));
    assert_eq!(h.log[1], Effect::Detach(C.into()));
    assert!(h.log.contains(&Effect::Attach(A.into())));
    call(&mut w, &mut h, CLOSE, json!([A]));
    assert_eq!(
        &h.log[2..],
        &[Effect::Reset, Effect::Save(w.persist()), Effect::Welcome]
    );
    assert_eq!(
        call(&mut w, &mut h, REOPEN, json!([])),
        json!({"ok":true,"id":"tab_4_100"})
    );
}

#[test]
fn failed_attachment_is_private_and_retired_frames_cannot_reopen_tabs() {
    let (mut w, mut h) = setup();
    h.fail = true;
    assert_eq!(
        call(&mut w, &mut h, NEW, json!([OTHER])),
        json!({"ok":false,"error":"handler-failed"})
    );
    denied(&mut w, &mut h, GET, json!([]), "handler-failed");
    h.fail = false;
    w.flush(&mut h).unwrap();
    assert_eq!(h.log[0], Effect::Attach(A.into()));
    h.locked = true;
    denied(&mut w, &mut h, GET, json!([]), "untrusted-sender");
    denied(&mut w, &mut h, CLOSE, json!([A]), "untrusted-sender");
    h.locked = false;
    w.dispatch(Action::SignOut, 101, &mut h).unwrap();
    denied(&mut w, &mut h, NEW, json!([OTHER]), "untrusted-sender");
    h.session = w.session();
    assert_eq!(call(&mut w, &mut h, GET, json!([]))["tabs"], json!([]));
    denied(&mut w, &mut h, REOPEN, json!([]), "nothing-to-reopen");
}
