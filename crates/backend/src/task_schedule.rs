//! Apply, regenerate and cancel task schedules for a visit.
use serde_json::{Value, json};
use yc_shared::{
    companion::Date,
    ecma_whitespace,
    task_schedule::{Options, Schedule, bundle, instant, parameters_with_local},
};

pub struct Session<'a> {
    pub user: &'a str,
    pub active_org: Option<&'a str>,
    pub permissions: &'a [&'a str],
}
pub struct Instance {
    pub id: String,
    pub org: String,
    pub author: Option<String>,
    pub signer: Option<String>,
    pub template: String,
    pub version: i32,
    pub kind: String,
    pub ownership: String,
    pub input: Value,
    pub appointment: Option<String>,
    pub encounter: Option<String>,
    pub case_id: Option<String>,
    pub signed: Option<Date>,
    pub created: Date,
    pub schedule: Option<Schedule>,
}
pub struct Listed {
    pub schedule: Schedule,
    pub encounter: String,
    pub updated: Date,
    pub created: Date,
}
pub struct Appointment {
    pub org: String,
    pub id: String,
    pub encounter: Option<String>,
    pub inpatient: bool,
    pub start: Option<Date>,
    pub patient: Value,
    pub lead: Value,
    pub support: Value,
}
pub mod engine;
mod materialize;
pub struct Context<'a> {
    pub anchor: &'a Date,
    pub admission: &'a Date,
    pub patient: Option<&'a str>,
    pub parent: &'a str,
    pub staff: &'a str,
    pub source: &'static str,
    pub creator: &'a str,
}
pub struct Seed {
    /// Serialized blueprint output with normalized dates, supplied by the materializer.
    pub data: Value,
}
#[derive(Debug)]
pub struct Error(pub u16, pub String);
pub type Result<T> = std::result::Result<T, Error>;
const FORBIDDEN: &str = "Forbidden – insufficient permissions";
fn err(code: u16, msg: &str) -> Error {
    Error(code, msg.into())
}
fn internal() -> Error {
    err(500, "Internal Server Error")
}
fn trim(s: &str) -> &str {
    s.trim_matches(ecma_whitespace)
}

/// Adapter must execute the closure once atomically, rolling back every error
/// (including task changes). Commit/rollback failures must return an error.
pub trait Transaction {
    fn run(&mut self, operation: impl FnOnce(&mut dyn Store) -> Result<Value>) -> Result<Value>;
}
/// Tasks belong to one practice and schedule. Cancelling one schedule
/// must leave all others unchanged.
pub trait Store {
    fn list(&mut self, org: &str, encounter: &str, owner: Option<&str>) -> Result<Vec<Listed>>;
    fn load(&mut self, id: &str) -> Result<Option<Instance>>;
    fn appointment(&mut self, org: &str, id: &str) -> Result<Option<Appointment>>;
    fn admission(&mut self, org: &str, encounter: &str) -> Result<Option<Date>>;
    fn cancel(&mut self, org: &str, schedule: &str, task: &str, user: &str) -> Result<()>;
    /// Insert when id is empty, otherwise update by instance. Persist instance links.
    fn persist(
        &mut self,
        i: &Instance,
        patient: Option<&str>,
        schedule: &Schedule,
    ) -> Result<String>;
    fn create(
        &mut self,
        schedule: &Schedule,
        seed: &Seed,
        notify: Option<bool>,
    ) -> Result<Option<String>>;
    fn update(&mut self, schedule: &Schedule) -> Result<()>;
}

pub fn handle(
    tx: &mut impl Transaction,
    session: Option<&Session<'_>>,
    method: &str,
    path: &str,
    body: &Value,
    now: &Date,
) -> (u16, Value) {
    match route(tx, session, method, path, body, now) {
        Ok(v) => (200, v),
        Err(Error(code, message)) => (code, json!({"message":message})),
    }
}
fn local_time(input: &str) -> Option<Date> {
    let clock = input.parse::<Date>().ok()?;
    let local = clock.as_iso().strip_suffix('Z')?.parse().ok()?;
    let zone = jiff::tz::TimeZone::try_system().ok()?;
    zone.to_timestamp(local).ok()?.to_string().parse().ok()
}

