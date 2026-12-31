//! Auxiliary windows. Only the trusted shell owns requests and native IDs.
use super::*;
use crate::tabs::surfaces::Lifetime;
use palette::Surface;
use serde::Serialize;

#[derive(Clone, Copy, Serialize)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
impl Area {
    fn valid(self) -> bool {
        [
            self.x,
            self.y,
            self.width,
            self.height,
            self.x + self.width,
            self.y + self.height,
        ]
        .into_iter()
        .all(|v| v.abs() <= i32::MAX as f64)
            && self.width > 0.
            && self.height > 0.
    }
}
pub fn pin_bounds(area: Area, size: Option<(f64, f64)>) -> Option<Area> {
    let (w, h) = size.unwrap_or((440., 720.));
    if !area.valid() || !w.is_finite() || !h.is_finite() || w <= 0. || h <= 0. {
        return None;
    }
    let width = w.min(area.width);
    let r = Area {
        x: (area.x + area.width - width - 24. + 0.5).floor(),
        y: (area.y + 24. + 0.5).floor(),
        width,
        height: h.min(area.height),
    };
    r.valid().then_some(r)
}
#[derive(Clone, Copy)]
pub struct Display {
    pub id: u64,
    pub bounds: Area,
    pub primary: bool,
    pub scale: f64,
}
/// Manager fallback. The menu separately requires two attached displays.
pub fn select(list: &[Display], index: usize) -> Option<Area> {
    let Some(d) = list.get(index).or_else(|| list.iter().find(|d| !d.primary)) else {
        return Some(Area {
            x: 0.,
            y: 0.,
            width: 1920.,
            height: 1080.,
        });
    };
    (d.bounds.valid() && d.scale.is_finite() && d.scale > 0.).then_some(d.bounds)
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Id(Key);
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Pin,
    Second,
}
#[derive(Clone, Copy)]
pub enum Style {
    Floating {
        title: &'static str,
        min_width: u32,
        min_height: u32,
    },
    Fullscreen,
}
pub enum Guard {
    Navigate,
    Redirect,
}
/// Run window operations in order. Create each window hidden and associate
/// callbacks with its Id, since the operating system can reuse window numbers.
/// Finish setup before loading the page.
pub trait Port {
    fn work_area(&self, key: Key) -> Option<Area>;
    fn screens(&self) -> Option<Vec<Display>>;
    fn info(&mut self, title: &'static str, detail: &'static str, button: &'static str) -> bool;
    fn create_hidden(
        &mut self,
        t: Surface,
        id: Id,
        bounds: Area,
        style: Style,
        policy: &Navigation,
    ) -> Option<u64>;
    fn alive(&self, id: Id, native: u64) -> bool;
    fn floating(&mut self, id: Id) -> bool;
    fn guard(&mut self, id: Id, event: Guard) -> bool;
    /// Queue guarded load. Reveal only after Desktop::display_allows on commit.
    fn load(&mut self, id: Id, url: &Url) -> bool;
    fn focus(&mut self, id: Id, native: u64) -> bool;
    /// Infallible synchronous barrier, also on failed close. Never restore.
    fn conceal(&mut self, id: Id, native: u64);
    fn close(&mut self, id: Id, native: u64) -> bool;
}
pub trait Bridge: controls::Native {
    fn displays(&mut self) -> (&mut Manager, &mut dyn Port);
}
/// Move directly from the native effect queue. No IPC deserialization.
pub struct Request {
    target: Surface,
    pin: Option<Url>,
}
impl Request {
    pub fn palette(target: Surface, e: palette::Op) -> Option<Self> {
        if let palette::Op::Pin(url, _) = e {
            Some(Self {
                target,
                pin: Some(url),
            })
        } else {
            None
        }
    }
    pub fn menu(target: Surface, e: menu::MenuEffect) -> Option<Self> {
        matches!(e, menu::MenuEffect::OpenOnSecondScreen).then_some(Self { target, pin: None })
    }
}
#[derive(Clone)]
pub struct Entry {
    pub id: Id,
    pub kind: Kind,
    pub url: Url,
    native: u64,
    key: Key,
    owner: Lifetime,
}
impl Entry {
    pub fn status(&self) -> &'static str {
        "open"
    }
    pub fn config(&self) -> Option<Value> {
        (self.kind==Kind::Second).then(||serde_json::json!({"role":"presentation","url":self.url.as_str(),"mode":"extend","displayIndex":1}))
    }
    fn belongs(&self, t: Surface) -> bool {
        self.key == t.key && self.owner == t.owner
    }
}
#[derive(Default)]
pub struct Manager {
    open: Vec<Entry>,
}
impl Manager {
    /// Called within the native input barrier before the lock overlay is displayed.
    pub fn idle(&mut self, op: &idle::Operation, p: &mut dyn Port) -> bool {
        !matches!(op, idle::Operation::Seal | idle::Operation::CloseOthers) || self.close_all(p)
    }
    /// Native destruction notification. Late notifications cannot remove a replacement.
    pub fn destroyed(&mut self, id: Id) {
        self.open.retain(|e| e.id != id)
    }
    pub fn close(&mut self, id: Id, p: &mut dyn Port) -> bool {
        let Some(i) = self.open.iter().position(|e| e.id == id) else {
            return false;
        };
        let e = self.open.remove(i);
        p.conceal(id, e.native);
        p.close(id, e.native)
    }
    /// Required under idle Seal, sign-out, DestroyAll and shutdown, before
    /// acknowledging the transition. A failed close leaves a sealed orphan.
    pub fn close_all(&mut self, p: &mut dyn Port) -> bool {
        let mut ok = true;
        for e in &self.open {
            p.conceal(e.id, e.native)
        }
        for e in self.open.drain(..) {
            ok &= p.close(e.id, e.native)
        }
        ok
    }
    fn reconcile(&mut self, t: Surface, p: &mut dyn Port) -> Result {
        self.open.retain(|e| p.alive(e.id, e.native));
        if self.open.iter().any(|e| !e.belongs(t)) && !self.close_all(p) {
            return Err(Error::Host);
        }
        Ok(())
    }
    fn open(
        &mut self,
        t: Surface,
        url: Option<Url>,
        kind: Kind,
        policy: &Navigation,
        p: &mut dyn Port,
    ) -> Result<Option<Id>> {
        self.reconcile(t, p)?;
        let (bounds, style) = match kind {
            Kind::Pin => {
                if let Some(e) = self
                    .open
                    .iter()
                    .find(|e| e.kind == Kind::Pin && Some(&e.url) == url.as_ref())
                {
                    return p
                        .focus(e.id, e.native)
                        .then_some(Some(e.id))
                        .ok_or(Error::Host);
                }
                (
                    pin_bounds(p.work_area(t.key).ok_or(Error::Host)?, None).ok_or(Error::Host)?,
                    Style::Floating {
                        title: "Pinned · Yosemite Crew",
                        min_width: 320,
                        min_height: 360,
                    },
                )
            }
            Kind::Second => {
                let list = match p.screens() {
                    None => return notice(p, "Display manager not ready."),
                    Some(list) if list.len() < 2 => {
                        return notice(p, "No secondary display detected.");
                    }
                    Some(list) => list,
                };
                (select(&list, 1).ok_or(Error::Host)?, Style::Fullscreen)
            }
        };
        let url = url.ok_or(Error::Stale)?;
        let id = Id(Key::fresh());
        let native = p
            .create_hidden(t, id, bounds, style, policy)
            .ok_or(Error::Host)?;
        if !p.alive(id, native)
            || (kind == Kind::Pin && !p.floating(id))
            || !p.guard(id, Guard::Navigate)
            || !p.guard(id, Guard::Redirect)
            || !p.load(id, &url)
        {
            p.conceal(id, native);
            p.close(id, native);
            return Err(Error::Host);
        }
        self.open.push(Entry {
            id,
            kind,
            url,
            native,
            key: t.key,
            owner: t.owner,
        });
        Ok(Some(id))
    }
}
fn notice(p: &mut dyn Port, detail: &'static str) -> Result<Option<Id>> {
    p.info("Second Screen", detail, "OK")
        .then_some(None)
        .ok_or(Error::Host)
}
impl<S: Storage> Desktop<S> {
    /// Consume on the owning thread before accepting another host event.
    pub fn display(&self, r: Request, h: &mut dyn Bridge) -> Result<Option<Id>> {
        let t = self.palette_target(r.target.key, h)?;
        let (again, raw) = h.palette(t.key, t.view).ok_or(Error::Stale)?;
        if t != r.target || again != t {
            return Err(Error::Stale);
        }
        let seed = if raw.is_empty() && r.pin.is_none() {
            self.policy.start().as_str()
        } else {
            raw
        };
        let url = Url::parse(seed).ok().filter(|_| self.policy.allows(seed));
        let kind = if let Some(pin) = r.pin {
            if Some(&pin) != url.as_ref() {
                return Err(Error::Stale);
            }
            Kind::Pin
        } else {
            Kind::Second
        };
        let (m, p) = h.displays();
        m.open(t, url, kind, &self.policy, p)
    }
    /// Trusted snapshot only. Closed entries are removed, as in the original maps.
    pub fn display_list(&self, k: Key, h: &mut dyn Bridge) -> Result<Vec<Entry>> {
        let t = self.palette_target(k, h)?;
        let (m, p) = h.displays();
        m.reconcile(t, p)?;
        Ok(m.open.clone())
    }
    /// Check proposed navigation, redirects, load commits and every reveal.
    /// The proposed address is never used as a command or passed to the host.
    pub fn display_allows(&self, k: Key, id: Id, raw: &str, h: &mut dyn Bridge) -> bool {
        let Ok(t) = self.palette_target(k, h) else {
            return false;
        };
        let (m, p) = h.displays();
        m.open.iter().any(|e| {
            e.id == id
                && e.belongs(t)
                && p.alive(id, e.native)
                && self.policy.allows(raw)
                && (e.kind == Kind::Pin
                    || Url::parse(raw).is_ok_and(|next| next.origin() == e.url.origin()))
        })
    }
}
pub mod markup;
