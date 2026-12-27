//! One serialized background worker. Post native events here, never wait on
//! the UI thread. Only the two channel names are supplied by a renderer.
use super::{
    pages::{PageHost, Pages},
    *,
};
use crate::{
    daemon::{DEFAULT_INTERVAL, Daemon, Delivery},
    queue::{Mutation, Queue},
    upload::{DesktopSync, MutationUpload, Profile as Account, UploadSession, commands::SyncHost},
};
use std::path::Path;

pub const STORE_MS: u64 = 60_000;
const MANUAL: &str = "yc:sync-now";

#[derive(Clone, PartialEq, Eq)]
pub struct Identity {
    pub account: Account,
    pub generation: u64,
}

/// Authenticate the exact root, partition, principal and non-reused session.
/// Every hook must fence work with this same identity, including at the
/// actual send and commit. None from load means a verified empty store.
/// replace is an atomic durable compare-and-swap of protected snapshots.
/// queue_receipt returns the exact committed edit only after durable proof.
pub trait Backend: PageHost {
    type Session: UploadSession;
    fn identify(&self, window: Key, root: &Path, partition: &str) -> Option<Identity>;
    fn load(&self, owner: &Identity) -> io::Result<Option<Vec<u8>>>;
    fn replace(&self, owner: &Identity, expected: Option<&[u8]>, next: &[u8]) -> io::Result<()>;
    fn session(&self, owner: &Identity) -> Self::Session;
    /// Resolve the account recorded when this exact edit was saved.
    /// Return None if the original account cannot be established.
    fn queued_account(&self, edit: &Mutation) -> Option<Account>;
    fn queue_receipt(&self, owner: &Identity, edit: &Mutation) -> Option<(Identity, Mutation)>;
}

pub enum Dispatch {
    Reply(Value),
    Pending(Key),
}

type Engine<S> = DesktopSync<fn() -> i64, S>;

struct Pending {
    ticket: Key,
    sender: Option<(u64, u64)>,
}

pub struct Worker<S> {
    key: Key,
    window: Key,
    owner: Identity,
    daemon: Daemon,
    upload: MutationUpload,
    configured: bool,
    clock: fn() -> i64,
    saved: Option<Vec<u8>>,
    engine: Option<Engine<S>>,
    pending: Option<Pending>,
    queue_at: u64,
    store_at: u64,
    paused: bool,
}

fn disk<T>(r: io::Result<T>) -> Result<T> {
    r.map_err(|_| Error::Storage)
}
fn store<T>(r: std::result::Result<T, String>) -> Result<T> {
    r.map_err(|_| Error::Storage)
}

impl Desktop<Pages<'_>> {
    fn owner(&self, key: Key, host: &impl Backend) -> Result<Identity> {
        self.authorized(key, host)?;
        host.identify(key, &self.storage.profile.root, self.policy.partition())
            .filter(|id| {
                !id.account.practice.trim().is_empty() && !id.account.staff.trim().is_empty()
            })
            .ok_or(Error::Stale)
    }

    /// Start the queue without waiting for store initialization.
    pub fn start_sync<B: Backend>(
        &mut self,
        window: Key,
        host: &B,
        base: Option<&str>,
        now: u64,
        clock: fn() -> i64,
    ) -> Result<Worker<B::Session>> {
        let owner = self.owner(window, host)?;
        if self.sync_worker.is_some() {
            return Err(Error::Busy);
        }
        let upload = MutationUpload::new(base).map_err(|_| Error::Host)?;
        let mut daemon = Daemon::new(Queue::new(&self.storage.profile.root), host.online());
        disk(daemon.status())?;
        daemon.start();
        let key = Key::fresh();
        self.sync_worker = Some(key);
        Ok(Worker {
            key,
            window,
            owner,
            daemon,
            upload,
            configured: base.is_some_and(|s| !s.is_empty()),
            clock,
            saved: None,
            engine: None,
            pending: None,
            queue_at: next_queue(now),
            store_at: 0,
            paused: false,
        })
    }

    /// Stop timers even when the old identity has already been revoked.
    pub fn stop_sync<S>(&mut self, mut worker: Worker<S>) {
        worker.daemon.stop();
        if self.sync_worker == Some(worker.key) {
            self.sync_worker = None;
        }
    }
}

