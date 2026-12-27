use super::*;
use crate::navigation;

/// Stage the native suffix in order so a failure cannot replay a successful
/// create, a previous navigation or a published window.
pub(super) struct Batch {
    pub steps: VecDeque<Step>,
    active: Option<u64>,
    locked: bool,
}
impl Batch {
    pub fn new(steps: VecDeque<Step>) -> Self {
        Self {
            steps,
            active: None,
            locked: true,
        }
    }
}
impl tabs::Host for Batch {
    fn apply(&mut self, effect: &Effect) -> std::result::Result<(), String> {
        self.steps.push_back(Step::Tab(effect.clone()));
        Ok(())
    }
}
impl navigation::Workspace for Batch {
    fn active_tab(&self) -> Option<u64> {
        self.active
    }
    fn locked(&self) -> bool {
        self.locked
    } // dispatch and delivery both check the live lock
    fn load(&mut self, view: u64, url: &Url) {
        self.steps.push_back(Step::Load(view, url.clone()))
    }
    fn focus_window(&mut self) {
        self.steps.push_back(Step::Focus)
    }
}

fn authenticated(url: &str) -> bool {
    let Ok(url) = Url::parse(url) else {
        return false;
    };
    let path = url.path().trim_end_matches('/').to_ascii_lowercase();
    !path.is_empty()
        && !matches!(
            path.split('/').nth(1),
            Some(
                "signin"
                    | "signup"
                    | "forgot-password"
                    | "reset-password"
                    | "verify"
                    | "verify-email"
                    | "pricing"
                    | "contact-us"
                    | "about-us"
                    | "developers"
                    | "dev-docs"
                    | "pet-businesses"
                    | "pet-parents"
            )
        )
}

impl Window {
    pub(super) fn geometry(&mut self, event: WindowEvent, now: u64, host: &dyn Host) {
        if let Some(state) = self.geometry.handle(event, now, || host.snapshot()) {
            self.batch.steps.push_back(Step::Bounds(state));
        }
    }

    pub(super) fn active(&self) -> Option<&tabs::Tab> {
        let state = self.tabs.state();
        state
            .tabs
            .iter()
            .find(|t| Some(t.id.as_str()) == state.active_id)
    }

    pub(super) fn resume_links(&mut self, link: Option<String>) {
        self.batch.locked = false;
        self.batch.active = Some(self.active().map_or(0, |t| t.view));
        if let Some(raw) = link {
            self.navigation.open_link(&raw, &mut self.batch);
        } else {
            self.navigation.resume(&mut self.batch);
        }
    }

    fn repaint(&mut self, now: i64) -> Result {
        if let Some(t) = self.active() {
            let id = t.id.clone();
            self.batch
                .steps
                .push_back(Step::Tab(Effect::Detach(id.clone())));
            self.tabs
                .dispatch(Action::Select(&id), now, &mut self.batch)
                .map_err(Error::Tab)?;
        }
        Ok(())
    }

    fn show(&mut self, now: i64) -> Result {
        if !self.visible {
            self.visible = true;
            self.batch.steps.push_back(Step::Show);
            self.repaint(now)?;
            self.batch.steps.push_back(Step::Focus);
        }
        Ok(())
    }

    pub(super) fn enter(&mut self, raw: &str, now: i64) -> Result {
        if !self.published {
            return Err(Error::Busy);
        }
        if self.entered {
            return Ok(());
        }
        self.bar += 1;
        self.batch.steps.push_back(Step::TabBar(self.bar));
        let action = if self.bar == 1 {
            Action::Restore(raw)
        } else {
            Action::Open {
                url: None,
                title: "",
                pinned: false,
            }
        };
        self.tabs
            .dispatch(action, now, &mut self.batch)
            .map_err(Error::Tab)?;
        self.entered = true;
        if self.visible {
            self.repaint(now)?;
        }
        self.batch.active = self.active().map(|t| t.view);
        self.navigation.resume(&mut self.batch);
        Ok(())
    }

    fn auth(&mut self, url: &str, signed_in: bool) {
        if self.tabs.allows(url) && signed_in != authenticated(url) {
            self.batch.steps.push_back(Step::SignedIn(!signed_in));
        }
    }

    fn failure(&mut self, url: &str, code: i32, main_frame: bool, description: &str) {
        let Some(view) = self.batch.active else {
            return;
        };
        let current = self.active().map_or("", |t| &t.url).to_owned();
        let safe = if self.tabs.allows(url) { url } else { &current };
        self.navigation.tab_load_failed(
            LoadFailure {
                tab: view,
                url: safe,
                current: &current,
                main_frame,
                code,
                description,
            },
            &mut self.batch,
        );
    }

    fn action(&mut self, action: Action<'_>, now: i64, signed_in: bool) -> Result {
        if !self.entered || matches!(action, Action::SignOut | Action::Restore(_)) {
            return Err(Error::Busy);
        }
        let old = if let Action::Close(id) = action {
            self.tabs
                .state()
                .tabs
                .iter()
                .find(|t| t.id == id)
                .map(|t| t.view)
        } else {
            None
        };
        let failed = match &action {
            Action::Event(
                view,
                tabs::Event::Failed {
                    url,
                    code,
                    main_frame,
                    description,
                },
            ) if Some(*view) == self.batch.active => Some((*url, *code, *main_frame, *description)),
            _ => None,
        };
        let before = self.batch.steps.len();
        self.tabs
            .dispatch(action, now, &mut self.batch)
            .map_err(Error::Tab)?;
        if let Some(view) = old {
            self.navigation.closed(view)
        }
        if let Some((url, code, main_frame, description)) = failed {
            self.batch
                .steps
                .retain(|s| !matches!(s, Step::Tab(Effect::LoadError { .. })));
            self.failure(url, code, main_frame, description)
        }
        if let Some(Step::Tab(Effect::TrackNavigation(url))) = self.batch.steps.get(before) {
            self.auth(&url.clone(), signed_in)
        }
        self.entered = !self.tabs.state().tabs.is_empty();
        Ok(())
    }
}

