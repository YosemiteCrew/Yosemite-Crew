use serde_json::{Value, json};
use std::{collections::HashMap, path::Path};
use yc_desktop::{
    navigation::Navigation,
    tabs::{
        Action, Effect, Event, Host, Layout, Orientation, Workspace,
        commands::{Caller, CommandHost},
        surfaces::*,
    },
};

const MENU: &str = "yc:tab-context-menu";
const PREVIEW: &str = "yc:tab-get-preview";
const DETACH: &str = "yc:tab-detach";
const URL: &str = "https://clinic.example/start";
const OTHER: &str = "https://clinic.example/chart";
const A: &str = "tab_1_10";
const B: &str = "tab_2_10";
const C: &str = "tab_3_10";

struct Recorder {
    epoch: Lifetime,
    sender: u64,
    frame: Option<&'static str>,
    session: u64,
    locked: bool,
    manager: bool,
    views: bool,
    window: bool,
    contents: HashMap<String, Contents>,
    menu: Option<Menu>,
    sent: Vec<(u64, String, Value)>,
    options: Option<WindowOptions>,
    hooks: Vec<Guard>,
    events: Vec<String>,
    fail: &'static str,
}

impl Host for Recorder {
    fn apply(&mut self, op: &Effect) -> Result<(), String> {
        let name = match op {
            Effect::Create { id, url, view } => {
                self.contents.insert(
                    id.clone(),
                    Contents {
                        view: *view,
                        document: 1,
                        url: url.clone(),
                        visible_active: false,
                    },
                );
                format!("create {id}")
            }
            Effect::Destroy(id) => {
                self.contents.remove(id);
                format!("destroy {id}")
            }
            Effect::Attach(id) => format!("attach {id}"),
            Effect::Detach(id) => format!("detach {id}"),
            Effect::Chrome(_) => "chrome".into(),
            Effect::Bounds(id, _) => format!("bounds {id}"),
            Effect::RaiseChromeAndLock => "raise".into(),
            Effect::Reset => {
                self.contents.clear();
                "reset".into()
            }
            Effect::Save(_) => "save".into(),
            _ => "other".into(),
        };
        if self.fail == name {
            return Err("host detail".into());
        }
        if name == "save" && self.fail == "lock-after-save" {
            self.locked = true;
        }
        self.events.push(name);
        Ok(())
    }
}
impl CommandHost for Recorder {
    fn caller(&self) -> Option<Caller<'_>> {
        Some(Caller {
            frame_url: self.frame?,
            local_root: Path::new("/app"),
            session: self.session,
            locked: self.locked,
            manager_ready: self.manager,
            views_ready: self.views,
            window_ready: self.window,
        })
    }
    fn has_view(&self, id: &str) -> bool {
        self.contents.contains_key(id)
    }
}
impl SurfaceHost for Recorder {
    fn lifetime(&self) -> Option<Lifetime> {
        (!self.locked).then_some(self.epoch)
    }
    fn sender(&self) -> u64 {
        self.sender
    }
    fn contents(&self, id: &str) -> Option<Contents> {
        self.contents.get(id).cloned()
    }
    fn product_name(&self) -> &str {
        "Clinic"
    }
    fn popup(&mut self, menu: Menu) -> bool {
        if self.fail == "popup" {
            return false;
        }
        self.menu = Some(menu);
        self.events.push("popup".into());
        true
    }
    fn send(&mut self, sender: u64, channel: &str, message: Value) -> bool {
        self.sent.push((sender, channel.into(), message));
        true
    }
    fn start_capture(&mut self, view: u64) -> bool {
        self.events.push(format!("capture {view}"));
        self.fail != "capture"
    }
    fn create_secure_window(&mut self, options: WindowOptions) -> Option<u64> {
        self.events.push("secure".into());
        self.options = Some(options);
        (self.fail != "create").then_some(9)
    }
    fn install(&mut self, window: u64, guard: Guard) -> bool {
        assert_eq!(window, 9);
        let name = format!("{:?}", guard.request());
        self.hooks.push(guard);
        self.events.push(name.clone());
        self.fail != name
    }
    fn load(&mut self, window: u64, url: &str) -> bool {
        assert_eq!(window, 9);
        self.events.push(format!("load {url}"));
        self.fail != "load"
    }
    fn discard(&mut self, window: u64) {
        assert_eq!(window, 9);
        self.events.push("discard".into());
    }
}