fn next_queue(now: u64) -> u64 {
    now.saturating_add(DEFAULT_INTERVAL.as_millis() as u64)
}

impl<S: UploadSession> Worker<S> {
    fn check(&self, app: &Desktop<Pages<'_>>, host: &impl Backend) -> Result {
        if self.paused
            || app.sync_worker != Some(self.key)
            || app.owner(self.window, host)? != self.owner
        {
            return Err(Error::Stale);
        }
        Ok(())
    }

    fn candidate(
        &self,
        host: &impl Backend<Session = S>,
        saved: Option<&[u8]>,
    ) -> Result<Engine<S>> {
        let mut next = store(self.upload.clone().open(
            saved,
            self.owner.account.clone(),
            host.session(&self.owner),
            self.clock,
        ))?;
        if let Some(old) = &self.engine {
            next.carry_history(old)
        }
        Ok(next)
    }

    pub fn ready(
        &mut self,
        app: &Desktop<Pages<'_>>,
        host: &impl Backend<Session = S>,
        now: u64,
    ) -> Result {
        self.check(app, host)?;
        if self.engine.is_some() {
            return Err(Error::Busy);
        }
        let saved = disk(host.load(&self.owner))?;
        let next = self.candidate(host, saved.as_deref())?;
        self.check(app, host)?;
        self.saved = saved;
        self.engine = Some(next);
        self.store_at = now.saturating_add(STORE_MS);
        Ok(())
    }

    fn commit(
        &mut self,
        mut next: Engine<S>,
        app: &Desktop<Pages<'_>>,
        host: &impl Backend,
    ) -> Result {
        let bytes = store(next.save())?;
        self.check(app, host)?;
        disk(host.replace(&self.owner, self.saved.as_deref(), &bytes))?;
        self.saved = Some(bytes);
        self.engine = Some(next);
        self.check(app, host)
    }

    /// Only acknowledge an edit after durable replacement. Reject overlapping
    /// writes rather than overwriting them with an older in-flight snapshot.
    pub fn insert(
        &mut self,
        app: &Desktop<Pages<'_>>,
        host: &impl Backend<Session = S>,
        id: &str,
        entity: Option<&str>,
        payload: Option<&str>,
    ) -> Result {
        self.check(app, host)?;
        if self.pending.is_some() || self.engine.is_none() {
            return Err(Error::Busy);
        }
        let mut next = self.candidate(host, self.saved.as_deref())?;
        store(next.insert(id, entity, payload))?;
        self.commit(next, app, host)
    }

    fn schedule(&mut self, sender: Option<(u64, u64)>) -> Result<Key> {
        if self.pending.is_some() {
            return Err(Error::Busy);
        }
        let ticket = Key::fresh();
        self.pending = Some(Pending { ticket, sender });
        Ok(ticket)
    }

    pub fn command(
        &mut self,
        app: &Desktop<Pages<'_>>,
        host: &impl Backend,
        view: u64,
        channel: &str,
    ) -> Result<Dispatch> {
        self.check(app, host)?;
        let generation = app.access(self.window, view, host)?.1;
        let online = host.online();
        self.daemon.network(online);
        if channel == MANUAL && online && self.engine.is_some() {
            return self
                .schedule(Some((view, generation)))
                .map(Dispatch::Pending);
        }
        let status = disk(self.daemon.status())?;
        let sync = self.engine.as_mut().map_or(
            SyncHost::Starting {
                endpoint_configured: self.configured,
            },
            SyncHost::Ready,
        );
        let reply = store(sync.dispatch(channel, online, Some(status)))?.ok_or(Error::Host)?;
        let value = serde_json::to_value(reply).map_err(|_| Error::Host)?;
        self.check(app, host)?;
        if app.access(self.window, view, host)?.1 != generation {
            return Err(Error::Stale);
        }
        Ok(Dispatch::Reply(value))
    }

