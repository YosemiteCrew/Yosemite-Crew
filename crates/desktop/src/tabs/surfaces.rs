//! Native tab operations. Bind these channels and the ordinary tab commands
//! to invoke_ipc. Only the host owns native callbacks and capture completions.
use super::{Effect, Workspace, commands::CommandHost};
use reqwest::Url;
use serde_json::{Value, json};
use std::collections::HashMap;

const MENU: &str = "yc:tab-context-menu";
const PREVIEW: &str = "yc:tab-get-preview";
const DETACH: &str = "yc:tab-detach";
pub const CHANNELS: &[&str] = &[MENU, PREVIEW, DETACH];
const TTL: i64 = 60_000;

/// Host-issued, non-reusable generations. Rotate on window replacement,
/// account change (including re-login) and every lock, even after unlocking.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Lifetime {
    pub window: u64,
    pub user: u64,
    pub lock: u64,
}

/// A trusted snapshot of the original live contents. Advance document on
/// every navigation, including reload and same-URL history traversal.
#[derive(Clone, PartialEq, Eq)]
pub struct Contents {
    pub view: u64,
    pub document: u64,
    pub url: String,
    pub visible_active: bool,
}

pub trait SurfaceHost: CommandHost {
    /// None while locked or retired. Read from the window, never from IPC.
    fn lifetime(&self) -> Option<Lifetime>;
    /// Identity of the invoking frame, including its document generation.
    fn sender(&self) -> u64;
    fn contents(&self, id: &str) -> Option<Contents>;
    fn product_name(&self) -> &str;
    /// Use the native menu on the parent window, including native keyboard
    /// handling. Transfer ownership to the selection or dismissal callback.
    fn popup(&mut self, menu: Menu) -> bool;
    fn send(&mut self, sender: u64, channel: &str, message: Value) -> bool;
    /// Start capture on this exact view. Bind its terminal result to the
    /// returned pending invocation. False means capture could not start.
    fn start_capture(&mut self, view: u64) -> bool;
    /// Create a blank window with secure web preferences and the application's
    /// trusted preload. Keep it covered until all policy hooks are installed.
    fn create_secure_window(&mut self, options: WindowOptions) -> Option<u64>;
    fn install(&mut self, window: u64, guard: Guard) -> bool;
    fn load(&mut self, window: u64, url: &str) -> bool;
    fn discard(&mut self, window: u64);
}

/// Reply to the original invocation only. Never log preview replies.
pub enum Reply {
    Ready(Value),
    Pending(Capture),
}

fn failure(reason: &str) -> Value {
    json!({"ok":false,"error":reason})
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Owner {
    lifetime: Lifetime,
    session: u64,
    sender: u64,
}

impl Workspace {
    fn owner(&self, host: &dyn SurfaceHost) -> Option<Owner> {
        let caller = host.caller()?;
        if !self.trusted(&caller) {
            return None;
        }
        Some(Owner {
            lifetime: host.lifetime()?,
            session: self.session,
            sender: host.sender(),
        })
    }

    pub fn invoke_ipc(
        &mut self,
        channel: &str,
        args: &[Value],
        now: i64,
        host: &mut dyn SurfaceHost,
    ) -> Reply {
        if !CHANNELS.contains(&channel) {
            return Reply::Ready(self.invoke(channel, args, now, host));
        }
        let result = self.surface(channel, args.first().and_then(Value::as_str), now, host);
        result.unwrap_or_else(|e| Reply::Ready(failure(e)))
    }

    fn surface(
        &mut self,
        channel: &str,
        id: Option<&str>,
        now: i64,
        host: &mut dyn SurfaceHost,
    ) -> Result<Reply, &'static str> {
        let owner = self.owner(host).ok_or("untrusted-sender")?;
        if !self.pending.is_empty() {
            return Err("handler-failed");
        }
        let caller = host.caller().ok_or("untrusted-sender")?;
        let ok = match channel {
            MENU => {
                let id = id.filter(|_| caller.manager_ready).ok_or("invalid-args")?;
                if !caller.window_ready {
                    return Err("not-ready");
                }
                let index = self.index(id).map_err(|_| "tab-not-found")?;
                host.popup(Menu::new(self, index, owner))
            }
            PREVIEW => {
                let id = id.filter(|_| caller.views_ready).ok_or("invalid-args")?;
                return self.preview(id, owner, now, host);
            }
            _ => {
                let id = id
                    .filter(|_| caller.views_ready && caller.manager_ready && caller.window_ready)
                    .ok_or("not-ready")?;
                self.detach(id, owner, host)?
            }
        };
        if !ok {
            return Err("handler-failed");
        }
        Ok(Reply::Ready(json!({"ok":true})))
    }
}