fn setup(count: usize) -> (Workspace, Recorder) {
    let policy = Navigation::from_settings(|k| (k == "YC_DESKTOP_START_URL").then(|| URL.into()));
    let mut w = Workspace::new(
        policy,
        Layout {
            width: 900,
            height: 600,
            orientation: Orientation::Horizontal,
        },
    );
    let mut h = Recorder {
        epoch: Lifetime {
            window: 1,
            user: 1,
            lock: 1,
        },
        sender: 7,
        frame: Some("file:///app/pages/tabbar.html"),
        session: w.session(),
        locked: false,
        manager: true,
        views: true,
        window: true,
        contents: HashMap::new(),
        menu: None,
        sent: vec![],
        options: None,
        hooks: vec![],
        events: vec![],
        fail: "",
    };
    for _ in 0..count {
        call(&mut w, &mut h, "yc:tab-new", json!([]), 10);
    }
    h.events.clear();
    (w, h)
}
fn call(w: &mut Workspace, h: &mut Recorder, channel: &str, args: Value, now: i64) -> Value {
    let Reply::Ready(reply) = w.invoke_ipc(channel, args.as_array().unwrap(), now, h) else {
        panic!("unexpected capture")
    };
    reply
}
fn err(reason: &str) -> Value {
    json!({"ok":false,"error":reason})
}
fn menu(w: &mut Workspace, h: &mut Recorder, id: &str) -> Menu {
    assert_eq!(call(w, h, MENU, json!([id]), 10), json!({"ok":true}));
    h.menu.take().unwrap()
}
fn capture(w: &mut Workspace, h: &mut Recorder, at: i64) -> Capture {
    h.contents.get_mut(A).unwrap().visible_active = true;
    let Reply::Pending(c) = w.invoke_ipc(PREVIEW, &[json!(A)], at, h) else {
        panic!("capture did not start")
    };
    c
}
fn hover(w: &mut Workspace, h: &mut Recorder, at: i64) -> Value {
    call(w, h, PREVIEW, json!([A]), at)
}

#[test]
fn native_menu_preserves_labels_groups_and_delivers_to_its_original_sender() {
    let (mut w, mut h) = setup(1);
    let first = menu(&mut w, &mut h, A);
    use Item::{Action as Entry, Separator};
    assert_eq!(
        first.items(),
        &[
            Entry {
                key: "duplicate",
                label: "Duplicate",
                enabled: true
            },
            Entry {
                key: "pin",
                label: "Pin tab",
                enabled: true
            },
            Separator,
            Entry {
                key: "close",
                label: "Close tab",
                enabled: true
            },
            Entry {
                key: "close-others",
                label: "Close others",
                enabled: false
            },
            Entry {
                key: "close-right",
                label: "Close tabs to the right",
                enabled: false
            },
            Separator,
            Entry {
                key: "reopen-closed",
                label: "Reopen closed tab",
                enabled: false
            },
        ]
    );
    assert!(!first.choose(5, &w, &mut h));
    call(&mut w, &mut h, "yc:tab-new", json!([]), 10);
    call(&mut w, &mut h, "yc:tab-pin", json!([A, true]), 10);
    let pinned = menu(&mut w, &mut h, A);
    assert!(matches!(
        pinned.items()[1],
        Entry {
            key: "unpin",
            label: "Unpin tab",
            enabled: true
        }
    ));
    assert!(matches!(pinned.items()[5], Entry { enabled: true, .. }));
    call(&mut w, &mut h, "yc:tab-close", json!([B]), 10);
    assert!(pinned.choose(0, &w, &mut h));
    assert_eq!(
        h.sent,
        [(
            7,
            "yc:tab-context-action".into(),
            json!({"action":"duplicate","tabId":A})
        )]
    );
    assert!(matches!(
        menu(&mut w, &mut h, A).items()[7],
        Entry { enabled: true, .. }
    ));
}

#[test]
fn delayed_menu_events_keep_closed_ids_but_never_cross_frames() {
    let (mut w, mut h) = setup(2);
    let first = menu(&mut w, &mut h, A);
    h.sender += 1;
    assert!(!first.choose(0, &w, &mut h));
    let second = menu(&mut w, &mut h, B);
    h.frame = None;
    assert!(!second.choose(3, &w, &mut h));
    h.frame = Some(URL);
    let third = menu(&mut w, &mut h, A);
    call(&mut w, &mut h, "yc:tab-close", json!([A]), 10);
    assert!(h.sent.is_empty());
    assert!(third.choose(0, &w, &mut h));
    assert_eq!(
        h.sent,
        [(
            8,
            "yc:tab-context-action".into(),
            json!({"action":"duplicate","tabId":A})
        )]
    );
    assert_eq!(
        call(&mut w, &mut h, MENU, json!([A]), 10),
        err("tab-not-found")
    );
    h.fail = "popup";
    assert_eq!(
        call(&mut w, &mut h, MENU, json!([B]), 10),
        err("handler-failed")
    );
}

