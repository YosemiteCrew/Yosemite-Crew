use super::*;

/// Prevent the current native quit unless Allow is returned. Retry requests a
/// fresh before-quit event. A veto by another handler consumes that pass.
#[derive(Debug, PartialEq)]
pub enum Quit {
    Allow,
    Wait,
    Retry,
}

impl<S: Storage> Desktop<S> {
    // A last-window quit may run after closed. Only partition cleanup
    // remains authorized on that retired key, never workspace access.
    fn exit_phase(&self, key: Key, host: &dyn Native) -> Result<Phase> {
        if self.window.is_none()
            && let Some(lock) = &self.idle
            && lock.detached == Some(key)
        {
            return self.authenticate(host).map(|_| lock.phase);
        }
        Ok(self.guard(key, host)?.phase)
    }

    /// After open has assigned a replacement window under Cover, publish
    /// with this method instead of the ordinary Published and Ready callbacks.
    pub fn reattach(&mut self, key: Key, host: &mut dyn Native) -> Result {
        self.live(key, host)?;
        if self.closing || !self.idle.as_ref().is_some_and(|l| l.detached.is_some()) {
            return Err(Error::Stale);
        }
        send(host, key, Operation::Seal)?;
        let w = self.window.as_mut().unwrap();
        w.batch
            .steps
            .extend([Step::Publish, Step::Broadcast, Step::Cover]);
        self.drain(key, host)?;
        let w = self.window.as_mut().unwrap();
        w.published = true;
        let lock = self.idle.as_mut().unwrap();
        lock.detached = None;
        if lock.biometric && lock.crashes < 3 {
            self.mount(key, host)?;
        } else {
            self.begin_clear(key, host)?;
        }
        let w = self.window.as_mut().unwrap();
        w.visible = true;
        w.batch.steps.push_back(Step::Show);
        self.drain(key, host)
    }

    /// Trusted recovery only, including after a failed marker write or
    /// exhausted renderer budget. It can only discard the old session.
    pub fn recover_locked(&mut self, key: Key, host: &mut dyn Native) -> Result {
        if self.guard(key, host)?.phase != Phase::Blocked {
            return Err(Error::Busy);
        }
        send(host, key, Operation::Seal)?;
        self.replace(FileKind::Locked, Some(b""))?;
        self.begin_clear(key, host)
    }

    pub(super) fn begin_clear(&mut self, key: Key, host: &mut dyn Native) -> Result {
        let ticket = Ticket(Key::fresh());
        let lock = self.idle.as_mut().unwrap();
        lock.phase = Phase::Blocked;
        lock.biometric = false;
        self.dirty = None;
        let w = self.window.as_mut().unwrap();
        w.navigation.signed_out();
        w.batch.steps.clear();
        send(host, key, Operation::Clear(ticket))?;
        self.idle.as_mut().unwrap().phase = Phase::Clearing(ticket);
        Ok(())
    }

