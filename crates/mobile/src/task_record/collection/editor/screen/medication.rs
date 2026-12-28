//! Medication controls on the task form. Closing the sheet discards unsaved doses.

use super::{Date, Effects, Host, Screen, Stop, Value, json};
use crate::task_record::{draft::initial::clock_today, parse, parts};

pub use crate::task_record::calendar::Platform;

#[derive(Clone, Copy)]
pub enum Menu {
    Type,
    Frequency,
}

const TYPES: &[(&str, &str)] = &[
    ("tablets-pills", "Tablets/Pills"),
    ("capsule", "Capsule"),
    ("liquids", "Liquids"),
    ("topical-medicine", "Topical medicine"),
    ("injection", "Injection"),
    ("inhales", "Inhales"),
    ("patches", "Patches"),
    ("suppositories", "Suppositories"),
    ("sprinkle-capsules", "Sprinkle Capsules"),
];
const FREQUENCIES: &[(&str, &str)] = &[
    ("once", "Once"),
    ("daily", "Daily"),
    ("weekly", "Weekly"),
    ("monthly", "Monthly"),
];

impl Menu {
    fn field(self) -> &'static str {
        match self {
            Self::Type => "medicineType",
            Self::Frequency => "medicationFrequency",
        }
    }
    fn items(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Type => TYPES,
            Self::Frequency => FREQUENCIES,
        }
    }
    fn view(self, values: &Value) -> Value {
        let (title, search) = match self {
            Self::Type => ("Medication type", true),
            Self::Frequency => ("Medication frequency", false),
        };
        let items: Vec<_> = self
            .items()
            .iter()
            .map(|(id, label)| json!({"id":id,"label":label}))
            .collect();
        let selected = values[self.field()]
            .as_str()
            .filter(|v| !v.is_empty())
            .map(|id| {
                let label = self
                    .items()
                    .iter()
                    .find(|(k, _)| *k == id)
                    .map_or(id, |(_, l)| l);
                json!({"id":id,"label":label})
            });
        json!({"title":title,"hasSearch":search,"items":items,"selectedItem":selected})
    }
}

pub enum Action<'a> {
    Select(Menu, Option<&'a str>),
    Start,
    End,
    Open,
    Add,
    Rename(&'a str, &'a str),
    Remove(&'a str),
    EditTime(&'a str),
    Roll(Date),
    Done,
    Cancel,
    Save,
    Dismiss,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    OpenDosage,
    SavedDosage,
    CloseSheet,
}

#[derive(Clone, Copy)]
enum Target {
    Start,
    End,
    Time(usize),
}
struct Picker {
    target: Target,
    value: Date,
}

fn day(host: &impl Host, value: &Value) -> Option<String> {
    let date = parse(host, value.as_str()?)?;
    let (text, _) = parts(&host.local_clock(&date));
    let (year, md) = text.split_at(text.len() - 6);
    let month: usize = md[1..3].parse().expect("calendar month");
    let name = [
        "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
    ][month - 1];
    Some(format!("{}-{name}-{year}", &md[4..]))
}

fn instant(host: &impl Host, row: &Value) -> Option<Date> {
    let time = row["time"].as_str()?;
    if time.contains('T') {
        parse(host, time)
    } else {
        clock_today(host, &host.now(), Some(time)).ok().flatten()
    }
}

fn time_label(host: &impl Host, row: &Value) -> String {
    let Some(date) = instant(host, row) else {
        return "Invalid time".into();
    };
    let clock = host.local_clock(&date);
    let (_, time) = parts(&clock);
    let hour: u8 = time[..2].parse().expect("clock hour");
    let suffix = if hour < 12 { "AM" } else { "PM" };
    format!("{}:{} {suffix}", (hour + 11) % 12 + 1, &time[3..5])
}

/// The form cannot be submitted or rebound to another task while its controls are borrowed.
pub struct Medication<'ui, 'a, 'store, E> {
    screen: &'ui mut Screen<'a, 'store, E>,
    platform: Platform,
    draft: Option<Vec<Value>>,
    picker: Option<Picker>,
}

impl<'a, 'store, E: Effects> Screen<'a, 'store, E> {
    pub fn medication(
        &mut self,
        platform: Platform,
    ) -> Result<Medication<'_, 'a, 'store, E>, Stop> {
        self.current()?;
        if self.values["healthTaskType"] != "give-medication" {
            return Err(Stop::InvalidChoice);
        }
        Ok(Medication {
            screen: self,
            platform,
            draft: None,
            picker: None,
        })
    }
}

fn position(rows: &[Value], id: &str) -> Result<usize, Stop> {
    let mut matching = rows.iter().enumerate().filter(|(_, r)| r["id"] == id);
    match (matching.next(), matching.next()) {
        (Some((index, _)), None) if !id.is_empty() => Ok(index),
        _ => Err(Stop::InvalidChoice),
    }
}