#[derive(Debug, PartialEq)]
pub enum Item {
    Separator,
    Action {
        key: &'static str,
        label: &'static str,
        enabled: bool,
    },
}

pub struct Menu {
    owner: Owner,
    id: String,
    view: u64,
    items: [Item; 8],
}
impl Menu {
    fn new(w: &Workspace, index: usize, owner: Owner) -> Self {
        let tab = &w.tabs[index];
        let item = |key, label, enabled| Item::Action {
            key,
            label,
            enabled,
        };
        Self {
            owner,
            id: tab.id.clone(),
            view: tab.view,
            items: [
                item("duplicate", "Duplicate", true),
                if tab.pinned {
                    item("unpin", "Unpin tab", true)
                } else {
                    item("pin", "Pin tab", true)
                },
                Item::Separator,
                item("close", "Close tab", true),
                item("close-others", "Close others", w.tabs.len() > 1),
                item(
                    "close-right",
                    "Close tabs to the right",
                    index + 1 < w.tabs.len(),
                ),
                Item::Separator,
                item("reopen-closed", "Reopen closed tab", !w.closed.is_empty()),
            ],
        }
    }
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// A closed target still sends its original ID, as in the native handler.
    /// Never retarget a delayed click to a replacement frame or reused ID.
    pub fn choose(self, index: usize, w: &Workspace, host: &mut dyn SurfaceHost) -> bool {
        let Some(Item::Action {
            key, enabled: true, ..
        }) = self.items.get(index)
        else {
            return false;
        };
        if w.owner(host) != Some(self.owner)
            || w.tabs
                .iter()
                .any(|t| t.id == self.id && t.view != self.view)
        {
            return false;
        }
        host.send(
            self.owner.sender,
            "yc:tab-context-action",
            json!({"action":key,"tabId":self.id}),
        )
    }
}

#[derive(Default)]
pub(super) struct Previews {
    next: u64,
    pending: Option<(u64, u64)>,
    cache: HashMap<u64, Thumbnail>,
}

impl Previews {
    pub(super) fn cancel(&mut self) {
        self.pending = None;
    }
    pub(super) fn forget(&mut self, view: u64) {
        self.cache.remove(&view);
        if self.pending.is_some_and(|(v, _)| v == view) {
            self.cancel();
        }
    }
}

struct Thumbnail {
    owner: Owner,
    url: String,
    document: u64,
    at: i64,
    data: String,
}

pub struct Capture {
    owner: Owner,
    id: String,
    contents: Contents,
    started: i64,
    sequence: u64,
}

fn fresh(now: i64, at: i64) -> bool {
    (0..=TTL).contains(&now.saturating_sub(at))
}

impl Workspace {
    /// Call on lock, account change or teardown to release cached data immediately.
    pub fn clear_previews(&mut self) {
        self.previews.cancel();
        self.previews.cache.clear();
    }

    fn preview(
        &mut self,
        id: &str,
        owner: Owner,
        now: i64,
        host: &mut dyn SurfaceHost,
    ) -> Result<Reply, &'static str> {
        let i = self.index(id).map_err(|_| "no-contents")?;
        let tab = &self.tabs[i];
        let view = tab.view;
        let Some(contents) = host.contents(id).filter(|c| c.view == view) else {
            self.previews.forget(view);
            return Err("no-contents");
        };
        if contents.url != tab.url || !self.allows(&contents.url) {
            self.previews.forget(view);
            return Err("no-preview");
        }
        self.previews
            .cache
            .retain(|_, t| t.owner == owner && fresh(now, t.at));
        if self.active.as_deref() != Some(id) || !contents.visible_active {
            if self.active.as_deref() == Some(id) {
                self.previews.cancel();
            }
            let cache = &mut self.previews.cache;
            if let Some(t) = cache.get(&view)
                && t.url == contents.url
                && t.document == contents.document
            {
                return Ok(Reply::Ready(json!({"ok":true,"dataUrl":t.data})));
            }
            cache.remove(&view);
            return Err("no-preview");
        }
        self.previews.forget(view);
        if !host.start_capture(view) {
            return Err("capture-failed");
        }
        self.previews.next += 1;
        let sequence = self.previews.next;
        self.previews.pending = Some((view, sequence));
        Ok(Reply::Pending(Capture {
            owner,
            id: id.into(),
            contents,
            started: now,
            sequence,
        }))
    }
}

