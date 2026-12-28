use std::cell::{Cell, RefCell};
use std::rc::Rc;
use yc_mobile::application::{Application, Mount, View};
use yc_mobile::navigator::{self as nav, Auth, AuthKey, Destination, Effect::*, Event, Ticket};
use yc_mobile::onboarding::{
    Accessibility, Action, Listener, ONBOARDING_COMPLETED_KEY, Reply, Scroll, Slide, Storage, Store,
};
use yc_mobile::tabs::{
    self, Companion, Effect as Intent, Layout, Motion, Props, Refresh, Route, Tab,
};

type ReadReply = Reply<Option<String>, ()>;
type MotionListener = Box<dyn Fn(bool)>;

#[derive(Default)]
struct Log {
    read: RefCell<Option<ReadReply>>,
    writes: RefCell<Vec<Reply<(), ()>>>,
    events: RefCell<Vec<&'static str>>,
    initial: RefCell<Vec<Reply<bool, ()>>>,
    changes: RefCell<Vec<MotionListener>>,
    removed: Cell<usize>,
    effects: RefCell<Vec<nav::Effect>>,
}

#[derive(Clone, Default)]
struct Host(Rc<Log>);

impl Storage for Host {
    type Error = ();
    fn get_item(&self, key: &'static str, reply: ReadReply) {
        assert_eq!(key, ONBOARDING_COMPLETED_KEY);
        self.0.events.borrow_mut().push("read");
        assert!(self.0.read.replace(Some(reply)).is_none());
    }
    fn set_item(&self, key: &'static str, value: &'static str, reply: Reply<(), ()>) {
        assert_eq!((key, value), (ONBOARDING_COMPLETED_KEY, "true"));
        self.0.events.borrow_mut().push("write");
        self.0.writes.borrow_mut().push(reply);
    }
    fn report_write_error(&self, (): ()) {
        self.0.events.borrow_mut().push("error");
    }
}
impl Accessibility for Host {
    type Error = ();
    fn is_reduce_motion_enabled(&self, reply: Reply<bool, ()>) {
        self.0.initial.borrow_mut().push(reply);
    }
    fn on_reduce_motion_changed(&self, callback: MotionListener) -> Option<Box<dyn FnOnce()>> {
        self.0.changes.borrow_mut().push(callback);
        let log = self.0.clone();
        Some(Box::new(move || log.removed.set(log.removed.get() + 1)))
    }
}
type App = Application<Host, Host>;

fn account(key: u32, linked: bool) -> Auth {
    Auth {
        signed_in: true,
        user: Some(nav::User {
            key: nav::Alias(key),
            linked,
            instance: nav::Handle::default(),
        }),
        loading: false,
    }
}

struct Case {
    host: Host,
    store: Rc<Store<Host>>,
    app: App,
    read: Ticket,
    sub: Ticket,
}
impl Case {
    fn new(auth: Auth) -> Self {
        let host = Host::default();
        let store = Store::new(host.clone());
        let sink = host.0.clone();
        let app = App::mount(store.clone(), auth, host.clone(), move |e| {
            if let Emit(t) = &e {
                assert!(t.is_live())
            }
            sink.effects.borrow_mut().push(e)
        });
        let effects = host.0.effects.take();
        let [Read(read), Subscribe(sub), ShowLoader] = effects.as_slice() else {
            panic!("{effects:?}")
        };
        Self {
            app,
            store,
            host,
            read: read.clone(),
            sub: sub.clone(),
        }
    }
    fn settle(&mut self, result: Result<Option<String>, ()>) -> Option<View> {
        self.host.0.read.take().unwrap()(result);
        self.app.render()
    }
    fn ready(&mut self) -> Mount {
        self.settle(Ok(Some(String::new()))).unwrap().mount
    }
    fn showing(&mut self) -> Mount {
        let view = self.settle(Ok(None)).unwrap();
        assert_eq!(view.root.screen, Destination::Onboarding);
        view.mount
    }
    fn fresh_read(&mut self) -> Ticket {
        self.app.handle(Event::Updated(self.sub.clone()));
        let calls = self.host.0.effects.take();
        let [Read(t)] = calls.as_slice() else {
            panic!("{calls:?}")
        };
        t.clone()
    }
}

