//! One desktop controller per authenticated, private profile. Native callbacks
//! carry the key captured at binding time, never an ID supplied by a renderer.
use crate::{
    navigation::{LoadFailure, Navigation, Tabs},
    tabs::{self, Action, Effect, Layout, Orientation, Workspace},
    window::{self, WindowEvent, WindowManager, WindowState},
};
use reqwest::Url;
use serde_json::Value;
use std::{
    collections::VecDeque,
    io,
    sync::atomic::{AtomicU64, Ordering},
};

#[cfg(unix)]
mod profile;
#[cfg(unix)]
pub use profile::Profile;
pub mod controls;
pub mod displays;
pub mod idle;
pub mod landing;
pub mod menu;
#[cfg(unix)]
pub mod pages;
pub mod palette;
pub mod printing;
mod routing;
pub mod settings;
pub mod shortcuts;
#[cfg(unix)]
pub mod sync;
pub mod updates;
use routing::Batch;

#[derive(Clone, Copy)]
pub enum FileKind {
    Settings,
    Recents,
    Session,
    Hint,
    Locked,
}
impl FileKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Recents => "command-palette-recents.json",
            Self::Settings => "settings.json",
            Self::Session => "tab-session.json",
            Self::Hint => "auth-hint.json",
            Self::Locked => "idle-locked",
        }
    }
}
/// Bind to one trusted principal for the controller's entire lifetime.
/// Replace atomically and durably. None removes a file.
pub trait Storage {
    fn managed_pages(&self) -> bool {
        false
    }
    fn clear_pages(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn read(&self, kind: FileKind) -> io::Result<Option<Vec<u8>>>;
    fn replace(&self, kind: FileKind, data: Option<&[u8]>) -> io::Result<()>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key(u64);
impl Key {
    fn fresh() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    Welcome,
    Loading,
    WhatsNew,
}
#[derive(Debug, PartialEq)]
pub enum Error {
    Stale,
    Busy,
    Storage,
    Host,
    Tab(tabs::Error),
}
type Result<T = ()> = std::result::Result<T, Error>;

pub struct Launch<'a> {
    pub saved: &'a Value,
    pub displays: &'a [window::Rect],
    pub version: &'a str,
    pub last_seen: &'a str,
    pub channel: &'a str,
    pub orientation: Orientation,
}

/// Load uses view zero for the base page. A hidden window must use the
/// trusted partition, preload and platform chrome. TabBar mounts a transparent
/// native child. DestroyAll must also remove chrome, timers and listeners.
#[derive(PartialEq)]
pub enum Step {
    ClearSession,
    Hidden(WindowState),
    Maximize,
    Permissions,
    Downloads,
    OfflineServe,
    Manage,
    VisibleAt(u64),
    NavigationGuards,
    Menu,
    Local(Page),
    Watchdog(u64),
    Updates(String),
    Publish,
    Broadcast,
    Cover,
    TabBar(u64),
    SeedBar(Orientation),
    Tab(Effect),
    Show,
    Focus,
    Zoom(f64),
    Load(u64, Url),
    Bounds(WindowState),
    SignedIn(bool),
    DestroyAll,
}

/// Complete each step before acknowledging it. Install navigation, redirect,
/// popup and permission checks using the supplied policy on every child too.
/// False means unapplied or safely repeatable. Keep partial batches covered.
/// DestroyAll must be idempotent. Never log effects, addresses or file bytes.
pub trait Host {
    fn principal(&self) -> u64;
    fn locked(&self) -> bool;
    fn apply(&mut self, key: Key, policy: &Navigation, step: &Step) -> bool;
    fn snapshot(&self) -> Option<window::Snapshot>;
    /// Serve only a nonempty, verified, same-profile cached main document.
    /// A miss must leave the page untouched. Never evaluate remote code here.
    fn show_cached(&mut self, key: Key, url: &str) -> bool;
}

pub enum Event<'a> {
    Published,
    Enter,
    BarReady(u64),
    Ready,
    Timer(&'a str),
    Loaded(&'a str),
    Navigated(&'a str),
    Crash {
        reason: &'a str,
        current: &'a str,
    },
    Failed {
        url: &'a str,
        code: i32,
        main_frame: bool,
        description: &'a str,
    },
    Retry(u64, &'a Url),
    DeepLink(&'a str),
    Resize(Layout),
    Move,
    Tab(Action<'a>),
}

struct Window {
    key: Key,
    control_epoch: Key,
    menu: Option<Key>,
    page: Page,
    published: bool,
    entered: bool,
    bar: u64,
    visible: bool,
    show_at: u64,
    geometry: WindowManager,
    zoom: Option<f64>,
    tabs: Workspace,
    navigation: Tabs,
    batch: Batch,
}

pub struct Desktop<S> {
    storage: S,
    principal: u64,
    policy: Navigation,
    offline: Url,
    shortcuts: Option<shortcuts::Manager>,
    window: Option<Window>,
    dirty: Option<String>,
    signed_in: bool,
    closing: bool,
    idle: Option<idle::Lock>,
    awaiting_activity: bool,
    pending_page: Option<Key>,
    sync_worker: Option<Key>,
    revoked: bool,
}

fn read(s: &impl Storage, kind: FileKind) -> Result<Option<Vec<u8>>> {
    s.read(kind).map_err(|_| Error::Storage)
}

impl<S: Storage> Desktop<S> {
    /// The profile and local offline page are trusted shell configuration.
    pub fn new(storage: S, principal: u64, policy: Navigation, offline: Url) -> Result<Self> {
        if offline.scheme() != "file"
            || offline.host().is_some()
            || offline.query().is_some()
            || offline.fragment().is_some()
        {
            return Err(Error::Storage);
        }
        if !policy.allows(policy.start().as_str()) {
            return Err(Error::Storage);
        }
        Ok(Self {
            storage,
            principal,
            policy,
            offline,
            shortcuts: None,
            window: None,
            dirty: None,
            signed_in: false,
            closing: false,
            idle: None,
            awaiting_activity: false,
            pending_page: None,
            sync_worker: None,
            revoked: false,
        })
    }

    fn authenticate(&self, host: &dyn Host) -> Result {
        if host.principal() != self.principal {
            return Err(Error::Stale);
        }
        Ok(())
    }

    fn live(&self, key: Key, host: &dyn Host) -> Result<&Window> {
        self.authenticate(host)?;
        self.window
            .as_ref()
            .filter(|w| w.key == key)
            .ok_or(Error::Stale)
    }

    pub fn state(&self, key: Key, host: &dyn Host) -> Result<tabs::State<'_>> {
        let w = self.live(key, host)?;
        if self.closing || self.idle.is_some() || host.locked() {
            return Err(Error::Stale);
        }
        Ok(w.tabs.state())
    }

    fn replace(&self, kind: FileKind, data: Option<&[u8]>) -> Result {
        // All logout paths, including interrupted lock recovery, write this hint.
        if matches!(kind, FileKind::Hint) && data != Some(br#"{"signedIn":true}"#) {
            self.storage
                .replace(FileKind::Recents, None)
                .map_err(|_| Error::Storage)?;
        }
        self.storage.replace(kind, data).map_err(|_| Error::Storage)
    }

    fn purge(&mut self, key: Key, host: &mut dyn Host) -> Result {
        self.dirty = None;
        self.signed_in = false;
        if !host.apply(key, &self.policy, &Step::ClearSession) {
            return Err(Error::Host);
        }
        self.remove_session()?;
        self.replace(FileKind::Locked, None)?;
        self.revoked = false;
        Ok(())
    }

    /// The host calls Published after update initialization settles and the
    /// new window, manager and view host have been assigned. Until then only
    /// visibility, window events and the watchdog may run.
    pub fn open(&mut self, launch: Launch<'_>, now: u64, host: &mut dyn Host) -> Result<Key> {
        self.authenticate(host)?;
        if self.closing {
            let key = self.window.as_ref().unwrap().key;
            self.close(key, now, host)?;
        }
        if self.window.is_some() || self.idle.as_ref().is_some_and(idle::Lock::quitting) {
            return Err(Error::Busy);
        }
        let key = Key::fresh();
        if self.idle.is_none() && (self.revoked || read(&self.storage, FileKind::Locked)?.is_some())
        {
            self.purge(key, host)?
        }
        self.signed_in = read(&self.storage, FileKind::Hint)?
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .is_some_and(|v| v["signedIn"] == true);
        if !self.signed_in {
            self.replace(FileKind::Recents, None)?;
            self.storage.clear_pages().map_err(|_| Error::Storage)?;
        }
        self.revoked = false;
        let page = if !self.signed_in {
            Page::Welcome
        } else if !launch.last_seen.is_empty() && launch.last_seen != launch.version {
            Page::WhatsNew
        } else {
            Page::Loading
        };
        let state = window::clamp_to_visible_displays(
            window::normalize_window_state(launch.saved, window::DEFAULT_BOUNDS),
            launch.displays,
        );
        let layout = Layout {
            width: state.width as u32,
            height: state.height as u32,
            orientation: launch.orientation,
        };
        let mut navigation = Tabs::new(self.policy.clone(), self.offline.clone());
        let show_at = now.saturating_add(3000);
        let watchdog = navigation.start_window(now).expect("fresh window");
        let mut steps = VecDeque::from([Step::Hidden(state)]);
        if self.idle.is_some() || host.locked() {
            steps.push_back(Step::Cover)
        }
        if state.is_maximized {
            steps.push_back(Step::Maximize)
        }
        steps.extend([
            Step::Permissions,
            Step::Downloads,
            Step::OfflineServe,
            Step::Manage,
            Step::VisibleAt(show_at),
            Step::NavigationGuards,
            Step::Menu,
            Step::Local(page),
            Step::Watchdog(watchdog),
            Step::Updates(launch.channel.into()),
        ]);
        self.window = Some(Window {
            key,
            control_epoch: key,
            menu: None,
            page,
            published: false,
            entered: false,
            bar: 0,
            visible: false,
            show_at,
            geometry: WindowManager::default(),
            zoom: state.zoom_level,
            tabs: Workspace::new(self.policy.clone(), layout),
            navigation,
            batch: Batch::new(steps),
        });
        if let Err(e) = self.drain(key, host) {
            self.close(key, now, host)?;
            return Err(e);
        }
        Ok(key)
    }

    pub fn unsaved(&self) -> bool {
        self.dirty.is_some()
    }
    pub fn save(&mut self) -> Result {
        if let Some(data) = &self.dirty {
            self.replace(FileKind::Session, Some(data.as_bytes()))?;
            self.dirty = None;
        }
        Ok(())
    }

    /// Close supersedes incomplete native work. Keep the latest logical
    /// snapshot even when a native view or an earlier save failed.
    pub fn close(&mut self, key: Key, now: u64, host: &mut dyn Host) -> Result {
        self.live(key, host)?;
        let w = self.window.as_mut().unwrap();
        if !self.closing {
            self.sync_worker = None;
            self.closing = true;
            self.shortcuts = None;
            w.navigation.signed_out();
            w.tabs.clear_previews();
            if w.bar != 0 && self.idle.as_ref().is_none_or(|lock| lock.biometric) {
                self.dirty = Some(w.tabs.persist());
            }
            w.batch.steps.clear();
            w.geometry(WindowEvent::Close, now, host);
            w.batch.steps.push_back(Step::DestroyAll);
        }
        self.drain(key, host)?;
        if let Some(lock) = &mut self.idle {
            lock.detached(key);
        }
        self.window = None;
        self.closing = false;
        Ok(())
    }

    /// Write the recovery marker before clearing cookies or session data.
    pub fn sign_out(&mut self, key: Key, now: u64, host: &mut dyn Host) -> Result {
        self.live(key, host)?;
        if self.idle.is_some() {
            return Err(Error::Busy);
        }
        self.sync_worker = None;
        self.shortcuts = None;
        self.revoked = true;
        self.pending_page = None;
        self.replace(FileKind::Locked, Some(b""))?;
        self.close(key, now, host)?;
        self.purge(key, host)
    }

    pub fn flush(&mut self, key: Key, host: &mut dyn Host) -> Result {
        if self.idle.is_some() {
            return Err(Error::Busy);
        }
        self.drain(key, host)
    }

    fn drain(&mut self, key: Key, host: &mut dyn Host) -> Result {
        self.live(key, host)?;
        while let Some(step) = self.window.as_ref().unwrap().batch.steps.front() {
            self.authenticate(host)?;
            match step {
                Step::Tab(Effect::Save(data)) => self.dirty = Some(data.clone()),
                Step::SignedIn(value) => {
                    self.shortcuts = None;
                    if !value {
                        self.sync_worker = None;
                        self.storage.clear_pages().map_err(|_| Error::Storage)?;
                    }
                    let bytes = if *value {
                        br#"{"signedIn":true}"#.as_slice()
                    } else {
                        br#"{"signedIn":false}"#
                    };
                    self.replace(FileKind::Hint, Some(bytes))?;
                    self.signed_in = *value;
                    let applied = host.apply(key, &self.policy, step);
                    self.window.as_mut().unwrap().control_epoch = Key::fresh();
                    if !applied {
                        return Err(Error::Host);
                    }
                }
                _ => {
                    if host.locked()
                        && !self.closing
                        && matches!(step, Step::Load(..) | Step::Tab(_) | Step::TabBar(_))
                    {
                        return Err(Error::Busy);
                    }
                    if !host.apply(key, &self.policy, step) {
                        return Err(Error::Host);
                    }
                }
            }
            self.window.as_mut().unwrap().batch.steps.pop_front();
        }
        // Persistence failures are nonfatal and explicitly retryable.
        let _ = self.save();
        Ok(())
    }
}
