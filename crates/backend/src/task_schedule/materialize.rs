//! Pure expansion of a stored snapshot. Identity and timestamps come from launch.
use super::{Context, Instance, Result, Seed, instant, internal, trim};
use serde_json::{Value as V, json};
use std::collections::{HashMap, HashSet};
use yc_shared::companion::Date;

const DAY: i64 = 86400000;
const STAFF: &str = "EMPLOYEE_TASK";
const PARENT: &str = "PARENT_TASK";

// Gregorian civil days relative to March 1 of year zero. Moving January and
// February to the end of the year places leap days at cycle boundaries.
fn millis(d: &Date) -> i64 {
    let (year, s) = instant(d);
    let n = |a, b| s[a..b].parse::<i64>().unwrap();
    let month = n(1, 3);
    let y = i64::from(year) - i64::from(month < 3);
    let days = 365 * y + y.div_euclid(4) - y.div_euclid(100)
        + y.div_euclid(400)
        + (153 * ((month + 9) % 12) + 2) / 5
        + n(4, 6)
        - 1;
    days * DAY + (n(7, 9) * 60 + n(10, 12)) * 60000 + n(13, 15) * 1000 + n(16, 19)
}
const EPOCH: i64 = 719468 * DAY;
fn offset(base: i64, amount: f64) -> Result<i64> {
    let ms = (base - EPOCH) as f64 + amount;
    if ms.abs() <= 8640000000000000. {
        Ok(ms as i64 + EPOCH)
    } else {
        Err(internal())
    }
}
fn civil(ms: i64) -> (i64, i64, i64) {
    let day = ms.div_euclid(DAY);
    let era = day.div_euclid(146097);
    let d = day.rem_euclid(146097);
    let y = (d - d / 1460 + d / 36524 - d / 146096) / 365;
    let doy = d - (365 * y + y / 4 - y / 100);
    let m = (5 * doy + 2) / 153;
    let dom = doy - (153 * m + 2) / 5 + 1;
    let month = (m + 2) % 12 + 1;
    let year = era * 400 + y + i64::from(month < 3);
    (year, month, dom)
}
fn iso(ms: i64) -> String {
    let (year, month, dom) = civil(ms);
    let prefix = if (0..=9999).contains(&year) {
        format!("{year:04}")
    } else {
        format!("{year:+07}")
    };
    let t = ms.rem_euclid(DAY);
    format!(
        "{prefix}-{month:02}-{dom:02}T{:02}:{:02}:{:02}.{:03}Z",
        t / 3600000,
        t / 60000 % 60,
        t / 1000 % 60,
        t % 1000
    )
}
fn minutes(s: &str) -> Result<i64> {
    let b = s.as_bytes();
    if b.len() != 5 || b[2] != b':' || !b[..2].iter().chain(&b[3..]).all(u8::is_ascii_digit) {
        return Err(internal());
    }
    let pair = |i: usize| i64::from((b[i] - 48) * 10 + b[i + 1] - 48);
    Ok(pair(0) * 60 + pair(3))
}
fn array(v: &V) -> &[V] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn text(v: &V) -> &str {
    trim(v.as_str().unwrap_or_default())
}
fn value<'a>(v: &'a V, section: &str, k: &str) -> Option<&'a V> {
    v.get(k).or_else(|| {
        let s = array(&v["sections"]).iter().find(|s| s["id"] == section)?;
        s["data"].get(k).or_else(|| s["values"].get(k)).or_else(|| {
            if let Some(fields) = s["fields"].as_array() {
                let f = fields.iter().find(|f| f["key"] == k)?;
                f.get("value")
                    .filter(|v| !v.is_null())
                    .or_else(|| f.get("answer").filter(|v| !v.is_null()))
                    .or_else(|| f.get("defaultValue"))
            } else {
                s.get(k)
            }
        })
    })
}
fn number(v: &V) -> Result<f64> {
    match v {
        V::Bool(b) => Ok(f64::from(*b)),
        V::String(_) if text(v).is_empty() => Ok(0.),
        V::String(_) => text(v).parse().map_err(|_| internal()),
        _ => v.as_f64().ok_or_else(internal),
    }
}
fn recurrence(raw: &V, due: i64) -> Result<V> {
    let kind = raw
        .as_str()
        .or_else(|| raw["type"].as_str())
        .ok_or_else(internal)?;
    let cron = &raw["customCron"];
    if !matches!(kind, "ONCE" | "DAILY" | "WEEKLY" | "CUSTOM")
        || (kind == "CUSTOM" && text(cron).is_empty())
    {
        return Err(internal());
    }
    let mut r = json!({"type":kind,"isMaster":true});
    if !text(cron).is_empty() {
        r["cronExpression"] = cron.clone()
    }
    let days = if raw["defaultEndOffsetDays"].is_null() {
        &raw["endAfterDays"]
    } else {
        &raw["defaultEndOffsetDays"]
    };
    if !days.is_null() {
        let n = number(days)?;
        if n < 0. {
            return Err(internal());
        }
        r["endDate"] = json!(iso(offset(due, n * 24. * 60. * 60. * 1000.)?));
    }
    Ok(r)
}
fn audience(v: &V) -> Option<&'static str> {
    match v.as_str()? {
        "EMPLOYEE" | "EMPLOYEE_TASK" => Some(STAFF),
        "PARENT" | "PARENT_TASK" => Some(PARENT),
        _ => None,
    }
}
fn seed(i: &Instance, c: &Context<'_>, role: &str, assigned: &V) -> V {
    let who = if audience(assigned).unwrap_or(role) == PARENT {
        c.parent
    } else {
        c.staff
    };
    let mut s = json!({"source":c.source,"templateId":i.template,"organisationId":i.org});
    if let Some(a) = &i.appointment {
        s["appointmentId"] = json!(a)
    }
    if let Some(p) = c.patient {
        s["patientId"] = json!(p)
    }
    s["createdBy"] = json!(c.creator);
    s["assignedBy"] = json!(c.creator);
    s["assignedTo"] = json!(who);
    s["audience"] = json!(role);
    s
}
fn finish(mut data: V, due: i64, raw: &V, reminder: &V) -> Result<Seed> {
    data["dueAt"] = json!(iso(due));
    if !raw.is_null() {
        data["recurrence"] = recurrence(raw, due)?
    }
    if reminder.is_number() {
        data["reminder"] = json!({"enabled":true,"offsetMinutes":reminder})
    }
    Ok(Seed { data })
}
fn single(i: &Instance, c: &Context<'_>) -> Result<Seed> {
    let get = |s, k| value(&i.input, s, k).unwrap_or(&V::Null);
    let category = get("definition", "category");
    let kind = get("definition", "taskKind");
    let kind = if kind.is_null() { category } else { kind };
    if !matches!(
        kind.as_str(),
        Some(
            "MEDICATION"
                | "OBSERVATION_TOOL"
                | "HYGIENE"
                | "DIET"
                | "CUSTOM"
                | "CARE"
                | "PROCEDURE"
                | "DIAGNOSTIC"
                | "COMMUNICATION"
                | "BILLING"
                | "RECORD"
                | "ADMIN"
        )
    ) {
        return Err(internal());
    }
    let role = audience(get("assignment", "defaultRole")).ok_or_else(internal)?;
    let due = offset(
        millis(c.anchor),
        get("timing", "dueOffsetMinutes")
            .as_f64()
            .unwrap_or_default()
            * 60000.,
    )?;
    let mut s = seed(i, c, role, get("assignment", "defaultAssigneeRole"));
    let name = text(get("definition", "name"));
    s["category"] = if text(category).is_empty() {
        kind.clone()
    } else {
        json!(text(category))
    };
    s["name"] = json!(if name.is_empty() { "Task" } else { name });
    for (section, k, out) in [
        ("definition", "description", "description"),
        ("definition", "defaultMedication", "medication"),
        (
            "assignment",
            "defaultObservationToolId",
            "observationToolId",
        ),
    ] {
        if let Some(v) = value(&i.input, section, k)
            && (!v.is_null() || out == "medication")
        {
            s[out] = v.clone()
        }
    }
    let mut task = finish(
        s,
        due,
        get("timing", "recurrence"),
        get("timing", "defaultReminderOffsetMinutes"),
    )?;
    let sync = get("assignment", "syncWithCalendar");
    if !sync.is_null() {
        task.data["syncWithCalendar"] = sync.clone();
    }
    Ok(task)
}
// Iterative postorder avoids recursion on long chains. Anonymous blocks
// participate in reference validation but are emitted at their input position.
fn ordered(raw: &V) -> Result<Vec<&V>> {
    let blocks: Vec<_> = array(raw).iter().filter(|v| v.is_object()).collect();
    let lookup: HashMap<_, _> = blocks
        .iter()
        .map(|&b| (text(&b["id"]), b))
        .filter(|(id, _)| !id.is_empty())
        .collect();
    if lookup.is_empty() {
        return Ok(blocks);
    }
    let deps = |b: &V| {
        array(&b["dependsOn"])
            .iter()
            .map(text)
            .filter(|id| !id.is_empty())
            .map(|id| lookup.get(id).copied().ok_or_else(internal))
            .collect::<Result<Vec<_>>>()
    };
    let mut result = vec![];
    let mut active = HashSet::new();
    let mut done = HashSet::new();
    for root in blocks {
        let mut stack = vec![(root, false)];
        while let Some((b, exit)) = stack.pop() {
            let id = text(&b["id"]);
            if exit {
                active.remove(id);
                done.insert(id);
                result.push(b);
                continue;
            }
            let refs = deps(b)?;
            if id.is_empty() {
                result.push(b)
            } else if !done.contains(id) {
                if !active.insert(id) {
                    return Err(internal());
                }
                stack.push((b, true));
                stack.extend(refs.into_iter().rev().map(|r| (r, false)));
            }
        }
    }
    Ok(result)
}
fn at(day: i64, time: &str) -> Result<i64> {
    offset(day, (minutes(time)? * 60000) as f64)
}
fn adjust(base: i64, exceptions: &V, windows: &V) -> Result<Option<i64>> {
    let day = base - base.rem_euclid(DAY);
    let key = &iso(base)[..10];
    if let Some(e) = array(exceptions)
        .iter()
        .find(|e| e["date"] == key && matches!(e["mode"].as_str(), Some("SKIP" | "SHIFT")))
    {
        if e["mode"] == "SKIP" {
            return Ok(None);
        }
        if let Some(t) = e["start"].as_str().filter(|s| !s.is_empty()) {
            return at(day, t).map(Some);
        }
    }
    let weekday = ((day - EPOCH).div_euclid(DAY) + 4).rem_euclid(7) as f64;
    let due = (base - day) / 60000;
    let mut best: Option<(bool, i64)> = None;
    for w in array(windows) {
        let (Some(start), Some(end)) = (w["start"].as_str(), w["end"].as_str()) else {
            continue;
        };
        if let Some(days) = w["days"].as_array()
            && !days.iter().any(|v| v.as_f64() == Some(weekday))
        {
            continue;
        }
        let start = minutes(start)?;
        if (start..=minutes(end)?).contains(&due) {
            return Ok(Some(base));
        }
        // Later starts sort first, then wrap to the earliest on the same day.
        let candidate = (start <= due, start);
        best = Some(candidate.min(best.unwrap_or(candidate)));
    }
    match best {
        None => Ok(Some(base)),
        Some((_, m)) => offset(day, (m * 60000) as f64).map(Some),
    }
}
pub(super) fn expand(i: &Instance, c: Context<'_>) -> Result<Vec<Seed>> {
    if i.kind == "TASK_TEMPLATE" {
        return single(i, &c).map(|s| vec![s]);
    }
    let get = |s, k| value(&i.input, s, k).unwrap_or(&V::Null);
    let admission = millis(c.admission);
    let shifted = |s, k| offset(admission, get(s, k).as_f64().unwrap_or_default() * 60000.);
    let anchor = shifted("admission", "admissionOffsetMinutes")?;
    let dom = civil(anchor).2 as f64;
    let windows = get("schedule", "shiftWindows");
    let exceptions = get("schedule", "exceptions");
    if array(windows)
        .iter()
        .chain(array(exceptions))
        .any(V::is_null)
    {
        return Err(internal());
    }
    let mut seeds = vec![];
    for b in ordered(get("schedule", "taskBlocks"))? {
        let delta = if b["dayOffset"].is_null() {
            0.
        } else {
            number(&b["dayOffset"])?
        };
        // setUTCDate truncates the new day of month, not the relative offset.
        let day = offset(
            anchor - anchor.rem_euclid(DAY),
            ((dom + delta).trunc() - dom) * DAY as f64,
        )?;
        let Some(due) = adjust(at(day, text(&b["timeOfDay"]))?, exceptions, windows)? else {
            continue;
        };
        let mut s = seed(
            i,
            &c,
            audience(&b["audience"]).unwrap_or(STAFF),
            &b["assignedRole"],
        );
        s["category"] = json!(text(&b["category"]));
        s["name"] = json!(text(&b["name"]));
        for k in ["additionalNotes", "medication", "observationToolId"] {
            if let Some(v) = b.get(k)
                && (!v.is_null() || k == "medication")
            {
                s[k] = v.clone()
            }
        }
        seeds.push(finish(
            s,
            due,
            &b["recurrence"],
            &b["reminderOffsetMinutes"],
        )?)
    }
    if let Some(name) = get("discharge", "followUpTaskName")
        .as_str()
        .filter(|s| !s.is_empty())
    {
        let due = shifted("discharge", "dischargeOffsetMinutes")?;
        let mut s = seed(i, &c, STAFF, &V::Null);
        s["category"] = json!("Discharge");
        s["name"] = json!(name);
        let reminder = if get("discharge", "signOffRequired") == false {
            V::Null
        } else {
            json!(0)
        };
        seeds.push(finish(s, due, &V::Null, &reminder)?)
    }
    Ok(seeds)
}
