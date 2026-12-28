//! First-launch gate and onboarding presentation. Keep one store on the UI
//! thread. Mount a screen when the gate opens and drop it on unmount.
//! Hosts own storage, translations, native views and the existing media.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

pub const ONBOARDING_COMPLETED_KEY: &str = "@onboarding_completed";

/// Return each result once on the UI thread. Only a missing key yields Ok(None).
pub type Reply<T, E> = Box<dyn FnOnce(Result<T, E>)>;

pub trait Storage {
    type Error;

    fn get_item(&self, key: &'static str, reply: Reply<Option<String>, Self::Error>);
    fn set_item(&self, key: &'static str, value: &'static str, reply: Reply<(), Self::Error>);
    fn report_write_error(&self, error: Self::Error);
}

/// The two external-store selectors used by the navigator.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub loading: bool,
    pub show_onboarding: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Phase {
    Cold,
    Reading,
    Showing,
    Complete,
}

pub type Listener = Rc<dyn Fn(Snapshot)>;

pub struct Store<S> {
    storage: S,
    phase: Cell<Phase>,
    next_id: Cell<u64>,
    listeners: RefCell<BTreeMap<u64, Listener>>,
}

impl<S: Storage + 'static> Store<S> {
    pub fn new(storage: S) -> Rc<Self> {
        Rc::new(Self {
            storage,
            phase: Cell::new(Phase::Cold),
            next_id: Cell::new(0),
            listeners: RefCell::default(),
        })
    }

    pub fn snapshot(&self) -> Snapshot {
        let phase = self.phase.get();
        Snapshot {
            loading: matches!(phase, Phase::Cold | Phase::Reading),
            show_onboarding: phase == Phase::Showing,
        }
    }

    /// The same callback has one entry, as in a JavaScript Set. Subscribing
    /// after the read does not replay a notification. Read snapshot() instead.
    pub fn subscribe(self: &Rc<Self>, listener: Listener) {
        let mut listeners = self.listeners.borrow_mut();
        if !listeners.values().any(|entry| Rc::ptr_eq(entry, &listener)) {
            let id = self.next_id.get();
            self.next_id.set(id + 1);
            listeners.insert(id, listener);
        }
        drop(listeners);

        if self.phase.get() != Phase::Cold {
            return;
        }
        self.phase.set(Phase::Reading);
        let store = Rc::downgrade(self);
        self.storage.get_item(
            ONBOARDING_COMPLETED_KEY,
            Box::new(move |result| {
                if let Some(store) = store.upgrade() {
                    store.publish(match result {
                        Ok(Some(_)) => Phase::Complete,
                        Ok(None) | Err(_) => Phase::Showing,
                    });
                }
            }),
        );
    }

    pub fn unsubscribe(&self, listener: &Listener) {
        self.listeners
            .borrow_mut()
            .retain(|_, entry| !Rc::ptr_eq(entry, listener));
    }

    fn publish(&self, phase: Phase) {
        self.phase.set(phase);
        // Advance through the live set in insertion order. Callbacks may
        // remove themselves, remove a later entry or add a new listener.
        let mut cursor = 0;
        loop {
            let next = self
                .listeners
                .borrow()
                .range(cursor..)
                .next()
                .map(|(&id, listener)| (id, Rc::clone(listener)));
            let Some((id, listener)) = next else { break };
            cursor = id + 1;
            listener(self.snapshot());
        }
    }

    fn complete(self: &Rc<Self>) {
        // Each visible press starts its own write. The first reply closes the
        // screen, but every outstanding reply still notifies current listeners.
        let store = Rc::downgrade(self);
        self.storage.set_item(
            ONBOARDING_COMPLETED_KEY,
            "true",
            Box::new(move |result| {
                if let Some(store) = store.upgrade() {
                    if let Err(error) = result {
                        store.storage.report_write_error(error);
                    }
                    store.publish(Phase::Complete);
                }
            }),
        );
    }

    /// Call once per native screen mount, not on every render.
    pub fn mount(self: &Rc<Self>, platform: &impl Accessibility) -> Option<Screen<S>> {
        if !self.snapshot().show_onboarding {
            return None;
        }
        let reduced = Rc::new(Cell::new(false));
        let initial = Rc::downgrade(&reduced);
        platform.is_reduce_motion_enabled(Box::new(move |result| {
            if let (Some(state), Ok(value)) = (initial.upgrade(), result) {
                state.set(value);
            }
        }));
        let changes = Rc::downgrade(&reduced);
        let remove = platform.on_reduce_motion_changed(Box::new(move |value| {
            if let Some(state) = changes.upgrade() {
                state.set(value);
            }
        }));
        Some(Screen {
            store: Rc::clone(self),
            visible: Slide::First,
            reduced,
            remove,
        })
    }
}