    pub fn store_tick(
        &mut self,
        app: &Desktop<Pages<'_>>,
        host: &impl Backend,
        now: u64,
    ) -> Result<Option<Key>> {
        self.check(app, host)?;
        if self.engine.is_none() || now < self.store_at {
            return Ok(None);
        }
        self.store_at = now.saturating_add(STORE_MS);
        if !host.online() || self.pending.is_some() {
            return Ok(None);
        }
        self.schedule(None).map(Some)
    }

    fn current(
        &self,
        app: &Desktop<Pages<'_>>,
        host: &impl Backend,
        sender: Option<(u64, u64)>,
    ) -> Result {
        self.check(app, host)?;
        if !host.online() {
            return Err(Error::Stale);
        }
        if let Some((view, generation)) = sender
            && app.access(self.window, view, host)?.1 != generation
        {
            return Err(Error::Stale);
        }
        Ok(())
    }

    /// Run once on the worker. Never publish speculative engine state.
    pub fn complete(
        &mut self,
        app: &Desktop<Pages<'_>>,
        host: &impl Backend<Session = S>,
        ticket: Key,
    ) -> Result<Option<Value>> {
        if self.pending.as_ref().map(|p| p.ticket) != Some(ticket) {
            return Err(Error::Stale);
        }
        let sender = self.pending.take().unwrap().sender;
        self.current(app, host, sender)?;
        if disk(host.load(&self.owner))? != self.saved {
            return Err(Error::Storage);
        }
        let mut next = self.candidate(host, self.saved.as_deref())?;
        self.daemon.network(host.online());
        let status = disk(self.daemon.status())?;
        self.current(app, host, sender)?;
        let response = if sender.is_some() {
            let reply = store(SyncHost::Ready(&mut next).dispatch(MANUAL, true, Some(status)))?;
            Some(serde_json::to_value(reply).map_err(|_| Error::Host)?)
        } else {
            next.sync();
            None
        };
        self.current(app, host, sender)?;
        self.commit(next, app, host)?;
        self.current(app, host, sender)?;
        Ok(response)
    }

    fn flush_queue(&self, app: &Desktop<Pages<'_>>, host: &impl Backend) -> Result {
        if !host.online() {
            return Ok(());
        }
        let live = || {
            self.current(app, host, None)
                .map_err(|_| io::ErrorKind::PermissionDenied)
        };
        let sent = self.daemon.checked_batch(&mut |edit| {
            live()?;
            if host.queued_account(edit).as_ref() != Some(&self.owner.account) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            live()?;
            let proof = host.queue_receipt(&self.owner, edit);
            live()?;
            Ok(
                if proof.is_some_and(|(owner, row)| owner == self.owner && row == *edit) {
                    Delivery::Accepted(edit.id.clone())
                } else {
                    Delivery::Rejected(None)
                },
            )
        });
        self.check(app, host)?;
        disk(sent)?;
        Ok(())
    }

    pub fn queue_tick(
        &mut self,
        app: &Desktop<Pages<'_>>,
        host: &impl Backend,
        now: u64,
    ) -> Result {
        self.check(app, host)?;
        if now < self.queue_at {
            return Ok(());
        }
        self.queue_at = next_queue(now);
        self.flush_queue(app, host)
    }

    pub fn connection_changed(&mut self, app: &Desktop<Pages<'_>>, host: &impl Backend) -> Result {
        self.check(app, host)?;
        self.daemon.network(host.online());
        if !host.online() {
            self.pending = None;
            return Ok(());
        }
        self.flush_queue(app, host)
    }

    /// Retire pending work before native quit. Resume only on a real veto.
    pub fn before_quit(&mut self) {
        self.daemon.stop();
        self.pending = None;
        self.paused = true;
    }

    pub fn quit_cancelled(
        &mut self,
        app: &Desktop<Pages<'_>>,
        host: &impl Backend,
        now: u64,
    ) -> Result {
        if !self.paused {
            return Err(Error::Busy);
        }
        self.paused = false;
        if let Err(e) = self.check(app, host) {
            self.paused = true;
            return Err(e);
        }
        self.daemon.start();
        self.daemon.network(host.online());
        self.queue_at = next_queue(now);
        self.store_at = now.saturating_add(STORE_MS);
        Ok(())
    }
}
