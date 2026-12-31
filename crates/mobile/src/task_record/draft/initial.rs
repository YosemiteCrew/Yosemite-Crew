//! Populate a task editor from the same record used by the task list.

use super::super::{Date, Fields, Host, Record, Value, json, put, truthy};
use yc_shared::ecma_number;

fn local_date(host: &impl Host, value: Option<&Value>) -> Option<Date> {
    let date = value?.as_str()?;
    let (year, rest) = date.split_once('-')?;
    // The form accepts a calendar day. A saved timestamp has no editable end day.
    let (month, day) = rest.split_once('-')?;
    let year = year.parse::<u32>().ok()?;
    let month = month.parse::<u8>().ok()?;
    let day = day.parse::<u8>().ok()?;
    let year = if year < 100 { year + 1900 } else { year };
    host.local_instant(&format!("{year:04}-{month:02}-{day:02}T00:00:00.000"))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidTime;

pub(in crate::task_record) fn clock_today(
    host: &impl Host,
    now: &Date,
    clock: Option<&str>,
) -> Result<Option<Date>, InvalidTime> {
    let mut parts = clock.unwrap_or_default().split(':');
    let (Some(hour), Some(minute)) = (
        parts.next().and_then(ecma_number),
        parts.next().and_then(ecma_number),
    ) else {
        return Ok(None);
    };
    let second = parts.next().and_then(ecma_number).unwrap_or_default();
    let day = host.local_clock(now).unix_ms().div_euclid(86_400_000);
    // Each clock component is truncated separately before rolling onto another day.
    let at = (day * 86_400_000) as f64
        + hour.trunc() * 3_600_000.0
        + minute.trunc() * 60_000.0
        + second.trunc() * 1_000.0;
    if !at.is_finite() {
        return Err(InvalidTime);
    }
    let wall = Date::from_unix_ms(at as i64).ok_or(InvalidTime)?;
    host.local_instant(wall.as_iso().trim_end_matches('Z'))
        .map(Some)
        .ok_or(InvalidTime)
}

fn dosages(host: &impl Host, now: &Date, details: &Value) -> Result<Vec<Value>, InvalidTime> {
    let Some(rows) = details["dosages"].as_array() else {
        return Ok(Vec::new());
    };
    rows.iter()
        .map(|row| {
            let mut item = row.clone();
            let clock = row["time"].as_str().unwrap_or_default();
            if !clock.contains('T') {
                item["time"] = json!(clock_today(host, now, Some(clock))?.as_ref().unwrap_or(now));
            }
            Ok(item)
        })
        .collect()
}

fn visible(v: Option<&Value>) -> &Value {
    v.filter(|v| truthy(v)).unwrap_or(&Value::Null)
}

fn group(out: &mut Fields, key: &str, kind: &str, task: &Fields, details: &Value) {
    if task["category"] == kind {
        put(out, key, details.get("taskType"));
    } else {
        out.insert(key.into(), Value::Null);
    }
}

impl Record {
    /// Keep display fields, attachment metadata and dose identifiers when reopening a task.
    /// The edited fields can be decoded as a form before validation and submission.
    pub fn edit_fields(&self, host: &impl Host) -> Result<Value, InvalidTime> {
        let task = self.fields();
        let now = host.now();
        let details = &task["details"];
        let kind = details["taskType"].as_str();
        let (medication, observation) = match kind {
            Some("give-medication") => (details, &Value::Null),
            Some("take-observational-tool") => (&Value::Null, details),
            _ => (&Value::Null, &Value::Null),
        };
        let provider = visible(task.get("calendarProvider"));
        let name = match provider.as_str() {
            Some("google") => Some("Google Calendar"),
            Some("icloud") => Some("iCloud Calendar"),
            _ => None,
        };
        let mut out = Fields::new();
        for key in ["category", "subcategory"] {
            put(&mut out, key, task.get(key))
        }
        out.insert("parasitePreventionType".into(), Value::Null);
        out.insert(
            "chronicConditionType".into(),
            visible(observation.get("chronicConditionType")).clone(),
        );
        out.insert(
            "healthTaskType".into(),
            json!(kind.filter(|v| matches!(*v, "give-medication" | "take-observational-tool"))),
        );
        group(&mut out, "hygieneTaskType", "hygiene", task, details);
        group(&mut out, "dietaryTaskType", "dietary", task, details);
        put(&mut out, "title", task.get("title"));
        out.insert(
            "date".into(),
            json!(local_date(host, task.get("date")).as_ref().unwrap_or(&now)),
        );
        out.insert(
            "time".into(),
            json!(clock_today(
                host,
                &now,
                task.get("time").and_then(Value::as_str)
            )?),
        );
        put(&mut out, "frequency", task.get("frequency"));
        out.insert("assignedTo".into(), visible(task.get("assignedTo")).clone());
        put(&mut out, "reminderEnabled", task.get("reminderEnabled"));
        out.insert(
            "reminderOptions".into(),
            visible(task.get("reminderOptions")).clone(),
        );
        put(&mut out, "syncWithCalendar", task.get("syncWithCalendar"));
        out.insert("calendarProvider".into(), provider.clone());
        out.insert("calendarProviderName".into(), json!(name));
        put(&mut out, "attachDocuments", task.get("attachDocuments"));
        put(&mut out, "attachments", task.get("attachments"));
        out.insert(
            "additionalNote".into(),
            json!(
                task.get("additionalNote")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            ),
        );
        out.insert(
            "medicineName".into(),
            json!(medication["medicineName"].as_str().unwrap_or_default()),
        );
        out.insert(
            "medicineType".into(),
            visible(medication.get("medicineType")).clone(),
        );
        out.insert(
            "dosages".into(),
            Value::Array(dosages(host, &now, medication)?),
        );
        out.insert(
            "medicationFrequency".into(),
            visible(medication.get("frequency")).clone(),
        );
        out.insert(
            "startDate".into(),
            json!(local_date(host, medication.get("startDate"))),
        );
        out.insert(
            "endDate".into(),
            json!(local_date(host, medication.get("endDate"))),
        );
        out.insert(
            "observationalTool".into(),
            visible(observation.get("toolType")).clone(),
        );
        out.insert(
            "description".into(),
            json!(details["description"].as_str().unwrap_or_default()),
        );
        Ok(Value::Object(out))
    }
}
