use crate::companion::{Date, LocalTimeResolver};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    pub id: String,
    pub template_instance_id: String,
    pub template_id: String,
    pub template_version: i32,
    pub template_kind: String,
    pub organisation_id: String,
    pub created_by: String,
    pub activated_by: Option<String>,
    pub activated_at: Option<Date>,
    pub status: String,
    pub schedule_input: Value,
    pub materialized_seeds: Value,
    pub generated_task_ids: Value,
    pub completed_at: Option<Date>,
    pub last_materialized_at: Option<Date>,
    pub metadata: Value,
}

#[derive(Default, Debug, PartialEq)]
pub struct Options {
    pub force: bool,
    pub notify: Option<bool>,
    pub defer_until: Option<Date>,
}

// ECMAScript's legacy parser can reinterpret years below 100 and roll invalid
// days into the next month. Only accept dates that round-trip exactly.
fn checked_day(day: &str) -> Option<Date> {
    let date = day.parse::<Date>().ok()?;
    (day.len() == 10 && day >= "0100-01-01" && date.day() == day).then_some(date)
}

fn gmt_date(raw: &str) -> Option<Date> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    const DAYS: [&str; 7] = ["Sun,", "Mon,", "Tue,", "Wed,", "Thu,", "Fri,", "Sat,"];
    let [weekday, day, month, year, clock, "GMT"]: [&str; 6] =
        raw.split(' ').take(7).collect::<Vec<_>>().try_into().ok()?
    else {
        return None;
    };
    let m = MONTHS.iter().position(|&s| s == month)?;
    let iso = format!("{year}-{:02}-{day}", m + 1);
    checked_day(&iso)?;
    // Gregorian weekday, counting January and February in the previous year.
    let y = year.parse::<usize>().ok()? - usize::from(m < 2);
    let offset = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4][m];
    let index = (y + y / 4 - y / 100 + y / 400 + offset + day.parse::<usize>().ok()?) % 7;
    let instant = format!("{iso}T{clock}.000Z");
    let date = instant.parse::<Date>().ok()?;
    (weekday == DAYS[index] && date.as_iso() == instant).then_some(date)
}

fn schedule_date(raw: &str, local: &LocalTimeResolver<'_>) -> Result<Option<Date>, &'static str> {
    if raw.contains(',') {
        return gmt_date(raw).map(Some).ok_or("Invalid GMT date");
    }
    let trimmed = raw.trim_matches(' ');
    let midnight = if raw.contains('/') {
        let [month, day, year]: [&str; 3] = raw
            .split('/')
            .take(4)
            .collect::<Vec<_>>()
            .try_into()
            .map_err(|_| "Invalid slash date")?;
        Some(format!("{year}-{month}-{day}"))
    } else if raw != trimmed {
        Some(trimmed.to_owned())
    } else {
        None
    };
    if let Some(day) = midnight {
        checked_day(&day).ok_or("Invalid local date")?;
        return local(&format!("{day}T00:00:00"))
            .map(Some)
            .ok_or("Missing time zone");
    }
    let resolved = Date::parse_with_local(raw, local);
    if resolved.is_none() && raw.parse::<Date>().is_ok() {
        return Err("Missing time zone");
    }
    Ok(resolved)
}

/// Only a Parameters envelope supplies options. First occurrence wins.
pub fn parameters(body: &Value) -> Result<Options, &'static str> {
    read_options(body, false, &|s| s.parse().ok())
}

/// Regeneration supplies its own force flag. Only timezone-free clock readings
/// depend on the time zone configured for the service.
pub fn parameters_with_local(
    body: &Value,
    regenerate: bool,
    local: &LocalTimeResolver<'_>,
) -> Result<Options, &'static str> {
    let options = read_options(body, regenerate, local)?;
    // An invalid deferral must never launch a schedule immediately.
    if !options.force
        && options.defer_until.is_none()
        && body["resourceType"] == "Parameters"
        && body["parameter"]
            .as_array()
            .is_some_and(|items| items.iter().any(|v| v["name"] == "deferUntil"))
    {
        return Err("Invalid deferral");
    }
    Ok(options)
}

fn read_options(
    body: &Value,
    regenerate: bool,
    local: &LocalTimeResolver<'_>,
) -> Result<Options, &'static str> {
    if body["resourceType"] != "Parameters" || body["parameter"].is_null() {
        return Ok(Options {
            force: regenerate,
            ..Options::default()
        });
    }
    let entries = body["parameter"]
        .as_array()
        .ok_or("Internal Server Error")?;
    let get = |name: &str| -> Result<&Value, &'static str> {
        for item in entries {
            if item.is_null() {
                return Err("Internal Server Error");
            }
            if item["name"] == name {
                return Ok(item);
            }
        }
        Ok(&Value::Null)
    };
    let force = regenerate || get("force")?["valueBoolean"].as_bool().unwrap_or(false);
    let notify = get("notify")?["valueBoolean"].as_bool();
    let defer_until = match get("deferUntil")?["valueDateTime"].as_str() {
        Some(raw) => schedule_date(raw, local)?,
        None => None,
    };
    Ok(Options {
        force,
        notify,
        defer_until,
    })
}

