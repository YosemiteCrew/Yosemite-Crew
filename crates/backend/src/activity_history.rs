//! Read a practice's activity feed and individual histories.

pub use crate::availability_api::Response;
use crate::keyset;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json, value::RawValue};
use yc_shared::{companion::Date, ecma_whitespace as whitespace};

#[derive(Clone, PartialEq, Eq)]
pub struct Membership {
    pub organisation_id: String,
    pub active: bool,
    pub permissions: Vec<String>,
    /// Changes when the signed-in member or their access changes.
    pub revision: u64,
}

pub struct Position {
    pub millis: i64,
    pub id: String,
}

pub struct FeedQuery {
    pub organisation_id: String,
    pub after: Option<Position>,
    pub take: usize,
}

impl FeedQuery {
    /// Time bounds in this query are signed Unix milliseconds.
    pub fn plan(&self) -> Value {
        let mut filter = json!({"organisationId": self.organisation_id});
        if let Some(p) = &self.after {
            filter["OR"] = json!([
                {"occurredAt":{"lt":p.millis}},
                {"occurredAt":p.millis,"id":{"lt":p.id}}
            ]);
        }
        json!({
            "where":filter,
            "select":{"id":true,"patientId":true,"eventType":true,"actorType":true,
                "actorName":true,"entityType":true,"occurredAt":true},
            "orderBy":[{"occurredAt":"desc"},{"id":"desc"}],
            "take":self.take
        })
    }
}

/// Only summary fields are visible on the practice feed.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Summary {
    pub id: String,
    pub patient_id: String,
    pub event_type: String,
    pub actor_type: Option<String>,
    pub actor_name: Option<String>,
    pub entity_type: Option<String>,
    pub occurred_at: Date,
}

pub struct ScopedSummary {
    pub organisation_id: String,
    pub entry: Summary,
}

pub enum Subject {
    Companion {
        patient_id: String,
        events: Vec<String>,
        entities: Vec<String>,
    },
    Appointment(String),
}

pub struct HistoryQuery {
    pub organisation_id: String,
    pub subject: Subject,
    pub before: Option<Date>,
    pub take: usize,
}

impl HistoryQuery {
    pub fn plan(&self) -> Value {
        let mut filter = json!({"organisationId":self.organisation_id});
        match &self.subject {
            Subject::Companion {
                patient_id,
                events,
                entities,
            } => {
                filter["patientId"] = json!(patient_id);
                if !events.is_empty() {
                    filter["eventType"] = json!({"in":events});
                }
                if !entities.is_empty() {
                    filter["entityType"] = json!({"in":entities});
                }
            }
            Subject::Appointment(id) => {
                filter["OR"] = json!([
                    {"entityType":"APPOINTMENT","entityId":id},
                    {"metadata":{"path":["appointmentId"],"equals":id}}
                ]);
            }
        }
        if let Some(date) = &self.before {
            filter["occurredAt"] = json!({"lt":date});
        }
        json!({"where":filter,"orderBy":{"occurredAt":"desc"},"take":self.take})
    }

