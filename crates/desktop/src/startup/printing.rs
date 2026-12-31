//! Printing, label status and PDF export for the active page.
use super::*;
use menu::MenuEffect;
use palette::Surface;
use std::sync::atomic::{AtomicU64, Ordering};

pub struct Job {
    pub id: String,
    pub template: String,
    pub data: serde_json::Map<String, Value>,
    pub options: Option<Value>,
}

#[derive(Default)]
pub struct Queue(Vec<Job>);
impl Queue {
    pub fn enqueue(&mut self, mut job: Job, generate: impl FnOnce() -> String) -> String {
        if job.id.is_empty() {
            job.id = generate();
        }
        let id = job.id.clone();
        self.0.push(job);
        id
    }
    pub fn cancel(&mut self, id: &str) -> bool {
        let Some(i) = self.0.iter().position(|j| j.id == id) else {
            return false;
        };
        self.0.remove(i);
        true
    }
    pub fn pending(&self) -> &[Job] {
        &self.0
    }
    pub fn completed(&self) -> &[Job] {
        &[]
    }
}

pub fn default_id(now_ms: u64) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("print-{now_ms}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

pub const TYPES: [&str; 4] = ["cage-card", "vaccine", "folder", "vial"];
pub trait Source {
    fn now_ms(&self) -> u64;
    /// Use fresh secure randomness for each label or return the error.
    fn random_bytes(&mut self) -> Result<[u8; 4]>;
}
/// Acknowledges the label request. Printer delivery is a separate step.
pub struct Receipt<L> {
    pub id: String,
    pub label: L,
    pub success: bool,
}
pub fn labels<L>(batch: Vec<L>, source: &mut impl Source) -> Result<Vec<Receipt<L>>> {
    batch
        .into_iter()
        .map(|label| {
            let now = source.now_ms();
            let suffix = u32::from_be_bytes(source.random_bytes()?);
            Ok(Receipt {
                id: format!("label-{now}-{suffix:08x}"),
                label,
                success: true,
            })
        })
        .collect()
}

#[derive(Default)]
pub struct Labels(Option<String>);
impl Labels {
    pub fn new(names: Result<&[String]>) -> Self {
        let mut service = Self::default();
        service.status(names);
        service
    }
    pub fn status(&mut self, names: Result<&[String]>) -> Option<&str> {
        match names {
            Ok(list) => {
                if let Some(first) = list.first() {
                    self.0 = Some(first.clone())
                }
            }
            Err(_) => self.0 = None,
        }
        self.0.as_deref()
    }
}
pub fn detail(queue: Option<&Queue>, service: Option<(&mut Labels, Result<&[String]>)>) -> String {
    let count = queue.map_or(0, |q| q.pending().len());
    let types = if service.is_some() {
        TYPES.join(", ")
    } else {
        "none".into()
    };
    let name = match service.and_then(|(l, n)| l.status(n)) {
        None => "not detected",
        Some("") => "available",
        Some(s) => s,
    };
    format!("Pending print jobs: {count}\nLabel printer: {name}\nSupported label types: {types}")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Contents {
    Main,
    Tab(u64),
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub surface: Surface,
    pub contents: Option<Contents>,
    parent: bool,
    epoch: Key,
    menu: Key,
}
pub struct Choice(Target, Key);
pub struct Render<D>(Target, D);
pub struct Enumeration(Target);
pub struct Chooser {
    pub default_path: &'static str,
    pub filter: &'static str,
    pub extension: &'static str,
}
/// Keep each operation bound to the page that opened the native dialog.
/// Cancel pending work when the page changes or closes.
pub trait Port: menu::Adapter + Sized {
    type Grant;
    type Document;
    /// Whether the status service captured a parent window at setup.
    fn has_parent(&self) -> bool;
    fn main_alive(&self) -> bool;
    fn print_defaults(&mut self, t: Target) -> Result;
    fn choose(&mut self, c: Choice, options: Chooser) -> Result;
    /// Consume the native chooser result once. Empty paths and cancellation yield None.
    fn selection(&mut self, c: &Choice) -> Result<Option<Self::Grant>>;
    fn render_defaults(&mut self, t: Target, callback: Render<Self::Grant>) -> Result;
    /// Return the byte length and trusted display path only after successful write.
    fn write(
        &mut self,
        t: Target,
        dest: Self::Grant,
        data: Self::Document,
    ) -> std::result::Result<(u64, String), String>;
    /// Native info message with the single OK button.
    fn info(&mut self, t: Target, message: &str, detail: &str) -> Result;
    fn refresh(&mut self, t: Target, callback: Enumeration);
}

impl<S: Storage> Desktop<S> {
    fn print_target(&self, s: Surface, h: &impl Port) -> Result<Target> {
        if self.palette_target(s.key, h)? != s {
            return Err(Error::Stale);
        }
        let w = self.window.as_ref().unwrap();
        let contents = if s.view != 0 && h.has_view(s.key, s.view) {
            Some(Contents::Tab(s.view))
        } else {
            h.main_alive().then_some(Contents::Main)
        };
        Ok(Target {
            surface: s,
            parent: h.has_parent(),
            contents,
            epoch: w.control_epoch,
            menu: w.menu.ok_or(Error::Stale)?,
        })
    }
    /// Invoke synchronously with the pair delivered by menu::Adapter::request.
    pub fn print_request(&self, s: Surface, e: MenuEffect, h: &mut impl Port) -> Result {
        let t = self.print_target(s, h)?;
        match e {
            MenuEffect::Print => {
                if t.contents.is_some() {
                    h.print_defaults(t)
                } else {
                    Ok(())
                }
            }
            MenuEffect::SavePageAsPdf => {
                if !t.parent {
                    h.info(t, "Save as PDF", "No window is available.")
                } else {
                    h.choose(
                        Choice(t, Key::fresh()),
                        Chooser {
                            default_path: "yosemite-crew.pdf",
                            filter: "PDF",
                            extension: "pdf",
                        },
                    )
                }
            }
            MenuEffect::ShowPrintStatus => {
                t.refresh(h);
                t.check(self, h)?;
                // First-launch status captured both null dependencies before setup.
                h.info(t, "Printing & Labels", &detail(None, None))
            }
            _ => Err(Error::Stale),
        }
    }
}

impl Target {
    fn check(&self, w: &Desktop<impl Storage>, h: &impl Port) -> Result {
        if w.print_target(self.surface, h)? != *self {
            return Err(Error::Stale);
        }
        Ok(())
    }
    fn refresh(self, h: &mut impl Port) {
        if self.contents.is_some() {
            h.refresh(self, Enumeration(self));
        }
    }
}
impl Choice {
    pub fn id(&self) -> Key {
        self.1
    }
    pub fn target(&self) -> Target {
        self.0
    }
    pub fn finish<H: Port>(self, w: &Desktop<impl Storage>, h: &mut H) -> Result {
        let t = self.0;
        t.check(w, h)?;
        let Some(dest) = h.selection(&self)? else {
            return Ok(());
        };
        t.check(w, h)?;
        if t.contents.is_none() {
            return h.info(t, "Save as PDF failed", "Error: no-active-content");
        }
        h.render_defaults(t, Render(t, dest))
    }
}
impl<D> Render<D> {
    pub fn finish<H: Port<Grant = D>>(
        self,
        w: &Desktop<impl Storage>,
        h: &mut H,
        data: std::result::Result<H::Document, String>,
    ) -> Result {
        let Self(t, dest) = self;
        t.check(w, h)?;
        let result = data.and_then(|doc| h.write(t, dest, doc));
        t.check(w, h)?;
        match result {
            Ok((n, path)) => {
                let kb = n / 1024 + u64::from(n % 1024 >= 512);
                h.info(t, "Saved as PDF", &format!("Saved {kb} KB to:\n{path}"))
            }
            Err(error) => h.info(t, "Save as PDF failed", &error),
        }
    }
}

/// Native setup captures the original names array. Enumeration replaces
/// the main cache without mutating that captured array.
pub struct Services {
    pub jobs: Queue,
    labels: Labels,
    captured: Vec<String>,
    names: Vec<String>,
    owner: Target,
}
impl Services {
    pub fn start(
        w: &Desktop<impl Storage>,
        s: Surface,
        names: Vec<String>,
        h: &mut impl Port,
    ) -> Result<Self> {
        let owner = w.print_target(s, h)?;
        let labels = Labels::new(Ok(&names));
        owner.refresh(h);
        Ok(Self {
            jobs: Queue::default(),
            labels,
            captured: names.clone(),
            names,
            owner,
        })
    }
    pub fn names(&self) -> &[String] {
        &self.names
    }
    pub fn status(&mut self) -> String {
        detail(
            Some(&self.jobs),
            Some((&mut self.labels, Ok(&self.captured))),
        )
    }
    pub fn enumerated(
        &mut self,
        w: &Desktop<impl Storage>,
        h: &impl Port,
        callback: Enumeration,
        names: Result<Vec<String>>,
    ) -> Result {
        callback.0.check(w, h)?;
        if self.owner.surface.owner != callback.0.surface.owner
            || self.owner.surface.key != callback.0.surface.key
        {
            return Err(Error::Stale);
        }
        self.names = names?;
        Ok(())
    }
}
