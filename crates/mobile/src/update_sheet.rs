use crate::update_policy::{Kind, Prompt, should_show_optional_prompt};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    UpdateNow,
    Later,
}

pub struct Button {
    pub name: String,
    pub action: Action,
    pub disabled: bool,
}

impl Button {
    pub const ROLE: &'static str = "button";
}

pub struct Change {
    pub key: String,
    pub text: String,
    pub icon: &'static str,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BackdropPress {
    Close,
    None,
}

pub struct Presentation {
    pub visit: Visit,
    pub kind: Kind,
    pub title: String,
    pub version_line: String,
    pub changelog: Vec<Change>,
    pub update: Button,
    pub later: Option<Button>,
    pub initial_index: i32,
    pub pan_down_to_close: bool,
    pub handle_panning: bool,
    pub backdrop_press: BackdropPress,
}

impl Presentation {
    pub const SNAP_POINTS: [&'static str; 1] = ["90%"];
    pub const Z_INDEX: u8 = 100;
    pub const DYNAMIC_SIZING: bool = true;
    pub const CONTENT_TYPE: &'static str = "view";
    pub const CONTENT_PANNING: bool = false;
    pub const BACKDROP: bool = true;
    pub const BACKDROP_OPACITY: f32 = 0.5;
    pub const BACKDROP_APPEARS: i32 = 0;
    pub const BACKDROP_DISAPPEARS: i32 = -1;
    pub const LOGO: &'static str = "yosemiteLogo";
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alert {
    MissingStore,
    OpenFailed,
}

impl Alert {
    pub fn labels(self, translate: impl Fn(&str) -> String) -> (String, String) {
        let message = match self {
            Self::MissingStore => "appUpdate.missingStoreUrl",
            Self::OpenFailed => "appUpdate.openStoreFailed",
        };
        (translate("common.error"), translate(message))
    }
}

#[derive(Clone)]
pub struct Visit(Arc<()>);

pub struct StoreIntent {
    visit: Visit,
    target: String,
}

impl StoreIntent {
    pub fn target(&self) -> &str {
        &self.target
    }
}

pub struct Deferral {
    visit: Visit,
    pub prompted_at_iso: String,
}

pub enum Effect {
    SnapTo(i32),
    Close,
    Deferred(Deferral),
    OpenStore(StoreIntent),
    Alert(Alert),
}

#[derive(Clone, Copy)]
pub enum Event {
    Open,
    Close,
    IndexChanged(i32),
    Press(Action),
}

enum Destination {
    Trusted(String),
    Missing,
    Refused,
}

impl Destination {
    fn from_prompt(prompt: &Prompt) -> Self {
        if let Some(target) = prompt.update_target() {
            return Self::Trusted(target.to_owned());
        }
        if prompt.has_store_url() {
            Self::Refused
        } else {
            Self::Missing
        }
    }
}

fn changes(message: &str) -> Vec<Change> {
    let icons = ["sparkles-outline", "flash-outline", "bug-outline"];
    message
        .split('\n')
        .map(|s| s.trim_matches(|c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')))
        .filter(|s| !s.is_empty())
        .enumerate()
        .map(|(i, text)| Change {
            key: format!("changelog-{i}"),
            text: text.to_owned(),
            icon: icons[i % icons.len()],
        })
        .collect()
}

struct Sheet {
    visit: Visit,
    kind: Kind,
    title: Option<String>,
    message: Option<String>,
    version: String,
    destination: Destination,
    initial_index: i32,
    opened: bool,
    handled: bool,
}

impl Sheet {
    fn new(prompt: Prompt, initial_open: bool) -> Self {
        let destination = Destination::from_prompt(&prompt);
        let mut version = prompt.current_version;
        if let Some(latest) = prompt.latest_version.filter(|s| !s.is_empty()) {
            version.push_str(" → ");
            version.push_str(&latest);
        }
        Self {
            visit: Visit(Arc::new(())),
            kind: prompt.kind,
            title: prompt.title.filter(|s| !s.is_empty()),
            message: prompt.message.filter(|s| !s.is_empty()),
            version,
            destination,
            initial_index: if initial_open { 0 } else { -1 },
            opened: false,
            handled: false,
        }
    }

    fn disabled(&self) -> bool {
        self.kind == Kind::Required && matches!(self.destination, Destination::Missing)
    }

    fn presentation(&self, t: impl Fn(&str) -> String) -> Presentation {
        let optional = self.kind == Kind::Optional;
        let title = self.title.clone().unwrap_or_else(|| {
            t(if optional {
                "appUpdate.optionalTitle"
            } else {
                "appUpdate.requiredTitle"
            })
        });
        let message = self.message.clone().unwrap_or_else(|| {
            t(if optional {
                "appUpdate.optionalMessage"
            } else {
                "appUpdate.requiredMessage"
            })
        });
        Presentation {
            visit: self.visit.clone(),
            kind: self.kind,
            title,
            version_line: self.version.clone(),
            changelog: changes(&message),
            update: Button {
                name: t("appUpdate.updateNowButton"),
                action: Action::UpdateNow,
                disabled: self.disabled(),
            },
            later: optional.then(|| Button {
                name: t("appUpdate.laterButton"),
                action: Action::Later,
                disabled: false,
            }),
            initial_index: self.initial_index,
            pan_down_to_close: optional,
            handle_panning: optional,
            backdrop_press: if optional {
                BackdropPress::Close
            } else {
                BackdropPress::None
            },
        }
    }

    fn event(&mut self, event: Event, clock: Option<&dyn Fn() -> String>) -> Vec<Effect> {
        let mut effects = Vec::new();
        let defer = || {
            clock.map(|now| {
                Effect::Deferred(Deferral {
                    visit: self.visit.clone(),
                    prompted_at_iso: now(),
                })
            })
        };
        let optional = self.kind == Kind::Optional;
        match event {
            Event::Open => effects.push(Effect::SnapTo(0)),
            Event::Close if optional => effects.push(Effect::Close),
            Event::IndexChanged(-1) => {
                if self.opened && optional && !self.handled {
                    effects.extend(defer());
                }
                self.opened = false;
                self.handled = false;
            }
            Event::IndexChanged(index) if index >= 0 => self.opened = true,
            Event::Press(Action::Later) if optional => {
                self.handled = true;
                effects.extend(defer());
                effects.push(Effect::Close);
            }
            Event::Press(Action::UpdateNow) if !self.disabled() => {
                effects.push(match &self.destination {
                    Destination::Trusted(target) => Effect::OpenStore(StoreIntent {
                        visit: self.visit.clone(),
                        target: target.clone(),
                    }),
                    Destination::Missing => Effect::Alert(Alert::MissingStore),
                    Destination::Refused => Effect::Alert(Alert::OpenFailed),
                });
            }
            _ => {}
        }
        effects
    }
}

#[derive(Debug)]
pub struct Failed;

pub struct Load(Arc<()>);

pub struct PreferenceRead<C> {
    load: Load,
    config: C,
    prompt: Prompt,
    preview: bool,
}

pub struct UpdateSheet<C> {
    mounted: bool,
    loading: bool,
    pending: Option<Arc<()>>,
    config: Option<C>,
    sheet: Option<Sheet>,
}

impl<C> Default for UpdateSheet<C> {
    fn default() -> Self {
        Self {
            mounted: true,
            loading: true,
            pending: None,
            config: None,
            sheet: None,
        }
    }
}

impl<C> UpdateSheet<C> {
    pub fn loading(&self) -> bool {
        self.loading
    }

    pub fn config(&self) -> Option<&C> {
        self.config.as_ref()
    }

    pub fn presentation(&self, translate: impl Fn(&str) -> String) -> Option<Presentation> {
        Some(self.sheet.as_ref()?.presentation(translate))
    }

    pub fn begin(&mut self) -> Option<Load> {
        if !self.mounted {
            return None;
        }
        let load = Load(Arc::new(()));
        self.pending = Some(load.0.clone());
        Some(load)
    }

    fn current(&self, load: &Load) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|p| Arc::ptr_eq(p, &load.0))
    }

    fn done(&mut self) {
        self.pending = None;
        self.loading = false;
    }

    /// Only an optional suggestion waits for the last deferral time.
    pub fn evaluated(
        &mut self,
        load: Load,
        result: Result<(C, Option<Prompt>), Failed>,
        optional_preview: bool,
    ) -> Option<PreferenceRead<C>> {
        if !self.current(&load) {
            return None;
        }
        if let Ok((config, prompt)) = result {
            match prompt {
                Some(prompt) if prompt.kind == Kind::Optional => {
                    return Some(PreferenceRead {
                        load,
                        config,
                        prompt,
                        preview: optional_preview,
                    });
                }
                other => {
                    self.config = Some(config);
                    self.sheet = other.map(|prompt| Sheet::new(prompt, false));
                }
            }
        }
        self.done();
        None
    }

    pub fn preference_read(
        &mut self,
        read: PreferenceRead<C>,
        last: Result<Option<&str>, Failed>,
        now_ms: i64,
    ) {
        if !self.current(&read.load) {
            return;
        }
        if let Ok(last) = last {
            let show = read.preview
                || should_show_optional_prompt(last, read.prompt.remind_after_hours, now_ms);
            self.config = Some(read.config);
            self.sheet = show.then(|| Sheet::new(read.prompt, read.preview));
        }
        self.done();
    }

    fn active(&self, visit: &Visit) -> bool {
        self.sheet
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(&s.visit.0, &visit.0))
    }

    /// Supply the current ISO time only when deferral is supported.
    pub fn event(
        &mut self,
        visit: &Visit,
        event: Event,
        now_iso: Option<&dyn Fn() -> String>,
    ) -> Vec<Effect> {
        match &mut self.sheet {
            Some(sheet) if Arc::ptr_eq(&sheet.visit.0, &visit.0) => sheet.event(event, now_iso),
            _ => Vec::new(),
        }
    }

    /// A failed preference write still dismisses this optional prompt.
    pub fn deferred(&mut self, write: Deferral, _result: Result<(), Failed>) {
        if self.active(&write.visit)
            && self
                .sheet
                .as_ref()
                .is_some_and(|s| s.kind == Kind::Optional)
        {
            self.sheet = None;
        }
    }

    pub fn store_finished(&self, intent: StoreIntent, result: Result<(), Failed>) -> Option<Alert> {
        (self.active(&intent.visit) && result.is_err()).then_some(Alert::OpenFailed)
    }

    pub fn unmount(&mut self) {
        self.mounted = false;
        self.config = None;
        self.sheet = None;
        self.done();
    }
}
