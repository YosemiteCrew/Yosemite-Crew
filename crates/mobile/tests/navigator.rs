use std::cell::RefCell;
use std::rc::Rc;
use yc_mobile::navigator::{AuthRoute::*, Effect::*, *};
use yc_mobile::onboarding::{
    Accessibility, Action, Listener, ONBOARDING_COMPLETED_KEY, Reply, Slide, Storage, Store,
};

type ReadReply = Reply<Option<String>, ()>;

#[derive(Default)]
struct Calls {
    read: RefCell<Option<ReadReply>>,
    writes: RefCell<Vec<Reply<(), ()>>>,
    observations: RefCell<Vec<u8>>,
    effects: RefCell<Vec<Effect>>,
}

struct Host(Rc<Calls>);

impl Storage for Host {
    type Error = ();

    fn get_item(&self, key: &'static str, reply: ReadReply) {
        assert_eq!(key, ONBOARDING_COMPLETED_KEY);
        assert!(self.0.read.replace(Some(reply)).is_none());
    }

    fn set_item(&self, key: &'static str, value: &'static str, reply: Reply<(), ()>) {
        assert_eq!((key, value), (ONBOARDING_COMPLETED_KEY, "true"));
        self.0.writes.borrow_mut().push(reply);
    }

    fn report_write_error(&self, (): ()) {
        self.0.observations.borrow_mut().push(0);
    }
}

impl Accessibility for Calls {
    type Error = ();

    fn is_reduce_motion_enabled(&self, reply: Reply<bool, ()>) {
        reply(Ok(false));
    }

    fn on_reduce_motion_changed(&self, _: Box<dyn Fn(bool)>) -> Option<Box<dyn FnOnce()>> {
        None
    }
}

type Nav = Navigator<Host>;

fn mount(store: &Rc<Store<Host>>, host: &Rc<Calls>, auth: Auth) -> Nav {
    let sink = host.clone();
    Navigator::mount(store.clone(), auth, move |effect| {
        if let Emit(t) = &effect {
            assert!(t.is_live());
        }
        sink.effects.borrow_mut().push(effect);
    })
}

struct Case {
    host: Rc<Calls>,
    store: Rc<Store<Host>>,
    nav: Nav,
    read: Ticket,
    sub: Ticket,
    check: Option<Ticket>,
}

impl Case {
    fn new(auth: Auth) -> Self {
        let host = Rc::new(Calls::default());
        let store = Store::new(Host(host.clone()));
        let nav = mount(&store, &host, auth);
        let calls = host.effects.take();
        let [Read(read), Subscribe(sub), extra @ .., ShowLoader] = calls.as_slice() else {
            panic!("{calls:?}");
        };
        let check = match extra {
            [] => None,
            [CheckAvailability(t)] => Some(t.clone()),
            _ => panic!("{extra:?}"),
        };
        Self {
            host,
            store,
            nav,
            read: read.clone(),
            sub: sub.clone(),
            check,
        }
    }

    fn resolve(&self, value: Result<Option<String>, ()>) {
        self.host.read.take().unwrap()(value);
    }

    fn ready(&self) {
        self.resolve(Ok(Some(String::new())));
        assert_eq!(self.host.effects.take(), [HideLoader]);
    }

    fn screen(&self) -> Destination {
        self.nav.root().unwrap().screen
    }

    fn auth(&self, key: &str, initial: AuthRoute) -> Option<InitialParams> {
        let Destination::Auth { key: actual, stack } = self.screen() else {
            panic!()
        };
        assert_eq!(actual.to_string(), key);
        assert_eq!(stack.initial, initial);
        stack.create_account
    }

    fn updated(&mut self) -> Ticket {
        self.nav.handle(Event::Updated(self.sub.clone()));
        let calls = self.host.effects.take();
        let [Read(t)] = calls.as_slice() else {
            panic!("{calls:?}")
        };
        t.clone()
    }
}

fn signed(key: u32, linked: bool) -> Auth {
    Auth {
        signed_in: true,
        user: Some(User {
            key: Alias(key),
            linked,
            instance: Handle::default(),
        }),
        loading: false,
    }
}

fn resume(key: u32) -> Resume {
    Resume {
        key: Alias(key),
        params: Handle::default(),
    }
}

#[test]
fn selectors_share_the_cold_read_and_overlay_tracks_only_combined_loading() {
    let mut auth = signed(1, true);
    auth.loading = true;
    let mut c = Case::new(auth.clone());
    assert!(c.check.is_none());
    assert_eq!(c.nav.root(), None);
    c.resolve(Ok(Some(String::new())));
    assert_eq!(c.nav.root(), None);
    assert!(c.host.effects.take().is_empty());
    auth.loading = false;
    c.nav.update(auth.clone());
    c.nav.update(auth.clone());
    assert_eq!(c.screen(), Destination::Main);
    auth.loading = true;
    c.nav.update(auth);
    assert_eq!(c.nav.root(), None);
    assert_eq!(c.host.effects.take(), [HideLoader, ShowLoader]);
}