#[test]
fn unavailable_or_untrusted_requests_have_no_surface_effects() {
    let (mut w, mut h) = setup(1);
    let before = w.persist();
    for channel in [MENU, PREVIEW, DETACH] {
        h.frame = Some("https://else.example");
        assert_eq!(
            call(&mut w, &mut h, channel, json!([A,{"url":URL}]), 10),
            err("untrusted-sender")
        );
        h.frame = Some(URL);
        h.locked = true;
        assert_eq!(
            call(&mut w, &mut h, channel, json!([A]), 10),
            err("untrusted-sender")
        );
        h.locked = false;
        assert_eq!(
            call(&mut w, &mut h, channel, json!([3]), 10),
            err(if channel == DETACH {
                "not-ready"
            } else {
                "invalid-args"
            })
        );
    }
    h.manager = false;
    assert_eq!(
        call(&mut w, &mut h, MENU, json!([A]), 10),
        err("invalid-args")
    );
    h.manager = true;
    h.window = false;
    assert_eq!(call(&mut w, &mut h, MENU, json!([A]), 10), err("not-ready"));
    assert_eq!(
        call(&mut w, &mut h, DETACH, json!([A]), 10),
        err("not-ready")
    );
    h.window = true;
    h.views = false;
    assert_eq!(hover(&mut w, &mut h, 10), err("invalid-args"));
    h.views = true;
    assert_eq!(
        call(&mut w, &mut h, "yc:tab-detach ", json!([A]), 10),
        err("unknown-channel")
    );
    assert_eq!(
        call(&mut w, &mut h, DETACH, json!([B]), 10),
        err("tab-not-found")
    );
    assert_eq!(
        call(&mut w, &mut h, PREVIEW, json!([B]), 10),
        err("no-contents")
    );
    assert_eq!(w.persist(), before);
    assert!(h.events.is_empty());
}

#[test]
fn only_visible_tabs_capture_and_background_previews_expire_after_one_minute() {
    let (mut w, mut h) = setup(1);
    assert_eq!(hover(&mut w, &mut h, 10), err("no-preview"));
    assert!(h.events.is_empty());
    let c = capture(&mut w, &mut h, 10);
    let expected = json!({"ok":true,"dataUrl":"marker"});
    assert_eq!(c.complete(&mut w, &h, 15, Some("marker".into())), expected);
    assert_eq!(h.events, ["capture 1"]);
    call(&mut w, &mut h, "yc:tab-new", json!([]), 20);
    h.events.clear();
    assert_eq!(hover(&mut w, &mut h, 60015), expected);
    assert_eq!(hover(&mut w, &mut h, 60016), err("no-preview"));
    assert!(h.events.is_empty());
    assert!(!w.persist().contains("marker"));
    assert!(!json!(w.state()).to_string().contains("marker"));
}

#[test]
fn overlapping_captures_cannot_overwrite_a_newer_result() {
    let (mut w, mut h) = setup(1);
    let old = capture(&mut w, &mut h, 10);
    let latest = capture(&mut w, &mut h, 11);
    assert_eq!(
        old.complete(&mut w, &h, 12, Some("old".into())),
        err("no-preview")
    );
    assert_eq!(
        latest.complete(&mut w, &h, 13, Some("new".into())),
        json!({"ok":true,"dataUrl":"new"})
    );
    h.contents.get_mut(A).unwrap().visible_active = false;
    assert_eq!(hover(&mut w, &mut h, 14)["dataUrl"], "new");
    let late = capture(&mut w, &mut h, 15);
    assert_eq!(
        late.complete(&mut w, &h, 60016, Some("late".into())),
        err("no-preview")
    );
    let failed = capture(&mut w, &mut h, 20);
    assert_eq!(failed.complete(&mut w, &h, 21, None), err("capture-failed"));
    h.fail = "capture";
    assert_eq!(hover(&mut w, &mut h, 22), err("capture-failed"));
}

