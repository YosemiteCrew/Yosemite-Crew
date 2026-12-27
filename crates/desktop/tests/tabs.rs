use serde_json::{Value, json};
use yc_desktop::tabs::Event as ViewEvent;
use yc_desktop::{
    navigation::Navigation,
    tabs::{Action::*, *},
};
const A: &str = "https://clinic.example/a";
const B: &str = "https://clinic.example/b";
const C: &str = "https://clinic.example/c";
const SIZE: Layout = Layout {
    width: 1000,
    height: 800,
    orientation: Orientation::Horizontal,
};

fn workspace() -> Workspace {
    Workspace::new(
        Navigation::from_settings(|key| (key == "YC_DESKTOP_START_URL").then(|| A.into())),
        SIZE,
    )
}

#[derive(Default)]
struct Recorder {
    log: Vec<Effect>,
    fail_at: Option<usize>,
}
impl Host for Recorder {
    fn apply(&mut self, op: &Effect) -> Result<(), String> {
        if self.fail_at == Some(self.log.len()) {
            self.fail_at = None;
            return Err("unavailable".into());
        }
        self.log.push(op.clone());
        Ok(())
    }
}
fn open(url: &str) -> Action<'_> {
    Open {
        url: Some(url),
        title: "",
        pinned: false,
    }
}
fn run(w: &mut Workspace, a: Action<'_>) -> Vec<Effect> {
    let mut h = Recorder::default();
    w.dispatch(a, 100, &mut h).unwrap();
    h.log
}
fn active(w: &Workspace) -> String {
    w.state().active_id.unwrap().into()
}
fn reject(w: &mut Workspace, a: Action<'_>, e: Error) {
    let before = json!(w.state());
    let mut h = Recorder::default();
    assert_eq!(w.dispatch(a, 100, &mut h), Err(e));
    assert!(h.log.is_empty());
    assert_eq!(before, json!(w.state()));
}

fn reference() -> Value {
    serde_json::from_str(include_str!("tabs/workspace.json")).unwrap()
}
fn compare(w: &Workspace, key: &str) {
    let state = json!(w.state());
    let expected = &reference()[key];
    for field in ["tabs", "activeId", "closedStack"] {
        assert_eq!(state[field], expected[field], "{key} {field}");
    }
}

#[test]
fn current_page_and_metadata_survive_reordering_and_reopening() {
    let mut w = workspace();
    let mut h = Recorder::default();
    w.dispatch(
        Open {
            url: Some(A),
            title: "Alpha",
            pinned: false,
        },
        100,
        &mut h,
    )
    .unwrap();
    let a = active(&w);
    w.dispatch(
        Open {
            url: Some(B),
            title: "",
            pinned: true,
        },
        101,
        &mut h,
    )
    .unwrap();
    let b = active(&w);
    w.dispatch(open(C), 102, &mut h).unwrap();
    let c = active(&w);
    for action in [Pin(&c, true), Pin(&b, false), Move(&b, 999), Select(&a)] {
        run(&mut w, action);
    }
    reject(&mut w, Move(&b, -1), Error::PinnedBoundary);
    for event in [
        ViewEvent::Navigated {
            url: "https://clinic.example/visits",
            status: 200,
        },
        ViewEvent::Title("Café"),
        ViewEvent::Stopped,
        ViewEvent::Favicon("icon"),
        ViewEvent::Audible(true),
    ] {
        run(&mut w, Event(1, event));
    }
    run(&mut w, Zoom(&a, 1.25));
    run(&mut w, ToggleMute(&a));
    w.dispatch(Duplicate(&a), 103, &mut h).unwrap();
    run(&mut w, Close(&a));
    compare(&w, "closed");
    h.log.clear();
    w.dispatch(Reopen, 104, &mut h).unwrap();
    compare(&w, "reopened");
    assert!(h.log.contains(&Effect::Mute(active(&w), true)));
    assert_eq!(w.persist(), reference()["saved"]);
    assert_eq!(h.log.last(), Some(&Effect::Save(w.persist())));
    let mut restored = workspace();
    restored
        .dispatch(Restore(&w.persist()), 105, &mut h)
        .unwrap();
    compare(&restored, "restored");
}