#[test]
fn remount_reads_current_snapshot_and_drops_both_cold_subscriptions() {
    let c = Case::new(Auth::default());
    let Case {
        host,
        store,
        nav,
        sub,
        ..
    } = c;
    drop(nav);
    assert_eq!(host.effects.take(), [Remove(sub)]);
    host.read.take().unwrap()(Ok(None));
    assert!(host.effects.take().is_empty());
    let nav = mount(&store, &host, signed(1, true));
    assert_eq!(nav.root().unwrap().screen, Destination::Onboarding);
    assert!(host.read.borrow().is_none());
    assert!(matches!(
        host.effects.take().as_slice(),
        [Read(_), Subscribe(_), HideLoader]
    ));
}

#[test]
fn real_screen_overlap_closes_on_first_error_and_notifies_live_listeners() {
    let c = Case::new(signed(1, true));
    c.resolve(Err(()));
    assert_eq!(c.screen(), Destination::Onboarding);
    let mut screen = c.store.mount(c.host.as_ref()).unwrap();
    screen.viewable_items_changed(&[Some(Slide::Third)]);
    assert_eq!(screen.press(Slide::Third, Action::Finish), None);
    assert_eq!(c.host.writes.borrow().len(), 1);
    assert_eq!(screen.press(Slide::First, Action::SignIn), None);
    assert_eq!(c.host.writes.borrow().len(), 2);
    assert_eq!(c.screen(), Destination::Onboarding);

    let observer = |number| -> Listener {
        let host = c.host.clone();
        Rc::new(move |snapshot| {
            assert!(!snapshot.show_onboarding);
            host.observations.borrow_mut().push(number);
        })
    };
    let second = observer(2);
    let third = observer(3);
    let first: Listener = {
        let host = c.host.clone();
        let weak = Rc::downgrade(&c.store);
        let second = second.clone();
        Rc::new(move |_| {
            host.observations.borrow_mut().push(1);
            let store = weak.upgrade().unwrap();
            store.unsubscribe(&second);
            store.subscribe(third.clone());
        })
    };
    c.store.subscribe(first.clone());
    c.store.subscribe(second);
    let mut writes = c.host.writes.take();
    writes.pop().unwrap()(Err(()));
    assert_eq!(c.host.observations.take(), [0, 1, 3]);
    assert_eq!(c.screen(), Destination::Main);
    c.store.unsubscribe(&first);
    assert_eq!(screen.press(Slide::First, Action::Skip), None);
    assert!(c.host.writes.take().is_empty());
    writes.pop().unwrap()(Ok(()));
    assert_eq!(c.host.observations.take(), [3]);
    assert_eq!(c.host.effects.take(), [HideLoader]);
}

#[test]
fn pending_cannot_override_onboarding_or_signed_in_linked_parent() {
    let mut auth = signed(4, true);
    let mut c = Case::new(auth.clone());
    c.nav
        .handle(Event::Read(c.read.clone(), Ok(Some(resume(4)))));
    c.resolve(Ok(None));
    assert_eq!(c.screen(), Destination::Onboarding);
    let screen = c.store.mount(c.host.as_ref()).unwrap();
    assert_eq!(screen.press(Slide::First, Action::Skip), None);
    c.host.writes.take().pop().unwrap()(Ok(()));
    assert_eq!(c.screen(), Destination::Main);
    auth.user.as_mut().unwrap().linked = false;
    c.nav.update(auth);
    assert!(c.auth("pending-4", CreateAccount).is_some());
    assert_eq!(c.host.effects.take(), [HideLoader]);
}

#[test]
fn auth_keys_distinguish_absent_user_anonymous_and_incomplete() {
    for (auth, key, check) in [
        (Auth::default(), "auth-default", false),
        (
            Auth {
                signed_in: false,
                ..signed(7, true)
            },
            "auth-default",
            false,
        ),
        (
            Auth {
                signed_in: true,
                ..Auth::default()
            },
            "incomplete-unknown",
            false,
        ),
        (signed(7, false), "incomplete-7", true),
    ] {
        let c = Case::new(auth);
        c.ready();
        assert_eq!(c.check.is_some(), check);
        assert_eq!(c.auth(key, SignUp), None);
    }
}

