//! Fields and picker state for the add, reuse and edit screens.

pub mod assignment;
pub mod attachments;
mod labels;
pub mod medication;
mod prefill;
pub mod reminders;

use super::{Back, Editor, Effects, Form, Mode, Pending, Stop, Target, companion_key, task_key};
use crate::task_record::{Date, Fields, Host, Value, json};
use labels::breadcrumb;
use prefill::{blank, due};

#[derive(Clone, Copy)]
pub enum Route<'a> {
    Add {
        date: Option<&'a str>,
    },
    Reuse {
        task: &'a str,
        date: Option<&'a str>,
    },
    Edit {
        task: &'a str,
        home: bool,
    },
}

#[derive(Clone, Copy)]
pub struct Companion<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub category: &'a str,
    pub image: Option<&'a str>,
}

pub struct Profile<'a> {
    pub companions: &'a [Companion<'a>],
    pub selected: Option<&'a str>,
    pub user: Option<&'a str>,
    pub parent: Option<&'a str>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    Select(String),
    People {
        id: String,
        name: Option<String>,
        image: Option<String>,
    },
    Discard,
    Return(Back),
}

pub enum Action<'a> {
    Field(&'a str, Value),
    Picker(&'a str, bool),
    Choose(Value),
    Select(Option<&'a str>),
    Validate,
    Back { can_pop: bool },
    Reset,
}

const PICKERS: [&str; 4] = ["date", "time", "startDate", "endDate"];

pub struct Screen<'a, 'store, E> {
    editor: &'a Editor<'store, E>,
    profile: Profile<'a>,
    route: Route<'a>,
    companion: Option<String>,
    selected: Option<String>,
    values: Value,
    choice: Option<Value>,
    errors: Fields,
    initial: Date,
    dirty: bool,
    pickers: [bool; 4],
    reminders: Option<reminders::Controls>,
    documents: attachments::Controls,
    people: assignment::People,
    reassigned: bool,
    prefilled: bool,
    missing: bool,
}

fn companion<'a>(profile: &Profile<'a>, id: Option<&str>) -> Option<Companion<'a>> {
    profile
        .companions
        .iter()
        .find(|c| Some(c.id) == id)
        .copied()
}

impl<'a, 'store, E: Effects> Screen<'a, 'store, E> {
    /// Apply returned selection and co-parent requests in order on the owner thread.
    pub fn mount(
        editor: &'a Editor<'store, E>,
        profile: Profile<'a>,
        route: Route<'a>,
    ) -> Result<(Self, Vec<Effect>), Stop> {
        editor.current()?;
        let initial = editor.effects.now();
        let mut screen = Self {
            editor,
            selected: profile.selected.filter(|s| !s.is_empty()).map(String::from),
            route,
            profile,
            values: blank(&initial),
            initial,
            companion: None,
            choice: None,
            errors: Fields::new(),
            dirty: false,
            pickers: [false; 4],
            reminders: None,
            documents: attachments::Controls::default(),
            people: assignment::People::default(),
            reassigned: false,
            prefilled: false,
            missing: false,
        };
        let mut effects = vec![];
        if !matches!(route, Route::Edit { .. }) {
            if let Some(id) = screen.selected.as_deref() {
                screen.load(id.to_owned(), &mut effects)?;
            } else if let Some(first) = screen.profile.companions.first() {
                screen.select(first.id, &mut effects)?;
            }
            if let Route::Add { date: Some(text) } = route
                && let Some(day) = due(editor.effects, text)
            {
                screen.day(day);
            }
        }
        screen.receive(&mut effects)?;
        Ok((screen, effects))
    }

    fn select(&mut self, id: &str, effects: &mut Vec<Effect>) -> Result<(), Stop> {
        if !companion_key(id) {
            return Err(Stop::MissingCompanion);
        }
        self.selected = Some(id.into());
        effects.push(Effect::Select(id.into()));
        Ok(())
    }

