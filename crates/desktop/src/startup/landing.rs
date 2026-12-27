use super::*;
use controls::{Binding, Frame, Native};

const TIPS: [&str; 4] = [
    "Connecting to your practice…",
    "Loading your workspace securely",
    "Your session stays signed in",
    "Almost there…",
];
const SLIDES: [(&str, &str); 5] = [
    (
        "It works when the Wi-Fi doesn't",
        "Charts, schedules, and notes stay open on a flaky connection. Your edits sync once you're back.",
    ),
    (
        "Patient data stays on this machine",
        "Local storage is encrypted, the app runs sandboxed, and you can lock it behind Touch ID.",
    ),
    (
        "Fast enough for a full waiting room",
        "Pull up a patient, print a label, or start a telehealth call without leaving the app.",
    ),
    (
        "Open as many cases as you need",
        "Tabs and split view keep two patients, a lab result, and an invoice side by side.",
    ),
    (
        "Sign in once",
        "The app remembers you on this computer until you choose to sign out.",
    ),
];
pub const NOTES: [&str; 6] = [
    "A warmer look across every window, in light and dark",
    "Touch ID idle lock that covers patient data while you are away",
    "Minimize, maximize, and close controls on Windows and Linux",
    "Preferences rebuilt into grouped cards",
    "Document vault with the file list and preview side by side",
    "Command palette with a dedicated search header on Cmd/Ctrl+K",
];
pub const BROWSER: &str = "Open in browser";
pub const WELCOME_TEXT: &str = "Your whole practice in one window: appointments, records, prescriptions, labels, and telehealth.";
pub const FOOTER: &str = "You stay signed in on this computer until you sign out.";
pub const OFFLINE_TEXT: &str = "We can't reach the Yosemite Crew workspace right now. Check your internet connection. Your session is saved and you won't need to sign in again.";
pub const SYNC_NOTE: &str = "Edits are saved on this device and sync when the connection returns";

pub struct Slide {
    pub heading: &'static str,
    pub body: &'static str,
    pub dot_label: String,
    pub active: bool,
    pub aria_current: Option<bool>,
    pub inert: bool,
    pub aria_hidden: bool,
    pub icon_hidden: bool,
}
pub struct Button {
    pub label: &'static str,
    pub shadow_background_ms: u16,
    pub press_transform_ease_ms: Option<u16>,
    pub pressed: bool,
}
fn button(label: &'static str, reduced: bool, down: bool) -> Button {
    Button {
        label,
        shadow_background_ms: 150,
        press_transform_ease_ms: (!reduced).then_some(120),
        pressed: down && !reduced,
    }
}
pub enum Screen<'a> {
    Welcome {
        slides: Box<[Slide; 5]>,
        offset_percent: i32,
        toggle_hidden: bool,
        aria_pressed: bool,
        toggle_label: &'static str,
        status: &'static str,
        signin: Button,
        pointer: Option<(f64, f64)>,
    },
    Loading {
        tip: &'static str,
        opaque: bool,
    },
    Release {
        version: &'a str,
        continue_button: Button,
    },
    Offline {
        retry: &'static str,
        detail: &'a str,
        seconds: u8,
        countdown: String,
    },
}
pub struct View<'a> {
    pub title: &'static str,
    pub heading: &'static str,
    pub logo_alt: &'static str,
    pub screen: Screen<'a>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Document {
    pub key: Key,
    pub view: u64,
    pub frame: Frame,
    id: Key,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Alarm(Key);