#[test]
fn changing_the_split_detaches_the_old_pane_before_raising_both_views() {
    let mut w = workspace();
    let mut ids = vec![];
    for url in [A, B, C] {
        run(&mut w, open(url));
        ids.push(active(&w));
    }
    run(&mut w, Select(&ids[0]));
    for row in reference()["panes"].as_array().unwrap() {
        let layout = Layout {
            width: row["width"].as_u64().unwrap() as u32,
            height: row["height"].as_u64().unwrap() as u32,
            orientation: if row["isVertical"] == true {
                Orientation::Vertical
            } else {
                Orientation::Horizontal
            },
        };
        run(&mut w, Resize(layout));
        run(&mut w, Split(Some(&ids[2])));
        let effects = run(&mut w, Split(Some(&ids[1])));
        let name = |id: &String| ["a", "b", "c"][ids.iter().position(|v| v == id).unwrap()];
        let log: Vec<_> = effects
            .iter()
            .filter_map(|op| match op {
                Effect::Detach(id) => Some(json!(["detach", name(id)])),
                Effect::Bounds(id, b) => Some(json!(["bounds", name(id), b])),
                Effect::Attach(id) => Some(json!(["attach", name(id)])),
                _ => None,
            })
            .collect();
        assert_eq!(json!(log), row["log"]);
        assert_eq!(effects.last(), Some(&Effect::RaiseChromeAndLock));
        let full = run(&mut w, Split(None));
        assert_eq!(full[0], Effect::Detach(ids[1].clone()));
        assert!(
            full.iter()
                .any(|e| matches!(e,Effect::Bounds(id,b) if id==&ids[0] && json!(b)==row["full"]))
        );
    }
}