fn route(
    tx: &mut impl Transaction,
    session: Option<&Session<'_>>,
    method: &str,
    path: &str,
    body: &Value,
    now: &Date,
) -> Result<Value> {
    let missing = || err(404, "Not Found");
    let parts: Vec<_> = path
        .strip_prefix("/fhir/v1/task-schedule/organisation/")
        .ok_or_else(missing)?
        .split('/')
        .collect();
    let (org, id, action) = match (method, parts.as_slice()) {
        ("GET", [org, "encounter", id]) => (*org, *id, "list"),
        (
            "POST",
            [
                org,
                "template-instance",
                id,
                a @ ("$apply" | "$pause" | "$resume" | "$cancel" | "$regenerate"),
            ],
        ) => (*org, *id, *a),
        _ => return Err(missing()),
    };
    if id.is_empty() || org.is_empty() {
        return Err(missing());
    }
    let s = session.ok_or_else(|| err(401, "Unauthorized"))?;
    let (org, id, user) = (trim(org), trim(id), trim(s.user));
    if org.is_empty() {
        return Err(err(400, "Invalid organisationId"));
    }
    if user.is_empty() {
        return Err(err(400, "Invalid actorId"));
    }
    if s.active_org != Some(org) {
        return Err(err(403, "You are not associated with this organisation"));
    }
    let (wide, narrow) = if action == "list" {
        ("tasks:view:any", "tasks:view:own")
    } else {
        ("tasks:edit:any", "tasks:edit:own")
    };
    let any = s.permissions.contains(&wide);
    if !any && !s.permissions.contains(&narrow) {
        return Err(err(403, FORBIDDEN));
    }
    if action == "list" {
        if id.is_empty() {
            return Err(err(400, "Invalid encounterId"));
        }
        return tx.run(|db| {
            let mut rows = db.list(org, id, (!any).then_some(user))?;
            rows.retain(|r| {
                r.schedule.organisation_id == org
                    && r.encounter == id
                    && (any
                        || r.schedule.created_by == user
                        || r.schedule.activated_by.as_deref() == Some(user))
            });
            rows.sort_by(|a, b| {
                (instant(&b.updated), instant(&b.created))
                    .cmp(&(instant(&a.updated), instant(&a.created)))
            });
            Ok(bundle(rows.into_iter().map(|r| r.schedule)))
        });
    }
    if id.is_empty() {
        return Err(err(404, "Template instance not found"));
    }
    let options = if matches!(action, "$apply" | "$regenerate") {
        let opts = parameters_with_local(body, action == "$regenerate", &local_time)
            .map_err(|_| internal())?;
        // Never turn a failed deferral or malformed notification into a forced launch.
        if opts.force
            && body["resourceType"] == "Parameters"
            && body["parameter"].as_array().is_some_and(|items| {
                items.iter().any(|item| {
                    (item["name"] == "deferUntil" && opts.defer_until.is_none())
                        || (item["name"] == "notify" && opts.notify.is_none())
                })
            })
        {
            return Err(internal());
        }
        opts
    } else {
        Options::default()
    };
    tx.run(|db| {
        let mut i = db
            .load(id)?
            .ok_or_else(|| err(404, "Template instance not found"))?;
        if i.org != org
            || i.id != id
            || i.schedule
                .as_ref()
                .is_some_and(|s| s.organisation_id != org || s.template_instance_id != id)
        {
            return Err(err(
                403,
                "Template instance does not belong to organisation",
            ));
        }
        if action != "$apply" && i.schedule.is_none() {
            return Err(err(404, "Task schedule not found"));
        }
        if !any
            && i.author.as_deref() != Some(user)
            && i.signer.as_deref() != Some(user)
            && !i.schedule.as_ref().is_some_and(|s| s.created_by == user)
        {
            return Err(err(403, FORBIDDEN));
        }
        if matches!(action, "$apply" | "$regenerate") {
            return launch(db, &i, user, now, options);
        }
        let mut row = i.schedule.take().unwrap();
        if action == "$cancel" {
            let ids = cancel(db, &row, user)?;
            row.status = "CANCELLED".into();
            row.completed_at = Some(now.clone());
            row.generated_task_ids = json!(ids);
        } else {
            if action == "$resume" && row.status != "PAUSED" {
                return Err(err(400, "Schedule is not paused"));
            }
            row.status = if action == "$resume" {
                "ACTIVE"
            } else {
                "PAUSED"
            }
            .into();
            row.activated_by = Some(user.into());
        }
        db.update(&row)?;
        Ok(row.task(&[]))
    })
}
fn ids(s: &Schedule) -> Vec<String> {
    s.ids()
        .filter(|id| !trim(id).is_empty())
        .map(String::from)
        .collect()
}
fn cancel(db: &mut dyn Store, s: &Schedule, user: &str) -> Result<Vec<String>> {
    let tasks = ids(s);
    for task in &tasks {
        db.cancel(&s.organisation_id, &s.id, task, user)?
    }
    Ok(tasks)
}
fn key(v: &Value) -> Option<&str> {
    v["id"].as_str().map(trim).filter(|s| !s.is_empty())
}

