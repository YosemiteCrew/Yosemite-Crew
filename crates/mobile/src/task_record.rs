//! Convert one task response into the record shared by the daily and category views.

pub mod calendar;
pub mod collection;
pub mod draft;

use crate::task_home::{Item, Nulls};
use crate::task_list::{Details, Id, Task};
use serde_json::{Map, Value, json};
use yc_shared::companion::Date;

type Fields = Map<String, Value>;

/// Use the same device calendar and observation catalogue for an entire response.
/// Local clocks carry wall time in the date and clock components of a Date.
pub trait Host {
    fn now(&self) -> Date;
    fn local_clock(&self, instant: &Date) -> Date;
    fn local_instant(&self, wall_time: &str) -> Option<Date>;
    fn observation_id(&self, name: &str) -> Option<String>;
    fn attachment_base(&self) -> &str;
}

pub struct Record(Fields);

impl Record {
    pub fn fields(&self) -> &Map<String, Value> {
        &self.0
    }

    /// Keep a stable details handle within this set of visible records.
    /// A malformed identity must never become another task's navigation target.
    pub fn item(&self, handle: u64) -> Option<Item<'_>> {
        let text = |key: &str| self.0.get(key).and_then(Value::as_str);
        let task = Task {
            id: Id(text("id")?),
            companion_id: Id(text("companionId")?),
            title: text("title")?,
            category: text("category")?,
            subcategory: text("subcategory"),
            date: text("date")?,
            time: text("time"),
            assigned_to: text("assignedTo").map(Id),
            status: text("status")?,
            details: Some(Details {
                handle,
                task_type: self.0["details"]["taskType"].as_str(),
            }),
        };
        Some(Item {
            task,
            frequency: text("frequency"),
            end: text("recurrenceEndDate"),
            nulls: Nulls {
                assigned_to: self.0.get("assignedTo") == Some(&Value::Null),
                ..Nulls::default()
            },
        })
    }
}

fn first<'a>(input: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter()
        .find_map(|k| input.get(k).filter(|v| !v.is_null()))
}

fn put(out: &mut Fields, name: &str, value: Option<&Value>) {
    if let Some(v) = value {
        out.insert(name.into(), v.clone());
    }
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::String(s) => !s.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
        _ => true,
    }
}

fn category(code: &Value) -> &'static str {
    match code.as_str() {
        Some("MEDICATION" | "OBSERVATION_TOOL") => "health",
        Some("HYGIENE") => "hygiene",
        Some("DIET") => "dietary",
        _ => "custom",
    }
}

fn cadence(code: &Value) -> &'static str {
    match code.as_str() {
        Some("DAILY" | "CUSTOM") => "daily",
        Some("WEEKLY") => "weekly",
        Some("MONTHLY") => "monthly",
        _ => "once",
    }
}

fn reminder_name(minutes: &Value) -> Option<&'static str> {
    let n = minutes.as_f64()?;
    match n {
        5.0 => Some("5-mins-prior"),
        30.0 => Some("30-mins-prior"),
        60.0 => Some("1-hour-prior"),
        720.0 => Some("12-hours-prior"),
        1440.0 => Some("1-day-prior"),
        4320.0 => Some("3-days-prior"),
        _ => None,
    }
}

fn mime(name: &str) -> Option<&'static str> {
    match name.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "webp" => Some("image/webp"),
        "pdf" => Some("application/pdf"),
        "doc" => Some("application/msword"),
        "docx" => Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
        _ => None,
    }
}

fn attachment(raw: &Value, base: &str) -> Value {
    let key = first(raw, &["key", "id", "_id", "name"]).and_then(Value::as_str);
    let name = first(raw, &["name", "fileName"])
        .and_then(Value::as_str)
        .or(key)
        .unwrap_or("attachment");
    let key = key.filter(|s| !s.is_empty());
    let resolved = key.map(|s| {
        let root = base.strip_suffix('/').unwrap_or(base);
        Value::String(format!("{root}/{}", s.trim_matches('/')))
    });
    let uri = first(raw, &["uri", "url"]).or(resolved.as_ref());
    let mut entry = Fields::new();
    entry.insert("id".into(), json!(key.unwrap_or(name)));
    if let Some(k) = key {
        entry.insert("key".into(), json!(k));
    }
    entry.insert("name".into(), json!(name));
    put(&mut entry, "uri", uri);
    for field in ["downloadUrl", "viewUrl"] {
        entry.insert(
            field.into(),
            first(raw, &[field]).or(uri).cloned().unwrap_or_default(),
        );
    }
    if let Some(kind) = first(raw, &["type"])
        .cloned()
        .or_else(|| mime(name).map(Value::from))
    {
        entry.insert("type".into(), kind);
    }
    put(&mut entry, "size", raw.get("size"));
    Value::Object(entry)
}

