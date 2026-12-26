use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use yc_web::guard::*;

fn session(status: &str, role: Option<&str>, roles: &[Option<&str>]) -> Session {
    Session {
        epoch: 1,
        status: status.into(),
        role: role.map(str::to_owned),
        roles: Some(roles.iter().map(|v| v.map(str::to_owned)).collect()),
    }
}
fn developer() -> Session {
    session("authenticated", Some("developer"), &[])
}
fn member() -> Session {
    session("authenticated", Some("member"), &[])
}

#[test]
fn held_names_override_fallback() {
    for (roles, expected) in [
        (vec![None], Screen::Developer),
        (vec![Some("")], Screen::Rejected),
        (vec![Some("   ")], Screen::Rejected),
        (vec![Some("member"), None], Screen::Rejected),
        (
            vec![Some("owner"), Some("\u{feff} DeVeLOPer\u{2029}")],
            Screen::Developer,
        ),
        (vec![Some("\u{85}developer")], Screen::Rejected),
    ] {
        let s = session("signin-authenticated", Some("developer"), &roles);
        assert_eq!(decide(Some(MCP), &s), expected)
    }
    let s = session(
        "authenticated",
        None,
        &[None, Some("developer"), Some("owner")],
    );
    assert_eq!(decide(Some(MCP), &s), Screen::Developer);
    assert_eq!(decide(None, &s), Screen::Outside);
}
#[test]
fn strict_first_render() {
    for status in ["idle", "checking", "unauthenticated", "unrecognized"] {
        let s = session(status, Some("developer"), &[]);
        let want = if matches!(status, "idle" | "checking") {
            Screen::Pending
        } else {
            Screen::SignIn
        };
        assert_eq!(decide(Some(MCP), &s), want);
        assert!(ssr(Some(&s), 1).is_empty());
    }
    assert_eq!(
        decide(Some("/home"), &session("checking", None, &[])),
        Screen::Pending
    );
    assert!(ssr(None, 10).is_empty());
    let h = ssr(Some(&member()), 10);
    assert!(
        h.contains("This isn&apos;t a developer account")
            && h.contains("Create a developer account")
            && h.contains("Back to Yosemite Crew")
    );
    assert!(h.contains("yc-state-icon--warn") && h.contains("aria-hidden=\"true\""));
    assert!(h.contains("yc-primary-button"));
    assert!(h.contains(r#"data-action="signup" type="button" aria-disabled="false""#));
    assert!(h.contains(r#"data-action="back" type="button" aria-disabled="false""#));
    assert!(h.contains("<span>Back to Yosemite Crew</span>"));
    assert!(!h.contains("<input"));
    assert_eq!(ssr(Some(&developer()), 9), yc_web::mcp::page(9));
}
#[test]
fn preview_is_never_a_grant() {
    let yes = Some("true");
    for host in ["LOCALHOST", "127.0.0.1", "localhost.invalid", "::1"] {
        assert!(!local_preview(false, yes, Some(host), yes));
        assert_eq!(
            local_preview(true, yes, Some(host), yes),
            cfg!(debug_assertions) && matches!(host, "LOCALHOST" | "127.0.0.1")
        );
    }
    assert!(!local_preview(true, None, Some("localhost"), yes));
    assert!(!local_preview(true, yes, Some("localhost"), None));
    assert_eq!(decide(Some(MCP), &member()), Screen::Rejected)
}
#[derive(Default)]
struct Store {
    snapshot: RefCell<Option<Session>>,
    listener: RefCell<Option<Notify>>,
    stops: Cell<u32>,
    views: RefCell<Vec<(Screen, Lease)>>,
    closed: RefCell<Vec<Screen>>,
    reads: Cell<u32>,
}
impl Store {
    fn set(&self, s: Option<Session>) {
        self.snapshot.replace(s);
        let f = self.listener.borrow().as_ref().unwrap().clone();
        f()
    }
    fn lease(&self) -> Lease {
        self.views.borrow().last().unwrap().1.clone()
    }
    fn bind(self: &Rc<Self>) -> Binding {
        let read = self.clone();
        let show = self.clone();
        Binding::attach(
            move || {
                read.reads.set(read.reads.get() + 1);
                read.snapshot.borrow().clone()
            },
            |wake| {
                wake();
                self.listener.replace(Some(wake.clone()));
                let s = self.clone();
                Some(Box::new(move || {
                    s.stops.set(s.stops.get() + 1);
                    wake()
                }))
            },
            move |screen, lease| {
                show.views.borrow_mut().push((screen, lease.clone()));
                let view = show.clone();
                Box::new(move || {
                    assert!(!lease.active(screen));
                    view.closed.borrow_mut().push(screen)
                })
            },
        )
        .unwrap()
    }
}
#[test]
fn replacement_and_disposal() {
    assert!(
        Binding::attach(
            || panic!(),
            |wake| {
                wake();
                None
            },
            |_, _| panic!()
        )
        .is_none()
    );
    let store = Rc::new(Store::default());
    let owner = store.bind();
    store.set(Some(session("idle", None, &[])));
    store.set(Some(member()));
    store.set(Some(session("unauthenticated", None, &[])));
    assert!(
        store
            .views
            .borrow()
            .iter()
            .all(|(s, _)| *s != Screen::Developer)
    );
    store.set(Some(developer()));
    let old = store.lease();
    assert!(old.active(Screen::Developer));
    store.set(Some(developer()));
    assert!(old.active(Screen::Developer));
    store.set(Some(Session {
        epoch: 2,
        ..developer()
    }));
    assert!(!old.active(Screen::Developer));
    store.set(None);
    store.set(Some(developer()));
    let last = store.lease();
    drop(owner);
    assert!(!last.active(Screen::Developer));
    let count = store.reads.get();
    store.set(Some(developer()));
    assert_eq!(store.reads.get(), count);
    assert_eq!(store.stops.get(), 1);
    assert_eq!(
        store
            .closed
            .borrow()
            .iter()
            .filter(|s| **s == Screen::Developer)
            .count(),
        3
    );
    assert_eq!(store.closed.borrow().len(), store.views.borrow().len());
}
#[test]
fn rejection_actions_are_session_bound() {
    let store = Rc::new(Store::default());
    let _owner = store.bind();
    store.set(Some(member()));
    let rejected = store.lease();
    let calls = RefCell::new(Vec::<String>::new());
    rejected.action("back", || panic!(), |p| calls.borrow_mut().push(p.into()));
    rejected.action("signup", || false, |_| panic!());
    rejected.action(
        "signup",
        || {
            calls.borrow_mut().push("out".into());
            true
        },
        |p| calls.borrow_mut().push(p.into()),
    );
    assert_eq!(&*calls.borrow(), &["/", "out", "/developers/signup"]);
    store.set(Some(developer()));
    store.lease().action("signup", || panic!(), |_| panic!());
    store.set(Some(member()));
    rejected.action("signup", || panic!(), |_| panic!());
}
#[test]
fn revocation_during_refresh() {
    let store = Rc::new(Store::default());
    let read = store.clone();
    let show = store.clone();
    let _owner = Binding::attach(
        move || {
            let s = read.snapshot.borrow().clone();
            if read.reads.replace(1) == 0 {
                read.set(Some(member()));
                return Some(developer());
            }
            s
        },
        |wake| {
            store.listener.replace(Some(wake));
            Some(Box::new(|| {}))
        },
        move |screen, _| {
            assert_ne!(screen, Screen::Developer);
            let s = show.clone();
            Box::new(move || {
                if screen == Screen::Rejected {
                    s.set(None)
                }
            })
        },
    )
    .unwrap();
    store.set(Some(developer()));
    assert!(store.snapshot.borrow().is_none())
}

#[test]
fn a_new_snapshot_during_read_keeps_the_current_view_until_the_decision_is_final() {
    let store = Rc::new(Store::default());
    store.snapshot.replace(Some(developer()));
    let read = store.clone();
    let show = store.clone();
    let owner = Binding::attach(
        move || {
            let snapshot = read.snapshot.borrow().clone();
            let n = read.reads.get();
            read.reads.set(n + 1);
            if n == 1 {
                read.set(Some(developer()));
            }
            snapshot
        },
        |wake| {
            store.listener.replace(Some(wake));
            Some(Box::new(|| {}))
        },
        move |screen, lease| {
            show.views.borrow_mut().push((screen, lease));
            let closed = show.clone();
            Box::new(move || closed.closed.borrow_mut().push(screen))
        },
    )
    .unwrap();
    let lease = store.lease();
    store.set(Some(member()));
    assert_eq!(store.reads.get(), 3);
    assert_eq!(store.views.borrow().len(), 1);
    assert!(store.closed.borrow().is_empty());
    assert!(lease.active(Screen::Developer));
    drop(owner);
    assert_eq!(*store.closed.borrow(), [Screen::Developer]);
}

#[test]
fn disposal_inside_host_callbacks_is_final() {
    for phase in ["read", "release", "present"] {
        let owner = Rc::new(RefCell::new(None::<Binding>));
        let on_read = Rc::downgrade(&owner);
        let on_view = on_read.clone();
        let log = Rc::new(RefCell::new(vec![]));
        let events = log.clone();
        let store = Store::default();
        let binding = Binding::attach(
            move || {
                let holder = on_read.upgrade().unwrap();
                if holder.borrow().is_none() {
                    return None;
                }
                if phase == "read" {
                    holder.take();
                }
                Some(developer())
            },
            |wake| {
                store.listener.replace(Some(wake));
                Some(Box::new(|| {}))
            },
            move |screen, _| {
                events.borrow_mut().push(("show", screen));
                if phase == "present" && screen == Screen::Developer {
                    on_view.upgrade().unwrap().take();
                }
                let close = on_view.clone();
                let removed = events.clone();
                Box::new(move || {
                    removed.borrow_mut().push(("remove", screen));
                    if phase == "release" {
                        close.upgrade().unwrap().take();
                    }
                })
            },
        )
        .unwrap();
        owner.replace(Some(binding));
        store.set(None);
        store.set(None);
        assert!(owner.borrow().is_none());
        let mut expected = vec![("show", Screen::Pending), ("remove", Screen::Pending)];
        if phase == "present" {
            expected.extend([("show", Screen::Developer), ("remove", Screen::Developer)])
        }
        assert_eq!(*log.borrow(), expected)
    }
}

#[test]
fn access_loss_during_mount_blocks_old_events() {
    let store = Rc::new(Store::default());
    store.snapshot.replace(Some(developer()));
    let read = store.clone();
    let show = store.clone();
    let _owner = Binding::attach(
        move || read.snapshot.borrow().clone(),
        |wake| {
            store.listener.replace(Some(wake));
            Some(Box::new(|| {}))
        },
        move |screen, lease| {
            show.views.borrow_mut().push((screen, lease.clone()));
            if screen == Screen::Developer {
                show.set(None);
                assert!(!lease.active(Screen::Developer))
            }
            Box::new(|| {})
        },
    )
    .unwrap();
    assert_eq!(store.views.borrow().last().unwrap().0, Screen::Pending)
}