#[test]
fn shared_cold_load_and_loader_are_forwarded_once() {
    let mut c = Case::new(Auth {
        loading: true,
        ..Auth::default()
    });
    assert!(c.app.render().is_none());
    assert!(c.settle(Err(())).is_none());
    assert!(c.host.0.effects.take().is_empty());
    assert!(c.host.0.initial.borrow().is_empty());
    let v = c.app.update(Auth::default()).unwrap();
    assert_eq!(v.root.screen, Destination::Onboarding);
    assert_eq!(c.host.0.effects.take(), [HideLoader]);
    assert_eq!(c.app.render(), Some(v));
    assert_eq!(c.host.0.events.take(), ["read"]);
    assert_eq!(c.host.0.changes.borrow().len(), 1);
    assert!(c.host.0.effects.take().is_empty());
}

#[test]
fn slide_motion_and_scroll_survive_redraws() {
    let mut c = Case::new(Auth::default());
    let b = c.showing();
    let app = &mut c.app;
    assert_eq!(
        app.press_onboarding(&b, Slide::First, Action::Continue),
        Some(Scroll {
            index: 1,
            animated: true
        })
    );
    assert!(
        app.page(&b, Slide::Second, 300., 500.)
            .unwrap()
            .video
            .paused
    );
    app.viewable_items_changed(&b, &[Some(Slide::Second), Some(Slide::Third)]);
    app.viewable_items_changed(&b, &[None, Some(Slide::First)]);
    assert_eq!(app.update(Auth::default()).unwrap().mount, b);
    let page = app.page(&b, Slide::Second, 400., 600.).unwrap();
    assert_eq!(page.layout.offset, 400.);
    assert_eq!(page.bottom.dots, [false, true, false]);
    assert!(!page.video.paused);
    c.host.0.initial.borrow_mut().remove(0)(Ok(true));
    assert!(
        app.page(&b, Slide::Second, 400., 600.)
            .unwrap()
            .video
            .paused
    );
    c.host.0.changes.borrow()[0](false);
    assert!(
        !app.page(&b, Slide::Second, 400., 600.)
            .unwrap()
            .video
            .paused
    );
    assert_eq!(
        app.press_onboarding(&b, Slide::Second, Action::Back)
            .unwrap()
            .index,
        0
    );
    assert_eq!(c.host.0.changes.borrow().len(), 1);
    assert!(c.host.0.initial.borrow().is_empty());
    assert_eq!(c.host.0.removed.get(), 0);
}

#[test]
fn overlapping_writes_keep_store_order_and_close_only_once() {
    let mut c = Case::new(account(1, true));
    let b = c.showing();
    let log = c.host.0.clone();
    let observer: Listener = Rc::new(move |s| {
        assert!(!s.loading && !s.show_onboarding);
        log.events.borrow_mut().push("notify");
    });
    c.store.subscribe(observer.clone());
    for (i, (slide, action)) in [(Slide::Third, Action::Finish), (Slide::First, Action::Skip)]
        .into_iter()
        .enumerate()
    {
        assert!(c.app.press_onboarding(&b, slide, action).is_none());
        assert_eq!(c.host.0.writes.borrow().len(), i + 1);
        assert_eq!(c.app.render().unwrap().mount, b);
    }
    c.host.0.writes.borrow_mut().remove(1)(Err(()));
    // Deliver another native callback before the scheduled redraw.
    assert!(c.app.page(&b, Slide::First, 1., 1.).is_none());
    assert!(!b.is_live());
    let main = c.app.render().unwrap();
    assert_eq!(main.root.screen, Destination::Main);
    assert_eq!(c.host.0.removed.get(), 1);
    assert!(
        c.app
            .press_onboarding(&b, Slide::First, Action::Skip)
            .is_none()
    );
    c.host.0.writes.borrow_mut().remove(0)(Ok(()));
    assert_eq!(c.app.render(), Some(main));
    assert_eq!(
        c.host.0.events.take(),
        ["read", "write", "write", "error", "notify", "notify"]
    );
    assert_eq!(c.host.0.removed.get(), 1);
    c.store.unsubscribe(&observer);
}

