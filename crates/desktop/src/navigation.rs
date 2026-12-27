//! Desktop links, document windows and recovery of a failed tab.
pub mod telehealth;

use crate::window::{ColdStartWatchdog, ReloadGuard};
use reqwest::Url;
use std::collections::{BTreeMap, BTreeSet};
use yc_shared::ecma_whitespace;

const START: &str = "https://www.yosemitecrew.com/signin";
const ORIGINS: [&str; 2] = ["https://www.yosemitecrew.com", "https://yosemitecrew.com"];
const DOCUMENTS: [&str; 3] = [
    "https://cdn.yc.dev",
    "https://ds.yosemitecrew.com",
    "https://portal.idexx.com",
];

#[derive(Clone)]
pub struct Navigation {
    start: Url,
    allowed: BTreeSet<String>,
    offline: BTreeSet<String>,
    popups: BTreeSet<String>,
    prefixes: Vec<String>,
    partition: String,
}

fn entries(value: &str) -> impl Iterator<Item = &str> {
    value
        .split(',')
        .map(|s| s.trim_matches(ecma_whitespace))
        .filter(|s| !s.is_empty())
}

fn web(raw: &str) -> Option<Url> {
    Url::parse(raw)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
}

fn origins<const N: usize>(defaults: [&str; N], value: &str) -> BTreeSet<String> {
    defaults
        .into_iter()
        .chain(entries(value))
        .filter_map(web)
        .map(|u| u.origin().ascii_serialization())
        .collect()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    Allowed,
    ExternalProtocol,
    ExternalOrigin,
    BlockedPath,
    UnsupportedProtocol,
    InvalidUrl,
}
pub struct Decision {
    pub reason: Reason,
    pub url: Option<Url>,
}
impl Decision {
    pub fn external(&self) -> Option<&Url> {
        self.url.as_ref().filter(|u| {
            matches!(
                self.reason,
                Reason::ExternalOrigin | Reason::ExternalProtocol | Reason::BlockedPath
            ) && matches!(u.scheme(), "http" | "https" | "mailto")
        })
    }
}

impl Navigation {
    /// Check every proposed top-level navigation and redirect before loading.
    pub fn allows(&self, raw: &str) -> bool {
        let Ok(url) = Url::parse(raw) else {
            return false;
        };
        let decision = self.decide(raw);
        url.username().is_empty()
            && url.password().is_none()
            && decision.reason == Reason::Allowed
            && decision.url.as_ref() == Some(&url)
    }

