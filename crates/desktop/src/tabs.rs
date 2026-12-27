//! Tab state and ordered view operations for one desktop window.
pub mod commands;
mod layout;
pub mod surfaces;
use crate::navigation::{Navigation, Reason};
pub use layout::{Layout, Orientation, Rect};
use reqwest::Url;
use serde::Serialize;
use serde_json::Value;
use std::collections::VecDeque;

#[derive(Clone, Debug, Serialize)]
pub struct Tab {
    pub id: String,
    pub title: String,
    pub url: String,
    pub favicon: String,
    pub loading: bool,
    pub pinned: bool,
    #[serde(serialize_with = "write_zoom")]
    pub zoom: f64,
    pub error: Option<String>,
    pub offline: bool,
    pub audible: bool,
    pub muted: bool,
    pub created: i64,
    #[serde(skip)]
    view: u64,
    #[serde(skip)]
    status: u16,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State<'a> {
    pub ok: bool,
    pub tabs: &'a [Tab],
    pub active_id: Option<&'a str>,
    pub closed_stack: &'a VecDeque<Tab>,
    pub orientation: Orientation,
    pub split_id: Option<&'a str>,
}

/// Create loads the approved URL and binds callbacks to the window and view token.
/// Check subsequent navigation and redirects with Workspace::allows before loading.
/// LoadError reports a failed address for diagnostics only. Destroy drops previews.
/// Attach raises an existing view. RaiseChromeAndLock raises the lock last.
/// Reset removes all content, previews and tab chrome, preserving the lock.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Create {
        id: String,
        view: u64,
        url: String,
    },
    Attach(String),
    Detach(String),
    Destroy(String),
    Bounds(String, Rect),
    Chrome(Layout),
    SetOrientation(Orientation),
    RaiseChromeAndLock,
    Zoom(String, f64),
    Mute(String, bool),
    TrackNavigation(String),
    Finished(String, u16),
    LoadError {
        id: String,
        url: String,
        code: i32,
        description: String,
    },
    Save(String),
    Reset,
    Welcome,
}

/// Return an error only for an unapplied or safely repeatable operation.
/// Keep the surface covered until the whole batch succeeds.
pub trait Host {
    fn apply(&mut self, effect: &Effect) -> Result<(), String>;
}