fn parse(host: &impl Host, text: &str) -> Option<Date> {
    Date::parse_with_local(text, &|wall| host.local_instant(wall))
}

fn parts(clock: &Date) -> (String, &str) {
    let (day, time) = clock.as_iso().split_once('T').expect("date with time");
    let (year, rest) = day.split_at(day.len() - 6);
    let year: i32 = year.parse().expect("year");
    (format!("{year}{rest}"), &time[..8])
}

fn recurrence_end(host: &impl Host, value: &Value) -> (Option<String>, Option<String>) {
    let Some(text) = value.as_str().filter(|s| !s.is_empty()) else {
        return (None, None);
    };
    let Some(instant) = parse(host, text) else {
        return (Some("NaN-NaN-NaN".into()), None);
    };
    let clock = host.local_clock(&instant);
    let (day, time) = parts(&clock);
    let end = if time.starts_with("00:00") {
        let midnight = clock.as_iso().split_once('T').expect("date with time").0;
        host.local_instant(&format!("{midnight}T23:59:59.999"))
    } else {
        Some(instant)
    };
    (Some(day), end.map(|x| x.as_iso().to_owned()))
}

fn dose_time(host: &impl Host, time: &str) -> Option<String> {
    if time.contains('T')
        && let Some(date) = parse(host, time)
    {
        return Some(parts(&host.local_clock(&date)).1[..5].into());
    }
    let mut tokens = time.split(':');
    let hour = tokens.next()?;
    let minute = tokens.next()?;
    if hour.is_empty() || minute.is_empty() {
        return None;
    }
    Some(format!("{hour:0>2}:{minute:0>2}"))
}

fn doses(host: &impl Host, medication: &Value, time: Option<&str>) -> Vec<Value> {
    let explicit = medication["doses"].as_array().filter(|v| !v.is_empty());
    let count = explicit.map_or(usize::from(time.is_some()), Vec::len);
    (0..count)
        .map(|i| {
            let dose = explicit.map_or(&Value::Null, |v| &v[i]);
            let id = first(dose, &["id"])
                .cloned()
                .unwrap_or_else(|| json!(format!("dose-{}", i + 1)));
            let label = first(dose, &["dosage", "label"])
                .or_else(|| first(medication, &["dosage"]))
                .cloned()
                .unwrap_or_else(|| {
                    if explicit.is_none() {
                        json!("Dose")
                    } else {
                        json!(format!("Dose {}", i + 1))
                    }
                });
            let mut row = json!({"id":id,"label":label});
            if let Some(hm) = dose["time"]
                .as_str()
                .or(time)
                .and_then(|s| dose_time(host, s))
            {
                row["time"] = json!(hm);
            }
            row
        })
        .collect()
}

fn details(raw: &Value, host: &impl Host, record: &Fields, end: Option<String>) -> Value {
    let medication = &raw["medication"];
    if raw["category"] == "MEDICATION" || truthy(medication) {
        let mut result = json!({
            "taskType":"give-medication",
            "medicineName":medication["name"].as_str().unwrap_or_default(),
            "medicineType":medication["type"].as_str().unwrap_or_default(),
            "dosages":doses(host,medication,record.get("time").and_then(Value::as_str)),
            "frequency":first(medication,&["frequency"]).unwrap_or(&record["frequency"]),
            "startDate":record["date"]
        });
        if let Some(end) = end {
            result["endDate"] = Value::String(end);
        }
        result["description"] = json!(raw["description"].as_str().unwrap_or_default());
        return result;
    }
    let mut result = Fields::new();
    if raw["category"] == "OBSERVATION_TOOL" || truthy(&raw["observationToolId"]) {
        result.insert("taskType".into(), json!("take-observational-tool"));
        let tool = record["observationToolId"]
            .as_str()
            .or_else(|| raw["observationToolId"].as_str())
            .unwrap_or("observational-tool");
        result.insert("toolType".into(), json!(tool));
        put(
            &mut result,
            "chronicConditionType",
            raw.get("chronicConditionType"),
        );
    } else {
        put(&mut result, "description", raw.get("description"));
    }
    Value::Object(result)
}

