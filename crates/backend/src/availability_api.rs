//! Practitioner schedules, weekly overrides and occupied visit times.
pub mod persistence;
pub mod transport;

use crate::availability::{
    DayOfWeek, Midnight, OccupancyWindow, Slot, WeekSlotSource, compute_week_availability,
    resolve_status_from_slots,
};
use crate::utc;
use jiff::{
    SignedDuration,
    civil::{Date, DateTime},
};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
use serde_json::{Value, json};

#[derive(Debug, PartialEq)]
pub struct Response {
    pub status: u16,
    pub body: Value,
}

fn message(status: u16, text: &str) -> Response {
    Response {
        status,
        body: json!({"message": text}),
    }
}

fn data(value: impl Serialize) -> Response {
    Response {
        status: 200,
        body: json!({"data": value}),
    }
}

pub struct Request<'a> {
    pub method: &'a str,
    /// Absolute path without the query string.
    pub path: &'a str,
    pub query: &'a Value,
    pub body: &'a Value,
    pub now: Timestamp,
}

pub trait WebAuth {
    fn verified_user(&self) -> Result<String, Response>;
    /// None means the practitioner has no active membership.
    fn permissions(&self, actor: &str, org: &str) -> Result<Option<Vec<String>>, StorageError>;
    fn active_target(&self, user: &str, org: &str) -> Result<bool, StorageError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Timestamp(DateTime);

impl Timestamp {
    pub fn from_millis(ms: i64) -> Option<Self> {
        utc::from_millis(ms).map(Self)
    }
    pub fn millis(self) -> i64 {
        utc::millis(self.0)
    }
    fn system_time(self) -> Option<std::time::SystemTime> {
        use std::time::{Duration, UNIX_EPOCH};
        let ms = self.millis();
        let elapsed = Duration::from_millis(ms.unsigned_abs());
        if ms < 0 {
            UNIX_EPOCH.checked_sub(elapsed)
        } else {
            UNIX_EPOCH.checked_add(elapsed)
        }
    }
}

fn requested_date<'de, D: Deserializer<'de>>(d: D) -> Result<Timestamp, D::Error> {
    let value = Value::deserialize(d)?;
    if let Some(raw) = value.as_str().filter(|s| s.len() != 10) {
        return utc::request_time(raw)
            .and_then(|at| Timestamp::from_millis(utc::millis(at)))
            .ok_or_else(|| D::Error::custom("Invalid date"));
    }
    Timestamp::deserialize(&value).map_err(D::Error::custom)
}

fn input_date(v: &Value, error: &str) -> Result<Timestamp, Response> {
    requested_date(v).map_err(|_| message(400, error))
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&utc::iso(self.0))
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let invalid = || D::Error::custom("Invalid date");
        let ms = match Value::deserialize(d)? {
            Value::Number(n) => n.as_i64().ok_or_else(invalid)?,
            Value::String(s) if s.len() == 10 => {
                utc::millis(s.parse::<Date>().map_err(|_| invalid())?.at(0, 0, 0, 0))
            }
            Value::String(s) => utc::millis(utc::rfc3339(&s).ok_or_else(invalid)?),
            _ => return Err(invalid()),
        };
        Self::from_millis(ms).ok_or_else(invalid)
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    #[serde(deserialize_with = "weekday")]
    pub day_of_week: DayOfWeek,
    #[serde(deserialize_with = "slots")]
    pub slots: Vec<Slot>,
}

fn weekday<'de, D: Deserializer<'de>>(d: D) -> Result<DayOfWeek, D::Error> {
    use DayOfWeek::*;
    match String::deserialize(d)?.as_str() {
        "MONDAY" => Ok(Monday),
        "TUESDAY" => Ok(Tuesday),
        "WEDNESDAY" => Ok(Wednesday),
        "THURSDAY" => Ok(Thursday),
        "FRIDAY" => Ok(Friday),
        "SATURDAY" => Ok(Saturday),
        "SUNDAY" => Ok(Sunday),
        _ => Err(D::Error::custom("Invalid weekday")),
    }
}

fn slots<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Slot>, D::Error> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Input {
        start_time: String,
        end_time: String,
        is_available: bool,
    }
    Vec::<Input>::deserialize(d)?
        .into_iter()
        .map(|v| {
            Slot::new(&v.start_time, &v.end_time, v.is_available)
                .map_err(|_| D::Error::custom("Invalid slot"))
        })
        .collect()
}