    fn load(&mut self, id: String, effects: &mut Vec<Effect>) -> Result<(), Stop> {
        if !companion_key(&id) {
            return Err(Stop::MissingCompanion);
        }
        let pet = companion(&self.profile, Some(&id));
        effects.push(Effect::People {
            id: id.clone(),
            name: pet.map(|p| p.name.to_owned()),
            image: pet.and_then(|p| p.image).map(String::from),
        });
        if self.companion.is_some()
            && self.values["assignedTo"]
                .as_str()
                .is_some_and(|id| !id.is_empty())
        {
            self.reassigned = true;
        }
        self.people = assignment::People::default();
        self.companion = Some(id);
        Ok(())
    }

    fn settle(&mut self, effects: &mut Vec<Effect>) -> Result<(), Stop> {
        if !self.editing() {
            if let Some(id) = self.selected.clone()
                && self.companion.as_ref() != Some(&id)
            {
                self.load(id, effects)?;
            }
            if let Some(id) = self
                .profile
                .parent
                .or(self.profile.user)
                .filter(|s| !s.is_empty())
                && self.values["assignedTo"].as_str().is_none_or(str::is_empty)
            {
                self.write("assignedTo", json!(id));
            }
        }
        Ok(())
    }

    fn editing(&self) -> bool {
        matches!(self.route, Route::Edit { .. })
    }

    /// Call when the selected task is replaced, including after a delayed fetch.
    pub fn refresh(&mut self) -> Result<Vec<Effect>, Stop> {
        self.editor.current()?;
        if self.editor.closed.get() {
            return Err(Stop::Unavailable);
        }
        let mut effects = Vec::new();
        self.receive(&mut effects)?;
        Ok(effects)
    }

    fn receive(&mut self, effects: &mut Vec<Effect>) -> Result<(), Stop> {
        let id = match self.route {
            Route::Edit { task, .. } => task,
            Route::Reuse { task, .. } if !self.prefilled => task,
            _ => return self.settle(effects),
        };
        if !task_key(id) {
            return Err(Stop::Unavailable);
        }
        self.missing = self.editing();
        let store = self.editor.tasks.borrow();
        let mut matching = store.items().iter().filter(|t| t.fields()["id"] == id);
        let Some(row) = matching.next() else {
            return self.settle(effects);
        };
        let pet = row.fields()["companionId"]
            .as_str()
            .filter(|c| companion_key(c))
            .ok_or(Stop::Unavailable)?;
        if matching.next().is_some() {
            return Err(Stop::Unavailable);
        }
        if let Route::Reuse { date, .. } = self.route {
            self.documents = attachments::Controls::default();
            self.reuse(row, date)?;
            self.select(pet, effects)?;
            self.prefilled = true;
        } else {
            if self.companion.as_deref().is_some_and(|old| old != pet) {
                return Err(Stop::Unavailable);
            }
            self.documents = attachments::Controls::default();
            self.values = row
                .edit_fields(self.editor.effects)
                .map_err(|_| Stop::InvalidChoice)?;
            self.errors.clear();
            self.missing = false;
            self.reassigned = false;
            if self.companion.is_none() {
                self.load(pet.to_owned(), effects)?;
            }
        }
        self.settle(effects)
    }

    fn write(&mut self, key: &str, v: Value) {
        self.values[key] = v;
        self.dirty = true;
        self.errors.remove(key);
    }

    fn day(&mut self, day: Date) {
        self.write("date", json!(day));
        self.write("startDate", json!(day));
    }