#[test]
fn loading_gap_replaces_screen_and_rejects_old_motion_and_input() {
    let mut c = Case::new(Auth::default());
    let old = c.showing();
    c.app.viewable_items_changed(&old, &[Some(Slide::Third)]);
    assert!(
        c.app
            .update(Auth {
                loading: true,
                ..Auth::default()
            })
            .is_none()
    );
    assert!(!old.is_live());
    assert_eq!(c.host.0.removed.get(), 1);
    let now = c.app.update(Auth::default()).unwrap().mount;
    assert_ne!(old, now);
    assert_eq!(c.host.0.changes.borrow().len(), 2);
    c.host.0.changes.borrow()[0](true);
    c.host.0.initial.borrow_mut().remove(0)(Ok(true));
    c.app.viewable_items_changed(&old, &[Some(Slide::Second)]);
    assert!(
        c.app
            .press_onboarding(&old, Slide::First, Action::SignIn)
            .is_none()
    );
    let page = c.app.page(&now, Slide::First, 1., 1.).unwrap();
    assert!(!page.video.paused);
    assert_eq!(page.bottom.dots, [true, false, false]);
    assert_eq!(c.host.0.events.take(), ["read"]);
    assert_eq!(
        c.host.0.effects.take(),
        [HideLoader, ShowLoader, HideLoader]
    );
}

fn resume(key: u32) -> nav::Resume {
    nav::Resume {
        key: nav::Alias(key),
        params: nav::Handle::default(),
    }
}

#[test]
fn auth_key_controls_identity_while_resumed_props_update() {
    let mut c = Case::new(Auth::default());
    let first = c.ready();
    assert_eq!(c.host.0.effects.take(), [HideLoader]);
    assert!(c.app.page(&first, Slide::First, 1., 1.).is_none());
    let pending = c
        .app
        .handle(Event::Read(c.read.clone(), Ok(Some(resume(7)))))
        .unwrap();
    assert!(!first.is_live());
    let read = c.fresh_read();
    let second = resume(7);
    let next = c
        .app
        .handle(Event::Read(read, Ok(Some(second.clone()))))
        .unwrap();
    assert_eq!(pending.mount, next.mount);
    let Destination::Auth { key, stack } = next.root.screen else {
        panic!()
    };
    assert_eq!(key, AuthKey::Pending(nav::Alias(7)));
    let params = stack.create_account.unwrap();
    assert_eq!(params.handle, second.params);
    assert!(!params.show_otp_success);
    let read = c.fresh_read();
    let other = c
        .app
        .handle(Event::Read(read, Ok(Some(resume(8)))))
        .unwrap();
    assert_ne!(pending.mount, other.mount);
    assert!(!pending.mount.is_live());
    let read = c.fresh_read();
    let view = c.app.handle(Event::Read(read, Err(()))).unwrap();
    assert!(matches!(
        view.root.screen,
        Destination::Auth {
            key: AuthKey::Default,
            ..
        }
    ));
    assert!(!other.mount.is_live());
    assert_eq!(c.host.0.effects.take(), [Warn(nav::Warning::Read)]);
}