#[test]
fn captures_are_bound_to_the_document_user_lock_and_session() {
    let (mut w, mut h) = setup(1);
    for change in 0..10 {
        let pending = capture(&mut w, &mut h, 10);
        match change {
            0 => h.contents.get_mut(A).unwrap().document += 1,
            1 => h.epoch.user += 1,
            2 => h.epoch.lock += 1,
            3 => h.sender += 1,
            4 => w
                .dispatch(Action::Event(1, Event::Started), 11, &mut h)
                .unwrap(),
            5 => w
                .dispatch(
                    Action::Event(
                        1,
                        Event::InPage {
                            url: URL,
                            main_frame: true,
                        },
                    ),
                    11,
                    &mut h,
                )
                .unwrap(),
            6 => {
                call(&mut w, &mut h, "yc:tab-new", json!([]), 10);
                call(&mut w, &mut h, "yc:tab-activate", json!([A]), 11);
            }
            7 => w.clear_previews(),
            8 => h.contents.get_mut(A).unwrap().view += 1,
            _ => w.dispatch(Action::SignOut, 11, &mut h).unwrap(),
        }
        assert_eq!(
            pending.complete(&mut w, &h, 12, Some("expired".into())),
            err("no-preview"),
            "change {change}"
        );
        if change == 8 {
            h.contents.get_mut(A).unwrap().view = 1;
        }
    }
    assert_eq!(hover(&mut w, &mut h, 13), err("untrusted-sender"));
}

#[test]
fn stale_cache_entries_never_return_after_navigation_or_view_replacement() {
    for change in 0..5 {
        let (mut w, mut h) = setup(1);
        let pending = capture(&mut w, &mut h, 10);
        pending.complete(&mut w, &h, 11, Some("old".into()));
        let original = h.contents[A].clone();
        let wc = h.contents.get_mut(A).unwrap();
        wc.visible_active = false;
        match change {
            0 => wc.url = OTHER.into(),
            1 => wc.view += 1,
            2 => wc.document += 1,
            3 => h.epoch.lock += 1,
            _ => h.epoch.user += 1,
        }
        assert_eq!(
            hover(&mut w, &mut h, 12),
            err(if change == 1 {
                "no-contents"
            } else {
                "no-preview"
            }),
            "change {change}"
        );
        h.contents.insert(
            A.into(),
            Contents {
                visible_active: false,
                ..original
            },
        );
        assert_eq!(hover(&mut w, &mut h, 13), err("no-preview"));
    }
}

#[test]
fn active_detach_restores_last_view_and_guards_all_child_callbacks() {
    let (mut w, mut h) = setup(3);
    call(&mut w, &mut h, "yc:tab-activate", json!([B]), 11);
    call(&mut w, &mut h, "yc:tab-set-split", json!([A]), 12);
    w.dispatch(Action::Event(2, Event::Title("Chart")), 13, &mut h)
        .unwrap();
    h.contents.get_mut(B).unwrap().url = OTHER.into();
    h.events.clear();
    assert_eq!(
        call(&mut w, &mut h, DETACH, json!([B]), 14),
        json!({"ok":true})
    );
    assert_eq!(w.state().active_id, Some(C));
    assert_eq!(w.state().split_id, Some(A));
    assert_eq!(
        h.events,
        [
            "destroy tab_2_10",
            "save",
            "attach tab_3_10",
            "chrome",
            "bounds tab_3_10",
            "bounds tab_1_10",
            "attach tab_3_10",
            "attach tab_1_10",
            "raise",
            "secure",
            "Navigate",
            "Redirect",
            "Popup",
            "load https://clinic.example/chart"
        ]
    );
    assert_eq!(
        h.options,
        Some(WindowOptions {
            width: 1024,
            height: 700,
            min_width: 400,
            min_height: 300,
            title: "Chart".into()
        })
    );
    for g in &h.hooks {
        assert_eq!(g.decide(&w, &h, URL), Decision::Allow);
        for bad in ["?", "javascript:void(0)", "https://fake@clinic.example/"] {
            assert_eq!(g.decide(&w, &h, bad), Decision::Deny);
        }
        assert!(matches!(
            g.decide(&w, &h, "https://outside.example/"),
            Decision::External(_)
        ));
    }
    assert_eq!(
        h.hooks[2].decide(&w, &h, "https://cdn.yc.dev"),
        Decision::Allow
    );
    h.locked = true;
    assert_eq!(h.hooks[1].decide(&w, &h, URL), Decision::Deny);
    h.locked = false;
    w.dispatch(Action::SignOut, 15, &mut h).unwrap();
    assert_eq!(h.hooks[0].decide(&w, &h, URL), Decision::Deny);
}