#[test]
fn closing_the_primary_promotes_the_split_without_detaching_it() {
    let mut w = workspace();
    run(&mut w, Resize(SIZE));
    run(&mut w, open(A));
    let a = active(&w);
    run(&mut w, ToggleSplit);
    assert_eq!(w.state().split_id, None);
    run(&mut w, open(B));
    let b = active(&w);
    run(&mut w, open(C));
    let c = active(&w);
    run(&mut w, ToggleSplit);
    assert_eq!(w.state().split_id, Some(a.as_str()));
    run(&mut w, ToggleSplit);
    run(&mut w, Split(Some(&a)));
    run(&mut w, Select(&b));
    assert_eq!(w.state().split_id, Some(a.as_str()));
    let ops = run(&mut w, Close(&b));
    assert_eq!(active(&w), a);
    assert!(!ops.contains(&Effect::Detach(a.clone())));
    assert_eq!(w.state().split_id, None);
    assert!(ops.contains(&Effect::Destroy(b)));
    run(&mut w, Split(Some(&c)));
    let promoted = run(&mut w, Select(&c));
    assert!(!promoted.contains(&Effect::Detach(c.clone())));
    assert_eq!(w.state().split_id, None);
    run(&mut w, Split(Some(&a)));
    let closed = run(&mut w, Close(&a));
    assert_eq!(closed[0], Effect::Detach(a));
    assert_eq!(w.state().split_id, None);
    assert!(
        !run(&mut w, Resize(SIZE))
            .iter()
            .any(|e| matches!(e, Effect::Detach(_)))
    );
    let last = run(&mut w, Close(&c));
    assert_eq!(
        &last[2..],
        &[
            Effect::Reset,
            Effect::Save(r#"{"tabs":[],"activeId":null}"#.into()),
            Effect::Welcome
        ]
    );
    assert!(w.state().active_id.is_none());
}

#[test]
fn only_authorized_pages_are_restored_or_loaded() {
    for bad in [
        "{",
        "null",
        "{}",
        "[]",
        r#"{"tabs":[]}"#,
        r#"{"tabs":[null,{},{"url":"file:///bad"}]}"#,
    ] {
        let mut w = workspace();
        run(&mut w, Restore(bad));
        assert_eq!(w.state().tabs[0].url, A);
        assert_eq!(w.state().tabs.len(), 1);
    }
    let mut w = workspace();
    let unauthorized = [
        "",
        "/relative",
        "file:///tmp/x",
        "javascript:alert(1)",
        "https://else.example/a",
        "https://clinic.example/dev-docs/x",
        "https://name@clinic.example/",
    ];
    let mut rows: Vec<_> = unauthorized.iter().map(|u| json!({"url":u})).collect();
    rows.extend([
        json!({"url":B,"id":"tab_1_100","zoom":10}),
        json!({"url":C,"id":"tab_1_100"}),
        json!({"url":A,"id":"selected","zoom":-1}),
    ]);
    let data = json!({"tabs":rows,"activeId":"selected"});
    let ops = run(&mut w, Restore(&data.to_string()));
    assert_eq!(
        ops.iter()
            .filter_map(|op| if let Effect::Create { url, .. } = op {
                Some(url.as_str())
            } else {
                None
            })
            .collect::<Vec<_>>(),
        [B, A]
    );
    assert_eq!(active(&w), "selected");
    assert_eq!((w.state().tabs[0].zoom, w.state().tabs[1].zoom), (5., 0.1));
    for url in unauthorized {
        reject(&mut w, open(url), Error::Forbidden);
        reject(
            &mut w,
            Event(2, ViewEvent::Navigated { url, status: 200 }),
            Error::Forbidden,
        );
    }
    reject(&mut w, Restore("{}"), Error::AlreadyStarted);
    run(
        &mut w,
        Open {
            url: None,
            title: "",
            pinned: false,
        },
    );
    assert_eq!(active(&w), "tab_2_100");
    assert_eq!(w.state().tabs.last().unwrap().url, A);
}

#[test]
fn recent_tabs_are_bounded_and_sign_out_forgets_every_view() {
    let mut w = workspace();
    reject(&mut w, Reopen, Error::NothingClosed);
    for i in 0..22 {
        run(&mut w, open(&format!("{A}/{i}")));
        let id = active(&w);
        run(&mut w, Close(&id));
    }
    assert_eq!(w.state().closed_stack.len(), 20);
    assert_eq!(w.state().closed_stack.back().unwrap().url, format!("{A}/2"));
    run(&mut w, Reopen);
    let id = active(&w);
    run(&mut w, Pin(&id, true));
    run(&mut w, Pin(&id, true));
    run(&mut w, Close(&id));
    assert_eq!(w.state().closed_stack.len(), 19);
    run(&mut w, open(B));
    run(&mut w, open(C));
    run(&mut w, ToggleSplit);
    let ops = run(&mut w, SignOut);
    assert_eq!(
        ops,
        [Effect::Reset, Effect::Save(w.persist()), Effect::Welcome]
    );
    assert!(w.state().closed_stack.is_empty());
    assert!(w.state().tabs.is_empty());
    assert!(w.state().split_id.is_none());
    reject(&mut w, Reopen, Error::NothingClosed);
    run(
        &mut w,
        Open {
            url: None,
            title: "",
            pinned: false,
        },
    );
    assert_eq!(w.state().tabs[0].url, A);
    reject(&mut w, Event(25, ViewEvent::Title("old")), Error::StaleView);
}

#[test]
fn only_main_frame_failures_set_badges_and_only_the_primary_shows_recovery() {
    let mut w = workspace();
    run(&mut w, open(A));
    let a = active(&w);
    let fail = |code, main_frame| ViewEvent::Failed {
        url: A,
        code,
        main_frame,
        description: "failed",
    };
    for e in [
        fail(-3, true),
        fail(-106, false),
        ViewEvent::InPage {
            url: B,
            main_frame: false,
        },
    ] {
        assert!(run(&mut w, Event(1, e)).is_empty());
    }
    assert_eq!(w.state().tabs[0].url, A);
    for code in [
        -21, -100, -101, -102, -104, -105, -106, -109, -118, -130, -137, -138,
    ] {
        let ops = run(&mut w, Event(1, fail(code, true)));
        let tab = &w.state().tabs[0];
        assert!(tab.offline && !tab.loading && tab.error.is_none());
        assert!(matches!(ops.first(),Some(Effect::LoadError{code:c,..}) if *c==code));
    }
    run(&mut w, Event(1, ViewEvent::Started));
    assert!(!w.state().tabs[0].offline);
    run(
        &mut w,
        Event(
            1,
            ViewEvent::Navigated {
                url: B,
                status: 503,
            },
        ),
    );
    run(
        &mut w,
        Event(
            1,
            ViewEvent::InPage {
                url: C,
                main_frame: true,
            },
        ),
    );
    assert_eq!(
        run(&mut w, Event(1, ViewEvent::Finished)),
        [Effect::Finished(a.clone(), 503)]
    );
    reject(&mut w, Zoom(&a, f64::NAN), Error::InvalidZoom);
    run(&mut w, Zoom(&a, 12.));
    assert_eq!(
        run(&mut w, Event(1, ViewEvent::Stopped))[0],
        Effect::Zoom(a.clone(), 5.)
    );
    run(
        &mut w,
        Open {
            url: None,
            title: "",
            pinned: false,
        },
    );
    assert_eq!(w.state().tabs[1].url, C);
    for code in [-2, -103, -200] {
        let ops = run(&mut w, Event(1, fail(code, true)));
        assert!(matches!(ops.as_slice(), [Effect::Save(_)]));
        let tab = &w.state().tabs[0];
        assert!(!tab.offline);
        assert_eq!(tab.error.as_deref(), Some("failed"));
    }
    run(&mut w, Close(&a));
    reject(&mut w, Event(1, ViewEvent::Started), Error::StaleView);
    reject(&mut w, Select(&a), Error::UnknownTab);
    reject(&mut w, Split(Some(&a)), Error::UnknownTab);
}

#[test]
fn a_failed_view_operation_can_resume_or_be_retired_by_sign_out() {
    let mut w = workspace();
    let mut h = Recorder {
        fail_at: Some(1),
        ..Recorder::default()
    };
    assert_eq!(
        w.dispatch(open(A), 100, &mut h),
        Err(Error::Host("unavailable".into()))
    );
    reject(&mut w, open(B), Error::Pending);
    w.flush(&mut h).unwrap();
    assert_eq!(h.log, run(&mut workspace(), open(A)));
    h.log.clear();
    h.fail_at = Some(0);
    assert!(w.dispatch(open(B), 101, &mut h).is_err());
    w.dispatch(SignOut, 102, &mut h).unwrap();
    assert_eq!(
        h.log,
        [Effect::Reset, Effect::Save(w.persist()), Effect::Welcome]
    );
    reject(&mut w, Event(2, ViewEvent::Finished), Error::StaleView);
}

#[test]
fn closing_without_a_split_selects_the_last_tab_and_rejects_late_commands() {
    let mut w = workspace();
    run(&mut w, open(A));
    let first = active(&w);
    run(&mut w, open(B));
    let middle = active(&w);
    run(&mut w, open(C));
    let last = active(&w);
    run(&mut w, Select(&middle));
    run(&mut w, Close(&middle));
    assert_eq!(active(&w), last);
    assert_eq!(w.state().tabs[0].id, first);
    for action in [
        Close(&middle),
        Pin(&middle, true),
        Move(&middle, 0),
        Duplicate(&middle),
        Zoom(&middle, 1.5),
        ToggleMute(&middle),
    ] {
        reject(&mut w, action, Error::UnknownTab);
    }
}