#[test]
fn pending_events_forward_recovery_in_order_without_replaying() {
    let mut c = Case::new(Auth::default());
    c.ready();
    c.host.0.effects.take();
    let view = c.app.update(account(3, false)).unwrap();
    assert!(matches!(
        view.root.screen,
        Destination::Auth {
            key: AuthKey::Incomplete(Some(nav::Alias(3))),
            ..
        }
    ));
    let effects = c.host.0.effects.take();
    let [
        Remove(old),
        Read(read),
        Subscribe(sub),
        CheckAvailability(t),
    ] = effects.as_slice()
    else {
        panic!()
    };
    assert_eq!(old, &c.sub);
    assert!(!old.is_live() && !c.read.is_live());
    assert_eq!(
        c.app.handle(Event::Updated(old.clone())),
        Some(view.clone())
    );
    c.app.handle(Event::Read(read.clone(), Ok(None)));
    c.app
        .handle(Event::Availability(t.clone(), nav::Availability::Fresh));
    assert_eq!(c.host.0.effects.take(), [Seed(t.clone())]);
    c.app.handle(Event::Seeded(t.clone(), Ok(())));
    c.app.handle(Event::Seeded(t.clone(), Ok(())));
    assert_eq!(c.host.0.effects.take(), [Emit(t.clone())]);
    assert!(!t.is_live());
    c.sub = sub.clone();
    let r = c.fresh_read();
    let pending = c.app.handle(Event::Read(r, Ok(Some(resume(3))))).unwrap();
    assert_ne!(view.mount, pending.mount);
    assert_eq!(
        c.app.update(account(3, true)).unwrap().root.screen,
        Destination::Main
    );
    assert_eq!(
        c.app.update(account(3, false)).unwrap().root.screen,
        pending.root.screen
    );
    assert!(c.host.0.effects.take().is_empty());
}

const ROUTES: [Route<'static>; 4] = [
    Route {
        name: "HomeStack",
        key: "h",
        focused_name: None,
        params_screen: None,
        nested: EMPTY,
    },
    Route {
        name: "Appointments",
        key: "a",
        focused_name: None,
        params_screen: None,
        nested: EMPTY,
    },
    Route {
        name: "Documents",
        key: "d",
        focused_name: None,
        params_screen: None,
        nested: EMPTY,
    },
    Route {
        name: "Tasks",
        key: "t",
        focused_name: None,
        params_screen: None,
        nested: EMPTY,
    },
];
const EMPTY: tabs::Nested<'static> = tabs::Nested {
    key: None,
    index: None,
    routes: None,
    route_names: &[],
};
fn props(index: usize) -> Props<'static> {
    Props {
        state: tabs::Navigation {
            routes: &ROUTES,
            index,
        },
        companions: tabs::Companions {
            items: &[Some(Companion::Alias(5))],
            default_access: tabs::Access {
                role: Some("PRIMARY"),
                views: None,
            },
            ..Default::default()
        },
        ..Default::default()
    }
}

fn measure(app: &mut App, m: &Mount) {
    for i in [3, 0, 1, 2] {
        app.tab_layout(
            m,
            i,
            Layout {
                x: 40. * i as f64,
                width: 30. + i as f64,
            },
        );
    }
}
#[derive(Debug, PartialEq)]
enum Call<'a> {
    EmitTab(tabs::TabPress<'a>),
    State,
    Send(Intent<'a>),
}
#[derive(Default)]
struct BarHost<'a> {
    calls: Vec<Call<'a>>,
    state: tabs::Navigation<'a>,
    cancelled: bool,
}
impl<'a> tabs::Host<'a> for BarHost<'a> {
    fn emit(&mut self, e: tabs::TabPress<'a>) -> bool {
        self.calls.push(Call::EmitTab(e));
        self.cancelled
    }
    fn get_state(&mut self) -> tabs::Navigation<'a> {
        self.calls.push(Call::State);
        self.state
    }
    fn send(&mut self, e: Intent<'a>) {
        self.calls.push(Call::Send(e))
    }
}
fn emitted(key: &str) -> Call<'_> {
    Call::EmitTab(tabs::TabPress {
        target: key,
        can_prevent_default: true,
    })
}

#[test]
fn stable_main_keeps_measurements_and_dependency_history() {
    let mut c = Case::new(account(1, true));
    let m = c.ready();
    let p = props(2);
    let first = c.app.render_tabs(&m, &p).unwrap();
    assert_eq!(first.effects, [Intent::Refresh(Refresh::Documents(5))]);
    assert!(!first.ready);
    measure(&mut c.app, &m);
    assert_eq!(c.app.update(account(1, true)).unwrap().mount, m);
    let second = c.app.render_tabs(&m, &p).unwrap();
    assert!(second.ready);
    assert_eq!(second.pill_width, 32.);
    assert_eq!(
        second.effects,
        [Intent::Motion(Motion::Set {
            translate_x: 80.,
            scale: 1.
        })]
    );
    assert_eq!(c.app.render().unwrap().mount, m);
    assert!(c.app.render_tabs(&m, &p).unwrap().effects.is_empty());
    let mut changed = props(3);
    changed.companions.stored_selection = Some(Companion::Alias(6));
    let frame = c.app.render_tabs(&m, &changed).unwrap();
    assert!(matches!(
        frame.effects.as_slice(),
        [
            Intent::Motion(Motion::Spring { .. }),
            Intent::Refresh(Refresh::Tasks(6))
        ]
    ));
    assert_eq!(frame.bar.unwrap().buttons[3].selected, Some(true));
}

