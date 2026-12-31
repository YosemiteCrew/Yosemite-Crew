//! Native inactivity callbacks, serialized on the owning Desktop worker.
//! Never deserialize capabilities or outcomes from IPC. The host resolves the
//! exact live local lock frame to its Screen, and retains Tickets privately.
use super::*;
use std::collections::BTreeMap;
mod recovery;
pub use recovery::Quit;

pub const POLL_MS: u64 = 30_000;
pub const QUIT_MS: u64 = 3_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen(Key);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket(Key);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Platform {
    Mac { available: bool },
    Other,
}

/// A fresh read of validated settings, managed environment and OS idle time.
pub struct Sample<'a> {
    pub minutes: f64,
    pub managed: Option<&'a str>,
    pub biometric: bool,
    pub idle_seconds: u64,
}

fn number(raw: &str) -> Option<f64> {
    let s = raw.trim_matches(yc_shared::ecma_whitespace);
    for (prefix, radix) in [("0x", 16), ("0b", 2), ("0o", 8)] {
        if s.get(..2).is_some_and(|p| p.eq_ignore_ascii_case(prefix)) {
            let digits = &s[2..];
            return (!digits.is_empty())
                .then_some(digits)?
                .chars()
                .try_fold(0., |n, c| {
                    Some(n * radix as f64 + c.to_digit(radix)? as f64)
                });
        }
    }
    s.parse().ok()
}
impl Sample<'_> {
    pub fn limit(&self) -> u64 {
        let user = if self.minutes.is_finite() {
            self.minutes.round().clamp(0., 1440.) as u64
        } else {
            0
        };
        match self
            .managed
            .and_then(number)
            .filter(|m| m.is_finite() && *m > 0.)
        {
            Some(m) => {
                let cap = m.ceil().min(1440.) as u64;
                if user == 0 { cap } else { cap.min(user) }
            }
            None => user,
        }
    }
}

/// Non-reusable auxiliary window identity from the host registry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Auxiliary {
    pub id: u64,
    pub visible: bool,
    pub minimized: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verification {
    Verified,
    Denied,
    Cancelled,
    Error,
}

#[derive(Debug, PartialEq)]
pub enum Operation {
    Seal,
    Hide(u64),
    DockHide(Option<u64>),
    CloseTools,
    Mount(Screen),
    RaiseAndFocus(Screen),
    Uncover,
    Unmount(Screen),
    Prompt(Ticket),
    CancelPrompt(Ticket),
    Failed(Screen),
    CloseOthers,
    Clear(Ticket),
    AwaitPaint(Ticket),
    Release {
        restore: Vec<(u64, bool)>,
        main_minimized: bool,
        replacement: Option<Key>,
    },
}

/// Seal is a synchronous fail-closed barrier. Freeze native input, shortcuts,
/// gestures, devtools and bring-forward operations for all present and future
/// contents except the live lock page. Conceal all panes and chrome even on
/// failure. Only Release may atomically remove protection. On false no content
/// can have been exposed. DestroyAll invalidates outstanding native callbacks.
/// DockHide restores at zero opacity, hides on native restore and resets
/// opacity. Release restores survivors inactive, re-minimizes as recorded,
/// and focuses the workspace unless returning the main window to the Dock.
pub trait Native: Host {
    fn platform(&self) -> Platform;
    fn sample(&self) -> Sample<'_>;
    fn others(&self) -> Vec<Auxiliary>;
    fn main_minimized(&self) -> bool;
    fn perform(&mut self, key: Key, op: Operation) -> bool;
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Blocked,
    Waiting,
    Prompt(Ticket),
    Clearing(Ticket),
    Painting(Ticket),
    Quit(Ticket, u64),
    Pass,
}
pub(super) struct Lock {
    phase: Phase,
    screen: Option<Screen>,
    crashes: u8,
    held: BTreeMap<u64, bool>,
    dock: bool,
    pub(super) biometric: bool,
    detached: Option<Key>,
    direct: bool,
    pub(super) link: Option<String>,
}
impl Lock {
    pub(super) fn quitting(&self) -> bool {
        matches!(self.phase, Phase::Quit(..))
    }
    pub(super) fn detached(&mut self, key: Key) {
        self.detached = Some(key);
        self.screen = None;
        self.dock = false;
        if !self.quitting() {
            self.phase = Phase::Blocked;
        }
    }
}