pub enum Action<'a> {
    Open {
        url: Option<&'a str>,
        title: &'a str,
        pinned: bool,
    },
    Select(&'a str),
    Split(Option<&'a str>),
    ToggleSplit,
    Resize(Layout),
    Pin(&'a str, bool),
    Move(&'a str, i64),
    Duplicate(&'a str),
    Close(&'a str),
    Reopen,
    Restore(&'a str),
    SignOut,
    Zoom(&'a str, f64),
    ToggleMute(&'a str),
    Event(u64, Event<'a>),
}

pub enum Event<'a> {
    Title(&'a str),
    Favicon(&'a str),
    Audible(bool),
    Started,
    Stopped,
    Navigated {
        url: &'a str,
        status: u16,
    },
    InPage {
        url: &'a str,
        main_frame: bool,
    },
    Finished,
    Failed {
        url: &'a str,
        code: i32,
        description: &'a str,
        main_frame: bool,
    },
}

#[derive(Debug, PartialEq)]
pub enum Error {
    UnknownTab,
    PinnedBoundary,
    Forbidden,
    InvalidZoom,
    NothingClosed,
    StaleView,
    AlreadyStarted,
    Pending,
    Host(String),
}

pub struct Workspace {
    policy: Navigation,
    layout: Layout,
    tabs: Vec<Tab>,
    active: Option<String>,
    split: Option<String>,
    closed: VecDeque<Tab>,
    next_id: u64,
    next_view: u64,
    session: u64,
    pending: VecDeque<Effect>,
    previews: surfaces::Previews,
}

impl Workspace {
    pub fn new(policy: Navigation, layout: Layout) -> Self {
        Self {
            policy,
            layout,
            tabs: vec![],
            active: None,
            split: None,
            closed: VecDeque::new(),
            next_id: 1,
            next_view: 1,
            session: 1,
            pending: VecDeque::new(),
            previews: surfaces::Previews::default(),
        }
    }

    pub fn state(&self) -> State<'_> {
        State {
            ok: true,
            tabs: &self.tabs,
            active_id: self.active.as_deref(),
            closed_stack: &self.closed,
            orientation: self.layout.orientation,
            split_id: self.split.as_deref(),
        }
    }

    pub fn persist(&self) -> String {
        #[derive(Serialize)]
        struct Saved<'a> {
            title: &'a str,
            url: &'a str,
            favicon: &'a str,
            pinned: bool,
            #[serde(serialize_with = "write_zoom")]
            zoom: f64,
        }
        #[derive(Serialize)]
        struct Session<'a> {
            tabs: Vec<Saved<'a>>,
            #[serde(rename = "activeId")]
            active_id: Option<&'a str>,
        }
        let tabs = self
            .tabs
            .iter()
            .map(|t| Saved {
                title: &t.title,
                url: &t.url,
                favicon: &t.favicon,
                pinned: t.pinned,
                zoom: t.zoom,
            })
            .collect();
        serde_json::to_string(&Session {
            tabs,
            active_id: self.active.as_deref(),
        })
        .expect("finite tab settings")
    }

    /// Check every proposed top-level navigation and redirect before loading.
    pub fn allows(&self, raw: &str) -> bool {
        let Ok(url) = Url::parse(raw) else {
            return false;
        };
        let decision = self.policy.decide(raw);
        url.username().is_empty()
            && url.password().is_none()
            && decision.reason == Reason::Allowed
            && decision.url.as_ref() == Some(&url)
    }

    fn index(&self, id: &str) -> Result<usize, Error> {
        self.tabs
            .iter()
            .position(|t| t.id == id)
            .ok_or(Error::UnknownTab)
    }

    fn fresh_id(&mut self, now: i64) -> String {
        loop {
            let id = format!("tab_{}_{now}", self.next_id);
            self.next_id += 1;
            if self.index(&id).is_err() {
                return id;
            }
        }
    }

    fn insert(&mut self, mut tab: Tab, at: usize, now: i64) {
        tab.view = self.next_view;
        self.next_view += 1;
        tab.created = now;
        tab.loading = true;
        tab.error = None;
        tab.offline = false;
        tab.status = 0;
        self.pending.push_back(Effect::Create {
            id: tab.id.clone(),
            view: tab.view,
            url: tab.url.clone(),
        });
        if tab.muted {
            self.pending.push_back(Effect::Mute(tab.id.clone(), true));
        }
        self.tabs.insert(at, tab);
    }

    fn pinned_end(&self) -> usize {
        self.tabs
            .iter()
            .rposition(|t| t.pinned)
            .map_or(0, |i| i + 1)
    }

    fn open(
        &mut self,
        url: String,
        title: &str,
        pinned: bool,
        now: i64,
        bar: bool,
    ) -> Result<(), Error> {
        if !self.allows(&url) {
            return Err(Error::Forbidden);
        }
        let id = self.fresh_id(now);
        let at = if pinned {
            self.pinned_end()
        } else {
            self.tabs.len()
        };
        let tab = Tab::new(id.clone(), url, title, pinned);
        self.insert(tab, at, now);
        self.select(id, bar);
        Ok(())
    }

    fn restore(&mut self, json: &str, now: i64) -> Result<(), Error> {
        if self.next_view != 1 {
            return Err(Error::AlreadyStarted);
        }
        let data = serde_json::from_str::<Value>(json).unwrap_or_default();
        for row in data["tabs"].as_array().into_iter().flatten() {
            let Some(url) = row["url"].as_str().filter(|s| self.allows(s)) else {
                continue;
            };
            let id = row["id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("tab_restored_{}", self.tabs.len()));
            if self.index(&id).is_ok() {
                continue;
            }
            let mut tab = Tab::new(
                id,
                url.into(),
                row["title"].as_str().unwrap_or_default(),
                row["pinned"].as_bool().unwrap_or(false),
            );
            tab.favicon = row["favicon"].as_str().unwrap_or_default().into();
            tab.zoom = row["zoom"].as_f64().unwrap_or(1.0).clamp(0.1, 5.0);
            self.insert(tab, self.tabs.len(), now);
        }
        if self.tabs.is_empty() {
            return self.open(self.policy.start().to_string(), "", false, now, false);
        }
        let active = data["activeId"]
            .as_str()
            .and_then(|id| self.index(id).ok())
            .unwrap_or(0);
        self.select(self.tabs[active].id.clone(), false);
        Ok(())
    }

    fn select(&mut self, id: String, bar: bool) {
        if let Some(old) = self.active.replace(id.clone())
            && old != id
        {
            self.previews.cancel();
            self.pending.push_back(Effect::Detach(old));
        }
        if !bar && self.split.as_ref() == Some(&id) {
            self.split = None;
        }
        self.pending.push_back(Effect::Attach(id.clone()));
        // The tab strip sets initial full bounds before the shared layout pass.
        if bar {
            self.pending
                .push_back(Effect::Bounds(id, self.layout.panes(false).0));
        }
        self.arrange();
    }

    fn arrange(&mut self) {
        self.layout_panes(None);
    }

    fn layout_panes(&mut self, stale: Option<String>) {
        let Some(id) = self.active.clone() else {
            return;
        };
        self.pending.push_back(Effect::Chrome(self.layout));
        if let Some(old) = stale {
            self.pending.push_back(Effect::Detach(old));
        }
        let (left, right) = self
            .layout
            .panes(self.split.is_some() && self.split != self.active);
        self.pending.push_back(Effect::Bounds(id.clone(), left));
        if let (Some(other), Some(bounds)) = (self.split.clone(), right) {
            self.pending
                .push_back(Effect::Bounds(other.clone(), bounds));
            self.pending.push_back(Effect::Attach(id));
            self.pending.push_back(Effect::Attach(other));
        }
        self.pending.push_back(Effect::RaiseChromeAndLock);
    }

    fn split(&mut self, target: Option<&str>, bar: bool) -> Result<(), Error> {
        if let Some(id) = target {
            self.index(id)?;
        }
        let next = target.filter(|id| bar || Some(*id) != self.active.as_deref());
        let stale = self
            .split
            .take()
            .filter(|old| Some(old.as_str()) != next && Some(old) != self.active.as_ref());
        self.split = next.map(str::to_owned);
        if bar {
            self.layout_panes(stale);
        } else {
            if let Some(old) = stale {
                self.pending.push_back(Effect::Detach(old));
            }
            self.arrange();
        }
        Ok(())
    }

    fn retire(&mut self, i: usize) {
        let tab = self.tabs.remove(i);
        self.previews.forget(tab.view);
        if !tab.pinned {
            self.closed.push_front(tab);
            self.closed.truncate(20);
        }
    }

    fn close(&mut self, id: &str, bar: bool) -> Result<(), Error> {
        self.retire(self.index(id)?);
        let primary = self.active.as_deref() == Some(id);
        let secondary = self.split.as_deref() == Some(id);
        if primary || (secondary && !bar) {
            self.pending.push_back(Effect::Detach(id.into()));
        }
        if secondary {
            if bar && !primary {
                self.split(None, true)?;
            } else {
                self.split = None;
            }
        }
        self.pending.push_back(Effect::Destroy(id.into()));
        if primary {
            self.active = None;
        }
        // IPC reattaches the manager's selection even for a background close.
        // The keyboard command promotes the secondary pane instead.
        if bar {
            if let Some(next) = self
                .active
                .clone()
                .or_else(|| self.tabs.last().map(|t| t.id.clone()))
            {
                self.select(next, true);
            }
        } else if primary {
            if let Some(next) = self
                .split
                .take()
                .or_else(|| self.tabs.last().map(|t| t.id.clone()))
            {
                self.select(next, false);
            }
        } else if secondary {
            self.arrange();
        }
        Ok(())
    }

    fn event(&mut self, view: u64, event: Event<'_>) -> Result<bool, Error> {
        let i = self
            .tabs
            .iter()
            .position(|t| t.view == view)
            .ok_or(Error::StaleView)?;
        let tab = &mut self.tabs[i];
        match event {
            Event::Title(s) => tab.title = s.into(),
            Event::Favicon(s) => tab.favicon = s.into(),
            Event::Audible(on) => tab.audible = on,
            Event::Started => {
                self.previews.forget(view);
                tab.loading = true;
                tab.offline = false;
                tab.error = None;
                tab.status = 0;
            }
            Event::Stopped => {
                tab.loading = false;
                self.pending
                    .push_back(Effect::Zoom(tab.id.clone(), tab.zoom));
            }
            Event::Finished => {
                self.pending
                    .push_back(Effect::Finished(tab.id.clone(), tab.status));
                return Ok(false);
            }
            Event::InPage {
                main_frame: false, ..
            }
            | Event::Failed {
                main_frame: false, ..
            }
            | Event::Failed { code: -3, .. } => return Ok(false),
            Event::InPage { url, .. } | Event::Navigated { url, .. } => {
                self.previews.forget(view);
                if !self.allows(url) {
                    return Err(Error::Forbidden);
                }
                let tab = &mut self.tabs[i];
                if let Event::Navigated { status, .. } = event {
                    tab.status = status;
                }
                tab.url = url.into();
                self.pending.push_back(Effect::TrackNavigation(url.into()));
            }
            Event::Failed {
                code,
                url,
                description,
                ..
            } => {
                self.previews.forget(view);
                tab.loading = false;
                tab.offline = matches!(
                    code,
                    -21 | -100
                        | -101
                        | -102
                        | -104
                        | -105
                        | -106
                        | -109
                        | -118
                        | -130
                        | -137
                        | -138
                );
                tab.error = (!tab.offline).then(|| description.into());
                if self.active.as_ref() == Some(&tab.id) {
                    self.pending.push_back(Effect::LoadError {
                        id: tab.id.clone(),
                        url: url.into(),
                        code,
                        description: description.into(),
                    });
                }
            }
        }
        Ok(true)
    }

    /// The action has taken effect on Host failure. Retry only the undelivered
    /// suffix with flush. Sign-out supersedes even a partially delivered action.
    pub fn flush(&mut self, host: &mut dyn Host) -> Result<(), Error> {
        while let Some(effect) = self.pending.front() {
            host.apply(effect).map_err(Error::Host)?;
            self.pending.pop_front();
        }
        Ok(())
    }

    /// Supply wall time in milliseconds. Use a fresh workspace for each window.
    pub fn dispatch(
        &mut self,
        action: Action<'_>,
        now: i64,
        host: &mut dyn Host,
    ) -> Result<(), Error> {
        self.apply_action(action, now, host, false)
    }

    fn apply_action(
        &mut self,
        action: Action<'_>,
        now: i64,
        host: &mut dyn Host,
        bar: bool,
    ) -> Result<(), Error> {
        if !self.pending.is_empty() && !matches!(action, Action::SignOut) {
            return Err(Error::Pending);
        }
        let mut save = true;
        match action {
            Action::Open { url, title, pinned } => {
                let current = self
                    .tabs
                    .iter()
                    .find(|t| Some(&t.id) == self.active.as_ref());
                let url = url
                    .or_else(|| current.map(|t| t.url.as_str()))
                    .unwrap_or(self.policy.start().as_str());
                self.open(url.into(), title, pinned, now, bar)?;
            }
            Action::Restore(json) => self.restore(json, now)?,
            Action::Select(id) => {
                self.index(id)?;
                self.select(id.into(), bar);
                save = false;
            }
            Action::Split(target) => {
                self.split(target, bar)?;
                save = false;
            }
            Action::ToggleSplit => {
                let next = if self.split.is_none() && self.tabs.len() > 1 {
                    let i = self.index(self.active.as_deref().expect("active tab"))?;
                    Some(self.tabs[(i + 1) % self.tabs.len()].id.clone())
                } else {
                    None
                };
                self.split(next.as_deref(), false)?;
                save = false;
            }
            Action::Resize(layout) => {
                if bar {
                    self.pending
                        .push_back(Effect::SetOrientation(layout.orientation));
                }
                self.layout = layout;
                self.arrange();
                save = false;
            }
            Action::Pin(id, pinned) => {
                let i = self.index(id)?;
                if self.tabs[i].pinned != pinned {
                    let mut tab = self.tabs.remove(i);
                    tab.pinned = pinned;
                    let dest = if pinned {
                        self.pinned_end()
                    } else {
                        self.tabs
                            .iter()
                            .position(|t| !t.pinned)
                            .unwrap_or(self.tabs.len())
                    };
                    self.tabs.insert(dest, tab);
                }
            }
            Action::Move(id, to) => {
                let i = self.index(id)?;
                let dest = to.clamp(0, self.tabs.len() as i64 - 1) as usize;
                if self.tabs[i].pinned != self.tabs[dest].pinned {
                    return Err(Error::PinnedBoundary);
                }
                let tab = self.tabs.remove(i);
                self.tabs.insert(dest, tab);
            }
            Action::Duplicate(id) => {
                let tab = &self.tabs[self.index(id)?];
                self.open(tab.url.clone(), &tab.title.clone(), false, now, bar)?;
            }
            Action::Close(id) => self.close(id, bar)?,
            Action::Reopen => {
                let mut tab = self.closed.pop_front().ok_or(Error::NothingClosed)?;
                tab.id = self.fresh_id(now);
                let id = tab.id.clone();
                self.insert(tab, self.tabs.len(), now);
                self.select(id, bar);
            }
            Action::SignOut => {
                self.pending.clear();
                self.previews = surfaces::Previews::default();
                self.tabs.clear();
                self.closed.clear();
                self.active = None;
                self.split = None;
                self.next_view += 1;
                self.session += 1;
            }
            Action::Zoom(id, factor) => {
                if !factor.is_finite() {
                    return Err(Error::InvalidZoom);
                }
                let i = self.index(id)?;
                let factor = factor.clamp(0.1, 5.0);
                self.tabs[i].zoom = factor;
                self.pending.push_back(Effect::Zoom(id.into(), factor));
            }
            Action::ToggleMute(id) => {
                let i = self.index(id)?;
                let tab = &mut self.tabs[i];
                tab.muted = !tab.muted;
                self.pending.push_back(Effect::Mute(id.into(), tab.muted));
            }
            Action::Event(view, event) => save = self.event(view, event)?,
        }
        if save {
            if self.tabs.is_empty() {
                self.pending.push_back(Effect::Reset);
            }
            self.pending.push_back(Effect::Save(self.persist()));
            if self.tabs.is_empty() {
                self.pending.push_back(Effect::Welcome);
            }
        }
        self.flush(host)
    }
}

impl Tab {
    fn new(id: String, url: String, title: &str, pinned: bool) -> Self {
        Self {
            id,
            title: if title.is_empty() {
                "Loading..."
            } else {
                title
            }
            .into(),
            url,
            pinned,
            favicon: String::new(),
            loading: true,
            zoom: 1.0,
            error: None,
            offline: false,
            audible: false,
            muted: false,
            created: 0,
            view: 0,
            status: 0,
        }
    }
}

fn write_zoom<S: serde::Serializer>(factor: &f64, writer: S) -> Result<S::Ok, S::Error> {
    if factor.fract() == 0.0 {
        writer.serialize_i64(*factor as i64)
    } else {
        writer.serialize_f64(*factor)
    }
}