    fn choose(&mut self, choice: Value) {
        let now = self.editor.effects.now();
        let category = choice["category"].as_str().unwrap_or_default();
        self.write("category", choice["category"].clone());
        self.write("title", choice["label"].clone());
        for key in [
            "subcategory",
            "chronicConditionType",
            "parasitePreventionType",
        ] {
            self.write(key, json!(choice[key].as_str().filter(|v| !v.is_empty())));
        }
        for (group, key) in [
            ("health", "healthTaskType"),
            ("hygiene", "hygieneTaskType"),
            ("dietary", "dietaryTaskType"),
        ] {
            self.write(
                key,
                json!(
                    choice["taskType"]
                        .as_str()
                        .filter(|v| category == group && !v.is_empty())
                ),
            );
        }
        if self.values["healthTaskType"] != "give-medication" {
            self.write("medicineName", json!(""));
            self.write("medicineType", Value::Null);
            self.write("dosages", json!([]));
            self.write("medicationFrequency", Value::Null);
            self.write("startDate", json!(now));
            self.write("endDate", Value::Null);
        } else {
            for key in [
                "medicineName",
                "medicineType",
                "dosages",
                "medicationFrequency",
                "startDate",
            ] {
                self.errors.remove(key);
            }
        }
        if self.values["healthTaskType"] == "take-observational-tool" {
            self.errors.remove("observationalTool");
        } else {
            self.write("observationalTool", Value::Null);
        }
        self.choice = Some(choice);
    }

    fn form(&self) -> Result<Form, Stop> {
        serde_json::from_value(self.values.clone()).map_err(|_| Stop::InvalidChoice)
    }

    fn current(&self) -> Result<(), Stop> {
        self.editor.current()?;
        if self.editor.closed.get() || self.missing {
            return Err(Stop::Unavailable);
        }
        if self.editor.busy.get() {
            return Err(Stop::Busy);
        }
        Ok(())
    }

    fn back(&self, can_pop: bool) -> Effect {
        match self.route {
            Route::Edit { home, .. } if !can_pop => {
                Effect::Return(if home { Back::Home } else { Back::Tasks })
            }
            Route::Add { .. } | Route::Reuse { .. } if self.dirty => Effect::Discard,
            _ => Effect::Return(Back::Pop),
        }
    }

    fn change(&mut self, key: &str, v: Value) -> Result<(), Stop> {
        if self.values.get(key).is_none() && !matches!(key, "dietaryTaskType" | "hygieneTaskType") {
            return Err(Stop::InvalidChoice);
        }
        if (key == "additionalNote" && !v.is_string())
            || (key == "assignedTo"
                && !v.is_null()
                && !v.as_str().is_some_and(|id| self.selectable(id)))
        {
            return Err(Stop::InvalidChoice);
        }
        let old = std::mem::replace(&mut self.values[key], v);
        if self.form().is_err() {
            self.values[key] = old;
            return Err(Stop::InvalidChoice);
        }
        if key == "assignedTo" {
            self.reassigned = !self.values[key].is_null();
        }
        self.errors.remove(key);
        self.dirty = true;
        Ok(())
    }

