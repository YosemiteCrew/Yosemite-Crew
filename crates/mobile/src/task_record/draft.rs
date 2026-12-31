//! Build the mobile create or edit payload from a validated task form.

pub mod initial;
pub mod validation;

use super::{Date, Fields, Host, Value, attachment, dose_time, json, parts};
use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Form {
    pub category: Option<String>,
    pub health_task_type: Option<String>,
    pub subcategory: Option<String>,
    pub title: String,
    pub description: String,
    pub date: Option<Date>,
    pub start_date: Option<Date>,
    pub time: Option<Date>,
    pub end_date: Option<Date>,
    pub frequency: Option<String>,
    pub medication_frequency: Option<String>,
    pub assigned_to: Option<String>,
    pub reminder_enabled: bool,
    pub reminder_options: Option<String>,
    pub sync_with_calendar: bool,
    pub calendar_provider: Option<String>,
    pub attachments: Vec<Value>,
    pub medicine_name: String,
    pub medicine_type: Option<String>,
    pub dosages: Vec<Dose>,
    pub observational_tool: Option<String>,
}

#[derive(Deserialize)]
pub struct Dose {
    pub label: String,
    pub time: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum DraftError {
    MissingCompanion,
    InvalidDueTime,
    InvalidEndTime,
}

fn present(value: &str) -> Option<&str> {
    (!value.is_empty()).then_some(value)
}

fn insert(out: &mut Fields, name: &str, value: Option<&str>) {
    if let Some(text) = value {
        out.insert(name.into(), json!(text));
    }
}

impl Form {
    fn category(&self) -> &'static str {
        match (self.health_task_type.as_deref(), self.category.as_deref()) {
            (Some("take-observational-tool"), _) => "OBSERVATION_TOOL",
            (Some("give-medication"), _) => "MEDICATION",
            (_, Some("hygiene")) => "HYGIENE",
            (_, Some("dietary")) => "DIET",
            _ => "CUSTOM",
        }
    }

    fn frequency(&self) -> &'static str {
        let frequency = self
            .medication_frequency
            .as_deref()
            .and_then(present)
            .or(self.frequency.as_deref());
        match frequency.unwrap_or_default().to_ascii_lowercase().as_str() {
            "daily" | "every-day" => "DAILY",
            "weekly" => "WEEKLY",
            "monthly" => "MONTHLY",
            _ => "ONCE",
        }
    }

    fn due(&self, host: &impl Host) -> Result<Date, DraftError> {
        let date = self
            .date
            .as_ref()
            .or(self.start_date.as_ref())
            .cloned()
            .unwrap_or_else(|| host.now());
        let day = parts(&host.local_clock(&date)).0;
        let clock = self.time.as_ref().map(|time| host.local_clock(time));
        let time = clock.as_ref().map_or("00:00:00", |clock| parts(clock).1);
        host.local_instant(&format!("{day}T{time}"))
            .ok_or(DraftError::InvalidDueTime)
    }

    fn recurrence(&self, host: &impl Host) -> Result<Value, DraftError> {
        let mut recurrence = json!({"type":self.frequency()});
        if let Some(end) = &self.end_date {
            let day = parts(&host.local_clock(end)).0;
            let instant = host
                .local_instant(&format!("{day}T23:59:59"))
                .ok_or(DraftError::InvalidEndTime)?;
            recurrence["endDate"] = json!(instant);
        }
        Ok(recurrence)
    }

    fn reminder(&self) -> Value {
        if !self.reminder_enabled {
            return Value::Null;
        }
        let minutes = match self.reminder_options.as_deref() {
            Some("5-mins-prior") => 5,
            Some("1-hour-prior") => 60,
            Some("12-hours-prior") => 720,
            Some("1-day-prior") => 1440,
            Some("3-days-prior") => 4320,
            _ => 30,
        };
        json!({"enabled":true,"offsetMinutes":minutes})
    }

    fn medication(&self, host: &impl Host) -> Value {
        let mut out = Fields::new();
        out.insert("name".into(), json!(self.medicine_name));
        insert(&mut out, "type", self.medicine_type.as_deref());
        if !self.dosages.is_empty() {
            let doses = self
                .dosages
                .iter()
                .enumerate()
                .map(|(i, dose)| {
                    let mut row = Fields::new();
                    let label = present(&dose.label)
                        .map_or_else(|| format!("Dose {}", i + 1), String::from);
                    row.insert("dosage".into(), Value::String(label));
                    insert(&mut row, "time", dose_time(host, &dose.time).as_deref());
                    Value::Object(row)
                })
                .collect();
            out.insert("doses".into(), Value::Array(doses));
        }
        let frequency = self
            .medication_frequency
            .as_deref()
            .and_then(present)
            .map_or_else(|| self.frequency().to_owned(), str::to_uppercase);
        out.insert("frequency".into(), Value::String(frequency));
        Value::Object(out)
    }

    /// The device supplies its current time zone and converts both local clocks
    /// independently, since the offset may change before the last occurrence.
    pub fn draft(
        &self,
        companion: &str,
        observation: Option<&str>,
        timezone: Option<&str>,
        host: &impl Host,
    ) -> Result<Value, DraftError> {
        if companion.is_empty() {
            return Err(DraftError::MissingCompanion);
        }
        let category = self.category();
        let mut out = Fields::new();
        out.insert("companionId".into(), json!(companion));
        out.insert("patientId".into(), json!(companion));
        out.insert("category".into(), json!(category));
        insert(&mut out, "subcategory", self.subcategory.as_deref());
        let description = present(&self.description);
        out.insert(
            "name".into(),
            json!(present(&self.title).or(description).unwrap_or("Task")),
        );
        insert(&mut out, "description", description);
        out.insert("dueAt".into(), json!(self.due(host)?));
        out.insert("timezone".into(), json!(timezone));
        out.insert("audience".into(), json!("PARENT_TASK"));
        insert(
            &mut out,
            "assignedTo",
            self.assigned_to.as_deref().and_then(present),
        );
        out.insert("recurrence".into(), self.recurrence(host)?);
        insert(
            &mut out,
            "calendarProvider",
            self.calendar_provider.as_deref().and_then(present),
        );
        out.insert("reminder".into(), self.reminder());
        out.insert("syncWithCalendar".into(), json!(self.sync_with_calendar));
        let attachments = self
            .attachments
            .iter()
            .map(|a| attachment(a, host.attachment_base()))
            .collect();
        out.insert("attachments".into(), Value::Array(attachments));
        let medication = if category == "MEDICATION" {
            self.medication(host)
        } else {
            Value::Null
        };
        out.insert("medication".into(), medication);
        let tool = if category == "OBSERVATION_TOOL" {
            observation
                .or(self.observational_tool.as_deref())
                .and_then(present)
                .and_then(|v| host.observation_id(v))
        } else {
            None
        };
        out.insert("observationToolId".into(), json!(tool));
        Ok(Value::Object(out))
    }
}
