//! Trusted desktop callbacks only. No renderer-controlled accelerator or destination.
use super::*;
use crate::tabs::surfaces::Lifetime;
use palette::Surface;

pub struct Definition {
    pub accelerator: &'static str,
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub link: Option<&'static str>,
}
pub const SHORTCUTS: &[Definition] = &[
    Definition {
        accelerator: "CommandOrControl+K",
        id: "open-palette",
        label: "Command Palette",
        description: "Open command palette",
        link: None,
    },
    Definition {
        accelerator: "CommandOrControl+Alt+N",
        id: "new-patient",
        label: "New patient",
        description: "Create a new patient record",
        link: Some("yosemitecrew://patients/new"),
    },
    Definition {
        accelerator: "CommandOrControl+Alt+A",
        id: "appointments",
        label: "Appointments",
        description: "Go to appointments",
        link: Some("yosemitecrew://appointments"),
    },
    Definition {
        accelerator: "CommandOrControl+Alt+S",
        id: "search",
        label: "Search patients",
        description: "Search for patients",
        link: Some("yosemitecrew://patients/find"),
    },
    Definition {
        accelerator: "CommandOrControl+Alt+E",
        id: "check-in",
        label: "Check in patient",
        description: "Walk-in check-in",
        link: Some("yosemitecrew://appointments/check-in"),
    },
    Definition {
        accelerator: "CommandOrControl+Alt+M",
        id: "inbox",
        label: "Inbox",
        description: "Open inbox",
        link: Some("yosemitecrew://chat"),
    },
    Definition {
        accelerator: "CommandOrControl+Alt+B",
        id: "billing",
        label: "Billing",
        description: "Go to billing",
        link: Some("yosemitecrew://finance"),
    },
    Definition {
        accelerator: "CommandOrControl+Alt+T",
        id: "new-appointment",
        label: "New appointment",
        description: "Book a new appointment",
        link: Some("yosemitecrew://appointments/new"),
    },
];
pub const WINDOW_SHORTCUTS: &[&str] = &[
    "CommandOrControl+1",
    "CommandOrControl+2",
    "CommandOrControl+3",
    "CommandOrControl+4",
    "CommandOrControl+5",
    "CommandOrControl+6",
    "CommandOrControl+7",
    "CommandOrControl+8",
    "CommandOrControl+9",
];