    fn includes(&self, row: &Fields) -> bool {
        if row.organisation_id != self.organisation_id {
            return false;
        }
        match &self.subject {
            Subject::Companion {
                patient_id,
                events,
                entities,
            } => {
                row.patient_id == *patient_id
                    && (events.is_empty() || events.contains(&row.event_type))
                    && (entities.is_empty()
                        || row
                            .entity_type
                            .as_ref()
                            .is_some_and(|t| entities.contains(t)))
            }
            Subject::Appointment(id) => {
                (row.entity_type.as_deref() == Some("APPOINTMENT")
                    && row.entity_id.as_ref() == Some(id))
                    || row.metadata.get("appointmentId").and_then(Value::as_str)
                        == Some(id.as_str())
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fields {
    organisation_id: String,
    patient_id: String,
    event_type: String,
    entity_type: Option<String>,
    entity_id: Option<String>,
    #[serde(default)]
    metadata: Value,
    occurred_at: String,
}

/// A full history entry retains the field order of the original record.
pub struct Detail {
    original: Box<RawValue>,
    fields: Fields,
    time: Date,
}

pub enum ReadError {
    Denied,
    Unavailable,
}

impl Detail {
    pub fn from_json(original: Box<RawValue>) -> Result<Self, ReadError> {
        let fields: Fields =
            serde_json::from_str(original.get()).map_err(|_| ReadError::Unavailable)?;
        let time: Date = fields
            .occurred_at
            .parse()
            .map_err(|_| ReadError::Unavailable)?;
        if time.as_iso() != fields.occurred_at {
            return Err(ReadError::Unavailable);
        }
        Ok(Self {
            original,
            fields,
            time,
        })
    }
}

pub trait Store {
    fn membership(&self) -> Option<Membership>;
    fn local_time(&self, input: &str) -> Option<Date>;
    /// Return summaries with verified practice ownership, including any extra row.
    fn feed(
        &mut self,
        member: &Membership,
        query: &FeedQuery,
    ) -> Result<Vec<ScopedSummary>, ReadError>;
    /// Read only the requested history while the same membership remains active.
    fn history(
        &mut self,
        member: &Membership,
        query: &HistoryQuery,
    ) -> Result<Vec<Detail>, ReadError>;
}

fn message(status: u16, text: &str) -> Response {
    Response {
        status,
        body: json!({"message":text}),
    }
}
fn unavailable() -> Response {
    message(500, "Unable to fetch audit trail.")
}
fn forbidden() -> Response {
    message(403, "Forbidden – insufficient permissions")
}
fn failure(error: ReadError) -> Response {
    match error {
        ReadError::Denied => forbidden(),
        ReadError::Unavailable => unavailable(),
    }
}

fn page<T: Serialize>(entries: Vec<T>, next_cursor: Option<String>) -> Response {
    Response {
        status: 200,
        body: json!({"entries": entries, "nextCursor": next_cursor}),
    }
}

fn safe<'a>(value: &'a str, field: &str) -> Result<&'a str, Response> {
    let s = value.trim_matches(whitespace);
    if s.is_empty() {
        return Err(message(400, &format!("{field} is required")));
    }
    if s.contains(['$', '.']) {
        return Err(message(400, &format!("Invalid {field}")));
    }
    Ok(s)
}

fn feed_limit(mut value: &Value) -> Option<usize> {
    // Number coercion of a singleton array uses its element's string value.
    let mut array = false;
    while let Value::Array(values) = value {
        let [one] = values.as_slice() else {
            return None;
        };
        value = one;
        array = true;
    }
    let n = match value {
        Value::Bool(true) if !array => 1.0,
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => yc_shared::ecma_number(s)?,
        _ => return None,
    };
    (n.fract() == 0.0 && (1.0..=100.0).contains(&n)).then_some(n as usize)
}

fn feed_request(body: Option<&Value>) -> Result<(usize, &str), Response> {
    let invalid = || message(400, "Invalid audit request.");
    let Some(body) = body else {
        return Ok((50, ""));
    };
    let fields = body.as_object().ok_or_else(invalid)?;
    if fields.keys().any(|k| k != "limit" && k != "cursor") {
        return Err(invalid());
    }
    let limit = match fields.get("limit") {
        None => 50,
        Some(v) => feed_limit(v).ok_or_else(invalid)?,
    };
    let cursor = match fields.get("cursor") {
        None => "",
        Some(v) => v
            .as_str()
            .filter(|s| s.chars().count() <= 200)
            .ok_or_else(invalid)?,
    };
    Ok((limit, cursor))
}

fn feed(
    store: &mut impl Store,
    member: &Membership,
    body: Option<&Value>,
) -> Result<Response, Response> {
    let (limit, token) = feed_request(body)?;
    let organisation_id = safe(&member.organisation_id, "organisationId")?.to_owned();
    let after = if token.is_empty() {
        None
    } else {
        let (millis, id) = keyset::decode(token).ok_or_else(|| message(400, "Invalid cursor"))?;
        Some(Position { millis, id })
    };
    let query = FeedQuery {
        organisation_id,
        after,
        take: limit + 1,
    };
    let mut rows = store.feed(member, &query).map_err(failure)?;
    if rows.len() > query.take {
        return Err(unavailable());
    }
    let mut previous = query.after.as_ref().map(|p| (p.millis, p.id.as_str()));
    for row in &rows {
        let key = (row.entry.occurred_at.unix_ms(), row.entry.id.as_str());
        if row.organisation_id != query.organisation_id || previous.is_some_and(|p| key >= p) {
            return Err(unavailable());
        }
        previous = Some(key);
    }
    let next = if rows.len() > limit {
        rows.pop();
        let last = &rows[limit - 1].entry;
        Some(keyset::encode(last.occurred_at.unix_ms(), &last.id))
    } else {
        None
    };
    Ok(page(rows.into_iter().map(|row| row.entry).collect(), next))
}

fn history_limit(value: &Value) -> Result<usize, Response> {
    let n = match value {
        Value::Number(v) => v.as_f64().unwrap().floor(),
        Value::String(s) => {
            let s = s.trim_start_matches(whitespace);
            let unsigned = s.strip_prefix(['+', '-']).unwrap_or(s);
            let end = unsigned.bytes().take_while(u8::is_ascii_digit).count();
            if end == 0 {
                return Err(unavailable());
            }
            if s.starts_with('-') {
                return Ok(1);
            }
            unsigned[..end].parse::<f64>().map_err(|_| unavailable())?
        }
        _ => 50.0,
    };
    Ok(n.clamp(1.0, 200.0) as usize)
}

fn filters(value: &Value) -> Result<Vec<String>, Response> {
    match value {
        Value::String(s) if !s.trim_matches(whitespace).is_empty() => {
            Ok(s.split(',').map(str::to_owned).collect())
        }
        Value::Array(values) => values
            .iter()
            .map(|v| v.as_str().map(str::to_owned).ok_or_else(unavailable))
            .collect(),
        _ => Ok(vec![]),
    }
}

// Older history links also use local month/day/year or unpadded dates.
// A bare month chooses 2001. Two-digit years pivot at 50.
fn local_date(input: &str) -> Option<String> {
    let input = input.trim_matches(whitespace);
    let input = input.strip_prefix("-000000-").unwrap_or(input);
    let value = input.strip_prefix(['+', '-', '.']).unwrap_or(input);
    let mut fields = [1; 3];
    let mut parts = value
        .split(['/', '.', ','])
        .filter(|part| !part.is_empty())
        .flat_map(|part| part.split('-'))
        .peekable();
    parts.peek()?;
    for (i, part) in parts.enumerate() {
        if !part.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let mut n = part.parse::<i32>().ok()?;
        if i == 0 && input.starts_with('-') && part.len() == 6 {
            if n == 0 {
                return None;
            }
            n = -n;
        }
        *fields.get_mut(i)? = n;
    }
    let [first, second, third] = fields;
    let (year, month, day) = match first {
        1..=12 => (third, first, second),
        13..=31 => return None,
        _ => (first, second, third),
    };
    let year = match year {
        0..=49 => year + 2000,
        50..=99 => year + 1900,
        _ => year,
    };
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let year = if (0..10000).contains(&year) {
        format!("{year:04}")
    } else {
        format!("{year:+07}")
    };
    Some(format!("{year}-{month:02}-{day:02}T00:00:00"))
}

fn cutoff(store: &impl Store, s: &str) -> Option<Date> {
    if let Some(date) = Date::parse_with_local(s, &|text| store.local_time(text)) {
        return Some(date);
    }
    if s.contains(':') {
        let time = jiff::fmt::rfc2822::DateTimeParser::new()
            .parse_timestamp(s)
            .ok()?;
        return Date::from_unix_ms(time.as_millisecond());
    }
    store.local_time(&local_date(s)?)
}

fn history(
    store: &mut impl Store,
    member: &Membership,
    field: &str,
    body: &Value,
) -> Result<Response, Response> {
    let id = body[field].as_str().unwrap_or("");
    if id.trim_matches(whitespace).is_empty() {
        return Err(message(400, &format!("{field} is required")));
    }
    let organisation_id = safe(&member.organisation_id, "organisationId")?.to_owned();
    let id = safe(id, field)?.to_owned();
    let subject = if field == "patientId" {
        let mut events = filters(&body["eventTypes"])?;
        for event in &mut events {
            if let Some(tail) = event.strip_prefix("COMPANION_ORG_") {
                *event = format!("PATIENT_ORG_{tail}");
            }
        }
        Subject::Companion {
            patient_id: id,
            events,
            entities: filters(&body["entityTypes"])?,
        }
    } else {
        Subject::Appointment(id)
    };
    let before = body["before"]
        .as_str()
        .filter(|s| !s.trim_matches(whitespace).is_empty())
        .and_then(|s| cutoff(store, s));
    let take = history_limit(&body["limit"])?;
    let query = HistoryQuery {
        organisation_id,
        subject,
        before,
        take,
    };
    let rows = store.history(member, &query).map_err(failure)?;
    if rows.len() > query.take {
        return Err(unavailable());
    }
    let boundary = query.before.as_ref().map(Date::unix_ms);
    let mut previous = None;
    for row in &rows {
        let instant = row.time.unix_ms();
        if !query.includes(&row.fields)
            || boundary.is_some_and(|b| instant >= b)
            || previous.is_some_and(|p| instant > p)
        {
            return Err(unavailable());
        }
        previous = Some(instant);
    }
    let next = rows.last().map(|row| row.time.as_iso().to_owned());
    Ok(page(
        rows.into_iter().map(|row| row.original).collect(),
        next,
    ))
}

enum Route {
    Feed,
    History(&'static str),
    UsePost(&'static str),
}
fn route(method: &str, path: &str) -> Option<Route> {
    let path = path.strip_prefix("/v1/audit-trail/")?;
    let path = path.strip_suffix('/').unwrap_or(path);
    match (method, path) {
        ("POST", "organisation") => Some(Route::Feed),
        ("POST", "companion") => Some(Route::History("patientId")),
        ("POST", "appointment") => Some(Route::History("appointmentId")),
        ("GET", path) => {
            let (kind, id) = path.split_once('/')?;
            if id.is_empty() || id.contains('/') {
                return None;
            }
            match kind {
                "companion" => Some(Route::UsePost("patientId")),
                "appointment" => Some(Route::UsePost("appointmentId")),
                _ => None,
            }
        }
        _ => None,
    }
}

pub(crate) fn matches(method: &str, path: &str) -> bool {
    route(method, path).is_some()
}

/// Use the signed-in member's practice for every read.
pub fn handle(store: &mut impl Store, method: &str, path: &str, body: Option<&Value>) -> Response {
    let Some(route) = route(method, path) else {
        return message(404, "Not found");
    };
    let Some(member) = store.membership() else {
        return message(401, "Authentication required");
    };
    if !member.active {
        return message(403, "You are not associated with this organisation");
    }
    if !member.permissions.iter().any(|p| p == "audit:view:any") {
        return forbidden();
    }
    let result = match route {
        Route::UsePost(field) => {
            return message(405, &format!("Use POST with {field} in request body."));
        }
        _ if member.organisation_id.is_empty() => {
            return message(400, "organisationId is required");
        }
        Route::Feed => feed(store, &member, body),
        Route::History(field) => history(store, &member, field, body.unwrap_or(&Value::Null)),
    };
    if store.membership().as_ref() != Some(&member) {
        return forbidden();
    }
    result.unwrap_or_else(std::convert::identity)
}
