use serde::Serialize;
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Weight {
    Kg,
    Lbs,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Distance {
    Km,
    Mi,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Currency {
    Eur,
    Usd,
}

impl Currency {
    fn supported(code: &str) -> Option<Self> {
        match code.to_uppercase().as_str() {
            "EUR" => Some(Self::Eur),
            "USD" => Some(Self::Usd),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Eur => "EUR €",
            Self::Usd => "USD $",
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Scheme {
    Light,
    Dark,
}

impl Scheme {
    pub fn resolve(name: Option<&str>) -> Self {
        if name == Some("dark") {
            Self::Dark
        } else {
            Self::Light
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    En,
    Es,
}

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "type", content = "payload")]
pub enum Action {
    #[serde(rename = "preferences/setWeightOverride")]
    Weight(Option<Weight>),
    #[serde(rename = "preferences/setDistanceOverride")]
    Distance(Option<Distance>),
    #[serde(rename = "preferences/setCurrencyOverride")]
    Currency(Option<Currency>),
    #[serde(rename = "theme/setTheme")]
    Theme(Mode),
    #[serde(rename = "theme/toggleTheme")]
    Toggle,
    #[serde(rename = "theme/updateSystemTheme")]
    System(Scheme),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Invalid {
    Snapshot,
    ProfileCurrency,
    CurrencyLabel,
    Language,
}

// Persisted selections may contain values that are no longer offered.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Overrides {
    weight_override: Value,
    distance_override: Value,
    currency_override: Value,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Appearance {
    is_dark: Value,
    theme: Value,
}

/// Only explicit choices and appearance state are saved. Account defaults stay live.
#[derive(Serialize)]
pub struct Snapshot {
    preferences: Overrides,
    theme: Appearance,
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    pub measurement_system: &'static str,
    pub weight_unit: Value,
    pub distance_unit: Value,
    pub currency: Value,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Theme<'a> {
    pub theme: Scheme,
    pub is_dark: &'a Value,
    pub theme_mode: &'a Value,
    pub dark_mode_locked: bool,
}

impl Snapshot {
    fn hydrate(scheme: Scheme, saved: Option<&Value>) -> Result<Self, Invalid> {
        let empty = json!({});
        let value = saved.unwrap_or(&empty);
        let prefs = value.get("preferences").unwrap_or(&empty);
        let theme = value.get("theme").unwrap_or(&empty);
        if !value.is_object() || !prefs.is_object() || !theme.is_object() {
            return Err(Invalid::Snapshot);
        }
        Ok(Self {
            preferences: Overrides {
                weight_override: prefs["weightOverride"].clone(),
                distance_override: prefs["distanceOverride"].clone(),
                currency_override: prefs["currencyOverride"].clone(),
            },
            theme: Appearance {
                is_dark: theme
                    .get("isDark")
                    .cloned()
                    .unwrap_or_else(|| json!(matches!(scheme, Scheme::Dark))),
                theme: theme
                    .get("theme")
                    .cloned()
                    .unwrap_or_else(|| json!(Mode::System)),
            },
        })
    }

    /// The country name determines the system even when individual units differ.
    pub fn select(
        &self,
        country: Option<&str>,
        profile_currency: &Value,
    ) -> Result<Selection, Invalid> {
        let imperial = matches!(country, Some("United States" | "Myanmar" | "Liberia"));
        let prefs = &self.preferences;
        let currency = if prefs.currency_override.is_null() {
            match profile_currency {
                Value::Null => Value::Null,
                Value::String(code) => json!(Currency::supported(code)),
                _ => return Err(Invalid::ProfileCurrency),
            }
        } else {
            prefs.currency_override.clone()
        };
        let unit = |value: &Value, default: &str| {
            if value.is_null() {
                json!(default)
            } else {
                value.clone()
            }
        };
        Ok(Selection {
            measurement_system: if imperial { "imperial" } else { "metric" },
            weight_unit: unit(&prefs.weight_override, "kg"),
            distance_unit: unit(&prefs.distance_override, if imperial { "mi" } else { "km" }),
            currency: if truthy(&currency) {
                currency
            } else if imperial {
                json!(Currency::Usd)
            } else {
                json!(Currency::Eur)
            },
        })
    }

    pub fn theme(&self) -> Theme<'_> {
        Theme {
            theme: if truthy(&self.theme.is_dark) {
                Scheme::Dark
            } else {
                Scheme::Light
            },
            is_dark: &self.theme.is_dark,
            theme_mode: &self.theme.theme,
            dark_mode_locked: false,
        }
    }

    fn dispatch(&mut self, action: Action, host: &mut impl Host) {
        host.dispatched(action);
        let prefs = &mut self.preferences;
        let style = &mut self.theme;
        match action {
            Action::Weight(value) => prefs.weight_override = json!(value),
            Action::Distance(value) => prefs.distance_override = json!(value),
            Action::Currency(value) => prefs.currency_override = json!(value),
            Action::Theme(mode) => {
                style.theme = json!(mode);
                let dark = match mode {
                    Mode::System => matches!(host.scheme(), Scheme::Dark),
                    Mode::Light => false,
                    Mode::Dark => true,
                };
                style.is_dark = json!(dark);
            }
            Action::Toggle => {
                let dark = !truthy(&style.is_dark);
                style.theme = json!(if dark { Mode::Dark } else { Mode::Light });
                style.is_dark = json!(dark);
            }
            Action::System(scheme) if style.theme == "system" => {
                style.is_dark = json!(matches!(scheme, Scheme::Dark));
            }
            Action::System(_) => {}
        }
    }
}

#[derive(Serialize)]
pub struct OptionLabel {
    pub label: String,
    pub value: &'static str,
}

#[derive(Serialize)]
pub struct Segments {
    #[serde(rename = "testID")]
    pub test_id: &'static str,
    pub label: String,
    pub options: Vec<OptionLabel>,
    pub value: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrencyField {
    pub label: String,
    pub value: String,
    pub caption: String,
    pub selected_currency: String,
    pub choices: [Currency; 2],
}

#[derive(Clone, Copy, Serialize)]
pub struct LanguageItem {
    pub id: Language,
    pub label: &'static str,
}

const LANGUAGES: [LanguageItem; 2] = [
    LanguageItem {
        id: Language::En,
        label: "English",
    },
    LanguageItem {
        id: Language::Es,
        label: "Español",
    },
];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LanguageField {
    pub title: String,
    pub items: [LanguageItem; 2],
    pub selected_item: LanguageItem,
    pub mode: &'static str,
    pub has_search: bool,
    pub snap_points: [&'static str; 2],
    pub empty_message: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Screen {
    pub title: String,
    pub show_back_button: bool,
    pub glass: bool,
    pub distance: Segments,
    pub weight: Segments,
    pub currency: CurrencyField,
    pub appearance: Segments,
    pub language: LanguageField,
    pub footnote: String,
}

impl Selection {
    pub fn screen(
        &self,
        theme: &Theme<'_>,
        language: &Value,
        translate: impl Fn(&str) -> String,
    ) -> Result<Screen, Invalid> {
        let code = self.currency.as_str().ok_or(Invalid::CurrencyLabel)?;
        let label = match Currency::supported(code) {
            Some(currency) => currency.label(),
            None => code,
        };
        let language = if truthy(language) {
            language.as_str().ok_or(Invalid::Language)?
        } else {
            "en"
        };
        let spanish = language.split('-').next() == Some("es");
        let segments = |test_id, key, values: &[&'static str], value: &Value| Segments {
            test_id,
            label: translate(key),
            options: values
                .iter()
                .map(|&v| OptionLabel {
                    label: translate(&format!("{key}_{v}")),
                    value: v,
                })
                .collect(),
            value: value.clone(),
            caption: None,
        };
        Ok(Screen {
            title: translate("preferences.title"),
            show_back_button: true,
            glass: false,
            distance: segments(
                "distance-unit-control",
                "preferences.distance",
                &["km", "mi"],
                &self.distance_unit,
            ),
            weight: segments(
                "weight-unit-control",
                "preferences.weight",
                &["kg", "lbs"],
                &self.weight_unit,
            ),
            currency: CurrencyField {
                label: translate("preferences.currency"),
                value: label.to_owned(),
                caption: translate("preferences.currency_caption"),
                selected_currency: code.to_owned(),
                choices: [Currency::Eur, Currency::Usd],
            },
            appearance: Segments {
                caption: Some(translate("preferences.appearance_caption")),
                ..segments(
                    "appearance-control",
                    "preferences.appearance",
                    &["system", "light", "dark"],
                    theme.theme_mode,
                )
            },
            language: LanguageField {
                title: translate("preferences.language"),
                items: LANGUAGES,
                selected_item: LANGUAGES[usize::from(spanish)],
                mode: "select",
                has_search: false,
                snap_points: ["40%", "45%"],
                empty_message: translate("preferences.no_languages_available"),
            },
            footnote: translate("preferences.footnote"),
        })
    }
}

#[derive(Clone)]
pub struct Visit(Arc<()>);

pub trait Host {
    fn scheme(&mut self) -> Scheme;
    /// Report appearance changes for this visit until the returned cleanup runs.
    fn listen(&mut self, visit: Visit) -> Option<Box<dyn FnOnce()>>;
    /// Observe the action before it is applied to the snapshot.
    fn dispatched(&mut self, action: Action);
}

struct Mount {
    visit: Visit,
    remove: Option<Box<dyn FnOnce()>>,
}

impl Drop for Mount {
    fn drop(&mut self) {
        if let Some(remove) = self.remove.take() {
            remove();
        }
    }
}

pub enum Event {
    Dispatch(Action),
    Back { can_go_back: bool },
    CurrencyPressed { attached: bool },
    LanguagePressed { attached: bool },
    SaveLanguage(Option<Language>),
    LanguageFinished { success: bool },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Effect {
    GoBack,
    OpenCurrency,
    OpenLanguage,
    ChangeLanguage(Language),
    LanguageWarning,
}

pub struct Preferences {
    snapshot: Snapshot,
    mount: Option<Mount>,
}

impl Preferences {
    /// Restore the two saved slices before subscribing to live appearance changes.
    pub fn new(host: &mut impl Host, saved: Option<&Value>) -> Result<Self, Invalid> {
        Ok(Self {
            snapshot: Snapshot::hydrate(host.scheme(), saved)?,
            mount: None,
        })
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    pub fn mount(&mut self, host: &mut impl Host) -> Visit {
        if let Some(mount) = &self.mount {
            return mount.visit.clone();
        }
        let visit = Visit(Arc::new(()));
        self.snapshot.dispatch(Action::System(host.scheme()), host);
        self.mount = Some(Mount {
            visit: visit.clone(),
            remove: host.listen(visit.clone()),
        });
        visit
    }

    pub fn unmount(&mut self) {
        self.mount = None;
    }

    /// Events from a previous visit cannot change the current selections.
    pub fn event(&mut self, host: &mut impl Host, visit: &Visit, event: Event) -> Option<Effect> {
        if !Arc::ptr_eq(&self.mount.as_ref()?.visit.0, &visit.0) {
            return None;
        }
        match event {
            Event::Dispatch(action) => {
                self.snapshot.dispatch(action, host);
                None
            }
            Event::Back { can_go_back: true } => Some(Effect::GoBack),
            Event::CurrencyPressed { attached: true } => Some(Effect::OpenCurrency),
            Event::LanguagePressed { attached: true } => Some(Effect::OpenLanguage),
            Event::SaveLanguage(Some(language)) => Some(Effect::ChangeLanguage(language)),
            Event::LanguageFinished { success: false } => Some(Effect::LanguageWarning),
            _ => None,
        }
    }
}