impl From<Schedule> for WeekSlotSource {
    fn from(s: Schedule) -> Self {
        Self {
            day_of_week: s.day_of_week,
            slots: s.slots,
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Base {
    #[serde(rename = "_id")]
    pub id: String,
    pub organisation_id: String,
    pub user_id: String,
    #[serde(flatten)]
    pub schedule: Schedule,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Weekly {
    #[serde(rename = "_id")]
    pub id: String,
    pub organisation_id: String,
    pub user_id: String,
    pub week_start_date: Timestamp,
    pub overrides: Vec<Schedule>,
    pub created_at: Timestamp,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Source {
    Appointment,
    Blocked,
    Surgery,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Occupancy {
    #[serde(deserialize_with = "requested_date")]
    pub start_time: Timestamp,
    #[serde(deserialize_with = "requested_date")]
    pub end_time: Timestamp,
    pub source_type: Source,
    pub reference_id: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OccupancyRow {
    pub id: String,
    pub organisation_id: String,
    pub user_id: String,
    #[serde(flatten)]
    pub occupancy: Occupancy,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Clone, Copy)]
pub struct Scope<'a> {
    pub org: &'a str,
    pub user: &'a str,
}

#[derive(Clone, Copy)]
pub enum Range {
    /// GET occupancy: startTime < to AND endTime > from.
    Open { from: Timestamp, to: Timestamp },
    /// Week and current status: startTime <= to AND endTime >= from.
    Inclusive { from: Timestamp, to: Timestamp },
}

impl Range {
    pub fn overlaps(self, start: Timestamp, end: Timestamp) -> bool {
        match self {
            Self::Open { from, to } => start < to && end > from,
            Self::Inclusive { from, to } => start <= to && end >= from,
        }
    }
}

/// Only a client-safe message may cross the adapter boundary.
#[derive(Debug)]
pub struct StorageError(pub &'static str);
type Db<T> = Result<T, StorageError>;

impl From<StorageError> for Response {
    fn from(e: StorageError) -> Self {
        message(500, e.0)
    }
}

/// Schedules for one practitioner, except for the organisation-wide listing.
pub trait Storage {
    /// Order by dayOfWeek asc.
    fn base(&self, scope: Scope<'_>) -> Db<Vec<Base>>;
    /// Order by userId, dayOfWeek asc.
    fn base_all(&self, org: &str) -> Db<Vec<Base>>;
    /// Replace all days together, including clearing an empty schedule.
    fn replace_base(&mut self, scope: Scope<'_>, rows: Vec<Schedule>) -> Db<()>;
    fn weekly(&self, scope: Scope<'_>, monday: Timestamp) -> Db<Option<Weekly>>;
    /// Preserve the original identifier and creation time when editing a week.
    fn upsert_week(&mut self, scope: Scope<'_>, monday: Timestamp, rows: Vec<Schedule>) -> Db<()>;
    fn delete_week(&mut self, scope: Scope<'_>, monday: Timestamp) -> Db<()>;
    fn occupancies(&self, scope: Scope<'_>, range: Range) -> Db<Vec<OccupancyRow>>;
    /// calendarBlock targetType=STAFF, targetId=scope.user, organisationId=scope.org.
    fn staff_blocks(&self, scope: Scope<'_>, range: Range) -> Db<Vec<OccupancyWindow>>;
    fn insert(&mut self, scope: Scope<'_>, rows: Vec<Occupancy>, bulk: bool) -> Db<()>;
}

fn monday(date: Timestamp) -> Result<Timestamp, Response> {
    // Sunday selects the following Monday.
    let from_sunday = i64::from(date.0.weekday().to_sunday_zero_offset());
    let day = date
        .0
        .date()
        .checked_sub(SignedDuration::from_hours(24 * from_sunday))
        .and_then(|sunday| sunday.tomorrow())
        .map_err(|_| message(400, "Invalid date"))?;
    Ok(Timestamp(day.at(0, 0, 0, 0)))
}

fn checked_base(store: &impl Storage, scope: Scope<'_>) -> Db<Vec<Base>> {
    let rows = store.base(scope)?;
    if rows
        .iter()
        .any(|r| r.organisation_id != scope.org || r.user_id != scope.user)
    {
        return Err(StorageError("Invalid availability scope"));
    }
    Ok(rows)
}

fn checked_week(store: &impl Storage, scope: Scope<'_>, start: Timestamp) -> Db<Option<Weekly>> {
    let row = store.weekly(scope, start)?;
    if row.as_ref().is_some_and(|r| {
        r.organisation_id != scope.org || r.user_id != scope.user || r.week_start_date != start
    }) {
        return Err(StorageError("Invalid availability scope"));
    }
    Ok(row)
}

fn occupied(store: &impl Storage, scope: Scope<'_>, range: Range) -> Db<Vec<OccupancyRow>> {
    let mut rows = store.occupancies(scope, range)?;
    if rows
        .iter()
        .any(|r| r.organisation_id != scope.org || r.user_id != scope.user)
    {
        return Err(StorageError("Invalid availability scope"));
    }
    rows.retain(|r| range.overlaps(r.occupancy.start_time, r.occupancy.end_time));
    Ok(rows)
}

fn computed(
    store: &impl Storage,
    scope: Scope<'_>,
    at: Timestamp,
    status: bool,
) -> Result<Response, Response> {
    let start = monday(at)?;
    let end = Timestamp::from_millis(start.millis() + 7 * 86_400_000 - 1)
        .ok_or_else(|| message(400, "Invalid date"))?;
    let range = Range::Inclusive {
        from: start,
        to: end,
    };
    let base: Vec<_> = checked_base(store, scope)?
        .into_iter()
        .map(|r| r.schedule.into())
        .collect();
    let overrides: Option<Vec<_>> = checked_week(store, scope, start)?
        .map(|w| w.overrides.into_iter().map(Into::into).collect());
    let mut windows: Vec<_> = occupied(store, scope, range)?
        .into_iter()
        .map(|r| OccupancyWindow {
            start_ms: r.occupancy.start_time.millis(),
            end_ms: r.occupancy.end_time.millis(),
        })
        .collect();
    windows.extend(store.staff_blocks(scope, range)?);
    let invalid = |_| message(500, "Invalid availability date");
    let labels: [String; 7] = std::array::from_fn(|i| {
        (start.0.date() + SignedDuration::from_hours(24 * i as i64)).to_string()
    });
    let week = compute_week_availability(
        Midnight::new(start.millis()).map_err(invalid)?,
        labels.each_ref().map(String::as_str),
        &base,
        overrides.as_deref(),
        &windows,
    )
    .map_err(invalid)?;
    let day = &week[at.0.weekday().to_monday_zero_offset() as usize];
    let date = at.0.date();
    if status {
        let busy = !occupied(store, scope, Range::Inclusive { from: at, to: at })?.is_empty();
        let midnight = Midnight::new(utc::millis(date.at(0, 0, 0, 0))).map_err(invalid)?;
        let status = resolve_status_from_slots(at.millis(), midnight, &day.slots, busy);
        return Ok(Response {
            status: 200,
            body: json!({"status":status}),
        });
    }
    Ok(data(
        json!({"date":date.to_string(),"dayOfWeek":day.day_of_week,"slots":day.slots}),
    ))
}

fn parse<T: serde::de::DeserializeOwned>(value: &Value, error: &str) -> Result<T, Response> {
    T::deserialize(value).map_err(|_| message(400, error))
}

fn target<'a>(auth: &impl WebAuth, scope: Scope<'a>, user: &'a str) -> Result<Scope<'a>, Response> {
    let user = user.trim();
    if user.is_empty() || (scope.user != user && !auth.active_target(user, scope.org)?) {
        return Err(message(
            403,
            "You are not associated with this organisation",
        ));
    }
    Ok(Scope { user, ..scope })
}

/// Dispatch an availability request after URL decoding.
pub fn handle(req: Request<'_>, auth: &impl WebAuth, store: &mut impl Storage) -> Response {
    dispatch(req, auth, store).unwrap_or_else(|error| error)
}

fn dispatch(
    req: Request<'_>,
    auth: &impl WebAuth,
    store: &mut impl Storage,
) -> Result<Response, Response> {
    let missing = || message(404, "Not found");
    let path = req
        .path
        .strip_prefix("/fhir/v1/availability/")
        .ok_or_else(missing)?;
    let (org, route) = path
        .trim_end_matches('/')
        .split_once('/')
        .ok_or_else(missing)?;
    let org = org.trim();
    let actor = auth.verified_user()?;
    let user = actor.trim();
    if org.is_empty() || user.is_empty() {
        return Err(message(400, "Missing userId or organisationId"));
    }
    let perms = auth
        .permissions(user, org)
        .map_err(|_| message(500, "Failed to resolve permissions"))?
        .ok_or_else(|| message(403, "You are not associated with this organisation"))?;
    let required = match req.method {
        "GET" => "appointments:view:any",
        "POST" | "DELETE" => "appointments:edit:any",
        _ => return Err(missing()),
    };
    if !perms.iter().any(|p| p == required) {
        return Err(message(403, "Forbidden – insufficient permissions"));
    }
    let scope = Scope { org, user };
    let body = req.body;
    let query = req.query;
    let weekly_date = || {
        monday(input_date(
            &query["weekStartDate"],
            "Missing or invalid params",
        )?)
    };
    match (req.method, route) {
        ("GET", "base") => Ok(data(checked_base(store, scope)?)),
        ("GET", "base/all") => {
            let rows = store.base_all(org)?;
            if rows.iter().any(|r| r.organisation_id != org) {
                return Err(message(500, "Invalid availability scope"));
            }
            Ok(data(rows))
        }
        ("DELETE", "base") => {
            store.replace_base(scope, vec![])?;
            Ok(message(200, "Base availability deleted"))
        }
        ("POST", path) if path == "base" || path.ends_with("/base") => {
            let scope = if let Some(id) = path.strip_suffix("/base") {
                if id.contains('/') || id.is_empty() {
                    return Err(missing());
                }
                target(auth, scope, id)?
            } else {
                scope
            };
            let rows = parse(&body["availabilities"], "Missing or invalid payload")?;
            store.replace_base(scope, rows)?;
            let saved: Vec<_> = checked_base(store, scope)?
                .into_iter()
                .map(|r| r.schedule)
                .collect();
            Ok(Response {
                status: 201,
                body: json!({"message":"Base availability saved","data":saved}),
            })
        }
        ("GET", "weekly") => checked_week(store, scope, weekly_date()?)?
            .map(data)
            .ok_or_else(|| message(404, "No override found")),
        ("DELETE", "weekly") => {
            store.delete_week(scope, weekly_date()?)?;
            Ok(message(200, "Override deleted"))
        }
        ("POST", "weekly") => {
            let row: Schedule = parse(&body["overrides"], "Missing fields")?;
            if body["weekStartDate"].is_null() || body["weekStartDate"] == "" {
                return Err(message(400, "Missing fields"));
            }
            let start = monday(input_date(&body["weekStartDate"], "Invalid date")?)?;
            let mut rows = checked_week(store, scope, start)?
                .map(|w| w.overrides)
                .unwrap_or_default();
            if let Some(prev) = rows.iter_mut().find(|r| r.day_of_week == row.day_of_week) {
                *prev = row;
            } else {
                rows.push(row);
            }
            store.upsert_week(scope, start, rows)?;
            Ok(message(201, "Weekly override added"))
        }
        ("POST", "occupancy") => {
            store.insert(scope, vec![parse(body, "Invalid payload")?], false)?;
            Ok(message(201, "Occupancy added"))
        }
        ("POST", "occupancy/bulk") => {
            let fields = || message(400, "Missing fields");
            let org_id = body["organisationId"].as_str().ok_or_else(fields)?.trim();
            let id = body["userId"].as_str().ok_or_else(fields)?.trim();
            if org_id.is_empty() || id.is_empty() || !body["occupancies"].is_array() {
                return Err(fields());
            }
            if org_id != org {
                return Err(message(403, "Forbidden – insufficient permissions"));
            }
            let scope = target(auth, scope, id)?;
            let items = parse(&body["occupancies"], "Invalid occupancy payload")?;
            store.insert(scope, items, true)?;
            Ok(message(201, "Occupancies added"))
        }
        ("GET", "occupancy") => {
            let range = Range::Open {
                from: input_date(&query["startDate"], "Missing filters")?,
                to: input_date(&query["endDate"], "Missing filters")?,
            };
            Ok(data(occupied(store, scope, range)?))
        }
        ("GET", "final") => computed(
            store,
            scope,
            input_date(&query["referenceDate"], "Missing parameters")?,
            false,
        ),
        ("GET", "status") => computed(store, scope, req.now, true),
        _ => Err(missing()),
    }
}