fn identity(raw: &Value, host: &impl Host) -> Fields {
    let mut out = Fields::new();
    let id = first(raw, &["_id", "id"])
        .cloned()
        .unwrap_or_else(|| json!(format!("task-{}", host.now().unix_ms())));
    out.insert("id".into(), id);
    out.insert(
        "companionId".into(),
        first(raw, &["companionId", "patientId", "companion_id"])
            .cloned()
            .unwrap_or_else(|| json!("")),
    );
    put(&mut out, "backendCategory", raw.get("category"));
    out.insert("category".into(), json!(category(&raw["category"])));
    let subcategory = raw["subcategory"]
        .as_str()
        .filter(|s| {
            matches!(
                *s,
                "vaccination" | "parasite-prevention" | "chronic-conditions"
            )
        })
        .unwrap_or("none");
    out.insert("subcategory".into(), json!(subcategory));
    out.insert(
        "title".into(),
        first(raw, &["name", "title"])
            .cloned()
            .unwrap_or_else(|| json!("Task")),
    );
    for key in ["name", "description"] {
        put(&mut out, key, raw.get(key));
    }
    out
}

fn schedule(raw: &Value, host: &impl Host, out: &mut Fields) -> Option<String> {
    let due = first(raw, &["dueAt", "due_at"]);
    put(out, "dueAt", due);
    put(out, "timezone", raw.get("timezone"));
    let instant = due.and_then(Value::as_str).and_then(|s| parse(host, s));
    let clock = instant.as_ref().map_or_else(
        || host.local_clock(&host.now()),
        |date| host.local_clock(date),
    );
    let (day, time) = parts(&clock);
    out.insert("date".into(), Value::String(day));
    let recurrence = &raw["recurrence"];
    let (last, end) = recurrence_end(host, &recurrence["endDate"]);
    if let Some(last) = last {
        out.insert("recurrenceEndDate".into(), Value::String(last));
    }
    if instant.is_some() {
        out.insert("time".into(), json!(time));
    }
    let series = cadence(&recurrence["type"]);
    let frequency = if recurrence["isMaster"] == false {
        "once"
    } else {
        series
    };
    out.insert("frequency".into(), json!(frequency));
    out.insert("seriesFrequency".into(), json!(series));
    end
}

fn options(raw: &Value, out: &mut Fields) {
    put(
        out,
        "assignedTo",
        first(raw, &["assignedTo"]).or_else(|| raw.get("assigned_to")),
    );
    for key in ["assignedBy", "createdBy", "audience", "source"] {
        put(out, key, raw.get(key));
    }
    let reminder = &raw["reminder"];
    out.insert(
        "reminderEnabled".into(),
        json!(truthy(&reminder["enabled"])),
    );
    put(out, "reminderOffsetMinutes", reminder.get("offsetMinutes"));
    out.insert(
        "reminderOptions".into(),
        json!(reminder_name(&reminder["offsetMinutes"])),
    );
    out.insert(
        "syncWithCalendar".into(),
        json!(truthy(&raw["syncWithCalendar"])),
    );
    for (field, alias) in [
        ("calendarProvider", "calendar_provider"),
        ("calendarEventId", "calendar_event_id"),
    ] {
        out.insert(
            field.into(),
            first(raw, &[field, alias]).cloned().unwrap_or_default(),
        );
    }
}

pub fn map(raw: &Value, host: &impl Host) -> Record {
    let mut out = identity(raw, host);
    let end = schedule(raw, host, &mut out);
    options(raw, &mut out);
    let files: Vec<_> = raw["attachments"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| attachment(a, host.attachment_base()))
        .collect();
    out.insert("attachDocuments".into(), json!(!files.is_empty()));
    out.insert("attachments".into(), Value::Array(files));
    out.insert(
        "status".into(),
        first(raw, &["status"])
            .cloned()
            .unwrap_or_else(|| json!("PENDING")),
    );
    put(&mut out, "statusUpdatedAt", raw.get("updatedAt"));
    put(&mut out, "completedAt", raw.get("completedAt"));
    for key in ["createdAt", "updatedAt"] {
        out.insert(
            key.into(),
            first(raw, &[key])
                .cloned()
                .unwrap_or_else(|| json!(host.now().as_iso())),
        );
    }
    let resolved = raw["observationToolId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .and_then(|s| host.observation_id(s));
    out.insert("observationToolId".into(), json!(resolved));
    for field in ["appointmentId", "otSubmissionId"] {
        out.insert(field.into(), raw[field].clone());
    }
    out.insert("details".into(), details(raw, host, &out, end));
    Record(out)
}