impl<E: Effects> Medication<'_, '_, '_, E> {
    pub fn apply(&mut self, action: Action<'_>) -> Result<Option<Effect>, Stop> {
        self.screen.current()?;
        if let Some(picker) = &mut self.picker {
            let target = picker.target;
            let chosen = match action {
                Action::Cancel => None,
                Action::Roll(time) if self.platform == Platform::Ios => {
                    picker.value = time;
                    return Ok(None);
                }
                Action::Roll(time) => Some(time),
                Action::Done if self.platform == Platform::Ios => Some(picker.value.clone()),
                _ => return Err(Stop::InvalidChoice),
            };
            if let Some(value) = chosen {
                self.commit_time(target, value)?
            }
            self.picker = None;
            return Ok(None);
        }
        if self.draft.is_some() {
            return self.edit(action);
        }
        match action {
            Action::Select(menu, Some(id)) if menu.items().iter().any(|(key, _)| *key == id) => {
                self.screen.change(menu.field(), json!(id))?;
                return Ok(Some(Effect::CloseSheet));
            }
            Action::Select(_, None) => {}
            Action::Start => self.open_day("startDate", Target::Start),
            Action::End if self.screen.values["medicationFrequency"] != "once" => {
                self.open_day("endDate", Target::End)
            }
            Action::Open => {
                let rows = self.screen.values["dosages"]
                    .as_array()
                    .ok_or(Stop::InvalidChoice)?;
                self.draft = Some(rows.clone());
                return Ok(Some(Effect::OpenDosage));
            }
            _ => return Err(Stop::InvalidChoice),
        }
        Ok(None)
    }

    fn open_day(&mut self, key: &str, target: Target) {
        let value = self.screen.values[key]
            .as_str()
            .and_then(|s| parse(self.screen.editor.effects, s))
            .unwrap_or_else(|| self.screen.initial.clone());
        self.picker = Some(Picker { target, value });
    }

    fn commit_time(&mut self, target: Target, value: Date) -> Result<(), Stop> {
        match target {
            Target::Start => self.screen.change("startDate", json!(value))?,
            Target::End => self.screen.change("endDate", json!(value))?,
            Target::Time(index) => {
                self.draft.as_mut().expect("picker belongs to open sheet")[index]["time"] =
                    json!(value)
            }
        }
        Ok(())
    }

    fn edit(&mut self, action: Action<'_>) -> Result<Option<Effect>, Stop> {
        let host = self.screen.editor.effects;
        let rows = self.draft.as_mut().expect("open dosage sheet");
        match action {
            Action::Add => {
                let now = host.now();
                let base = format!("dosage_{}", now.unix_ms());
                let mut id = base.clone();
                let mut suffix = 1;
                while rows.iter().any(|d| d["id"] == id) {
                    id = format!("{base}-{suffix}");
                    suffix += 1;
                }
                rows.push(json!({
                    "id": id, "label": format!("Dose {}", rows.len() + 1), "time": now
                }));
            }
            Action::Remove(id) => {
                rows.remove(position(rows, id)?);
            }
            Action::Rename(id, name) => {
                let index = position(rows, id)?;
                rows[index]["label"] = json!(name);
            }
            Action::EditTime(id) => {
                let index = position(rows, id)?;
                let value = instant(host, &rows[index]).ok_or(Stop::InvalidChoice)?;
                self.picker = Some(Picker {
                    target: Target::Time(index),
                    value,
                });
            }
            Action::Dismiss => {
                self.draft = None;
                return Ok(Some(Effect::CloseSheet));
            }
            Action::Save => {
                self.screen.change("dosages", Value::Array(rows.clone()))?;
                self.draft = None;
                return Ok(Some(Effect::SavedDosage));
            }
            _ => return Err(Stop::InvalidChoice),
        }
        Ok(None)
    }

    pub fn view(&self) -> Result<Value, Stop> {
        self.screen.current()?;
        let host = self.screen.editor.effects;
        let fields = &self.screen.values;
        let saved = fields["dosages"].as_array().ok_or(Stop::InvalidChoice)?;
        let count = match saved.len() {
            0 => None,
            1 => Some("1 dosage".to_string()),
            n => Some(format!("{n} dosages")),
        };
        let cards: Vec<_> = saved
            .iter()
            .map(|dose| {
                let time = time_label(host, dose);
                let label = dose["label"].as_str().unwrap_or_default();
                json!({
                    "id": dose["id"], "label": label, "time": time,
                    "accessibilityRole": "button",
                    "accessibilityLabel": format!("{label}, {time}")
                })
            })
            .collect();

        let rows = self.draft.as_ref().map(|draft| {
            draft.iter().map(|dose| {
                let time = time_label(host, dose);
                json!({
                    "id": dose["id"], "label": dose["label"], "time": time,
                    "accessibilityRole": "button", "accessibilityLabel": format!("Time, {time}"),
                    "removeLabel": "Remove dose"
                })
            }).collect::<Vec<_>>()
        });
        let picker = self.picker.as_ref().map(|p| {
            let ios = self.platform == Platform::Ios;
            let time = matches!(p.target, Target::Time(_));
            json!({
                "value": p.value, "mode": if time { "time" } else { "date" },
                "display": if ios { "spinner" } else { "default" },
                "locale": (time && ios).then_some("en-US")
            })
        });
        let show_end = fields["medicationFrequency"] != "once";
        Ok(json!({
            "menus": [Menu::Type.view(fields), Menu::Frequency.view(fields)],
            "fields": fields, "dirty": self.screen.dirty,
            "start": day(host, &fields["startDate"]),
            "end": show_end.then(|| day(host, &fields["endDate"])),
            "showEnd": show_end, "count": count, "cards": cards, "addLabel": "Add dose",
            "rows": rows, "draft": self.draft, "picker": picker
        }))
    }
}
