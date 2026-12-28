//! A reused task starts a new schedule and keeps the selected companion.

use super::{Date, Effects, Host, Screen, Stop, Value, json};
use crate::task_record::{Record, parse};

pub(super) fn blank(date: &Date) -> Value {
    json!({
        "category":null,"subcategory":null,"parasitePreventionType":null,
        "chronicConditionType":null,"healthTaskType":null,"hygieneTaskType":null,
        "dietaryTaskType":null,"title":"","date":date,"time":null,"frequency":null,
        "assignedTo":null,"reminderEnabled":false,"reminderOptions":null,
        "syncWithCalendar":false,"calendarProvider":null,"calendarProviderName":null,
        "attachDocuments":false,"attachments":[],"additionalNote":"","medicineName":"",
        "medicineType":null,"dosages":[],"medicationFrequency":null,"startDate":date,
        "endDate":null,"observationalTool":null,"description":""
    })
}

fn resolve(host: &impl Host, millis: i64) -> Option<Date> {
    let clock = Date::from_unix_ms(millis)?;
    host.local_instant(clock.as_iso().trim_end_matches('Z'))
}

fn digits(raw: &str) -> Option<i64> {
    if raw.starts_with('+') {
        return None;
    }
    raw.parse::<u32>().ok().map(i64::from)
}

fn month_start(year: i64, month: i64) -> Option<Date> {
    let year = year + month.div_euclid(12);
    let month = month.rem_euclid(12) + 1;
    let year = if (0..=9999).contains(&year) {
        format!("{year:04}")
    } else {
        format!("{year:+07}")
    };
    format!("{year}-{month:02}-01").parse().ok()
}

// Only a padded calendar date denotes a local day. Other date-only
// arguments use UTC, including single-digit months and days.
pub(super) fn due(host: &impl Host, text: &str) -> Option<Date> {
    let (ymd, suffix) = text.split_at(text.find(['T', 't']).unwrap_or(text.len()));
    let parts = ymd.strip_prefix(['+', '-']).unwrap_or(ymd);
    let Some((year, rest)) = parts.split_once('-') else {
        return parse(host, text);
    };
    let (month, day) = rest.split_once('-').unwrap_or((rest, "1"));
    let local =
        suffix.is_empty() && parts == ymd && year.len() == 4 && month.len() == 2 && day.len() == 2;
    let mut y = digits(year)?;
    if local && y < 100 {
        y += 1900;
    }
    if ymd.starts_with('-') {
        y = -y;
    }
    let first = month_start(y, digits(month)? - 1)?;
    let delta = (digits(day)? - 1) * 86_400_000;
    let clock = Date::from_unix_ms(first.unix_ms() + delta)?;
    let date = clock.as_iso().split_once('T').expect("UTC date").0;
    if local {
        host.local_instant(&format!("{date}T00:00:00.000"))
    } else if suffix.is_empty() {
        Some(clock)
    } else {
        parse(host, &format!("{date}{suffix}"))
    }
}
fn time(host: &impl Host, clock: &Date, value: &str) -> Option<Date> {
    let (hour, tail) = value.split_once(':')?;
    let minute = tail.split_once(':').map_or(tail, |(v, _)| v);
    let hour = hour.parse::<u8>().ok()?;
    let minute = minute.parse::<u8>().ok()?;
    let now = clock.unix_ms();
    let midnight = now.div_euclid(86_400_000) * 86_400_000;
    resolve(
        host,
        midnight + i64::from(hour) * 3_600_000 + i64::from(minute) * 60_000 + now.rem_euclid(1000),
    )
}

impl<E: Effects> Screen<'_, '_, E> {
    pub(super) fn reuse(&mut self, row: &Record, prefill: Option<&str>) -> Result<(), Stop> {
        let fields = row.fields();
        let host = self.editor.effects;
        let clock = host.local_clock(&host.now());
        let date = prefill
            .and_then(|s| due(host, s))
            .or_else(|| resolve(host, clock.unix_ms() + 86_400_000))
            .ok_or(Stop::InvalidChoice)?;
        let at = fields
            .get("time")
            .and_then(Value::as_str)
            .map(|s| time(host, &clock, s).ok_or(Stop::InvalidChoice))
            .transpose()?;
        let detail = &fields["details"];
        let mut selection = json!({"category":fields["category"],"subcategory":fields["subcategory"].as_str().filter(|s|*s!="none")});
        if let Some(task) = detail.get("taskType") {
            selection["taskType"] = task.clone();
            if let Some(chronic) = detail.get("chronicConditionType") {
                selection["chronicConditionType"] = chronic.clone();
            }
        }
        self.choose(selection);
        self.day(date);
        for key in ["title", "frequency"] {
            self.write(key, fields[key].clone());
        }
        self.write(
            "additionalNote",
            json!(
                fields
                    .get("additionalNote")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            ),
        );
        self.write(
            "assignedTo",
            fields.get("assignedTo").cloned().unwrap_or_default(),
        );
        if let Some(time) = at {
            self.write("time", json!(time));
        }
        if fields["attachments"]
            .as_array()
            .is_some_and(|files| !files.is_empty())
        {
            self.write("attachments", fields["attachments"].clone());
            self.write("attachDocuments", Value::Bool(true));
        }
        if detail.get("medicineName").is_some() {
            self.write(
                "medicineName",
                json!(detail["medicineName"].as_str().unwrap_or_default()),
            );
            self.write(
                "medicineType",
                json!(detail["medicineType"].as_str().filter(|s| !s.is_empty())),
            );
            self.write("medicationFrequency", fields["frequency"].clone());
            if detail["dosages"].is_array() {
                self.write("dosages", detail["dosages"].clone());
            }
        }
        if let Some(id) = fields
            .get("observationToolId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            self.write("observationalTool", json!(id));
        }
        if detail["description"].is_string() {
            self.write("description", detail["description"].clone());
        }
        Ok(())
    }
}