// ISO dates are UTC and fixed-width apart from the signed extended year.
pub fn instant(d: &Date) -> (i32, &str) {
    let iso = d.as_iso();
    let n = if iso.starts_with(['+', '-']) { 7 } else { 4 };
    (iso[..n].parse().unwrap(), &iso[n..])
}

// Extensions carry JSON as a string, so property order and number spelling
// survive parsing the surrounding Task. Array-index keys precede other keys.
fn embedded_json(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_by_key(|(key, _)| {
                key.parse::<u32>()
                    .ok()
                    .filter(|n| n.to_string() == **key)
                    .unwrap_or(u32::MAX)
            });
            out.push('{');
            for (i, (key, v)) in entries.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&json!(key).to_string());
                out.push(':');
                embedded_json(v, out);
            }
            out.push('}');
        }
        Value::Array(values) => {
            out.push('[');
            for (i, v) in values.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                embedded_json(v, out);
            }
            out.push(']');
        }
        Value::Number(n) => {
            out.push_str(ryu_js::Buffer::new().format_finite(n.as_f64().unwrap()));
        }
        _ => out.push_str(&value.to_string()),
    }
}

fn extension(name: &str, value: Value) -> Value {
    let text = match value {
        Value::String(s) => s,
        other => {
            let mut out = String::new();
            embedded_json(&other, &mut out);
            out
        }
    };
    json!({"url":format!("https://yosemitecrew.com/fhir/StructureDefinition/task-schedule-{name}"),"valueString":text})
}

impl Schedule {
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.generated_task_ids
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
    }

    pub fn task(&self, generated: &[String]) -> Value {
        let status = match self.status.as_str() {
            "ACTIVE" => "accepted",
            "PAUSED" => "on-hold",
            "CANCELLED" => "cancelled",
            "COMPLETED" => "completed",
            _ => "draft",
        };
        let mut ext = vec![
            extension("template-instance", json!(self.template_instance_id)),
            extension("template", json!(self.template_id)),
            extension("template-version", json!(self.template_version)),
            extension("template-kind", json!(self.template_kind)),
            extension("organisation", json!(self.organisation_id)),
            extension("created-by", json!(self.created_by)),
            extension("activated-by", json!(self.activated_by)),
        ];
        for (key, d) in [
            ("activated-at", &self.activated_at),
            ("completed-at", &self.completed_at),
        ] {
            if let Some(d) = d {
                ext.push(extension(key, json!(d)))
            }
        }
        ext.extend([
            extension("input", self.schedule_input.clone()),
            extension("materialized-seeds", self.materialized_seeds.clone()),
            extension("generated-task-ids", self.generated_task_ids.clone()),
            extension("metadata", self.metadata.clone()),
        ]);
        let ids: Vec<_> = if generated.is_empty() {
            self.ids().collect()
        } else {
            generated.iter().map(String::as_str).collect()
        };
        let output:Vec<_>=ids.into_iter().map(|id|json!({"type":{"coding":[{"system":"https://yosemitecrew.com/fhir/CodeSystem/task-schedule","code":"generated-task","display":"Generated task"}],"text":"Generated task"},"valueReference":{"reference":format!("Task/{id}")}})).collect();
        let mut task = json!({"resourceType":"Task","id":self.id,"status":status,"intent":"order","description":format!("{} schedule",self.template_kind.replace('_'," ").to_lowercase()),"focus":{"reference":format!("PlanDefinition/{}",self.template_id)},"basedOn":[{"reference":format!("Task/{}",self.template_instance_id)}],"output":output,"extension":ext});
        if let Some(d) = self
            .last_materialized_at
            .as_ref()
            .or(self.activated_at.as_ref())
        {
            task["authoredOn"] = json!(d)
        }
        if let Some(d) = self
            .completed_at
            .as_ref()
            .or(self.last_materialized_at.as_ref())
        {
            task["lastModified"] = json!(d)
        }
        task
    }
}

pub fn bundle(rows: impl Iterator<Item = Schedule>) -> Value {
    let entry: Vec<_> = rows.map(|r| json!({"resource":r.task(&[])})).collect();
    json!({"resourceType":"Bundle","type":"searchset","total":entry.len(),"entry":entry})
}