impl<S: Storage> Desktop<S> {
    pub(super) fn session_json(&self) -> Result<String> {
        match &self.dirty {
            Some(data) => Ok(data.clone()),
            None => Ok(String::from_utf8(
                read(&self.storage, FileKind::Session)?.unwrap_or_default(),
            )
            .unwrap_or_default()),
        }
    }

    pub fn deadline(&self, key: Key, host: &dyn Host) -> Result<Option<u64>> {
        Ok(self.live(key, host)?.geometry.deadline())
    }

    /// Events originate at the host, including the actual sender's view token
    /// and committed URL for retry. Timers use the same millisecond clock as open.
    pub fn handle(&mut self, key: Key, event: Event<'_>, now: u64, host: &mut dyn Host) -> Result {
        self.live(key, host)?;
        if let Some(lock) = &mut self.idle {
            if self.closing {
                return Err(Error::Busy);
            }
            if let Event::DeepLink(raw) = event {
                if !lock.biometric {
                    return Err(Error::Stale);
                }
                self.policy
                    .deep_link(raw)
                    .ok_or(Error::Tab(tabs::Error::Forbidden))?;
                lock.link = Some(raw.into());
                return Ok(());
            }
            return Err(Error::Stale);
        }
        let w = self.window.as_ref().unwrap();
        if self.closing || !w.batch.steps.is_empty() {
            return Err(Error::Busy);
        }
        if host.locked() && !matches!(event, Event::Ready | Event::Published) {
            return Err(Error::Stale);
        }
        if matches!(
            event,
            Event::Tab(_)
                | Event::Navigated(_)
                | Event::Crash { .. }
                | Event::DeepLink(_)
                | Event::Retry(..)
                | Event::Failed { .. }
                | Event::Loaded(_)
        ) {
            self.pending_page = None;
        }
        let auto = matches!(event, Event::Published) && w.page == Page::Loading && !host.locked();
        let raw = if (auto || matches!(event, Event::Enter))
            && w.bar == 0
            && w.page != Page::Welcome
            && self.signed_in
        {
            self.session_json()?
        } else {
            String::new()
        };
        let w = self.window.as_mut().unwrap();
        let time = now.try_into().unwrap_or(i64::MAX);
        w.batch.locked = host.locked();
        w.batch.active = Some(w.active().map_or(0, |t| t.view));
        match event {
            Event::Published => {
                if w.published {
                    return Err(Error::Busy);
                }
                w.published = true;
                w.batch.steps.extend([Step::Publish, Step::Broadcast]);
                if host.locked() {
                    w.batch.steps.push_back(Step::Cover)
                }
                if auto {
                    w.enter(&raw, time)?
                }
            }
            Event::Enter => w.enter(&raw, time)?,
            Event::BarReady(bar) if w.entered && bar == w.bar => w
                .batch
                .steps
                .push_back(Step::SeedBar(w.tabs.state().orientation)),
            Event::BarReady(_) => return Err(Error::Stale),
            Event::Ready => w.show(time)?,
            Event::Timer(current) => {
                w.geometry(WindowEvent::Timer, now, host);
                if now >= w.show_at {
                    w.show(time)?
                }
                w.navigation.startup_tick(now, current, &mut w.batch);
            }
            Event::Loaded(url) => {
                if let Some(z) = w.zoom {
                    w.batch.steps.push_back(Step::Zoom(z))
                }
                if !w.entered {
                    w.batch.active = None
                }
                w.navigation.window_loaded(url, &mut w.batch);
            }
            Event::Navigated(url) => w.auth(url, self.signed_in),
            Event::Crash { reason, current } => {
                let safe = if w.tabs.allows(current) {
                    current
                } else {
                    self.policy.start().as_str()
                };
                w.navigation.renderer_gone(reason, safe, time, &mut w.batch)
            }
            Event::Failed {
                url,
                code,
                main_frame,
                description,
            } => {
                if main_frame
                    && code != -3
                    && !url.starts_with("file:")
                    && (self.storage.managed_pages()
                        || !w.tabs.allows(url)
                        || !host.show_cached(key, url))
                {
                    w.failure(url, code, main_frame, description)
                }
            }
            Event::Retry(view, current) => {
                if !(view == 0 && !w.entered || w.tabs.state().tabs.iter().any(|t| t.view == view))
                {
                    return Err(Error::Stale);
                }
                w.navigation.retry(view, current, &mut w.batch);
            }
            Event::DeepLink(raw) => {
                if !w.entered {
                    w.batch.active = None
                }
                if !w.navigation.open_link(raw, &mut w.batch) {
                    return Err(Error::Tab(tabs::Error::Forbidden));
                }
            }
            Event::Resize(layout) => {
                w.geometry(WindowEvent::Resize, now, host);
                w.tabs
                    .dispatch(Action::Resize(layout), time, &mut w.batch)
                    .map_err(Error::Tab)?;
            }
            Event::Move => w.geometry(WindowEvent::Move, now, host),
            Event::Tab(action) => w.action(action, time, self.signed_in)?,
        }
        self.flush(key, host)
    }
}
