//! Command palette. Only builtin IDs cross the renderer boundary.
use super::*;
use crate::tabs::surfaces::Lifetime;
use controls::{Binding, Native};
use serde::Serialize;
use serde_json::json;

#[derive(Serialize)]
pub struct Item {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub keywords: &'static [&'static str],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<&'static str>,
    pub r#type: &'static str,
}
pub const ACTIONS: &[Item] = &[
    Item {
        id: "go-dashboard",
        label: "Dashboard",
        description: "Go to workspace home",
        keywords: &["home", "overview"],
        url: Some("yosemitecrew://dashboard"),
        r#type: "navigate",
    },
    Item {
        id: "go-appointments",
        label: "Appointments",
        description: "View and manage appointments",
        keywords: &["schedule", "calendar", "visits", "booking"],
        url: Some("yosemitecrew://appointments"),
        r#type: "navigate",
    },
    Item {
        id: "go-patients",
        label: "Patients",
        description: "Companion (patient) records",
        keywords: &["records", "clients", "companions", "medical", "pets"],
        url: Some("yosemitecrew://companions"),
        r#type: "navigate",
    },
    Item {
        id: "go-chat",
        label: "Chat",
        description: "Messages and notifications",
        keywords: &["messages", "inbox", "communication", "alerts"],
        url: Some("yosemitecrew://chat"),
        r#type: "navigate",
    },
    Item {
        id: "go-finance",
        label: "Finance",
        description: "Invoices and payments",
        keywords: &["invoices", "payments", "billing", "charges"],
        url: Some("yosemitecrew://finance"),
        r#type: "navigate",
    },
    Item {
        id: "go-tasks",
        label: "Tasks",
        description: "Your tasks and to-dos",
        keywords: &["todo", "work", "checklist"],
        url: Some("yosemitecrew://tasks"),
        r#type: "navigate",
    },
    Item {
        id: "go-inventory",
        label: "Inventory",
        description: "Stock and supplies",
        keywords: &["stock", "supplies", "drugs", "products"],
        url: Some("yosemitecrew://inventory"),
        r#type: "navigate",
    },
    Item {
        id: "go-insights",
        label: "Insights",
        description: "Analytics and reporting",
        keywords: &["analytics", "reports", "data", "statistics"],
        url: Some("yosemitecrew://insights"),
        r#type: "navigate",
    },
    Item {
        id: "go-forms",
        label: "Forms",
        description: "Templates and forms",
        keywords: &["templates", "documents", "forms"],
        url: Some("yosemitecrew://forms"),
        r#type: "navigate",
    },
    Item {
        id: "go-organization",
        label: "Organization",
        description: "Practice settings",
        keywords: &["practice", "clinic", "team", "org"],
        url: Some("yosemitecrew://organization"),
        r#type: "navigate",
    },
    Item {
        id: "action-new-appointment",
        label: "New appointment",
        description: "Book a new appointment",
        keywords: &["create", "schedule", "book", "add"],
        url: Some("yosemitecrew://appointments?action=new"),
        r#type: "action",
    },
    Item {
        id: "action-find-patient",
        label: "Find patient",
        description: "Search for a companion",
        keywords: &["search", "lookup", "client", "find"],
        url: Some("yosemitecrew://companions?action=search"),
        r#type: "action",
    },
    Item {
        id: "action-new-invoice",
        label: "Create invoice",
        description: "Generate a new invoice",
        keywords: &["bill", "charge", "payment", "create"],
        url: Some("yosemitecrew://finance?action=new-invoice"),
        r#type: "action",
    },
    Item {
        id: "action-check-in",
        label: "Check in patient",
        description: "Walk-in patient check-in",
        keywords: &["arrival", "walk-in", "register"],
        url: Some("yosemitecrew://appointments?action=check-in"),
        r#type: "action",
    },
    Item {
        id: "open-settings",
        label: "Open settings",
        description: "Application preferences",
        keywords: &["preferences", "config", "options"],
        url: None,
        r#type: "action",
    },
    Item {
        id: "pin-current",
        label: "Pin current page",
        description: "Float the current page in an always-on-top window",
        keywords: &[
            "pin",
            "float",
            "reference",
            "always on top",
            "side",
            "window",
        ],
        url: None,
        r#type: "action",
    },
    Item {
        id: "tab:new",
        label: "New tab",
        description: "Open a new browser tab",
        keywords: &["tab", "add", "open"],
        url: None,
        r#type: "action",
    },
    Item {
        id: "tab:close",
        label: "Close tab",
        description: "Close the current tab",
        keywords: &["close", "remove", "exit"],
        url: None,
        r#type: "action",
    },
    Item {
        id: "tab:reopen",
        label: "Reopen closed tab",
        description: "Restore the last closed tab",
        keywords: &["undo", "restore", "reopen"],
        url: None,
        r#type: "action",
    },
    Item {
        id: "tab:search",
        label: "Search tabs",
        description: "Find and switch to a tab",
        keywords: &["find", "switch", "search", "filter"],
        url: None,
        r#type: "action",
    },
    Item {
        id: "tab:toggle-vertical",
        label: "Toggle vertical tabs",
        description: "Switch between horizontal and sidebar layout",
        keywords: &["vertical", "sidebar", "layout", "orientation"],
        url: None,
        r#type: "action",
    },
    Item {
        id: "tab:toggle-split",
        label: "Toggle split view",
        description: "View two tabs side by side",
        keywords: &["split", "side", "dual", "layout"],
        url: None,
        r#type: "action",
    },
];
fn builtin(id: &str) -> Option<&'static Item> {
    ACTIONS.iter().find(|a| a.id == id)
}
fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c == '\u{feff}' || c.is_whitespace() && c != '\u{85}')
}
fn folded(s: &str) -> Vec<u16> {
    s.to_lowercase().encode_utf16().collect()
}