    pub fn apply(&mut self, action: Action<'_>) -> Result<Vec<Effect>, Stop> {
        self.current()?;
        let mut effects = vec![];
        match action {
            Action::Field("attachments", _) => return Err(Stop::InvalidChoice),
            Action::Field("attachDocuments", value) => {
                self.attachment(attachments::Action::Enable(
                    value.as_bool().ok_or(Stop::InvalidChoice)?,
                ))?;
            }
            Action::Field(key, value) => self.change(key, value)?,
            Action::Picker(name, open) => {
                let ix = PICKERS
                    .iter()
                    .position(|k| *k == name)
                    .ok_or(Stop::InvalidChoice)?;
                self.pickers[ix] = open;
            }
            Action::Choose(choice)
                if !self.editing()
                    && choice["label"].is_string()
                    && matches!(
                        choice["category"].as_str(),
                        Some("health" | "hygiene" | "dietary" | "custom")
                    ) =>
            {
                self.choose(choice)
            }
            Action::Select(pet) if !self.editing() => {
                if let Some(id) = pet.filter(|v| !v.is_empty()) {
                    if companion(&self.profile, Some(id)).is_none() {
                        return Err(Stop::MissingCompanion);
                    }
                    if self.selected.as_deref() != Some(id) {
                        if self.documents.busy() {
                            return Err(Stop::Busy);
                        }
                        if self.values["attachments"]
                            .as_array()
                            .is_some_and(|files| !files.is_empty())
                        {
                            return Err(Stop::Alert {
                                title: "Attached documents",
                                message: "Remove the documents before choosing another pet.".into(),
                                saved: false,
                            });
                        }
                        self.documents = attachments::Controls::default();
                    }
                    self.select(id, &mut effects)?;
                }
            }
            Action::Validate => {
                let mode = if self.editing() {
                    Mode::Edit
                } else {
                    Mode::Add {
                        selected: self.choice.is_some(),
                    }
                };
                self.errors = self.form()?.validate(mode, self.editor.effects);
            }
            Action::Back { can_pop } => effects.push(self.back(can_pop)),
            Action::Reset => {
                self.documents = attachments::Controls::default();
                self.values = blank(&self.initial);
                self.dirty = false;
                self.reassigned = false;
                self.errors.clear();
                self.pickers.fill(false);
            }
            _ => return Err(Stop::InvalidChoice),
        }
        self.settle(&mut effects)?;
        Ok(effects)
    }

    /// Hand off a validated snapshot to the single-use confirmation workflow.
    pub fn prepare(&mut self, delete: bool) -> Result<Pending<'a, 'store, E>, Stop> {
        self.current()?;
        if !delete && self.documents.busy() {
            return Err(Stop::Busy);
        }
        let target = match self.route {
            Route::Edit { task, .. } => {
                let companion = self.companion.as_deref().ok_or(Stop::MissingCompanion)?;
                if delete {
                    Target::Delete { task, companion }
                } else {
                    Target::Edit { task, companion }
                }
            }
            _ if delete => return Err(Stop::InvalidChoice),
            _ => Target::New {
                companion: self.selected.as_deref(),
                selected: self.choice.is_some(),
            },
        };
        let form = if delete {
            Form::default()
        } else {
            self.form()?
        };
        if !delete
            && self.reassigned
            && form
                .assigned_to
                .as_deref()
                .is_some_and(|id| !self.selectable(id))
        {
            return Err(Stop::InvalidChoice);
        }
        let pending = self.editor.prepare(target, form);
        self.errors.clear();
        if let Err(Stop::Fields(Value::Object(errors))) = &pending {
            self.errors.clone_from(errors);
        }
        pending
    }

    pub fn view(&self) -> Result<Value, Stop> {
        self.editor.current()?;
        if self.editor.closed.get() {
            return Err(Stop::Unavailable);
        }
        let kind = companion(&self.profile, self.companion.as_deref())
            .map(|pet| pet.category)
            .filter(|s| !s.is_empty())
            .unwrap_or("dog");
        let open: Vec<_> = PICKERS
            .into_iter()
            .zip(self.pickers)
            .filter_map(|(name, on)| on.then_some(name))
            .collect();
        let mut view = json!({"companionType":kind,"selected":self.selected,
            "visible":!self.missing,"dirty":self.dirty,"pickers":open});
        if !self.missing {
            view["fields"] = self.values.clone();
            view["errors"] = Value::Object(self.errors.clone());
            view["mode"] = json!(match self.values["healthTaskType"].as_str() {
                Some("give-medication") => "medication",
                Some("take-observational-tool") => "observationalTool",
                _ => "simple",
            });
            view["disabled"] = json!(
                self.editor.busy.get()
                    || self.editor.tasks.borrow().loading()
                    || !self.editing() && self.choice.is_none()
            );
            if !self.editing() {
                view["selection"] = json!(self.choice);
                if let Some(choice) = &self.choice {
                    view["breadcrumb"] = json!(breadcrumb(choice));
                }
            }
        }
        Ok(view)
    }
}