fn send(host: &mut dyn Native, key: Key, op: Operation) -> Result {
    host.perform(key, op).then_some(()).ok_or(Error::Host)
}

impl<S: Storage> Desktop<S> {
    pub fn idle_locked(&self) -> bool {
        self.idle.is_some()
    }

    fn guard(&self, key: Key, host: &dyn Native) -> Result<&Lock> {
        self.live(key, host)?;
        self.idle
            .as_ref()
            .filter(|l| !self.closing && l.detached.is_none())
            .ok_or(Error::Stale)
    }

    /// Register once with the host's 30 second system idle timer. Activity
    /// never authenticates, even if the managed cap disappears while locked.
    pub fn poll_idle(&mut self, key: Key, host: &mut dyn Native) -> Result {
        let window = self.live(key, host)?;
        if self.closing || !window.published || self.idle.is_some() {
            return Ok(());
        }
        let sample = host.sample();
        let minutes = sample.limit();
        if minutes == 0 {
            return Ok(());
        }
        // Direct sign-out stays latched until the first active poll. This
        // never affects the overlay or authorizes a credential transition.
        if self.awaiting_activity {
            self.awaiting_activity = sample.idle_seconds != 0;
            return Ok(());
        }
        if sample.idle_seconds < 60 * minutes {
            return Ok(());
        }
        let biometric = sample.biometric && host.platform() == Platform::Mac { available: true };
        self.sync_worker = None;
        self.pending_page = None;
        self.idle = Some(Lock {
            phase: Phase::Blocked,
            screen: None,
            crashes: 0,
            held: BTreeMap::new(),
            dock: false,
            biometric,
            detached: None,
            direct: !biometric,
            link: None,
        });
        self.window.as_mut().unwrap().tabs.clear_previews();
        let sealed = send(host, key, Operation::Seal);
        if let Err(error) = self.replace(FileKind::Locked, Some(b"")) {
            self.idle.as_mut().unwrap().biometric = false;
            // Do not trust the old sign-in hint on restart if the marker
            // could not be committed. Keep the native barrier in place.
            let _ = self.remove_session();
            return Err(error);
        }
        sealed?;
        if !biometric {
            send(host, key, Operation::CloseOthers)?;
            return self.begin_clear(key, host);
        }
        for other in host.others() {
            if other.visible || other.minimized {
                self.hold(key, other, host)?
            }
        }
        send(host, key, Operation::CloseTools)?;
        if matches!(host.platform(), Platform::Mac { .. }) && host.main_minimized() {
            self.idle.as_mut().unwrap().dock = true;
            send(host, key, Operation::DockHide(None))?;
        }
        let screen = self.mount(key, host)?;
        self.request(key, screen, "biometric", host)
    }

    /// Call on new, shown, focused or restored secondary windows before
    /// bringing them forward. The native registry skips destroyed windows.
    pub fn hold(&mut self, key: Key, other: Auxiliary, host: &mut dyn Native) -> Result {
        self.guard(key, host)?;
        self.idle
            .as_mut()
            .unwrap()
            .held
            .entry(other.id)
            .or_insert(other.minimized);
        let op = if matches!(host.platform(), Platform::Mac { .. }) && other.minimized {
            Operation::DockHide(Some(other.id))
        } else {
            Operation::Hide(other.id)
        };
        send(host, key, op)
    }

    fn mount(&mut self, key: Key, host: &mut dyn Native) -> Result<Screen> {
        let screen = Screen(Key::fresh());
        send(host, key, Operation::Mount(screen))?;
        send(host, key, Operation::RaiseAndFocus(screen))?;
        let lock = self.idle.as_mut().unwrap();
        lock.screen = Some(screen);
        lock.phase = Phase::Waiting;
        Ok(screen)
    }