fn launch(db: &mut dyn Store, i: &Instance, user: &str, now: &Date, opt: Options) -> Result<Value> {
    if let Some(old) = &i.schedule
        && old
            .generated_task_ids
            .as_array()
            .is_some_and(|a| !a.is_empty())
    {
        if !opt.force {
            return Ok(old.task(&ids(old)));
        }
        cancel(db, old, user)?;
    }
    let single = i.kind == "TASK_TEMPLATE";
    if !single && i.kind != "CARE_PATHWAY" {
        return Err(err(
            400,
            "Template kind does not support task workflow generation",
        ));
    }
    let appt = if let Some(id) = i.appointment.as_deref().filter(|id| !id.is_empty()) {
        Some(
            db.appointment(&i.org, id)?
                .filter(|a| a.org == i.org && a.id == id)
                .ok_or_else(|| err(403, "Appointment does not belong to organisation"))?,
        )
    } else {
        None
    };
    let a = appt.as_ref();
    let encounter = i
        .encounter
        .as_ref()
        .or_else(|| a.and_then(|v| v.encounter.as_ref()));
    let admitted = match encounter {
        Some(e) if !e.is_empty() => db.admission(&i.org, e)?,
        _ => None,
    };
    if !single && admitted.is_none() && !a.is_some_and(|v| v.inpatient) {
        return Err(err(
            400,
            "Care pathway schedules require an inpatient appointment or admission",
        ));
    }
    let anchor = a
        .and_then(|v| v.start.as_ref())
        .or(i.signed.as_ref())
        .unwrap_or(&i.created);
    let patient = a.and_then(|v| key(&v.patient));
    let context = Context {
        anchor,
        admission: admitted.as_ref().unwrap_or(anchor),
        patient,
        parent: a.and_then(|v| key(&v.patient["parent"])).unwrap_or(user),
        staff: a
            .and_then(|v| key(&v.lead).or_else(|| v.support.as_array()?.iter().find_map(key)))
            .unwrap_or(user),
        source: if i.ownership == "YC_LIBRARY" {
            "YC_LIBRARY"
        } else {
            "ORG_TEMPLATE"
        },
        creator: user,
    };
    let seeds = materialize::expand(i, context)?;
    let defer = opt.defer_until.filter(|d| instant(d) > instant(now));
    let mut metadata = json!({"templateKind":i.kind,"ownership":i.ownership});
    if let Some(d) = &defer {
        metadata["deferredUntil"] = json!(d)
    }
    let mut row = Schedule {
        id: i
            .schedule
            .as_ref()
            .map(|r| r.id.clone())
            .unwrap_or_default(),
        template_instance_id: i.id.clone(),
        template_id: i.template.clone(),
        template_version: i.version,
        template_kind: i.kind.clone(),
        organisation_id: i.org.clone(),
        created_by: user.into(),
        activated_by: Some(user.into()),
        activated_at: Some(defer.as_ref().unwrap_or(now).clone()),
        status: if defer.is_some() {
            "DRAFT"
        } else if single {
            "COMPLETED"
        } else {
            "ACTIVE"
        }
        .into(),
        schedule_input: i.input.clone(),
        materialized_seeds: Value::Array(seeds.iter().map(|s| s.data.clone()).collect()),
        generated_task_ids: Value::Null,
        completed_at: (single && defer.is_none()).then(|| now.clone()),
        last_materialized_at: Some(now.clone()),
        metadata,
    };
    let saved = db.persist(i, patient, &row)?;
    if saved.is_empty() || (!row.id.is_empty() && saved != row.id) {
        return Err(internal());
    }
    row.id = saved;
    if defer.is_none() {
        let mut tasks = vec![];
        for seed in &seeds {
            if let Some(id) = db.create(&row, seed, opt.notify)? {
                tasks.push(id)
            }
        }
        if tasks.len() < seeds.len() {
            row.metadata["skippedSeeds"] = json!(seeds.len() - tasks.len())
        }
        row.generated_task_ids = json!(tasks);
        db.update(&row)?;
    }
    Ok(row.task(&[]))
}