fn subsequence(q: &[u16], t: &[u16]) -> Vec<usize> {
    let mut hits = Vec::new();
    for (i, c) in t.iter().enumerate() {
        if q.get(hits.len()) == Some(c) {
            hits.push(i);
        }
    }
    hits
}
pub fn score(query: &str, text: &str) -> usize {
    let q = folded(trim(query));
    let t = folded(trim(text));
    if q.is_empty() || t.is_empty() {
        return 0;
    }
    if q == t {
        return 100;
    }
    if t.starts_with(&q) {
        return 90;
    }
    if t.windows(q.len()).any(|w| w == q) {
        return 70;
    }
    let hits = subsequence(&q, &t);
    if hits.len() != q.len() {
        return 0;
    }
    let mut run = 1;
    let mut best = 1;
    for p in hits.windows(2) {
        run = if p[1] == p[0] + 1 { run + 1 } else { 1 };
        best = best.max(run)
    }
    (50 + best * 5).min(69)
}
fn escaped(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
/// Only fixed mark tags. Never split a Unicode scalar into invalid strings.
pub fn highlight(label: &str, query: &str) -> String {
    let q = folded(trim(query));
    let t = folded(label);
    if q.is_empty() {
        return escaped(label);
    }
    let run = t.windows(q.len()).position(|w| w == q);
    let hits = subsequence(&q, &t);
    if hits.len() != q.len() {
        return escaped(label);
    }
    let units: Vec<_> = label.encode_utf16().collect();
    let mut out = String::new();
    let mut last = 0;
    let ranges = if let Some(i) = run {
        vec![(i, i + q.len())]
    } else {
        hits.into_iter().map(|i| (i, i + 1)).collect()
    };
    for (a, b) in ranges {
        if b > units.len() {
            return escaped(label);
        }
        let (Ok(before), Ok(mark)) = (
            String::from_utf16(&units[last..a]),
            String::from_utf16(&units[a..b]),
        ) else {
            return escaped(label);
        };
        out += &format!("{}<mark>{}</mark>", escaped(&before), escaped(&mark));
        last = b;
    }
    out + &escaped(&String::from_utf16_lossy(&units[last..]))
}

#[derive(Serialize)]
pub struct Recent {
    pub id: &'static str,
    label: &'static str,
    url: &'static str,
    #[serde(rename = "visitedAt")]
    pub visited_at: u64,
}
impl Item {
    pub fn visit(&'static self, visited_at: u64) -> Option<Recent> {
        Some(Recent {
            id: self.id,
            label: self.label,
            url: self.url?,
            visited_at,
        })
    }
}
pub fn search(query: &str, recents: &[Recent], now: u64) -> Vec<(&'static Item, f64)> {
    let mut rows = Vec::new();
    for a in ACTIONS {
        let best = [a.label, a.description]
            .into_iter()
            .chain(a.keywords.iter().copied())
            .map(|s| score(query, s))
            .max()
            .unwrap();
        if best > 0 {
            let boost = recents.iter().find(|r| r.id == a.id).map_or(0., |r| {
                (15. - now.saturating_sub(r.visited_at) as f64 / 60000.).max(0.)
            });
            rows.push((a, best as f64 + boost));
        }
    }
    rows.sort_by(|a, b| b.1.total_cmp(&a.1));
    rows
}

pub struct Row {
    pub option: String,
    pub item: &'static Item,
    pub label_html: String,
    pub detail_html: String,
}
pub struct List {
    pub recent_group: bool,
    pub rows: Vec<Row>,
    pub announcement: String,
    selected: Option<usize>,
}
#[derive(Debug, PartialEq)]
pub enum Intent {
    Execute(&'static str),
    Close,
}
impl List {
    pub fn render(query: &str, recents: &[Recent], now: u64) -> Self {
        let q = trim(query);
        let recent = q.is_empty();
        let items: Vec<_> = if recent {
            recents.iter().filter_map(|r| builtin(r.id)).collect()
        } else {
            search(q, recents, now).into_iter().map(|r| r.0).collect()
        };
        let n = items.len();
        let rows = items
            .into_iter()
            .enumerate()
            .map(|(i, item)| Row {
                option: format!("cp-option-{i}"),
                item,
                label_html: highlight(item.label, q),
                detail_html: escaped(if recent {
                    item.description
                } else {
                    item.r#type
                }),
            })
            .collect();
        let announcement = match n {
            0 if !recent => format!("No results for \"{q}\""),
            0 if !recents.is_empty() => "No recents yet".into(),
            0 => "Type to search commands".into(),
            1 => "1 result".into(),
            _ => format!("{n} results"),
        };
        Self {
            recent_group: recent && n > 0,
            rows,
            announcement,
            selected: (n > 0).then_some(0),
        }
    }
    /// Bind to aria-activedescendant, aria-selected and nearest scrolling.
    /// The combobox is expanded exactly when this returns Some.
    pub fn active(&self) -> Option<&str> {
        self.rows.get(self.selected?).map(|r| r.option.as_str())
    }
    pub fn hover(&mut self, i: usize) {
        if i < self.rows.len() {
            self.selected = Some(i)
        }
    }
    pub fn click(&self, i: usize) -> Option<Intent> {
        self.rows.get(i).map(|r| Intent::Execute(r.item.id))
    }
    pub fn key(&mut self, key: &str) -> Option<Intent> {
        if key == "Escape" {
            return Some(Intent::Close);
        }
        let i = self.selected?;
        match key {
            "ArrowDown" => self.hover(i + 1),
            "ArrowUp" => self.hover(i.saturating_sub(1)),
            "Enter" => return self.click(i),
            _ => {}
        }
        None
    }
}

const GET: &str = "yc:get-palette-actions";
const HISTORY: &str = "yc:get-palette-recents";
const CLOSE: &str = "yc:close-palette";
const EXEC: &str = "yc:execute-command";
pub const CHANNELS: &[&str] = &[GET, HISTORY, CLOSE, EXEC];

/// Trusted main window snapshot. Advance generation on each active document
/// or view change, including ABA. Dialog IDs are unique, never recycled.
/// Return None if the main window or requested active contents is dead.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Surface {
    pub key: Key,
    pub owner: Lifetime,
    pub view: u64,
    pub generation: u64,
    /// Clear on any intervening navigation. Install only on exact commit.
    pub navigation: Option<Key>,
    pub dialog: Option<u64>,
    pub width: u32,
    pub height: u32,
}
/// Secure local palette, hidden until ready, frameless, non-resizable,
/// always on top, skipped in taskbar. Pin uses internal-only navigation and
/// redirect checks, floating, min 320x360. Never evaluate renderer code.
/// Serialize on the owner and compare Surface atomically before each effect.
pub enum Op {
    Open {
        width: u32,
        height: u32,
        top_offset: i32,
    },
    Show,
    Focus,
    Dismiss,
    Settings,
    Pin(Url, &'static str),
    /// Raise, focus and lay out the tab chrome before Search.
    Overlay(u64),
    Search(u64),
    Navigate(Url, Load),
    PageAction(&'static str),
}
/// Single-use callback. The adapter passes the *committed* surface only
/// for this exact navigation. Cancel on supersession, redirect or failure.
impl Load {
    pub fn token(&self) -> Key {
        self.token
    }
}
pub struct Load {
    token: Key,
    epoch: Key,
    target: Surface,
    id: &'static str,
}
pub enum DialogEvent {
    Ready,
    Blur,
}
fn emit(h: &mut dyn Native, t: Surface, op: Op) -> Result {
    h.palette_effect(t, op).then_some(()).ok_or(Error::Host)
}
const LIMIT: usize = 20;
impl<S: Storage> Desktop<S> {
    fn history(&self) -> Result<Vec<Recent>> {
        let data = read(&self.storage, FileKind::Recents)?.unwrap_or_default();
        let entries = serde_json::from_slice::<Vec<Value>>(&data).unwrap_or_default();
        let mut rows: Vec<Recent> = Vec::new();
        for v in entries {
            let (Some(a), Some(time)) =
                (v["id"].as_str().and_then(builtin), v["visitedAt"].as_u64())
            else {
                continue;
            };
            if v["url"].is_string()
                && v["label"].is_string()
                && !rows.iter().any(|r| r.id == a.id)
                && let Some(r) = a.visit(time)
            {
                rows.push(r)
            }
            if rows.len() == LIMIT {
                break;
            }
        }
        Ok(rows)
    }
    fn remember(&self, r: Recent) -> Result {
        let mut rows = self.history()?;
        rows.retain(|e| e.id != r.id);
        rows.insert(0, r);
        rows.truncate(LIMIT);
        self.replace(
            FileKind::Recents,
            Some(&serde_json::to_vec(&rows).map_err(|_| Error::Storage)?),
        )
    }
    pub fn palette_target(&self, k: Key, h: &dyn Native) -> Result<Surface> {
        let w = self.live(k, h)?;
        if !self.signed_in
            || self.revoked
            || self.closing
            || self.idle.is_some()
            || h.locked()
            || !w.published
            || !w.batch.steps.is_empty()
            || read(&self.storage, FileKind::Locked)?.is_some()
            || !read(&self.storage, FileKind::Hint)?
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .is_some_and(|v| v["signedIn"] == true)
        {
            return Err(Error::Stale);
        }
        let view = w.active().map_or(0, |t| t.view);
        h.palette(k, view)
            .map(|pair| pair.0)
            .filter(|s| s.key == k && s.view == view)
            .ok_or(Error::Stale)
    }
    fn verify_surface(&self, target: Surface, h: &dyn Native) -> Result {
        (self.palette_target(target.key, h)? == target)
            .then_some(())
            .ok_or(Error::Stale)
    }
    /// Trusted accelerator (CommandOrControl+K). Capture before scheduling.
    pub fn open_palette(&self, t: Surface, h: &mut dyn Native) -> Result {
        self.verify_surface(t, h)?;
        emit(
            h,
            t,
            if t.dialog.is_some() {
                Op::Focus
            } else {
                Op::Open {
                    width: 560,
                    height: 410,
                    top_offset: 60,
                }
            },
        )
    }
    /// Register Ready once. The host retires the exact dialog on close.
    pub fn palette_event(&self, t: Surface, e: DialogEvent, h: &mut dyn Native) -> Result {
        self.verify_surface(t, h)?;
        t.dialog.ok_or(Error::Stale)?;
        match e {
            DialogEvent::Blur => emit(h, t, Op::Dismiss),
            DialogEvent::Ready => {
                emit(h, t, Op::Show)?;
                self.verify_surface(t, h)?;
                emit(h, t, Op::Focus)
            }
        }
    }
    pub fn palette_loaded(&self, load: Load, committed: Surface, h: &mut dyn Native) -> Result {
        let t = load.target;
        if committed.navigation != Some(load.token)
            || committed.generation == t.generation
            || t.key != committed.key
            || t.owner != committed.owner
            || t.view != committed.view
            || committed.dialog.is_some()
            || self.live(t.key, h)?.control_epoch != load.epoch
        {
            return Err(Error::Stale);
        }
        self.verify_surface(committed, h)?;
        if !h.apply(t.key, &self.policy, &Step::Focus) {
            return Err(Error::Host);
        }
        if load.id.starts_with("action-") {
            self.verify_surface(committed, h)?;
            emit(h, committed, Op::PageAction(load.id))?
        }
        Ok(())
    }
    pub(super) fn palette_request(
        &mut self,
        b: Binding,
        id: &str,
        args: &[Value],
        now: u64,
        h: &mut dyn Native,
        trusted: bool,
    ) -> Result<Value> {
        use controls::failure;
        if id != EXEC && !args.is_empty() {
            return Ok(failure("unexpected-args"));
        }
        if !trusted {
            return Ok(failure("untrusted-sender"));
        }
        let (k, f) = b.target();
        let mut t = self.palette_target(k, h)?;
        if b.palette != Some(t) || t.owner != f.lifetime {
            return Err(Error::Stale);
        }
        let reply = match id {
            GET => json!({"ok":true,"actions":ACTIONS}),
            HISTORY => json!({"ok":true,"recents":self.history().unwrap_or_default()}),
            _ => {
                let action = if id == EXEC {
                    let Some(name) = args.first().and_then(Value::as_str) else {
                        return Ok(failure("invalid-command-id"));
                    };
                    let Some(a) = builtin(name) else {
                        return Ok(failure("unknown-command"));
                    };
                    Some(a)
                } else {
                    None
                };
                self.guard_control(b, h)?;
                if t.dialog.is_some() {
                    if emit(h, t, Op::Dismiss).is_err() {
                        self.guard_control(b, h)?;
                        return Ok(failure("handler-failed"));
                    }
                    t.dialog = None;
                }
                self.verify_surface(t, h)?;
                if let Some(a) = action {
                    // Like the original promise, acceptance is distinct from delivery.
                    if let Err(Error::Stale) = self.route(t, a, now, h) {
                        return Err(Error::Stale);
                    }
                }
                return Ok(json!({"ok":true}));
            }
        };
        self.guard_control(b, h)?;
        self.verify_surface(t, h)?;
        Ok(reply)
    }
    fn route(&mut self, t: Surface, a: &'static Item, now: u64, h: &mut dyn Native) -> Result {
        let k = t.key;
        let w = self.live(k, h)?;
        if let Some(r) = a.visit(now) {
            let url = self.policy.deep_link(r.url).ok_or(Error::Stale)?;
            let load = Load {
                token: Key::fresh(),
                target: t,
                epoch: w.control_epoch,
                id: a.id,
            };
            let _ = self.remember(r);
            self.verify_surface(t, h)?;
            self.pending_page = None;
            return emit(h, t, Op::Navigate(url, load));
        }
        let close;
        let action = match a.id {
            "open-settings" => return emit(h, t, Op::Settings),
            "tab:new" if !w.entered => return self.handle(k, Event::Enter, now, h),
            "pin-current" | "tab:new" => {
                let (current, raw) = h.palette(k, t.view).ok_or(Error::Stale)?;
                if current != t {
                    return Err(Error::Stale);
                }
                let internal = self.policy.allows(raw);
                if a.id == "pin-current" {
                    if internal {
                        let url = Url::parse(raw).map_err(|_| Error::Stale)?;
                        emit(h, t, Op::Pin(url, "Pinned · Yosemite Crew"))?;
                    }
                    return Ok(());
                }
                let url = if internal {
                    raw
                } else {
                    self.policy.start().as_str()
                }
                .to_owned();
                return self.handle(
                    k,
                    Event::Tab(Action::Open {
                        url: Some(&url),
                        title: "",
                        pinned: false,
                    }),
                    now,
                    h,
                );
            }
            "tab:close" => {
                close = w.active().ok_or(Error::Host)?.id.clone();
                Action::Close(&close)
            }
            "tab:reopen" => Action::Reopen,
            "tab:toggle-split" if w.tabs.state().tabs.len() > 1 => Action::ToggleSplit,
            "tab:toggle-vertical" => {
                let orientation = if w.tabs.state().orientation == Orientation::Vertical {
                    Orientation::Horizontal
                } else {
                    Orientation::Vertical
                };
                // Keep chrome notification and layout in one retryable batch.
                let w = self.window.as_mut().unwrap();
                w.batch
                    .steps
                    .push_back(Step::Tab(Effect::SetOrientation(orientation)));
                w.tabs
                    .dispatch(
                        Action::Resize(Layout {
                            width: t.width,
                            height: t.height,
                            orientation,
                        }),
                        now as i64,
                        &mut w.batch,
                    )
                    .map_err(Error::Tab)?;
                return self.flush(k, h);
            }
            "tab:search" if w.entered => {
                let bar = w.bar;
                if let Some(view) = h.chrome(k, bar) {
                    self.verify_surface(t, h)?;
                    emit(h, t, Op::Overlay(view))?;
                    self.verify_surface(t, h)?;
                    if h.chrome(k, bar) != Some(view) {
                        return Err(Error::Stale);
                    }
                    emit(h, t, Op::Search(view))?
                }
                return Ok(());
            }
            _ => return Ok(()),
        };
        self.handle(k, Event::Tab(action), now, h)
    }
}