    pub fn from_settings(mut value: impl FnMut(&str) -> Option<String>) -> Self {
        let start = value("YC_DESKTOP_START_URL")
            .as_deref()
            .and_then(web)
            .unwrap_or_else(|| Url::parse(START).expect("start page"));
        let mut offline = origins([], &value("YC_DESKTOP_ALLOWED_ORIGINS").unwrap_or_default());
        if offline.is_empty() {
            offline.insert(start.origin().ascii_serialization());
        }
        let mut allowed = origins(ORIGINS, "");
        allowed.extend(offline.iter().cloned());
        allowed.insert(start.origin().ascii_serialization());
        let popups = origins(
            DOCUMENTS,
            &value("YC_DESKTOP_IN_APP_POPUP_ORIGINS").unwrap_or_default(),
        );
        let mut prefixes = entries(&value("YC_DESKTOP_BLOCKED_PATH_PREFIXES").unwrap_or_default())
            .map(|s| {
                if s.starts_with('/') {
                    s.to_owned()
                } else {
                    format!("/{s}")
                }
            })
            .collect::<Vec<_>>();
        if prefixes.is_empty() {
            prefixes = vec!["/developers".into(), "/dev-docs".into()];
        }
        let partition = value("YC_DESKTOP_PARTITION")
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| "persist:yosemitecrew-pims".into());
        Self {
            start,
            allowed,
            offline,
            popups,
            prefixes,
            partition,
        }
    }

    pub fn start(&self) -> &Url {
        &self.start
    }
    pub fn partition(&self) -> &str {
        &self.partition
    }
    pub fn offline_origins(&self) -> impl Iterator<Item = &str> {
        self.offline.iter().map(String::as_str)
    }
    fn classify(&self, url: &Url) -> Reason {
        match url.scheme() {
            "mailto" | "tel" => Reason::ExternalProtocol,
            "http" | "https" => {
                if !self.allowed.contains(&url.origin().ascii_serialization()) {
                    return Reason::ExternalOrigin;
                }
                if self.prefixes.iter().any(|prefix| {
                    url.path()
                        .strip_prefix(prefix)
                        .is_some_and(|tail| tail.is_empty() || tail.starts_with('/'))
                }) {
                    return Reason::BlockedPath;
                }
                Reason::Allowed
            }
            _ => Reason::UnsupportedProtocol,
        }
    }

    pub fn decide(&self, raw: &str) -> Decision {
        let url = self.start.join(raw).ok();
        Decision {
            reason: url
                .as_ref()
                .map_or(Reason::InvalidUrl, |u| self.classify(u)),
            url,
        }
    }

    pub fn allow_popup(&self, raw: &str) -> bool {
        let link = self.decide(raw);
        link.reason == Reason::Allowed
            || link.url.is_some_and(|u| {
                u.scheme() == "https" && self.popups.contains(&u.origin().ascii_serialization())
            })
    }

    pub fn permits(&self, permission: &str, requested: &str, containing_page: &str) -> bool {
        let origin = if requested.is_empty() {
            containing_page
        } else {
            requested
        };
        matches!(
            permission,
            "clipboard-read" | "display-capture" | "geolocation" | "media" | "notifications"
        ) && web(origin).is_some_and(|u| self.classify(&u) == Reason::Allowed)
    }

    pub fn deep_link(&self, raw: &str) -> Option<Url> {
        let link = Url::parse(raw).ok()?;
        if link.scheme() != "yosemitecrew" {
            return None;
        }
        let mut path = String::new();
        if let Some(host) = link.host_str().filter(|h| !h.is_empty()) {
            path.push('/');
            path.push_str(host);
        }
        for ch in link.path().chars() {
            if ch != '/' || !path.ends_with('/') {
                path.push(ch)
            }
        }
        if path.is_empty() {
            path.push('/');
        }
        if let Some(query) = link.query().filter(|q| !q.is_empty()) {
            path.push('?');
            path.push_str(query);
        }
        if let Some(fragment) = link.fragment().filter(|f| !f.is_empty()) {
            path.push('#');
            path.push_str(fragment);
        }
        let target = Url::parse(&self.start.origin().ascii_serialization())
            .ok()?
            .join(&path)
            .ok()?;
        (self.classify(&target) == Reason::Allowed).then_some(target)
    }
}

pub fn launch_argument(args: &[String]) -> Option<&str> {
    args.iter()
        .find(|arg| arg.starts_with("yosemitecrew://"))
        .map(String::as_str)
}

pub trait Workspace {
    fn active_tab(&self) -> Option<u64>;
    fn locked(&self) -> bool;
    fn load(&mut self, tab: u64, url: &Url);
    fn focus_window(&mut self);
}

pub struct Tabs {
    policy: Navigation,
    offline_page: Url,
    signed_out: bool,
    pending: Option<Url>,
    failed: BTreeMap<u64, Url>,
    startup: ColdStartWatchdog,
    reloads: ReloadGuard,
}

impl Tabs {
    pub fn new(policy: Navigation, offline_page: Url) -> Self {
        Self {
            policy,
            offline_page,
            signed_out: false,
            pending: None,
            failed: BTreeMap::new(),
            startup: ColdStartWatchdog::default(),
            reloads: ReloadGuard::default(),
        }
    }

    pub fn open_link(&mut self, raw: &str, workspace: &mut impl Workspace) -> bool {
        if self.signed_out {
            return false;
        }
        let Some(url) = self.policy.deep_link(raw) else {
            return false;
        };
        self.pending = Some(url);
        self.resume(workspace);
        true
    }

    pub fn resume(&mut self, workspace: &mut impl Workspace) {
        if workspace.locked() {
            return;
        }
        if let Some(tab) = workspace.active_tab()
            && let Some(url) = self.pending.take()
        {
            workspace.load(tab, &url);
            workspace.focus_window();
        }
    }

    /// Retire this session. A new workspace starts with fresh tabs.
    pub fn signed_out(&mut self) {
        self.signed_out = true;
        self.pending = None;
        self.failed.clear();
        self.startup.cancel();
    }