/// Only successful acquisitions supply cleanup. The owner thread drops
/// registrations before detaching its listeners, even on failed shutdown.
pub struct Lease(Option<Box<dyn FnOnce() + Send + Sync>>);
impl Lease {
    pub fn new(release: impl FnOnce() + Send + Sync + 'static) -> Self {
        Self(Some(Box::new(release)))
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.0.take().unwrap()();
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Session {
    key: Key,
    epoch: Key,
    instance: Key,
    owner: Lifetime,
    mac: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Hotkey {
    session: Session,
    index: usize,
    registration: Key,
}
pub struct Blur {
    session: Session,
    round: Key,
}
pub struct Delivery {
    hotkey: Hotkey,
    focus: u64,
    surface: Surface,
    round: Key,
}
pub struct Input<'a> {
    pub kind: &'a str,
    pub key: &'a str,
    pub control: bool,
    pub meta: bool,
    pub alt: bool,
    pub shift: bool,
}
/// Serialize on the window thread. Bind focus, blur and before-input on
/// all app contents to the supplied session. Only count live, same-profile
/// windows. Advance the focus token for every focus or document change.
/// Drop old listeners on stop. Restart after lock or identity rotation.
/// Register must convert each individual refusal or exception to None.
pub trait Adapter: controls::Native {
    fn is_mac(&self) -> bool;
    fn listen(&mut self, session: Session) -> Option<Lease>;
    fn acquire(&mut self, accelerator: &'static str, callback: Hotkey) -> Option<Lease>;
    fn focused(&self, key: Key) -> Option<u64>;
    /// Resolve exactly this tab view in the original window and partition.
    fn has_tab(&self, key: Key, view: u64) -> bool;
    fn defer(&mut self, blur: Blur);
    /// Synchronously consume only the input belonging to this focus token.
    fn prevent_default(&mut self, focus: u64);
}
pub(super) struct Manager {
    session: Session,
    round: Key,
    keys: Vec<(Hotkey, Lease)>,
    _listeners: Lease,
}
impl<S: Storage> Desktop<S> {
    fn manager(&self, s: Session, h: &dyn Adapter) -> Result<&Manager> {
        let w = self.live(s.key, h)?;
        self.shortcuts
            .as_ref()
            .filter(|m| m.session == s && w.control_epoch == s.epoch)
            .ok_or(Error::Stale)
    }
    fn target(&self, s: Session, h: &dyn Adapter) -> Result<Surface> {
        self.manager(s, h)?;
        let t = self.palette_target(s.key, h)?;
        if t.owner != s.owner {
            return Err(Error::Stale);
        }
        Ok(t)
    }
    /// Start after publication and authentication. Repeated start for the same
    /// live owner does not install a second listener or duplicate acquisitions.
    pub fn start_shortcuts(&mut self, key: Key, h: &mut dyn Adapter) -> Result<Session> {
        let t = self.palette_target(key, h)?;
        let w = self.window.as_mut().unwrap();
        if let Some(m) = &self.shortcuts
            && m.session.owner == t.owner
        {
            return Ok(m.session);
        }
        self.shortcuts = None;
        let s = Session {
            key,
            epoch: w.control_epoch,
            owner: t.owner,
            mac: h.is_mac(),
            instance: Key::fresh(),
        };
        let listeners = h.listen(s).ok_or(Error::Host)?;
        self.shortcuts = Some(Manager {
            session: s,
            round: Key::fresh(),
            keys: vec![],
            _listeners: listeners,
        });
        if let Err(e) = self.shortcut_focus(s, h) {
            self.shortcuts = None;
            return Err(e);
        }
        Ok(s)
    }
    pub fn stop_shortcuts(&mut self, s: Session, h: &dyn Adapter) -> Result {
        self.manager(s, h)?;
        self.shortcuts = None;
        Ok(())
    }
    pub fn get_registered(&self, s: Session, h: &dyn Adapter) -> Result<Vec<&'static str>> {
        Ok(self
            .manager(s, h)?
            .keys
            .iter()
            .map(|(hot, _)| SHORTCUTS[hot.index].id)
            .collect())
    }
    pub fn shortcut_focus(&mut self, s: Session, h: &mut dyn Adapter) -> Result {
        self.target(s, h)?;
        if !self.manager(s, h)?.keys.is_empty() || h.focused(s.key).is_none() {
            return Ok(());
        }
        let mut keys = vec![];
        for (index, d) in SHORTCUTS.iter().enumerate() {
            let hot = Hotkey {
                session: s,
                index,
                registration: Key::fresh(),
            };
            if let Some(lease) = h.acquire(d.accelerator, hot) {
                keys.push((hot, lease))
            }
            self.target(s, h)?;
            if h.focused(s.key).is_none() {
                return Err(Error::Stale);
            }
        }
        self.shortcuts.as_mut().unwrap().keys = keys;
        Ok(())
    }
    pub fn shortcut_blur(&mut self, s: Session, h: &mut dyn Adapter) -> Result {
        self.manager(s, h)?;
        let round = Key::fresh();
        self.shortcuts.as_mut().unwrap().round = round;
        h.defer(Blur { session: s, round });
        Ok(())
    }
    pub fn settle_blur(&mut self, b: Blur, h: &dyn Adapter) -> Result {
        let m = self.manager(b.session, h)?;
        if b.round == m.round && h.focused(b.session.key).is_none() {
            self.shortcuts.as_mut().unwrap().keys.clear();
        }
        Ok(())
    }
    /// Capture immediately at native callback entry, before any async handoff.
    pub fn bind_shortcut(&self, hotkey: Hotkey, h: &dyn Adapter) -> Result<Delivery> {
        let s = hotkey.session;
        let m = self.manager(s, h)?;
        if !m.keys.iter().any(|(key, _)| *key == hotkey) {
            return Err(Error::Stale);
        }
        let focus = h.focused(s.key).ok_or(Error::Stale)?;
        Ok(Delivery {
            hotkey,
            focus,
            round: m.round,
            surface: self.target(s, h)?,
        })
    }
    fn current_delivery(&self, d: &Delivery, h: &dyn Adapter) -> Result {
        let now = self.bind_shortcut(d.hotkey, h)?;
        if now.focus != d.focus || now.round != d.round || now.surface != d.surface {
            return Err(Error::Stale);
        }
        Ok(())
    }
    /// Do not enqueue a stale load for retry on another document.
    pub fn deliver_shortcut(&mut self, d: Delivery, h: &mut dyn Adapter) -> Result {
        self.current_delivery(&d, h)?;
        let Some(link) = SHORTCUTS[d.hotkey.index].link else {
            return self.open_palette(d.surface, h);
        };
        let url = self
            .policy
            .deep_link(link)
            .ok_or(Error::Tab(tabs::Error::Forbidden))?;
        self.pending_page = None;
        let k = d.surface.key;
        if !h.apply(k, &self.policy, &Step::Load(d.surface.view, url)) {
            return Err(Error::Host);
        }
        self.current_delivery(&d, h)?;
        if !h.apply(k, &self.policy, &Step::Focus) {
            return Err(Error::Host);
        }
        Ok(())
    }
    /// Called synchronously on the originating contents, including lock pages.
    /// Recognized keys are consumed even when there is no corresponding tab.
    pub fn window_input(
        &mut self,
        s: Session,
        input: Input<'_>,
        now: u64,
        h: &mut dyn Adapter,
    ) -> Result {
        self.manager(s, h)?;
        let modifier = if s.mac { input.meta } else { input.control };
        if input.kind != "keyDown" || !modifier || input.alt || input.shift {
            return Ok(());
        }
        let Some(index) = WINDOW_SHORTCUTS
            .iter()
            .position(|a| a.rsplit('+').next() == Some(input.key))
        else {
            return Ok(());
        };
        let focus = h.focused(s.key).ok_or(Error::Stale)?;
        let w = self.live(s.key, h)?;
        let view = w.active().map_or(0, |t| t.view);
        let (before, _) = h.palette(s.key, view).ok_or(Error::Stale)?;
        if before.key != s.key || before.view != view || before.owner != s.owner {
            return Err(Error::Stale);
        }
        h.prevent_default(focus);
        if h.focused(s.key) != Some(focus) || self.target(s, h)? != before {
            return Err(Error::Stale);
        }
        let Some(tab) = self.state(s.key, h)?.tabs.get(index) else {
            return Ok(());
        };
        if !h.has_tab(s.key, tab.view)
            || h.focused(s.key) != Some(focus)
            || self.target(s, h)? != before
        {
            return Err(Error::Stale);
        }
        let id = tab.id.clone();
        self.handle(s.key, Event::Tab(Action::Select(&id)), now, h)
    }
}
