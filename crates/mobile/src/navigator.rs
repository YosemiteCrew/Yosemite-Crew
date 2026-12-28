//! Root presentation and pending-screen coordination on the UI thread.
//! The host supplies selectors and anonymous, mount-local aliases. It retains
//! all underlying data and owns verification, expiry and lifecycle changes.
//! A destination describes UI only. It never authorizes an operation.

use crate::onboarding::{Listener, Snapshot, Storage, Store};
use std::cell::Cell;
use std::fmt;
use std::rc::Rc;

/// A synthetic label. Keep it stable for one subject and never reuse it
/// for another subject during this mount.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Alias(pub u32);

/// Opaque reference to a host-owned object. Equality follows reference
/// identity, including when a selector supplies a new object for the same key.
#[derive(Clone, Debug, Default)]
pub struct Handle(Rc<()>);

impl PartialEq for Handle {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Handle {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct User {
    pub key: Alias,
    pub linked: bool,
    pub instance: Handle,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Auth {
    pub loading: bool,
    pub signed_in: bool,
    pub user: Option<User>,
}

impl Auth {
    fn linked(&self) -> bool {
        self.user.as_ref().is_some_and(|user| user.linked)
    }

    fn key(&self) -> Option<Alias> {
        self.user.as_ref().map(|user| user.key)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Resume {
    pub key: Alias,
    pub params: Handle,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthKey {
    Default,
    Incomplete(Option<Alias>),
    Pending(Alias),
}

impl fmt::Display for AuthKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Default => f.write_str("auth-default"),
            Self::Incomplete(None) => f.write_str("incomplete-unknown"),
            Self::Incomplete(Some(key)) => write!(f, "incomplete-{}", key.0),
            Self::Pending(key) => write!(f, "pending-{}", key.0),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthRoute {
    SignIn,
    SignUp,
    OTPVerification,
    CreateAccount,
    TermsAndConditions,
    PrivacyPolicy,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Descriptor {
    pub route: AuthRoute,
    pub component: &'static str,
    pub animation: Option<&'static str>,
    pub header_shown: Option<bool>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InitialParams {
    pub handle: Handle,
    pub show_otp_success: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuthStack {
    pub initial: AuthRoute,
    /// Attached exclusively to the CreateAccount descriptor.
    pub create_account: Option<InitialParams>,
}

impl AuthStack {
    pub fn new(initial: Option<AuthRoute>, create_account: Option<InitialParams>) -> Self {
        Self {
            initial: initial.unwrap_or(AuthRoute::SignUp),
            create_account,
        }
    }

    pub fn initial_params(&self, route: AuthRoute) -> Option<&InitialParams> {
        if route == AuthRoute::CreateAccount {
            self.create_account.as_ref()
        } else {
            None
        }
    }

    pub const HEADER_SHOWN: bool = false;
    pub const ANIMATION: &str = "slide_from_right";
    pub const SCREENS: [Descriptor; 6] = [
        Descriptor {
            route: AuthRoute::SignIn,
            component: "SignInScreen",
            animation: None,
            header_shown: None,
        },
        Descriptor {
            route: AuthRoute::SignUp,
            component: "SignUpScreen",
            animation: None,
            header_shown: None,
        },
        Descriptor {
            route: AuthRoute::OTPVerification,
            component: "OTPVerificationScreen",
            animation: Some("slide_from_bottom"),
            header_shown: None,
        },
        Descriptor {
            route: AuthRoute::CreateAccount,
            component: "CreateAccountScreen",
            animation: None,
            header_shown: None,
        },
        Descriptor {
            route: AuthRoute::TermsAndConditions,
            component: "TermsAndConditionsScreen",
            animation: None,
            header_shown: Some(false),
        },
        Descriptor {
            route: AuthRoute::PrivacyPolicy,
            component: "PrivacyPolicyScreen",
            animation: None,
            header_shown: Some(false),
        },
    ];
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Destination {
    /// Mount the existing onboarding Screen from the same Store.
    Onboarding,
    /// The host's TabNavigator.
    Main,
    Auth {
        key: AuthKey,
        stack: AuthStack,
    },
}

/// Providers wrap the navigator from outside in. Sheets are persistent
/// siblings following the navigator inside the innermost provider.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Root {
    pub screen: Destination,
}

impl Root {
    pub const PROVIDERS: [&str; 2] = ["NetworkProvider", "EmergencyProvider"];
    pub const HEADER_SHOWN: bool = false;
    pub const SHEETS: [&str; 3] = [
        "AppNavigatorEmergencySheet",
        "AppNavigatorCoParentInviteSheet",
        "AppNavigatorNetworkStatusSheet",
    ];
}

/// A callback reference. Check is_live immediately before committing host
/// work. The host must also verify the account and lifetime at commit time.
#[derive(Clone, Debug)]
pub struct Ticket(Rc<Cell<bool>>);

impl PartialEq for Ticket {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Ticket {}

impl Ticket {
    fn new() -> Self {
        Self(Rc::new(Cell::new(true)))
    }

    pub fn is_live(&self) -> bool {
        self.0.get()
    }

    fn cancel(&self) {
        self.0.set(false);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Availability {
    Fresh,
    Missing,
    Expired,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Warning {
    Read,
    Missing,
    Expired,
    Seed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Effect {
    ShowLoader,
    HideLoader,
    Read(Ticket),
    Subscribe(Ticket),
    Remove(Ticket),
    CheckAvailability(Ticket),
    Seed(Ticket),
    /// Emit synchronously for this seed. Deliver the resulting notification
    /// via Updated using the subscriber's ticket, as for any external update.
    Emit(Ticket),
    Warn(Warning),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event {
    Updated(Ticket),
    /// Err includes host decoding failures. None includes empty storage.
    Read(Ticket, Result<Option<Resume>, ()>),
    Availability(Ticket, Availability),
    Seeded(Ticket, Result<(), ()>),
}

enum Recovery {
    Checking(Ticket),
    Seeding(Ticket),
}

struct Selectors {
    snapshot: Cell<Snapshot>,
    auth_loading: Cell<bool>,
    overlay: Cell<Option<bool>>,
    send: Rc<dyn Fn(Effect)>,
}

impl Selectors {
    fn loading(&self) -> bool {
        self.snapshot.get().loading || self.auth_loading.get()
    }

    fn sync_loader(&self) {
        let loading = self.loading();
        if self.overlay.replace(Some(loading)) != Some(loading) {
            (self.send)(if loading {
                Effect::ShowLoader
            } else {
                Effect::HideLoader
            });
        }
    }

    fn listener(self: &Rc<Self>) -> Listener {
        let selectors = Rc::clone(self);
        Rc::new(move |snapshot| {
            // Publish both selectors together so a loader transition cannot
            // expose an intermediate Auth route on a first launch.
            selectors.snapshot.set(snapshot);
            if selectors.overlay.get().is_some() {
                selectors.sync_loader();
            }
        })
    }
}

/// Deliver effects in order, queuing replies until the current call returns.
/// Re-read root after selector changes, store replies and host events. Dispose
/// on host invalidation, even if a subsequent mount uses the same aliases.
pub struct Navigator<S: Storage + 'static> {
    store: Rc<Store<S>>,
    selectors: Rc<Selectors>,
    listeners: [Listener; 2],
    auth: Auth,
    pending: Option<Resume>,
    subscription: Option<Ticket>,
    reads: Vec<Ticket>,
    recovery: Option<Recovery>,
}

impl<S: Storage + 'static> Navigator<S> {
    pub fn mount(store: Rc<Store<S>>, auth: Auth, send: impl Fn(Effect) + 'static) -> Self {
        let selectors = Rc::new(Selectors {
            snapshot: Cell::new(store.snapshot()),
            auth_loading: Cell::new(auth.loading),
            overlay: Cell::new(None),
            send: Rc::new(send),
        });
        let listeners = [selectors.listener(), selectors.listener()];
        for listener in &listeners {
            store.subscribe(Rc::clone(listener));
        }
        let mut nav = Self {
            store,
            selectors,
            listeners,
            auth,
            pending: None,
            subscription: None,
            reads: Vec::new(),
            recovery: None,
        };
        nav.listen();
        nav.recover();
        nav.selectors.sync_loader();
        nav
    }

    pub fn root(&self) -> Option<Root> {
        self.subscription.as_ref()?;
        if self.selectors.loading() {
            return None;
        }
        let screen = if self.selectors.snapshot.get().show_onboarding {
            Destination::Onboarding
        } else if self.auth.signed_in && self.auth.linked() {
            Destination::Main
        } else {
            let (key, stack) = if let Some(resume) = &self.pending {
                let params = InitialParams {
                    handle: resume.params.clone(),
                    show_otp_success: false,
                };
                (
                    AuthKey::Pending(resume.key),
                    AuthStack::new(Some(AuthRoute::CreateAccount), Some(params)),
                )
            } else {
                let key = if self.auth.signed_in {
                    AuthKey::Incomplete(self.auth.key())
                } else {
                    AuthKey::Default
                };
                (key, AuthStack::new(None, None))
            };
            Destination::Auth { key, stack }
        };
        Some(Root { screen })
    }

    /// Keep a pending screen across changes to the same user's link. A sign
    /// transition or different subject starts a fresh host subscription.
    pub fn update(&mut self, auth: Auth) {
        if self.subscription.is_none() {
            return;
        }
        let changed = self.auth.signed_in != auth.signed_in || self.auth.key() != auth.key();
        let restart = changed || self.auth.user != auth.user;
        self.selectors.auth_loading.set(auth.loading);
        self.auth = auth;
        if changed {
            self.unlisten();
            self.listen();
        }
        if restart {
            self.recover();
        }
        self.selectors.sync_loader();
    }

    fn read(&mut self) {
        let ticket = Ticket::new();
        self.reads.push(ticket.clone());
        (self.selectors.send)(Effect::Read(ticket));
    }

    fn listen(&mut self) {
        self.read();
        let ticket = Ticket::new();
        self.subscription = Some(ticket.clone());
        (self.selectors.send)(Effect::Subscribe(ticket));
    }

    fn cancel_recovery(&mut self) {
        if let Some(Recovery::Checking(t) | Recovery::Seeding(t)) = self.recovery.take() {
            t.cancel();
        }
    }

    fn recover(&mut self) {
        self.cancel_recovery();
        if self.pending.is_none()
            && self.auth.signed_in
            && !self.auth.linked()
            && self.auth.user.is_some()
        {
            let ticket = Ticket::new();
            self.recovery = Some(Recovery::Checking(ticket.clone()));
            (self.selectors.send)(Effect::CheckAvailability(ticket));
        }
    }

    pub fn handle(&mut self, event: Event) {
        use Effect::*;
        let send = Rc::clone(&self.selectors.send);
        match event {
            Event::Updated(t) if self.subscription.as_ref() == Some(&t) => self.read(),
            Event::Read(t, result) => {
                // In one subscription each update has its own read. Preserve
                // completion order even when callbacks arrive out of order.
                let Some(i) = self.reads.iter().position(|r| r == &t) else {
                    return;
                };
                self.reads.swap_remove(i).cancel();
                let next = result.unwrap_or_else(|()| {
                    send(Warn(Warning::Read));
                    None
                });
                if next.is_some() || self.pending.is_some() {
                    self.pending = next;
                    self.recover();
                }
            }
            Event::Availability(t, result) if matches!(&self.recovery, Some(Recovery::Checking(r)) if r == &t) => {
                if result == Availability::Fresh {
                    self.recovery = Some(Recovery::Seeding(t.clone()));
                    send(Seed(t));
                } else {
                    self.cancel_recovery();
                    send(Warn(match result {
                        Availability::Missing => Warning::Missing,
                        Availability::Expired => Warning::Expired,
                        _ => Warning::Seed,
                    }));
                }
            }
            Event::Seeded(t, result) if matches!(&self.recovery, Some(Recovery::Seeding(r)) if r == &t) =>
            {
                if result.is_ok() {
                    send(Emit(t));
                } else {
                    send(Warn(Warning::Seed));
                }
                self.cancel_recovery();
            }
            _ => {}
        }
    }

    fn unlisten(&mut self) {
        self.cancel_recovery();
        self.pending = None;
        for read in self.reads.drain(..) {
            read.cancel();
        }
        if let Some(t) = self.subscription.take() {
            t.cancel();
            (self.selectors.send)(Effect::Remove(t));
        }
    }

    pub fn dispose(&mut self) {
        if self.subscription.is_some() {
            for listener in &self.listeners {
                self.store.unsubscribe(listener);
            }
            self.unlisten();
        }
    }
}

impl<S: Storage + 'static> Drop for Navigator<S> {
    fn drop(&mut self) {
        self.dispose();
    }
}