    /// RaiseAndFocus resizes to current content bounds, re-hides siblings,
    /// attaches last and focuses the lock renderer. Activation may uncover
    /// only the protected main window, never another held window.
    pub fn layout_lock(&mut self, key: Key, activate: bool, host: &mut dyn Native) -> Result {
        let lock = self.guard(key, host)?;
        let screen = lock.screen.ok_or(Error::Stale)?;
        if activate && lock.dock {
            send(host, key, Operation::Uncover)?;
            self.idle.as_mut().unwrap().dock = false;
        }
        send(host, key, Operation::RaiseAndFocus(screen))
    }

    /// Deliver native resize here while sealed. Reapply the workspace layout
    /// underneath the barrier and always finish by raising the lock.
    pub fn resize_lock(
        &mut self,
        key: Key,
        layout: Layout,
        now: u64,
        host: &mut dyn Native,
    ) -> Result {
        let lock = self.guard(key, host)?;
        if !matches!(lock.phase, Phase::Waiting | Phase::Prompt(_)) {
            return self.layout_lock(key, false, host);
        }
        let w = self.window.as_mut().unwrap();
        w.geometry(WindowEvent::Resize, now, host);
        w.tabs
            .dispatch(Action::Resize(layout), 0, &mut w.batch)
            .map_err(Error::Tab)?;
        let result = self.drain(key, host);
        self.layout_lock(key, false, host)?;
        result
    }

    pub fn renderer_lost(&mut self, key: Key, screen: Screen, host: &mut dyn Native) -> Result {
        let lock = self.guard(key, host)?;
        if lock.screen != Some(screen) {
            return Err(Error::Stale);
        }
        let phase = lock.phase;
        let lock = self.idle.as_mut().unwrap();
        lock.screen = None;
        if !matches!(phase, Phase::Waiting | Phase::Prompt(_)) {
            return Ok(());
        }
        lock.phase = Phase::Blocked;
        if let Phase::Prompt(ticket) = phase {
            send(host, key, Operation::CancelPrompt(ticket))?
        }
        send(host, key, Operation::Unmount(screen))?;
        let lock = self.idle.as_mut().unwrap();
        if lock.crashes < 3 {
            lock.crashes += 1;
            self.mount(key, host)?;
        }
        Ok(())
    }

    /// Only the page's confirmed password choice or biometric retry belongs
    /// here. Native prompts use the fixed reason "Unlock Yosemite Crew PIMS".
    pub fn request(
        &mut self,
        key: Key,
        screen: Screen,
        mode: &str,
        host: &mut dyn Native,
    ) -> Result {
        let lock = self.guard(key, host)?;
        if lock.screen != Some(screen) {
            return Err(Error::Stale);
        }
        if lock.phase != Phase::Waiting {
            return Err(Error::Busy);
        }
        match mode {
            "password" => self.begin_clear(key, host),
            "biometric" => {
                let ticket = Ticket(Key::fresh());
                if host.platform() != (Platform::Mac { available: true })
                    || !host.perform(key, Operation::Prompt(ticket))
                {
                    return send(host, key, Operation::Failed(screen));
                }
                self.idle.as_mut().unwrap().phase = Phase::Prompt(ticket);
                Ok(())
            }
            _ => Err(Error::Stale),
        }
    }

    pub fn verified(
        &mut self,
        key: Key,
        ticket: Ticket,
        outcome: Verification,
        host: &mut dyn Native,
    ) -> Result {
        let lock = self.guard(key, host)?;
        if lock.phase != Phase::Prompt(ticket) {
            return Err(Error::Stale);
        }
        let screen = lock.screen.unwrap();
        self.idle.as_mut().unwrap().phase = Phase::Waiting;
        if outcome != Verification::Verified || host.locked() {
            return send(host, key, Operation::Failed(screen));
        }
        self.release(key, false, host)
    }
}