pub enum Effect<'a> {
    Draw(View<'a>),
    Every(Alarm, u32),
    After(Alarm, u32),
    Cancel(Alarm),
    Settings,
    Version,
    StartSignin,
    OpenBrowser,
    Detach,
}
/// Serialize callbacks on the owner. Bind to the committed frame in this
/// partition. Draw text literally. Cancel and detach by original token only.
pub trait Port: Native {
    fn view(&self) -> u64;
    fn emit(&mut self, doc: Document, e: Effect<'_>) -> bool;
}
pub enum Input<'a> {
    Tick(Alarm),
    Dot(usize),
    Toggle,
    Hover(bool),
    Focus(bool),
    Reduced(bool),
    Press(bool),
    Pointer { x: f64, y: f64 },
    Signin,
    Browser,
    Continue,
    Channel(Option<&'a str>),
    Version(Option<&'a str>),
    Online,
    Retry,
}
enum Mode {
    Welcome {
        index: usize,
        paused: bool,
        hover: bool,
        focus: bool,
        status: &'static str,
        pointer: Option<(f64, f64)>,
    },
    Loading {
        index: usize,
        shown: usize,
    },
    Release {
        version: Option<Option<String>>,
        channel: Option<&'static str>,
        line: String,
    },
    Offline {
        reason: String,
        seconds: u8,
        retried: bool,
    },
}
pub struct Controller {
    doc: Document,
    binding: Binding,
    url: Url,
    mode: Mode,
    reduced: bool,
    down: bool,
    interval: Option<Alarm>,
    fade: Option<Alarm>,
    closed: bool,
}
impl Controller {
    pub fn document(&self) -> Document {
        self.doc
    }
    fn view(&self) -> View<'_> {
        let (title, heading, logo_alt, screen) = match &self.mode {
            Mode::Welcome {
                index,
                paused,
                status,
                pointer,
                ..
            } => {
                let slides = std::array::from_fn(|i| {
                    let active = i == *index;
                    Slide {
                        heading: SLIDES[i].0,
                        body: SLIDES[i].1,
                        dot_label: format!("Slide {}", i + 1),
                        active,
                        aria_current: active.then_some(true),
                        inert: !active,
                        aria_hidden: !active,
                        icon_hidden: true,
                    }
                });
                (
                    "Welcome | Yosemite Crew PIMS",
                    "Sign in to Yosemite Crew",
                    "Yosemite Crew beta",
                    Screen::Welcome {
                        slides: Box::new(slides),
                        offset_percent: -100 * *index as i32,
                        toggle_hidden: self.reduced,
                        aria_pressed: *paused,
                        toggle_label: if *paused {
                            "Play slideshow"
                        } else {
                            "Pause slideshow"
                        },
                        status,
                        signin: button("Sign in", self.reduced, self.down),
                        pointer: *pointer,
                    },
                )
            }
            Mode::Loading { shown, .. } => (
                "Yosemite Crew PIMS",
                "Yosemite Crew PIMS",
                "Yosemite Crew",
                Screen::Loading {
                    tip: TIPS[*shown],
                    opaque: self.fade.is_none(),
                },
            ),
            Mode::Release { line, .. } => (
                "What's new — Yosemite Crew PIMS",
                "What's new",
                "",
                Screen::Release {
                    version: line,
                    continue_button: button("Got it, continue", self.reduced, self.down),
                },
            ),
            Mode::Offline {
                reason, seconds, ..
            } => (
                "Connection lost — Yosemite Crew PIMS",
                "You're offline",
                "Yosemite Crew",
                Screen::Offline {
                    retry: "Try again",
                    detail: reason,
                    seconds: *seconds,
                    countdown: format!("Retrying automatically in {seconds}s"),
                },
            ),
        };
        View {
            title,
            heading,
            logo_alt,
            screen,
        }
    }
    fn draw(&self, h: &mut dyn Port) -> Result {
        h.emit(self.doc, Effect::Draw(self.view()))
            .then_some(())
            .ok_or(Error::Host)
    }
    fn cancel(&mut self, h: &mut dyn Port) {
        if let Some(id) = self.interval.take() {
            h.emit(self.doc, Effect::Cancel(id));
        }
    }
    pub fn detach(&mut self, h: &mut dyn Port) {
        if !self.closed {
            self.closed = true;
            self.cancel(h);
            if let Some(id) = self.fade.take() {
                h.emit(self.doc, Effect::Cancel(id));
            }
            h.emit(self.doc, Effect::Detach);
        }
    }
    fn schedule(&mut self, h: &mut dyn Port) -> Result {
        self.cancel(h);
        let ms = match self.mode {
            Mode::Welcome {
                paused,
                hover,
                focus,
                ..
            } if !self.reduced && !paused && !hover && !focus => 4000,
            Mode::Loading { .. } => 2600,
            Mode::Offline { .. } => 1000,
            _ => return Ok(()),
        };
        let id = Alarm(Key::fresh());
        self.interval = Some(id);
        h.emit(self.doc, Effect::Every(id, ms))
            .then_some(())
            .ok_or(Error::Host)
    }
}
impl<S: Storage> Desktop<S> {
    /// Mount once after publication and commit of the corresponding host step.
    pub fn mount_landing(
        &self,
        key: Key,
        step: &Step,
        reduced: bool,
        h: &mut dyn Port,
    ) -> Result<Controller> {
        let binding = self.bind_controls(key, h)?;
        let w = self.live(key, h)?;
        let (view, url, mode) = match step {
            Step::Local(page) if w.page == *page => {
                let (file, mode) = match page {
                    Page::Welcome => (
                        "welcome.html",
                        Mode::Welcome {
                            index: 0,
                            paused: false,
                            hover: false,
                            focus: false,
                            status: "",
                            pointer: None,
                        },
                    ),
                    Page::Loading => ("loading.html", Mode::Loading { index: 0, shown: 0 }),
                    Page::WhatsNew => (
                        "whats-new.html",
                        Mode::Release {
                            version: None,
                            channel: None,
                            line: String::new(),
                        },
                    ),
                };
                (0, self.offline.join(file).map_err(|_| Error::Stale)?, mode)
            }
            Step::Load(view, url) => {
                let mut base = url.clone();
                base.set_query(None);
                base.set_fragment(None);
                if base != self.offline {
                    return Err(Error::Stale);
                }
                let reason = url
                    .query_pairs()
                    .find(|(k, _)| k == "reason")
                    .map(|(_, v)| v.into_owned())
                    .unwrap_or_default();
                (
                    *view,
                    url.clone(),
                    Mode::Offline {
                        reason,
                        seconds: 20,
                        retried: false,
                    },
                )
            }
            _ => return Err(Error::Stale),
        };
        let doc = Document {
            key,
            view,
            frame: binding.target().1,
            id: Key::fresh(),
        };
        let mut c = Controller {
            doc,
            binding,
            url,
            mode,
            reduced,
            down: false,
            interval: None,
            fade: None,
            closed: false,
        };
        self.check_document(&c, h)?;
        if let Err(e) = c.draw(h).and_then(|_| c.schedule(h)) {
            c.detach(h);
            return Err(e);
        }
        if let Mode::Release {
            channel, version, ..
        } = &mut c.mode
        {
            if !h.emit(doc, Effect::Settings) {
                *channel = Some("")
            }
            if !h.emit(doc, Effect::Version) {
                *version = Some(None)
            }
        }
        Ok(c)
    }
    fn check_document(&self, c: &Controller, h: &dyn Port) -> Result {
        let d = c.doc;
        self.guard_control(c.binding, h)?;
        let w = self.live(d.key, h)?;
        let (frame, caller) = h
            .frame(d.key, self.policy.partition())
            .ok_or(Error::Stale)?;
        if frame != d.frame
            || h.view() != d.view
            || caller.frame_url != c.url.as_str()
            || (matches!(c.mode, Mode::Offline { .. })
                && w.active().map_or(0, |t| t.view) != d.view)
            || (w.entered && matches!(c.mode, Mode::Welcome { .. } | Mode::Release { .. }))
        {
            return Err(Error::Stale);
        }
        Ok(())
    }
    pub fn landing_event(
        &mut self,
        c: &mut Controller,
        d: Document,
        input: Input<'_>,
        now: u64,
        h: &mut dyn Port,
    ) -> Result {
        if c.closed || d != c.doc {
            return Err(Error::Stale);
        }
        if let Err(e) = self.check_document(c, h) {
            c.detach(h);
            return Err(e);
        }
        let result = self.route_landing(c, input, now, h);
        if result == Err(Error::Host) {
            c.detach(h)
        }
        result
    }
    fn route_landing(
        &mut self,
        c: &mut Controller,
        input: Input<'_>,
        now: u64,
        h: &mut dyn Port,
    ) -> Result {
        use Input::*;
        use Mode::*;
        let d = c.doc;
        let mut restart = false;
        match (&mut c.mode, input) {
            (Welcome { index, .. }, Tick(id)) if c.interval == Some(id) => {
                *index = (*index + 1) % SLIDES.len()
            }
            (Welcome { index, .. }, Dot(i)) if i < SLIDES.len() => {
                *index = i;
                restart = true
            }
            (Welcome { paused, .. }, Toggle) if !c.reduced => {
                *paused = !*paused;
                restart = true
            }
            (Welcome { hover, .. }, Hover(v)) | (Welcome { focus: hover, .. }, Focus(v)) => {
                *hover = v;
                return c.schedule(h);
            }
            (Welcome { .. } | Release { .. }, Reduced(v)) => {
                c.reduced = v;
                restart = matches!(c.mode, Welcome { .. })
            }
            (Welcome { .. } | Release { .. }, Press(v)) => c.down = v,
            (Welcome { pointer, .. }, Pointer { x, y }) if x.is_finite() && y.is_finite() => {
                *pointer = Some((x, y))
            }
            (Welcome { status, .. }, Signin) => {
                *status = "Opening sign-in...";
                c.draw(h)?;
                return h
                    .emit(d, Effect::StartSignin)
                    .then_some(())
                    .ok_or(Error::Host);
            }
            (Welcome { .. } | Offline { .. }, Browser) => {
                return h
                    .emit(d, Effect::OpenBrowser)
                    .then_some(())
                    .ok_or(Error::Host);
            }
            (Loading { index, .. }, Tick(id)) if c.interval == Some(id) => {
                *index = (*index + 1) % TIPS.len();
                if let Some(old) = c.fade.take() {
                    h.emit(d, Effect::Cancel(old));
                }
                let next = Alarm(Key::fresh());
                c.fade = Some(next);
                c.draw(h)?;
                return h
                    .emit(d, Effect::After(next, 400))
                    .then_some(())
                    .ok_or(Error::Host);
            }
            (Loading { index, shown }, Tick(id)) if c.fade == Some(id) => {
                c.fade = None;
                *shown = *index
            }
            (
                Release {
                    version,
                    channel,
                    line,
                },
                reply @ (Channel(_) | Version(_)),
            ) => {
                match reply {
                    Channel(v) if channel.is_none() => {
                        *channel = Some(match v {
                            Some("beta") => " · Beta channel",
                            None | Some("") => "",
                            _ => " · Stable channel",
                        })
                    }
                    Version(v) if version.is_none() => *version = Some(v.map(str::to_owned)),
                    _ => return Err(Error::Stale),
                }
                let (Some(Some(v)), Some(suffix)) = (version, channel) else {
                    return Ok(());
                };
                *line = format!("Version {v}{suffix}");
            }
            (Release { .. }, Continue) => {
                let reply = self.invoke_control(c.binding, "yc:dismiss-whats-new", &[], now, h)?;
                if reply["ok"] != true {
                    return Err(Error::Host);
                }
                c.detach(h);
                return Ok(());
            }
            (
                Offline {
                    seconds, retried, ..
                },
                e @ (Tick(_) | Online | Retry),
            ) => {
                if let Tick(id) = e {
                    if Some(id) != c.interval {
                        return Err(Error::Stale);
                    }
                    if *seconds > 1 {
                        *seconds -= 1;
                        return c.draw(h);
                    }
                }
                let send = !*retried;
                *retried = true;
                if matches!(e, Tick(_)) {
                    c.cancel(h)
                }
                if send {
                    return self.handle(d.key, Event::Retry(d.view, &c.url), now, h);
                }
                return Ok(());
            }
            _ => return Err(Error::Stale),
        }
        c.draw(h)?;
        if restart {
            c.schedule(h)?
        }
        Ok(())
    }
}
