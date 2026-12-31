//! One synchronous tick. The host supplies a single clock snapshot.
use super::{Date, Result, Schedule, Value as V, err, instant, json, trim};

pub struct Registration {
    pub queue: &'static str,
    pub repeat: &'static str,
    pub every_ms: u32,
    pub job: &'static str,
    pub remove_on_complete: bool,
    pub retain_failures: u32,
}
pub const RUN: Registration = Registration {
    queue: "task-schedule",
    repeat: "task-schedule-repeat",
    every_ms: 60000,
    job: "run",
    remove_on_complete: true,
    retain_failures: 50,
};

pub struct Candidate {
    pub row: Schedule,
    pub updated: Date,
    /// Each regenerated schedule starts a new revision.
    pub generation: String,
}
pub struct Step<'a> {
    pub expected: &'a Candidate,
    pub index: usize,
}
/// Bound to a single Step. Persist only progress fields, preserving all other data.
/// Each resulting task belongs to the practice and revision that created it.
pub trait Progress {
    fn create(&mut self, input: &V, notify: bool) -> Result<Option<String>>;
    fn checkpoint(&mut self, ids: &[String], metadata: Option<&V>) -> Result<()>;
}
pub trait Adapter {
    fn candidates(&mut self, practice: &str, now: &Date) -> Result<Vec<Candidate>>;
    /// Apply a step once per practice, schedule, revision and position, including skips.
    /// Save the task and progress together. A concurrent change to status, inputs,
    /// revision or progress invalidates the snapshot, including on a retry.
    fn atomic(
        &mut self,
        step: Step<'_>,
        op: impl FnOnce(&mut dyn Progress) -> Result<()>,
    ) -> Result<()>;
    /// Finish only if the schedule and its progress still match.
    fn finish(
        &mut self,
        expected: &Candidate,
        status: &str,
        completed: Option<&Date>,
        now: &Date,
    ) -> Result<()>;
}
fn truth(v: &V) -> bool {
    match v {
        V::Null => false,
        V::Bool(b) => *b,
        V::String(s) => !s.is_empty(),
        V::Number(n) => n.as_f64() != Some(0.),
        _ => true,
    }
}
fn object(v: &V) -> bool {
    v.is_object() || v.is_array()
}
fn strings(v: &V, names: &[&str]) -> V {
    let mut out = json!({});
    for &k in names {
        if v[k].is_string() {
            out[k] = v[k].clone();
        }
    }
    out
}
fn invalid() -> super::Error {
    err(400, "Invalid schedule seed payload")
}
fn date(v: &V) -> Result<V> {
    let d: Date = v
        .as_str()
        .ok_or_else(invalid)?
        .parse()
        .map_err(|_| invalid())?;
    Ok(json!(d))
}
fn normalize(v: &V, org: &str) -> Result<V> {
    let mut s = strings(
        v,
        &[
            "templateId",
            "appointmentId",
            "patientId",
            "assignedBy",
            "libraryTaskId",
            "description",
            "additionalNotes",
            "observationToolId",
            "timezone",
            "calendarEventId",
        ],
    );
    for k in [
        "organisationId",
        "createdBy",
        "assignedTo",
        "category",
        "name",
    ] {
        s[k] = json!(v[k].as_str().ok_or_else(invalid)?);
    }
    if s["organisationId"] != org {
        return Err(err(403, "Wrong practice"));
    }
    s["dueAt"] = date(&v["dueAt"])?;
    s["source"] = match v["source"].as_str() {
        Some("YC_LIBRARY" | "CUSTOM") => v["source"].clone(),
        _ => json!("ORG_TEMPLATE"),
    };
    s["audience"] = if v["audience"] == "PARENT_TASK" {
        json!("PARENT_TASK")
    } else {
        json!("EMPLOYEE_TASK")
    };
    for (k, keep) in [
        ("medication", object(&v["medication"])),
        ("attachments", v["attachments"].is_array()),
        ("syncWithCalendar", v["syncWithCalendar"].is_boolean()),
    ] {
        if keep {
            s[k] = v[k].clone()
        }
    }
    let r = &v["recurrence"];
    if object(r) {
        let mut a = strings(r, &["masterTaskId", "cronExpression"]);
        a["type"] = match r["type"].as_str() {
            Some("DAILY" | "WEEKLY" | "CUSTOM") => r["type"].clone(),
            _ => json!("ONCE"),
        };
        a["isMaster"] = json!(truth(&r["isMaster"]));
        if r["endDate"].as_str().is_some_and(|x| !x.is_empty()) {
            a["endDate"] = date(&r["endDate"])?
        }
        s["recurrence"] = a;
    }
    let r = &v["reminder"];
    if object(r) {
        let mut a = strings(r, &["scheduledNotificationId"]);
        a["enabled"] = json!(truth(&r["enabled"]));
        a["offsetMinutes"] = if r["offsetMinutes"].is_number() {
            r["offsetMinutes"].clone()
        } else {
            json!(0)
        };
        s["reminder"] = a;
    }
    Ok(s)
}
fn process(db: &mut impl Adapter, mut c: Candidate, now: &Date) -> Result<()> {
    let r = &c.row;
    let Some(raw) = r.materialized_seeds.as_array() else {
        return Ok(());
    };
    let mut ids = serde_json::from_value::<Vec<String>>(r.generated_task_ids.clone())
        .ok()
        .filter(|a| a.iter().all(|x| !trim(x).is_empty()))
        .unwrap_or_default();
    let count = r.metadata["skippedSeeds"]
        .as_f64()
        .unwrap_or_default()
        .max(0.);
    if count.fract() != 0. {
        return Err(invalid());
    }
    let mut skips = count as usize;
    let start = ids.len().saturating_add(skips);
    if start >= raw.len() {
        return Ok(());
    }
    if trim(&c.generation).is_empty() || trim(&r.id).is_empty() {
        return Err(invalid());
    }
    let seeds = raw
        .iter()
        .map(|v| normalize(v, &r.organisation_id))
        .collect::<Result<Vec<_>>>()?;
    for (index, input) in seeds.iter().enumerate().skip(start) {
        let mut metadata = c.row.metadata.clone();
        db.atomic(
            Step {
                expected: &c,
                index,
            },
            |tx| {
                if let Some(id) = tx.create(input, false)? {
                    if trim(&id).is_empty() || ids.contains(&id) {
                        return Err(invalid());
                    }
                    ids.push(id);
                } else {
                    skips += 1
                }
                if skips > 0 {
                    if metadata.is_null() {
                        metadata = json!({})
                    }
                    if !metadata.is_object() {
                        return Err(invalid());
                    }
                    metadata["skippedSeeds"] = json!(skips);
                }
                tx.checkpoint(&ids, (skips > 0).then_some(&metadata))
            },
        )?;
        c.row.generated_task_ids = json!(ids);
        c.row.metadata = metadata;
    }
    let single = c.row.template_kind == "TASK_TEMPLATE";
    db.finish(
        &c,
        if single { "COMPLETED" } else { "ACTIVE" },
        single.then_some(now),
        now,
    )
}
/// Return ordered schedule errors. A scan failure instead fails the invocation.
pub fn run(
    db: &mut impl Adapter,
    practice: &str,
    now: &Date,
) -> Result<Vec<(String, super::Error)>> {
    if trim(practice).is_empty() {
        return Err(err(403, "Missing practice"));
    }
    let mut rows = db.candidates(practice, now)?;
    rows.retain(|c| {
        c.row.organisation_id == practice
            && matches!(c.row.status.as_str(), "DRAFT" | "ACTIVE")
            && c.row
                .activated_at
                .as_ref()
                .is_some_and(|d| instant(d) <= instant(now))
    });
    rows.sort_by(|a, b| {
        a.row
            .activated_at
            .as_ref()
            .map(instant)
            .cmp(&b.row.activated_at.as_ref().map(instant))
            .then_with(|| instant(&a.updated).cmp(&instant(&b.updated)))
    });
    let mut errors = vec![];
    for c in rows {
        let id = c.row.id.clone();
        if let Err(e) = process(db, c, now) {
            errors.push((id, e))
        }
    }
    Ok(errors)
}