#[test]
fn stack_matches_order_options_components_and_default_route() {
    assert_eq!(Root::PROVIDERS, ["NetworkProvider", "EmergencyProvider"]);
    assert_eq!(
        Root::SHEETS,
        [
            "AppNavigatorEmergencySheet",
            "AppNavigatorCoParentInviteSheet",
            "AppNavigatorNetworkStatusSheet"
        ]
    );
    assert_eq!(
        (
            Root::HEADER_SHOWN,
            AuthStack::HEADER_SHOWN,
            AuthStack::ANIMATION
        ),
        (false, false, "slide_from_right")
    );
    assert_eq!(AuthStack::new(None, None).initial, SignUp);
    let stack = AuthStack::new(
        None,
        Some(InitialParams {
            handle: Handle::default(),
            show_otp_success: true,
        }),
    );
    for descriptor in AuthStack::SCREENS {
        assert_eq!(
            stack.initial_params(descriptor.route).is_some(),
            descriptor.route == CreateAccount
        );
    }
    let params = InitialParams {
        handle: Handle::default(),
        show_otp_success: true,
    };
    assert_eq!(
        AuthStack::new(Some(SignIn), Some(params.clone())),
        AuthStack {
            initial: SignIn,
            create_account: Some(params)
        }
    );
    assert_eq!(
        AuthStack::SCREENS.map(|d| (d.route, d.component, d.animation, d.header_shown)),
        [
            (SignIn, "SignInScreen", None, None),
            (SignUp, "SignUpScreen", None, None),
            (
                OTPVerification,
                "OTPVerificationScreen",
                Some("slide_from_bottom"),
                None
            ),
            (CreateAccount, "CreateAccountScreen", None, None),
            (
                TermsAndConditions,
                "TermsAndConditionsScreen",
                None,
                Some(false)
            ),
            (PrivacyPolicy, "PrivacyPolicyScreen", None, Some(false)),
        ]
    );
}

#[test]
fn resumed_params_are_opaque_and_suppress_the_immediate_success_sheet() {
    let mut c = Case::new(Auth::default());
    let pending = resume(6);
    c.nav
        .handle(Event::Read(c.read.clone(), Ok(Some(pending.clone()))));
    assert_eq!(c.nav.root(), None);
    c.ready();
    assert_eq!(
        c.auth("pending-6", CreateAccount),
        Some(InitialParams {
            handle: pending.params,
            show_otp_success: false
        })
    );
    assert!(!c.read.is_live());
    c.nav.handle(Event::Read(c.read.clone(), Err(())));
    assert!(c.host.effects.take().is_empty());
    assert!(c.auth("pending-6", CreateAccount).is_some());
}

#[test]
fn each_update_reads_once_and_resolves_in_callback_order() {
    let mut c = Case::new(Auth::default());
    c.ready();
    let earlier = c.updated();
    let later = c.updated();
    assert_ne!(earlier, later);
    c.nav.handle(Event::Read(later, Ok(Some(resume(2)))));
    assert!(c.auth("pending-2", CreateAccount).is_some());
    c.nav.handle(Event::Read(earlier, Ok(Some(resume(1)))));
    assert!(c.auth("pending-1", CreateAccount).is_some());
    c.nav.handle(Event::Read(c.read.clone(), Ok(None)));
    assert_eq!(c.auth("auth-default", SignUp), None);
    assert!(c.host.effects.take().is_empty());
}

#[test]
fn read_error_clears_pending_and_restarts_recovery_only_on_change() {
    let mut c = Case::new(signed(3, false));
    c.ready();
    c.nav
        .handle(Event::Read(c.read.clone(), Ok(Some(resume(3)))));
    assert!(!c.check.as_ref().unwrap().is_live());
    let read = c.updated();
    c.nav.handle(Event::Read(read, Err(())));
    assert_eq!(c.auth("incomplete-3", SignUp), None);
    assert!(matches!(
        c.host.effects.take().as_slice(),
        [Warn(Warning::Read), CheckAvailability(_)]
    ));
    let read = c.updated();
    c.nav.handle(Event::Read(read, Ok(None)));
    assert!(c.host.effects.take().is_empty());
}

#[test]
fn fresh_seed_emits_once_then_listener_rereads_before_route_change() {
    let mut c = Case::new(signed(2, false));
    c.ready();
    let t = c.check.clone().unwrap();
    c.nav.handle(Event::Seeded(t.clone(), Ok(())));
    c.nav
        .handle(Event::Availability(t.clone(), Availability::Fresh));
    c.nav
        .handle(Event::Availability(t.clone(), Availability::Fresh));
    assert_eq!(c.host.effects.take(), [Seed(t.clone())]);
    assert!(t.is_live());
    c.nav.handle(Event::Seeded(t.clone(), Ok(())));
    c.nav.handle(Event::Seeded(t.clone(), Ok(())));
    assert_eq!(c.host.effects.take(), [Emit(t.clone())]);
    assert!(!t.is_live());
    assert_eq!(c.auth("incomplete-2", SignUp), None);
    let read = c.updated();
    c.nav.handle(Event::Read(read, Ok(Some(resume(2)))));
    assert!(c.auth("pending-2", CreateAccount).is_some());
}