impl Capture {
    /// Consume once on the window worker. Supply None for native capture or
    /// conversion failure. A superseded operation must never evict a newer one.
    pub fn complete(
        self,
        w: &mut Workspace,
        host: &dyn SurfaceHost,
        now: i64,
        data: Option<String>,
    ) -> Value {
        let view = self.contents.view;
        if w.owner(host) != Some(self.owner) || w.previews.pending != Some((view, self.sequence)) {
            return failure("no-preview");
        }
        w.previews.cancel();
        if !fresh(now, self.started)
            || !w.pending.is_empty()
            || w.active.as_ref() != Some(&self.id)
            || host.contents(&self.id).as_ref() != Some(&self.contents)
        {
            return failure("no-preview");
        }
        let Some(data) = data else {
            return failure("capture-failed");
        };
        let reply = json!({"ok":true,"dataUrl":data});
        w.previews.cache.insert(
            view,
            Thumbnail {
                owner: self.owner,
                url: self.contents.url,
                document: self.contents.document,
                at: now,
                data,
            },
        );
        reply
    }
}

#[derive(Debug, PartialEq)]
pub struct WindowOptions {
    pub width: u32,
    pub height: u32,
    pub min_width: u32,
    pub min_height: u32,
    pub title: String,
}

pub struct Guard {
    request: Request,
    lifetime: Lifetime,
    session: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    Navigate,
    Redirect,
    Popup,
}

#[derive(Debug, PartialEq)]
pub enum Decision {
    Allow,
    External(Url),
    Deny,
}

impl Guard {
    pub fn request(&self) -> Request {
        self.request
    }

    /// External cancels the native navigation. Only the trusted shell may
    /// offer the returned destination through its existing external handler.
    pub fn decide(&self, w: &Workspace, host: &dyn SurfaceHost, raw: &str) -> Decision {
        if host.lifetime() != Some(self.lifetime) || w.session != self.session {
            return Decision::Deny;
        }
        let Ok(url) = Url::parse(raw) else {
            return Decision::Deny;
        };
        if !url.username().is_empty() || url.password().is_some() {
            return Decision::Deny;
        }
        if w.allows(raw) || (matches!(self.request, Request::Popup) && w.policy.allow_popup(raw)) {
            return Decision::Allow;
        }
        w.policy
            .decide(raw)
            .external()
            .cloned()
            .map_or(Decision::Deny, Decision::External)
    }
}

impl Workspace {
    fn detach(
        &mut self,
        id: &str,
        owner: Owner,
        host: &mut dyn SurfaceHost,
    ) -> Result<bool, &'static str> {
        let i = self.index(id).map_err(|_| "tab-not-found")?;
        let tab = &self.tabs[i];
        let current = host.contents(id);
        if current.as_ref().is_some_and(|c| c.view != tab.view) {
            return Err("no-contents");
        }
        let url = current
            .map(|c| c.url)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| tab.url.clone());
        if !self.allows(&url) {
            return Err("url-not-allowed");
        }
        let title = if tab.title.is_empty() {
            host.product_name().into()
        } else {
            tab.title.clone()
        };
        let options = WindowOptions {
            width: 1024,
            height: 700,
            min_width: 400,
            min_height: 300,
            title,
        };
        if self.split.as_deref() == Some(id) {
            self.split(None, true).map_err(|_| "handler-failed")?;
        }
        self.retire(i);
        self.pending.push_back(Effect::Destroy(id.into()));
        let primary = self.active.as_deref() == Some(id);
        if primary {
            self.active = self.tabs.last().map(|t| t.id.clone());
        }
        self.pending.push_back(Effect::Save(self.persist()));
        if primary {
            if let Some(next) = self.active.clone().filter(|n| host.has_view(n)) {
                self.pending.push_back(Effect::Attach(next));
                self.arrange();
            } else {
                self.pending.push_back(Effect::Chrome(self.layout));
                self.pending.push_back(Effect::RaiseChromeAndLock);
            }
        }
        self.flush(host).map_err(|_| "handler-failed")?;
        if self.owner(host) != Some(owner) {
            return Err("untrusted-sender");
        }
        let child = host.create_secure_window(options).ok_or("handler-failed")?;
        let installed = [Request::Navigate, Request::Redirect, Request::Popup]
            .into_iter()
            .all(|request| {
                host.install(
                    child,
                    Guard {
                        request,
                        lifetime: owner.lifetime,
                        session: self.session,
                    },
                )
            });
        if !installed || self.owner(host) != Some(owner) || !host.load(child, &url) {
            host.discard(child);
            return Ok(false);
        }
        Ok(true)
    }
}