#[test]
fn split_detach_clears_secondary_and_last_detach_leaves_empty_workspace() {
    let (mut w, mut h) = setup(2);
    call(&mut w, &mut h, "yc:tab-set-split", json!([A]), 11);
    h.events.clear();
    assert_eq!(
        call(&mut w, &mut h, DETACH, json!([A]), 12),
        json!({"ok":true})
    );
    assert_eq!(
        h.events,
        [
            "chrome",
            "detach tab_1_10",
            "bounds tab_2_10",
            "raise",
            "destroy tab_1_10",
            "save",
            "secure",
            "Navigate",
            "Redirect",
            "Popup",
            "load https://clinic.example/start"
        ]
    );
    assert_eq!(w.state().split_id, None);
    w.dispatch(Action::Event(2, Event::Title("")), 12, &mut h)
        .unwrap();
    h.contents.clear();
    h.events.clear();
    assert_eq!(
        call(&mut w, &mut h, DETACH, json!([B]), 13),
        json!({"ok":true})
    );
    assert_eq!(
        h.events,
        [
            "destroy tab_2_10",
            "save",
            "chrome",
            "raise",
            "secure",
            "Navigate",
            "Redirect",
            "Popup",
            "load https://clinic.example/start"
        ]
    );
    assert_eq!(h.options.unwrap().title, "Clinic");
    assert!(w.state().tabs.is_empty());
    assert_eq!(w.state().active_id, None);
    assert_eq!(w.state().closed_stack.len(), 2);
}

#[test]
fn detach_rejects_replaced_or_untrusted_views_and_discards_partial_windows() {
    let (mut w, mut h) = setup(1);
    h.contents.get_mut(A).unwrap().view = 5;
    assert_eq!(
        call(&mut w, &mut h, DETACH, json!([A]), 10),
        err("no-contents")
    );
    h.contents.get_mut(A).unwrap().view = 1;
    h.contents.get_mut(A).unwrap().url = "https://else.example".into();
    assert_eq!(
        call(&mut w, &mut h, DETACH, json!([A]), 10),
        err("url-not-allowed")
    );
    assert!(h.events.is_empty());
    for failure in ["save", "create", "Redirect", "load"] {
        let (mut w, mut h) = setup(1);
        h.fail = failure;
        assert_eq!(
            call(&mut w, &mut h, DETACH, json!([A]), 10),
            err("handler-failed")
        );
        assert!(w.state().tabs.is_empty());
        match failure {
            "save" => {
                assert_eq!(h.events, ["destroy tab_1_10"]);
                assert_eq!(
                    call(&mut w, &mut h, MENU, json!([A]), 11),
                    err("handler-failed")
                );
            }
            "create" => assert_eq!(h.events.last().unwrap(), "secure"),
            "Redirect" => assert!(h.events.ends_with(&["Redirect".into(), "discard".into()])),
            _ => assert_eq!(h.events.last().unwrap(), "discard"),
        }
    }
}

#[test]
fn restored_id_reuse_cannot_retarget_pending_capture_or_native_click() {
    let (mut w, mut h) = setup(0);
    let restored = json!({"tabs":[{"id":A,"url":URL}]}).to_string();
    w.dispatch(Action::Restore(&restored), 9, &mut h).unwrap();
    let original = menu(&mut w, &mut h, A);
    let stale = capture(&mut w, &mut h, 10);
    w.dispatch(Action::Close(A), 10, &mut h).unwrap();
    call(&mut w, &mut h, "yc:tab-new", json!([]), 10);
    assert_eq!(w.state().active_id, Some(A));
    assert_eq!(h.contents[A].view, 2);
    let live = capture(&mut w, &mut h, 11);
    assert!(!original.choose(0, &w, &mut h));
    assert_eq!(
        stale.complete(&mut w, &h, 12, Some("old".into())),
        err("no-preview")
    );
    assert_eq!(
        live.complete(&mut w, &h, 13, Some("fresh".into()))["dataUrl"],
        "fresh"
    );
}

#[test]
fn lock_during_detach_stops_before_window_creation() {
    let (mut w, mut h) = setup(1);
    h.fail = "lock-after-save";
    assert_eq!(
        call(&mut w, &mut h, DETACH, json!([A]), 10),
        err("untrusted-sender")
    );
    assert_eq!(h.events, ["destroy tab_1_10", "save", "chrome", "raise"]);
    assert!(h.options.is_none());
}
