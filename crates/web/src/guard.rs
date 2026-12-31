//! Developer portal presentation. The host supplies the current store on
//! every notification, including account changes and hydration.
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

#[cfg(target_arch = "wasm32")]
pub(crate) mod browser;

pub const SIGN_IN: &str = "/developers/signin";
pub const MCP: &str = "/developers/mcp";

#[derive(Clone, serde::Deserialize)]
pub struct Session {
    /// Change this opaque counter whenever the session is replaced.
    pub epoch: u64,
    pub status: String,
    pub role: Option<String>,
    pub roles: Option<Vec<Option<String>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Pending,
    Outside,
    SignIn,
    Rejected,
    Developer,
}

/// Shared by the server and the first client render.
pub fn decide(path: Option<&str>, session: &Session) -> Screen {
    if matches!(session.status.as_str(), "idle" | "checking") {
        return Screen::Pending;
    }
    if !path.is_some_and(|s| s.starts_with("/developers")) {
        return Screen::Outside;
    }
    if !matches!(
        session.status.as_str(),
        "authenticated" | "signin-authenticated"
    ) {
        return Screen::SignIn;
    }
    let mut roles = session.roles.iter().flatten().flatten().peekable();
    let developer = |role: &String| super::trim(role).eq_ignore_ascii_case("developer");
    let held = if roles.peek().is_some() {
        roles.any(developer)
    } else {
        session.role.as_ref().is_some_and(developer)
    };
    if held {
        Screen::Developer
    } else {
        Screen::Rejected
    }
}

/// Styling preview only. Never consumed by the route decision or mount.
pub fn local_preview(
    hydrated: bool,
    flag: Option<&str>,
    hostname: Option<&str>,
    stored: Option<&str>,
) -> bool {
    cfg!(debug_assertions)
        && hydrated
        && flag == Some("true")
        && stored == Some("true")
        && hostname.is_some_and(|h| h.eq_ignore_ascii_case("localhost") || h == "127.0.0.1")
}

pub const REJECTION: &str = r##"<div class="yc-state-wrap"><div class="yc-state-card"><span class="yc-state-icon yc-state-icon--warn" aria-hidden="true"><svg stroke="currentColor" fill="currentColor" stroke-width="0" viewBox="0 0 512 512" height="25" width="25" xmlns="http://www.w3.org/2000/svg"><path fill="none" stroke-linecap="round" stroke-linejoin="round" stroke-width="32" d="M160 368 32 256l128-112m192 224 128-112-128-112m-48-48-96 320"></path></svg></span><div class="yc-state-title">This isn&apos;t a developer account</div><p class="yc-state-text">You&apos;re signed in, but the developer portal needs an account registered as a developer. Your existing account still works everywhere else — you can create a separate developer account to build on the API.</p><div class="yc-state-actions"><button data-action="signup" type="button" aria-disabled="false" class="min-h-10 px-[18px] yc-primary-button gap-[7px] flex items-center justify-center rounded-full! transition-[background-color] duration-200 ease-out text-center  " style="background-color:var(--cta)"><span>Create a developer account</span></button><button data-action="back" type="button" aria-disabled="false" class="min-h-10 px-[18px] text-[13.5px] gap-[7px] flex items-center justify-center rounded-full! transition-all duration-200 ease-out font-semibold text-center font-satoshi border border-[var(--divider)]! text-[var(--ink-body)]! hover:text-[var(--blue-text)]! hover:border-[var(--blue)]!  "><span>Back to Yosemite Crew</span></button></div></div></div>"##;

/// Render only the contents of the dedicated MCP page slot.
pub fn ssr(session: Option<&Session>, instance: u32) -> String {
    markup(
        session.map_or(Screen::Pending, |s| decide(Some(MCP), s)),
        instance,
    )
}

pub(crate) fn markup(screen: Screen, instance: u32) -> String {
    match screen {
        Screen::Developer => crate::mcp::page(instance),
        Screen::Rejected => REJECTION.into(),
        _ => String::new(),
    }
}

