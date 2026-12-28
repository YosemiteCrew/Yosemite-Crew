//! Reminder and device-calendar controls shared by the task forms.

use super::{Effects, Screen, Stop, Value, json};
use crate::task_record::calendar::{Access, Failed, Platform};

const OFFSETS: [&str; 6] = [
    "5-mins-prior",
    "30-mins-prior",
    "1-hour-prior",
    "12-hours-prior",
    "1-day-prior",
    "3-days-prior",
];

pub struct Calendar {
    pub id: String,
    pub title: String,
    pub source: String,
    pub writable: bool,
}

impl Calendar {
    fn supported(&self, platform: Platform) -> bool {
        let source = self.source.to_lowercase();
        self.writable
            && match platform {
                Platform::Ios => !source.contains("google"),
                Platform::Android => !source.contains("apple") && !source.contains("icloud"),
            }
    }

    fn icon(&self) -> &'static str {
        let source = self.source.to_lowercase();
        let name = self.title.to_lowercase();
        if source.contains("google") || name.contains("google") {
            "google"
        } else if source.contains("icloud") || source.contains("apple") || name.contains("icloud") {
            "icloud"
        } else {
            "calendar"
        }
    }
}

pub enum Action<'a> {
    Mount(Platform),
    Checked(Access),
    Requested(Access),
    Listed(Result<Vec<Calendar>, Failed>),
    Sync(bool),
    Choose(Option<&'a str>),
    Reminder(bool),
    Press(&'a str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Check,
    Request,
    List,
    Close,
}

enum State {
    Checking,
    Requesting,
    Listing,
    Denied,
    Ready(Vec<Calendar>),
}

pub(super) struct Controls {
    platform: Platform,
    state: State,
}

impl Controls {
    fn receive(&mut self, action: Action<'_>) -> Result<Option<Effect>, Stop> {
        self.state = match (&self.state, action) {
            (State::Checking, Action::Checked(Access::Request)) => State::Requesting,
            (State::Checking, Action::Checked(Access::Authorized))
            | (State::Requesting, Action::Requested(Access::Authorized)) => State::Listing,
            (State::Checking, Action::Checked(Access::Unavailable | Access::AddOnly))
            | (
                State::Requesting,
                Action::Requested(Access::Unavailable | Access::AddOnly | Access::Request),
            ) => State::Denied,
            (State::Listing, Action::Listed(result)) => {
                let mut entries = result.unwrap_or_default();
                entries.retain(|c| c.supported(self.platform));
                State::Ready(entries)
            }
            _ => return Err(Stop::InvalidChoice),
        };
        Ok(match self.state {
            State::Requesting => Some(Effect::Request),
            State::Listing => Some(Effect::List),
            _ => None,
        })
    }

    fn calendars(&self) -> &[Calendar] {
        match &self.state {
            State::Ready(items) => items,
            _ => &[],
        }
    }

    fn menu(&self, provider: &Value) -> Value {
        let (items, message) = match &self.state {
            State::Ready(rows) => {
                let options = rows
                    .iter()
                    .map(|c| {
                        json!({
                            "id": c.id, "label": c.title, "icon": c.icon(), "status": "available"
                        })
                    })
                    .collect::<Vec<_>>();
                (options, "No writable calendars found")
            }
            State::Denied => (vec![], "Enable calendar permission to pick a calendar"),
            _ => (
                vec![json!({
                    "id": "loading", "label": "Loading calendars...", "icon": "calendar", "status": "connecting"
                })],
                "Loading calendars...",
            ),
        };
        let selected = provider.as_str().filter(|s| !s.is_empty()).map(|id| {
            let mut item = json!({"id":id,"label":"Unknown"});
            if let Some(c) = self.calendars().iter().find(|c| c.id == id) {
                if !c.title.is_empty() {
                    item["label"] = json!(c.title);
                }
                item["icon"] = json!(c.icon());
            }
            item
        });
        json!({
            "title": "Sync with your calendar", "hasSearch": false,
            "items": items, "selectedItem": selected, "emptyMessage": message
        })
    }
}

impl<E: Effects> Screen<'_, '_, E> {
    /// Return each device result to the same mounted form. Only the device can grant access.
    pub fn reminder(&mut self, action: Action<'_>) -> Result<Option<Effect>, Stop> {
        self.current()?;
        if let Action::Mount(platform) = action {
            if self.reminders.is_some() {
                return Err(Stop::InvalidChoice);
            }
            self.reminders = Some(Controls {
                platform,
                state: State::Checking,
            });
            return Ok(Some(Effect::Check));
        }
        let controls = self.reminders.as_mut().ok_or(Stop::Unavailable)?;
        match action {
            Action::Reminder(on) => self.write("reminderEnabled", json!(on)),
            Action::Sync(on) => self.write("syncWithCalendar", json!(on)),
            Action::Press(option)
                if self.values["reminderEnabled"] == true && OFFSETS.contains(&option) =>
            {
                let selected = self.values["reminderOptions"] != option;
                self.write("reminderOptions", json!(selected.then_some(option)));
            }
            Action::Choose(None | Some("loading")) => {}
            Action::Choose(Some(id))
                if self.values["syncWithCalendar"] == true && !id.is_empty() =>
            {
                let mut matches = controls.calendars().iter().filter(|c| c.id == id);
                let calendar = matches.next().ok_or(Stop::InvalidChoice)?;
                if matches.next().is_some() {
                    return Err(Stop::InvalidChoice);
                }
                let title = json!(calendar.title);
                self.write("calendarProvider", json!(id));
                self.write("calendarProviderName", title);
                return Ok(Some(Effect::Close));
            }
            other => return controls.receive(other),
        }
        Ok(None)
    }

    pub fn reminder_view(&self) -> Result<Value, Stop> {
        self.current()?;
        let controls = self.reminders.as_ref().ok_or(Stop::Unavailable)?;
        let form = &self.values;
        let pills: Vec<_> = OFFSETS
            .iter()
            .filter(|_| form["reminderEnabled"] == true)
            .map(|id| {
                json!({
                    "accessibilityLabel": id, "accessibilityRole": "radio",
                    "accessibilityState": {"selected": form["reminderOptions"] == *id}
                })
            })
            .collect();
        let display = (form["syncWithCalendar"] == true).then(|| {
            let value = form["calendarProviderName"]
                .as_str()
                .filter(|v| !v.is_empty());
            let placeholder = match controls.platform {
                Platform::Ios => "iCloud Calendar",
                Platform::Android => "Google Calendar",
            };
            json!({
                "label": value.map(|_| "Calendar provider"), "value":value,
                "placeholder":placeholder, "error": self.errors.get("calendarProvider")
            })
        });
        Ok(json!({
            "reminder": {"accessibilityLabel":"Reminder", "value":form["reminderEnabled"]},
            "pills":pills, "display":display,
            "sync": {"accessibilityLabel":"Sync with Calendar","value":form["syncWithCalendar"]},
            "menu":controls.menu(&form["calendarProvider"])
        }))
    }
}
