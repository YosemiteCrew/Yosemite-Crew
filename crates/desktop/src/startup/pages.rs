//! Serialized native callbacks. The renderer never chooses the owner, view,
//! generation, clock, profile, connectivity or resource type.
use super::*;
use crate::cache::{self, Cache, Platform};
use std::path::Path;

pub struct Pages<'a> {
    pub(super) profile: Profile,
    cache: Cache<'a>,
}
impl Storage for Pages<'_> {
    fn managed_pages(&self) -> bool {
        true
    }
    fn read(&self, kind: FileKind) -> io::Result<Option<Vec<u8>>> {
        self.profile.read(kind)
    }
    fn replace(&self, kind: FileKind, data: Option<&[u8]>) -> io::Result<()> {
        self.profile.replace(kind, data)
    }
    fn clear_pages(&mut self) -> io::Result<()> {
        self.cache.flush().map_err(|_| io::ErrorKind::InvalidData)?;
        if !self.cache.entries().is_empty() {
            self.cache.clear().map_err(|_| io::ErrorKind::Other)?;
        }
        Ok(())
    }
}

/// A trusted one-practice profile. Use the OS account uid and the existing
/// legacy format identifier. Never derive either from a page.
pub struct Binding<'p, 'a> {
    pub root: &'p Path,
    pub uid: u32,
    pub provider: &'a dyn Platform,
    pub legacy_id: &'a [u8],
}

/// Resolve only a live, authorized top-level native view on this exact
/// account, practice and partition. Change generation on navigation, lock,
/// cancellation, revocation or session change, even for the same URL.
/// Check practice access to each stored URL independently.
pub trait PageHost: Host {
    fn generation(&self, key: Key, view: u64, url: &str) -> Option<u64>;
    fn permits(&self, url: &str) -> bool;
    fn online(&self) -> bool;
}

pub struct Request {
    token: Key,
    window: Key,
    view: u64,
    url: String,
    generation: u64,
}

impl<'a> Desktop<Pages<'a>> {
    pub fn cached(
        binding: Binding<'_, 'a>,
        principal: u64,
        policy: Navigation,
        offline: Url,
        now: i64,
    ) -> Result<Self> {
        let (profile, mut cache) = Profile::pair(
            binding.root,
            binding.uid,
            &policy,
            binding.provider,
            binding.legacy_id,
        )
        .map_err(|_| Error::Storage)?;
        cache.clear_expired(now).map_err(|_| Error::Storage)?;
        Self::new(Pages { profile, cache }, principal, policy, offline)
    }

    pub(super) fn authorized(&self, key: Key, host: &dyn Host) -> Result<&Window> {
        let w = self.live(key, host)?;
        if self.revoked
            || !self.signed_in
            || self.closing
            || self.idle.is_some()
            || host.locked()
            || !w.published
            || !w.entered
            || !w.batch.steps.is_empty()
            || read(&self.storage, FileKind::Locked)?.is_some()
            || !read(&self.storage, FileKind::Hint)?
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .is_some_and(|v| v["signedIn"] == true)
        {
            return Err(Error::Stale);
        }
        Ok(w)
    }

    pub(super) fn access(&self, key: Key, view: u64, host: &dyn PageHost) -> Result<(&str, u64)> {
        let w = self.authorized(key, host)?;
        let tab = w
            .active()
            .filter(|t| t.view == view && self.allowed(&t.url, host))
            .ok_or(Error::Stale)?;
        let generation = host.generation(key, view, &tab.url).ok_or(Error::Stale)?;
        Ok((&tab.url, generation))
    }

    fn allowed(&self, url: &str, host: &dyn PageHost) -> bool {
        self.policy.allows(url) && self.storage.cache.validate(url).is_ok() && host.permits(url)
    }

    fn refresh(&mut self, now: i64) -> Result {
        let cache = &mut self.storage.cache;
        cache
            .verify()
            .and_then(|_| cache.clear_expired(now))
            .map_err(|_| Error::Storage)?;
        Ok(())
    }

    /// Reply synchronously only to the same authenticated frame. Never send
    /// the result to a later document or log content, headers or URLs.
    pub fn cache_command(
        &mut self,
        key: Key,
        view: u64,
        channel: &str,
        args: &[Value],
        now: i64,
        host: &dyn PageHost,
    ) -> Result<Value> {
        let generation = self.access(key, view, host)?.1;
        let clearing = channel == "yc:clear-cache";
        if clearing {
            self.pending_page = None;
        }
        self.refresh(now)?;
        if !clearing
            && self
                .storage
                .cache
                .entries()
                .iter()
                .any(|e| e.cached_at > now || !self.allowed(&e.url, host))
        {
            return Err(Error::Stale);
        }
        if self.access(key, view, host)?.1 != generation {
            return Err(Error::Stale);
        }
        let w = self.window.as_ref().unwrap();
        cache::ipc(
            Some(&mut self.storage.cache),
            w.navigation
                .offline_session(&w.batch, &self.storage.profile.root),
            channel,
            args,
        )
        .map_err(|_| Error::Storage)
    }

    /// Register on Step::OfflineServe before network dispatch. Only the
    /// active view's exact main document can receive an offline redirect.
    pub fn begin_page(
        &mut self,
        key: Key,
        view: u64,
        url: &str,
        main: bool,
        host: &dyn PageHost,
    ) -> Result<Request> {
        let (current, generation) = self.access(key, view, host)?;
        if !main || current != url || host.online() {
            return Err(Error::Stale);
        }
        let token = Key::fresh();
        self.pending_page = Some(token);
        Ok(Request {
            token,
            window: key,
            view,
            url: url.into(),
            generation,
        })
    }

    pub fn cancel_page(&mut self, request: &Request) {
        if self.pending_page == Some(request.token) {
            self.pending_page = None;
        }
    }

    /// Consume once. A stale/error result cancels the native request. Use a
    /// miss only for the ordinary guarded navigation failure/retry path.
    pub fn finish_page(
        &mut self,
        request: Request,
        now: i64,
        host: &dyn PageHost,
    ) -> Result<Value> {
        let Request {
            token,
            window,
            view,
            url,
            generation,
        } = request;
        if self.pending_page != Some(token) {
            return Err(Error::Stale);
        }
        self.pending_page = None;
        let check = |this: &Self| -> Result {
            if this.access(window, view, host)? != (url.as_str(), generation) || host.online() {
                return Err(Error::Stale);
            }
            Ok(())
        };
        check(self)?;
        self.refresh(now)?;
        let cache = &self.storage.cache;
        if cache.get(&url).is_some_and(|e| {
            e.cached_at > now
                || !e
                    .content_type
                    .split(';')
                    .next()
                    .is_some_and(|mime| mime.trim() == "text/html")
                || !(200..300).contains(&e.status_code)
        }) {
            return Err(Error::Stale);
        }
        let w = self.window.as_ref().unwrap();
        let response = w.navigation.offline_page(
            &w.batch,
            &self.storage.profile.root,
            Some(cache),
            false,
            &url,
        );
        check(self)?;
        Ok(response)
    }
}