/// Schedule a native redraw after delivering a preference callback.
pub trait Accessibility {
    type Error;

    fn is_reduce_motion_enabled(&self, reply: Reply<bool, Self::Error>);
    fn on_reduce_motion_changed(&self, listener: Box<dyn Fn(bool)>) -> Option<Box<dyn FnOnce()>>;
}

pub struct Screen<S> {
    store: Rc<Store<S>>,
    visible: Slide,
    reduced: Rc<Cell<bool>>,
    remove: Option<Box<dyn FnOnce()>>,
}

impl<S> Drop for Screen<S> {
    fn drop(&mut self) {
        if let Some(remove) = self.remove.take() {
            remove();
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Slide {
    First,
    Second,
    Third,
}

impl Slide {
    pub const ALL: [Self; 3] = [Self::First, Self::Second, Self::Third];

    pub fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Back,
    Continue,
    Finish,
    SignIn,
    Skip,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Scroll {
    pub index: usize,
    pub animated: bool,
}

impl<S: Storage + 'static> Screen<S> {
    pub fn visible(&self) -> Slide {
        self.visible
    }

    /// Pass tokens in native list order, retaining null indices.
    pub fn viewable_items_changed(&mut self, items: &[Option<Slide>]) {
        if let Some(Some(first)) = items.first() {
            self.visible = *first;
        }
    }

    /// Dispatch from the rendered item's index, even during a swipe. Apply
    /// the returned scroll if the host has a list ref. Only viewability
    /// changes selection. Presses stop when the first completion write settles.
    #[must_use]
    pub fn press(&self, item: Slide, action: Action) -> Option<Scroll> {
        use Action::*;
        use Slide::*;
        if !self.store.snapshot().show_onboarding {
            return None;
        }
        let index = item.index();
        let target = match (item, action) {
            (First | Second, Continue) => index + 1,
            (Second | Third, Back) => index - 1,
            (Third, Finish) | (_, SignIn) | (First | Second, Skip) => {
                self.store.complete();
                return None;
            }
            _ => return None,
        };
        Some(Scroll {
            index: target,
            animated: true,
        })
    }

    pub fn present(&self, item: Slide, width: f64, height: f64) -> Page {
        let first = item == Slide::First;
        let last = item == Slide::Third;
        let active = item == self.visible;
        let copy = &SLIDES[item.index()];
        let (action, cta) = if last {
            (Action::Finish, "onboarding.getStarted")
        } else {
            (Action::Continue, "onboarding.continue")
        };
        Page {
            id: copy.id,
            layout: Layout {
                width,
                height,
                offset: width * item.index() as f64,
                media_height: height * 0.6,
                content_top_percent: 52,
            },
            video: Video {
                source: copy.video,
                paused: !active || self.reduced.get(),
                repeat: true,
                muted: true,
                play_in_background: false,
                disable_focus: true,
                ignore_silent_switch: "obey",
                resize_mode: "cover",
            },
            leading: if first {
                Leading::Logo
            } else {
                Leading::Back(Button::new(Action::Back, None, "onboarding.back", 0))
            },
            trailing: if last {
                Trailing::Spacer
            } else {
                Trailing::Skip(Button::new(
                    Action::Skip,
                    Some("onboarding.skip"),
                    "onboarding.skipOnboarding",
                    0,
                ))
            },
            top: ContentTop {
                avatars: if first {
                    &["cat", "dog", "equine"]
                } else {
                    &[]
                },
                lead: copy.lead,
                accent: copy.accent,
                accent_delay_ms: copy.delay_ms,
                accent_active: active,
                subtitle: copy.subtitle,
            },
            bottom: ContentBottom {
                dots: Slide::ALL.map(|slide| slide == self.visible),
                primary: Button::new(action, Some(cta), cta, 0),
                account_prompt: "onboarding.alreadyHaveAccount",
                sign_in: Button::new(
                    Action::SignIn,
                    Some("onboarding.signIn"),
                    "onboarding.signIn",
                    10,
                ),
            },
        }
    }
}

/// Keys reference the host's existing translation and media tables.
struct SlideMeta {
    id: &'static str,
    video: &'static str,
    lead: &'static str,
    accent: &'static str,
    subtitle: &'static str,
    delay_ms: u16,
}

const SLIDES: [SlideMeta; 3] = [
    SlideMeta {
        id: "1",
        video: "onboarding.slide1.video",
        lead: "onboarding.slide1_lead",
        accent: "onboarding.slide1_accent",
        subtitle: "onboarding.slide1_subtitle",
        delay_ms: 1000,
    },
    SlideMeta {
        id: "2",
        video: "onboarding.slide2.video",
        lead: "onboarding.slide2_lead",
        accent: "onboarding.slide2_accent",
        subtitle: "onboarding.slide2_subtitle",
        delay_ms: 600,
    },
    SlideMeta {
        id: "3",
        video: "onboarding.slide3.video",
        lead: "onboarding.slide3_lead",
        accent: "onboarding.slide3_accent",
        subtitle: "onboarding.slide3_subtitle",
        delay_ms: 600,
    },
];

pub struct Pager {
    pub horizontal: bool,
    pub paging_enabled: bool,
    pub visible_percent_threshold: u8,
    pub scroll_event_throttle_ms: u8,
    pub horizontal_indicator: bool,
    pub bounces: bool,
}

pub const PAGER: Pager = Pager {
    horizontal: true,
    paging_enabled: true,
    visible_percent_threshold: 60,
    scroll_event_throttle_ms: 16,
    horizontal_indicator: false,
    bounces: false,
};

pub struct Layout {
    /// Also the horizontal item's length.
    pub width: f64,
    pub height: f64,
    pub offset: f64,
    pub media_height: f64,
    pub content_top_percent: u8,
}

pub struct Video {
    pub source: &'static str,
    pub paused: bool,
    pub repeat: bool,
    pub muted: bool,
    pub play_in_background: bool,
    pub disable_focus: bool,
    pub ignore_silent_switch: &'static str,
    pub resize_mode: &'static str,
}

pub struct Button {
    pub action: Action,
    pub role: &'static str,
    /// None selects the existing back chevron.
    pub text: Option<&'static str>,
    pub accessibility_label: &'static str,
    /// Uniform on all four sides.
    pub hit_slop: u8,
}

impl Button {
    fn new(action: Action, text: Option<&'static str>, label: &'static str, hit_slop: u8) -> Self {
        Self {
            action,
            role: "button",
            text,
            accessibility_label: label,
            hit_slop,
        }
    }
}

pub enum Leading {
    Logo,
    Back(Button),
}

pub enum Trailing {
    Skip(Button),
    /// Invisible, non-interactive placeholder, with no background or border.
    Spacer,
}

pub struct ContentTop {
    pub avatars: &'static [&'static str],
    pub lead: &'static str,
    pub accent: &'static str,
    pub accent_delay_ms: u16,
    pub accent_active: bool,
    pub subtitle: &'static str,
}

pub struct ContentBottom {
    /// In slide order. The selected dot is independent of the page rendered.
    pub dots: [bool; 3],
    pub primary: Button,
    pub account_prompt: &'static str,
    pub sign_in: Button,
}

/// Both content blocks share one vertical scroll view below the top safe area.
pub struct Page {
    pub id: &'static str,
    pub layout: Layout,
    pub video: Video,
    pub leading: Leading,
    pub trailing: Trailing,
    pub top: ContentTop,
    pub bottom: ContentBottom,
}

impl Page {
    pub const TOP_BAR_EDGE: &str = "top";
    pub const LOGO_SIZE: u8 = 44;
    pub const BACK_AND_SPACER_SIZE: u8 = 40;
    pub const CONTENT_SCROLL_ID: &str = "onboarding-content-scroll";
    pub const CONTENT_FLEX_GROW: u8 = 1;
    pub const CONTENT_JUSTIFY: &str = "space-between";
    pub const CONTENT_BOUNCES: bool = false;
    pub const VERTICAL_INDICATOR: bool = false;
    pub const COPY_MAX_WIDTH: u16 = 288;
    pub const DOTS_ID: &str = "onboarding-dots";
    pub const SPACER_ID: &str = "onboarding-topbar-spacer";
}