pub type Cleanup = Box<dyn FnOnce()>;
pub type Notify = Rc<dyn Fn()>;
type Present = dyn Fn(Screen, Lease) -> Cleanup;
struct State {
    read: Box<dyn Fn() -> Option<Session>>,
    present: Box<Present>,
    current: Cell<Option<(Screen, u64)>>,
    generation: Cell<u64>,
    busy: Cell<bool>,
    dirty: Cell<bool>,
    closed: Cell<bool>,
    cleanup: RefCell<Option<Cleanup>>,
}

/// A callback belongs to one rendered session only.
#[derive(Clone)]
pub struct Lease {
    state: Weak<State>,
    generation: u64,
}

impl Lease {
    pub fn active(&self, screen: Screen) -> bool {
        self.state.upgrade().is_some_and(|state| {
            !state.closed.get()
                && !state.dirty.get()
                && state.generation.get() == self.generation
                && state.current.get().is_some_and(|(view, _)| view == screen)
        })
    }
    pub fn action(&self, name: &str, sign_out: impl FnOnce() -> bool, navigate: impl FnOnce(&str)) {
        if !self.active(Screen::Rejected) {
            return;
        }
        match name {
            "signup" if sign_out() => navigate("/developers/signup"),
            "back" => navigate("/"),
            _ => {}
        }
    }
}

impl State {
    fn release(&self) {
        self.current.set(None);
        let previous = self.cleanup.take();
        if let Some(remove) = previous {
            remove()
        }
    }
    fn refresh(self: &Rc<Self>) {
        if self.closed.get() {
            return;
        }
        if self.busy.replace(true) {
            self.dirty.set(true);
            return;
        }
        loop {
            self.dirty.set(false);
            let next =
                (self.read)().map_or((Screen::Pending, 0), |s| (decide(Some(MCP), &s), s.epoch));
            if self.closed.get() {
                break;
            }
            if self.dirty.get() {
                continue;
            }
            if self.current.get() != Some(next) {
                if self.current.get().is_some() {
                    self.release();
                    if self.closed.get() {
                        break;
                    }
                    if self.dirty.get() {
                        continue;
                    }
                }
                self.current.set(Some(next));
                let generation = self.generation.get() + 1;
                self.generation.set(generation);
                let remove = (self.present)(
                    next.0,
                    Lease {
                        state: Rc::downgrade(self),
                        generation,
                    },
                );
                if self.closed.get() {
                    remove();
                    break;
                }
                self.cleanup.replace(Some(remove));
            }
            if !self.dirty.get() {
                break;
            }
        }
        self.busy.set(false)
    }
}

/// Keep a portal view in step with the current account.
pub struct Binding {
    state: Rc<State>,
    unsubscribe: Option<Cleanup>,
}
impl Binding {
    pub fn attach(
        read: impl Fn() -> Option<Session> + 'static,
        subscribe: impl FnOnce(Notify) -> Option<Cleanup>,
        present: impl Fn(Screen, Lease) -> Cleanup + 'static,
    ) -> Option<Self> {
        let state = Rc::new(State {
            read: Box::new(read),
            present: Box::new(present),
            current: Cell::new(None),
            generation: Cell::new(0),
            busy: Cell::new(true),
            dirty: Cell::new(false),
            closed: Cell::new(false),
            cleanup: RefCell::new(None),
        });
        let weak = Rc::downgrade(&state);
        let unsubscribe = subscribe(Rc::new(move || {
            if let Some(state) = weak.upgrade() {
                state.refresh()
            }
        }))?;
        state.busy.set(false);
        state.refresh();
        Some(Self {
            state,
            unsubscribe: Some(unsubscribe),
        })
    }
}
impl Drop for Binding {
    fn drop(&mut self) {
        self.state.closed.set(true);
        self.state.release();
        if let Some(stop) = self.unsubscribe.take() {
            stop()
        }
    }
}