#[test]
fn unavailable_or_failed_recovery_is_terminal_without_emission() {
    for (result, problem) in [
        (Availability::Missing, Warning::Missing),
        (Availability::Expired, Warning::Expired),
        (Availability::Failed, Warning::Seed),
        (Availability::Fresh, Warning::Seed),
    ] {
        let mut c = Case::new(signed(2, false));
        let t = c.check.clone().unwrap();
        c.nav.handle(Event::Availability(t.clone(), result));
        if result == Availability::Fresh {
            assert_eq!(c.host.effects.take(), [Seed(t.clone())]);
            c.nav.handle(Event::Seeded(t.clone(), Err(())));
        }
        c.nav
            .handle(Event::Availability(t.clone(), Availability::Fresh));
        assert_eq!(c.host.effects.take(), [Warn(problem)]);
        assert!(!t.is_live());
    }
}

#[test]
fn account_change_revokes_reads_subscription_and_seed_before_rebinding() {
    let mut c = Case::new(signed(1, false));
    c.ready();
    let t = c.check.clone().unwrap();
    c.nav
        .handle(Event::Availability(t.clone(), Availability::Fresh));
    assert_eq!(c.host.effects.take(), [Seed(t.clone())]);
    c.nav.update(signed(2, false));
    let calls = c.host.effects.take();
    let [
        Remove(old),
        Read(next),
        Subscribe(sub),
        CheckAvailability(check),
    ] = calls.as_slice()
    else {
        panic!("{calls:?}")
    };
    assert_eq!(*old, c.sub);
    assert!(!old.is_live() && !t.is_live() && !c.read.is_live());
    assert!(next.is_live() && sub.is_live() && check.is_live());
    c.nav.handle(Event::Updated(c.sub.clone()));
    c.nav
        .handle(Event::Read(c.read.clone(), Ok(Some(resume(1)))));
    c.nav.handle(Event::Seeded(t, Ok(())));
    assert!(c.host.effects.take().is_empty());
    assert_eq!(c.auth("incomplete-2", SignUp), None);
    c.nav.handle(Event::Read(next.clone(), Ok(Some(resume(2)))));
    c.nav.update(Auth {
        signed_in: false,
        ..signed(2, false)
    });
    assert_eq!(c.auth("auth-default", SignUp), None);
    assert!(matches!(
        c.host.effects.take().as_slice(),
        [Remove(_), Read(_), Subscribe(_)]
    ));
}

#[test]
fn user_reference_and_link_changes_cancel_stale_availability() {
    let mut auth = signed(1, false);
    let mut c = Case::new(auth.clone());
    c.ready();
    let old = c.check.clone().unwrap();
    c.nav.update(auth.clone());
    assert!(c.host.effects.take().is_empty());
    auth.user.as_mut().unwrap().instance = Handle::default();
    c.nav.update(auth.clone());
    let calls = c.host.effects.take();
    let [CheckAvailability(next)] = calls.as_slice() else {
        panic!()
    };
    assert!(!old.is_live());
    auth.user.as_mut().unwrap().linked = true;
    c.nav.update(auth);
    assert!(!next.is_live());
    for stale in [old, next.clone()] {
        c.nav
            .handle(Event::Availability(stale, Availability::Fresh));
    }
    assert!(c.host.effects.take().is_empty());
    assert_eq!(c.screen(), Destination::Main);
}

#[test]
fn disposal_is_terminal_for_every_outstanding_callback() {
    for seeding in [false, true] {
        let mut c = Case::new(signed(1, false));
        let t = c.check.clone().unwrap();
        if seeding {
            c.nav
                .handle(Event::Availability(t.clone(), Availability::Fresh));
            assert_eq!(c.host.effects.take(), [Seed(t.clone())]);
        }
        c.nav.dispose();
        c.nav.dispose();
        c.nav.update(signed(2, true));
        c.nav
            .handle(Event::Availability(t.clone(), Availability::Fresh));
        c.nav.handle(Event::Seeded(t.clone(), Ok(())));
        c.nav.handle(Event::Updated(c.sub.clone()));
        c.nav.handle(Event::Read(c.read.clone(), Err(())));
        c.resolve(Ok(None));
        assert!(!t.is_live() && !c.sub.is_live() && !c.read.is_live());
        assert_eq!(c.nav.root(), None);
        assert_eq!(c.host.effects.take(), [Remove(c.sub.clone())]);
    }
}