#[test]
fn access_changes_and_cancelled_presses_use_current_props_once() {
    let mut c = Case::new(account(1, true));
    let m = c.ready();
    let mut p = props(0);
    let mut bar = BarHost {
        state: p.state,
        ..Default::default()
    };
    c.app.render_tabs(&m, &p).unwrap();
    c.app.press_tab(&m, &p, 2, &mut bar);
    assert_eq!(
        bar.calls,
        [
            emitted("d"),
            Call::State,
            Call::Send(Intent::Refresh(Refresh::Documents(5))),
            Call::Send(Intent::Navigate {
                tab: "Documents",
                screen: Some("DocumentsMain")
            })
        ]
    );
    bar.calls.clear();
    p.companions.default_access = tabs::Access::default();
    assert!(c.app.render_tabs(&m, &p).unwrap().effects.is_empty());
    c.app.press_tab(&m, &p, 2, &mut bar);
    assert!(matches!(
        bar.calls.as_slice(),
        [
            Call::EmitTab(_),
            Call::Send(Intent::Alert {
                title_key: "alerts.shared.permissionNeeded",
                ..
            }),
            Call::Send(Intent::PreventDefault)
        ]
    ));
    bar.calls.clear();
    p.companions.items = &[];
    bar.cancelled = true;
    c.app.press_tab(&m, &p, 3, &mut bar);
    assert_eq!(bar.calls, [emitted("t"), Call::State]);
}

#[test]
fn hidden_bar_still_refreshes_and_accepts_native_listener_events() {
    let mut c = Case::new(account(1, true));
    let m = c.ready();
    let mut routes = ROUTES;
    routes[3].focused_name = Some("TaskView");
    routes[3].nested = tabs::Nested {
        routes: Some(&[Some("TasksMain"), Some("TaskView")]),
        key: Some("k"),
        ..Default::default()
    };
    let p = Props {
        state: tabs::Navigation {
            routes: &routes,
            index: 3,
        },
        ..props(3)
    };
    let frame = c.app.render_tabs(&m, &p).unwrap();
    assert!(frame.bar.is_none());
    assert_eq!(frame.effects, [Intent::Refresh(Refresh::Tasks(5))]);
    let mut bar = BarHost {
        state: p.state,
        ..Default::default()
    };
    c.app.press_tab(&m, &p, 2, &mut bar);
    assert!(bar.calls.is_empty());
    assert!(c.app.intercept_tab(&m, Tab::Tasks, &p, &mut bar));
    assert_eq!(
        bar.calls,
        [
            Call::State,
            Call::Send(Intent::PreventDefault),
            Call::Send(Intent::PopToTop { target: Some("k") })
        ]
    );
}

#[test]
fn switching_users_retires_main_and_stale_tab_events() {
    let mut c = Case::new(account(1, true));
    let first = c.ready();
    let p = props(2);
    c.app.render_tabs(&first, &p).unwrap();
    measure(&mut c.app, &first);
    assert!(c.app.render_tabs(&first, &p).unwrap().ready);
    let next = c.app.update(account(2, true)).unwrap().mount;
    assert!(!first.is_live() && next.is_live());
    assert!(!c.read.is_live() && !c.sub.is_live());
    assert!(c.app.render_tabs(&first, &p).is_none());
    let mut bar = BarHost::default();
    c.app.press_tab(&first, &p, 1, &mut bar);
    assert!(!c.app.intercept_tab(&first, Tab::HomeStack, &p, &mut bar));
    assert!(bar.calls.is_empty());
    let fresh = c.app.render_tabs(&next, &p).unwrap();
    assert!(!fresh.ready);
    assert_eq!(fresh.effects, [Intent::Refresh(Refresh::Documents(5))]);
    measure(&mut c.app, &first);
    assert!(!c.app.render_tabs(&next, &p).unwrap().ready);
    measure(&mut c.app, &next);
    assert!(matches!(
        c.app.render_tabs(&next, &p).unwrap().effects.as_slice(),
        [Intent::Motion(Motion::Set { .. })]
    ));
}