    pub(in crate::startup) fn remove_session(&mut self) -> Result {
        self.signed_in = false;
        self.dirty = None;
        self.storage.clear_pages().map_err(|_| Error::Storage)?;
        self.replace(FileKind::Hint, Some(br#"{"signedIn":false}"#))?;
        self.replace(FileKind::Session, None)
    }

    /// Acknowledge only after the native partition has actually been cleared
    /// and flushed. Delayed or failed cleanup never releases the barrier.
    pub fn cleared(
        &mut self,
        key: Key,
        ticket: Ticket,
        success: bool,
        now: u64,
        host: &mut dyn Native,
    ) -> Result<Quit> {
        let phase = self.exit_phase(key, host)?;
        if let Phase::Quit(expected, _) = phase
            && expected == ticket
        {
            if success {
                self.remove_session()?;
                self.replace(FileKind::Locked, None)?;
            }
            self.idle.as_mut().unwrap().phase = Phase::Pass;
            return Ok(Quit::Retry);
        }
        if phase != Phase::Clearing(ticket) {
            return Err(Error::Stale);
        }
        self.idle.as_mut().unwrap().phase = Phase::Blocked;
        if !success {
            return Err(Error::Host);
        }
        self.remove_session()?;
        let w = self.window.as_mut().unwrap();
        let time = now.try_into().unwrap_or(i64::MAX);
        w.tabs
            .dispatch(Action::SignOut, time, &mut w.batch)
            .map_err(Error::Tab)?;
        w.entered = false;
        w.page = Page::Welcome;
        w.navigation = Tabs::new(self.policy.clone(), self.offline.clone());
        // Restore is only valid on a virgin workspace. After SignOut seed
        // through Open and retain the monotone native view generation.
        w.bar = w.bar.max(1);
        w.enter("", time)?;
        self.drain(key, host)?;
        self.save()?;
        let paint = Ticket(Key::fresh());
        send(host, key, Operation::AwaitPaint(paint))?;
        self.idle.as_mut().unwrap().phase = Phase::Painting(paint);
        Ok(Quit::Wait)
    }

    /// Confirm the welcome document replaced the base and every old view
    /// is gone. Release must atomically rebind callbacks to the returned key.
    pub fn painted(
        &mut self,
        key: Key,
        ticket: Ticket,
        success: bool,
        host: &mut dyn Native,
    ) -> Result<Key> {
        if self.guard(key, host)?.phase != Phase::Painting(ticket) {
            return Err(Error::Stale);
        }
        self.idle.as_mut().unwrap().phase = Phase::Blocked;
        if !success || host.locked() {
            return Err(Error::Host);
        }
        send(host, key, Operation::CloseOthers)?;
        self.release(key, true, host)?;
        Ok(self.window.as_ref().unwrap().key)
    }

    pub(super) fn release(&mut self, key: Key, clean: bool, host: &mut dyn Native) -> Result {
        let window = self.live(key, host)?;
        if !clean && window.page == Page::Loading && window.bar == 0 {
            let raw = self.session_json()?;
            self.window.as_mut().unwrap().enter(&raw, 0)?;
        }
        // Finish any interrupted attachment while all panes are still hidden.
        self.drain(key, host)?;
        self.authenticate(host)?;
        if host.locked() {
            return Err(Error::Busy);
        }
        let lock = self.idle.as_ref().unwrap();
        let restore = if clean {
            vec![]
        } else {
            lock.held.iter().map(|(&id, &min)| (id, min)).collect()
        };
        let replacement = clean.then(Key::fresh);
        let release = Operation::Release {
            restore,
            main_minimized: lock.dock,
            replacement,
        };
        self.replace(FileKind::Locked, None)?;
        if !host.perform(key, release) {
            self.replace(FileKind::Locked, Some(b""))?;
            return Err(Error::Host);
        }
        let lock = self.idle.take().unwrap();
        self.awaiting_activity = lock.direct;
        let w = self.window.as_mut().unwrap();
        if let Some(new) = replacement {
            w.key = new;
            return Ok(());
        }

        self.window.as_mut().unwrap().resume_links(lock.link);
        self.flush(key, host)
    }

    pub fn before_quit(&mut self, key: Key, now: u64, host: &mut dyn Native) -> Result<Quit> {
        if self.idle.is_none() {
            self.live(key, host)?;
            return Ok(Quit::Allow);
        }
        let phase = self.exit_phase(key, host)?;
        if phase == Phase::Pass {
            self.idle.as_mut().unwrap().phase = Phase::Blocked;
            return Ok(Quit::Allow);
        }
        if matches!(phase, Phase::Quit(..)) {
            return Ok(Quit::Wait);
        }
        let lock = self.idle.as_mut().unwrap();
        lock.biometric = false;
        lock.phase = Phase::Blocked;
        self.replace(FileKind::Locked, Some(b""))?;
        self.remove_session()?;
        if let Phase::Prompt(t) = phase {
            send(host, key, Operation::CancelPrompt(t))?
        }
        let ticket = if let Phase::Clearing(t) = phase {
            t
        } else {
            let t = Ticket(Key::fresh());
            send(host, key, Operation::Clear(t))?;
            t
        };
        self.idle.as_mut().unwrap().phase = Phase::Quit(ticket, now.saturating_add(QUIT_MS));
        Ok(Quit::Wait)
    }

    pub fn quit_timeout(&mut self, key: Key, now: u64, host: &dyn Native) -> Result<Quit> {
        let Phase::Quit(_, deadline) = self.exit_phase(key, host)? else {
            return Err(Error::Stale);
        };
        if now < deadline {
            return Ok(Quit::Wait);
        }
        self.idle.as_mut().unwrap().phase = Phase::Pass;
        Ok(Quit::Retry)
    }
}