    #[cfg(unix)]
    pub fn offline_session<'a>(
        &self,
        workspace: &impl Workspace,
        profile: &'a std::path::Path,
    ) -> crate::cache::Session<'a> {
        use crate::cache::Session;
        if self.signed_out {
            Session::SignedOut
        } else if workspace.locked() {
            Session::Locked
        } else {
            Session::Unlocked(profile)
        }
    }

    #[cfg(unix)]
    pub fn offline_page(
        &self,
        workspace: &impl Workspace,
        profile: &std::path::Path,
        cache: Option<&crate::cache::Cache<'_>>,
        online: bool,
        url: &str,
    ) -> serde_json::Value {
        let decision = self.policy.decide(url);
        let eligible = decision.reason == Reason::Allowed
            && decision.url.is_some_and(|u| {
                self.policy
                    .offline
                    .contains(&u.origin().ascii_serialization())
            });
        crate::cache::before_request(
            cache.filter(|_| eligible),
            self.offline_session(workspace, profile),
            online,
            url,
        )
    }

    pub fn remember(&mut self, tab: u64, failed: Option<&str>, current: &str) -> &Url {
        if self.signed_out {
            return &self.policy.start;
        }
        let target = failed
            .into_iter()
            .chain([current])
            .filter(|s| !s.is_empty())
            .find_map(|s| {
                let decision = self.policy.decide(s);
                decision.url.filter(|_| decision.reason == Reason::Allowed)
            })
            .unwrap_or_else(|| self.policy.start.clone());
        self.failed.insert(tab, target);
        &self.failed[&tab]
    }

    pub fn closed(&mut self, tab: u64) {
        self.failed.remove(&tab);
    }

    pub fn retry_target(&self, tab: u64, current: &Url) -> &Url {
        let mut page = current.clone();
        page.set_query(None);
        page.set_fragment(None);
        if page == self.offline_page
            && let Some(target) = self.failed.get(&tab)
        {
            return target;
        }
        &self.policy.start
    }

    pub fn retry(&self, tab: u64, current: &Url, workspace: &mut impl Workspace) {
        if !self.signed_out && !workspace.locked() {
            workspace.load(tab, self.retry_target(tab, current));
        }
    }

    pub fn start_window(&mut self, now_ms: u64) -> Option<u64> {
        if self.signed_out {
            return None;
        }
        self.startup.start(now_ms)
    }

    pub fn startup_tick(&mut self, now_ms: u64, current: &str, workspace: &mut impl Workspace) {
        if let Some(tab) = self.visible_tab(workspace) {
            self.startup.tick(
                now_ms,
                || current.to_owned(),
                None,
                || workspace.load(tab, self.policy.start()),
            );
        }
    }

    pub fn window_loaded(&mut self, current: &str, workspace: &mut impl Workspace) {
        if !matches!(current, "" | "about:blank") {
            self.startup.cancel();
            if self.policy.decide(current).reason == Reason::Allowed {
                self.reloads.reset();
            }
        }
        self.resume(workspace);
    }

    fn visible_tab(&self, workspace: &impl Workspace) -> Option<u64> {
        if self.signed_out || workspace.locked() {
            return None;
        }
        workspace.active_tab()
    }

    pub fn renderer_gone(
        &mut self,
        reason: &str,
        current: &str,
        now_ms: i64,
        workspace: &mut impl Workspace,
    ) {
        if reason == "clean-exit" {
            return;
        }
        let Some(tab) = self.visible_tab(workspace) else {
            return;
        };
        if self.reloads.should_reload(|| now_ms) {
            workspace.load(tab, self.policy.start());
        } else {
            self.remember(tab, None, current);
            self.show_offline(
                tab,
                "Yosemite Crew PIMS stopped responding repeatedly. Please try again.",
                workspace,
            );
        }
    }

    /// Only a main document failure in the visible tab can take over its page.
    pub fn tab_load_failed(&mut self, failure: LoadFailure<'_>, workspace: &mut impl Workspace) {
        if !failure.main_frame
            || failure.code == -3
            || self.visible_tab(workspace) != Some(failure.tab)
        {
            return;
        }
        self.remember(failure.tab, Some(failure.url), failure.current);
        let message = if failure.description.is_empty() {
            format!("Could not reach {}", failure.url)
        } else {
            failure.description.to_owned()
        };
        self.show_offline(failure.tab, &message, workspace);
    }

    fn show_offline(&self, tab: u64, reason: &str, workspace: &mut impl Workspace) {
        let mut page = self.offline_page.clone();
        page.query_pairs_mut().append_pair("reason", reason);
        workspace.load(tab, &page);
    }
}

pub struct LoadFailure<'a> {
    pub tab: u64,
    pub main_frame: bool,
    pub code: i32,
    pub url: &'a str,
    pub current: &'a str,
    pub description: &'a str,
}