#[test]
fn leaving_main_for_auth_drops_the_measured_bar() {
    let mut c = Case::new(account(1, true));
    let main = c.ready();
    let p = props(3);
    c.app.render_tabs(&main, &p).unwrap();
    measure(&mut c.app, &main);
    assert!(c.app.render_tabs(&main, &p).unwrap().ready);
    let auth = c.app.update(account(1, false)).unwrap().mount;
    assert!(c.app.render_tabs(&auth, &p).is_none());
    let new = c.app.update(account(1, true)).unwrap().mount;
    assert_ne!(main, new);
    assert!(!main.is_live() && !auth.is_live());
    let fresh = c.app.render_tabs(&new, &p).unwrap();
    assert!(!fresh.ready);
    assert_eq!(fresh.effects, [Intent::Refresh(Refresh::Tasks(5))]);
}

#[test]
fn one_store_supports_distinct_mounts_and_cleans_up_on_drop() {
    let mut c = Case::new(Auth::default());
    let mut other = App::mount(c.store.clone(), Auth::default(), c.host.clone(), |_| {});
    let first = c.showing();
    let second = other.render().unwrap().mount;
    assert_ne!(first, second);
    assert!(other.page(&first, Slide::First, 1., 1.).is_none());
    assert!(
        other
            .press_onboarding(&second, Slide::First, Action::SignIn)
            .is_none()
    );
    assert_eq!(c.host.0.events.take(), ["read", "write"]);
    drop(other);
    assert!(!second.is_live() && first.is_live());
    assert_eq!(c.host.0.removed.get(), 1);
    c.host.0.writes.borrow_mut().remove(0)(Ok(()));
    assert!(matches!(
        c.app.render().unwrap().root.screen,
        Destination::Auth { .. }
    ));
    assert_eq!(c.host.0.removed.get(), 2);
}

#[test]
fn disposal_releases_both_store_listeners_and_all_host_callbacks() {
    let mut c = Case::new(Auth::default());
    c.app.dispose();
    c.app.dispose();
    assert!(!c.read.is_live() && !c.sub.is_live());
    assert_eq!(c.host.0.effects.take(), [Remove(c.sub.clone())]);
    assert!(c.settle(Ok(None)).is_none());
    assert!(c.app.handle(Event::Updated(c.sub)).is_none());
    assert!(c.app.update(account(2, true)).is_none());
    assert!(c.host.0.effects.take().is_empty());
    assert!(c.host.0.changes.borrow().is_empty());
    drop(c.app);
    // The test host and the retained Store each own one reference.
    assert_eq!(Rc::strong_count(&c.host.0), 2);
}

#[test]
fn dispose_while_showing_cancels_the_binding_even_with_a_pending_write() {
    let mut c = Case::new(Auth::default());
    let b = c.showing();
    c.host.0.effects.take();
    assert!(
        c.app
            .press_onboarding(&b, Slide::Second, Action::SignIn)
            .is_none()
    );
    c.app.dispose();
    assert!(!b.is_live());
    assert_eq!(c.host.0.removed.get(), 1);
    assert!(c.app.page(&b, Slide::Second, 1., 1.).is_none());
    c.host.0.initial.borrow_mut().remove(0)(Ok(true));
    c.host.0.writes.borrow_mut().remove(0)(Ok(()));
    assert!(c.app.render().is_none());
    assert_eq!(c.host.0.effects.take(), [Remove(c.sub.clone())]);
    drop(c.app);
    assert_eq!(c.host.0.removed.get(), 1);
}
