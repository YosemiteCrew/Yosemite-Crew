pub(crate) mod storage;

use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub const ENDPOINT: &str = "/v1/care-reminders/mobile/due";

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Status {
    Pending,
    Sent,
    Responded,
    Cancelled,
    Expired,
}

pub struct Row {
    pub id: String,
    pub patient_id: String,
    pub organisation_id: String,
    pub reminder_type: String,
    pub custom_message: Option<String>,
    pub due_ms: i64,
    pub status: Status,
    pub sent_ms: Option<i64>,
}

pub struct Owner {
    pub verified_id: String,
    pub parent_id: String,
}

pub struct Position {
    pub due_ms: i64,
    pub id: String,
}

#[derive(Clone, Copy)]
pub struct PageQuery<'a> {
    pub patient_ids: &'a [String],
    pub statuses: [Status; 2],
    pub after: Option<&'a Position>,
    pub take: usize,
}

impl PageQuery<'_> {
    pub const SELECT: [&str; 8] = [
        "id",
        "patientId",
        "organisationId",
        "reminderType",
        "customMessage",
        "dueDate",
        "status",
        "sentAt",
    ];
    pub const ORDER_BY: [(&str, &str); 2] = [("dueDate", "asc"), ("id", "asc")];

    pub fn includes(&self, row: &Row) -> bool {
        self.patient_ids.contains(&row.patient_id)
            && self.statuses.contains(&row.status)
            && self
                .after
                .is_none_or(|p| (row.due_ms, &row.id) > (p.due_ms, &p.id))
    }
}

pub struct NamesQuery<'a> {
    pub ids: &'a [&'a str],
}

impl NamesQuery<'_> {
    pub const SELECT: [&str; 2] = ["id", "name"];
}

#[derive(Debug)]
pub struct Unavailable;

/// All reads belong to one authenticated request. Only active links with
/// permission to see medical records qualify. Stale access must fail the read.
pub trait OwnerRead {
    fn verified_user(&mut self) -> Result<Option<String>, Unavailable>;
    fn parent_for(&mut self, verified_id: &str) -> Result<Option<String>, Unavailable>;
    fn active_permitted_ids(&mut self, owner: &Owner) -> Result<Vec<String>, Unavailable>;
    fn open_reminders(
        &mut self,
        owner: &Owner,
        query: PageQuery<'_>,
    ) -> Result<Vec<Row>, Unavailable>;
    fn companion_names(
        &mut self,
        owner: &Owner,
        query: NamesQuery<'_>,
    ) -> Result<Vec<(String, String)>, Unavailable>;
}

pub use crate::availability_api::transport::JsonResponse as Response;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Reminder {
    id: String,
    patient_id: String,
    patient_name: String,
    organisation_id: String,
    reminder_type: String,
    message: String,
    due_date: String,
    overdue: bool,
    status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    sent_at: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    reminders: Vec<Reminder>,
    next_cursor: Option<String>,
    has_more: bool,
    limit: usize,
}

fn limit(raw: &Value) -> usize {
    let text = raw
        .as_str()
        .unwrap_or_default()
        .trim_start_matches(yc_shared::ecma_whitespace);
    let text = text.strip_prefix('+').unwrap_or(text);
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    match text[..digits].parse::<f64>() {
        Ok(n) if n.is_finite() && n >= 1.0 => n.min(100.0) as usize,
        _ => 20,
    }
}

fn decode(text: &str) -> Option<Position> {
    let (due_ms, id) = crate::keyset::decode(text)?;
    Some(Position { due_ms, id })
}

fn iso(ms: i64) -> Result<String, Unavailable> {
    if ms.unsigned_abs() > 8_640_000_000_000_000 {
        return Err(Unavailable);
    }
    // March starts the year so a leap day always ends the last month.
    let days = ms.div_euclid(86_400_000) + 719468;
    let cycle = days.div_euclid(146097);
    let day = days.rem_euclid(146097);
    let y = (day - day / 1460 + day / 36524 - day / 146096) / 365;
    let ordinal = day - (365 * y + y / 4 - y / 100);
    let m = (5 * ordinal + 2) / 153;
    let d = ordinal - (153 * m + 2) / 5 + 1;
    let month = (m + 2) % 12 + 1;
    let year = y + 400 * cycle + i64::from(month <= 2);
    let year = if (0..=9999).contains(&year) {
        format!("{year:04}")
    } else {
        format!("{year:+07}")
    };
    let t = ms.rem_euclid(86_400_000);
    Ok(format!(
        "{year}-{month:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        t / 3_600_000,
        t / 60_000 % 60,
        t / 1000 % 60,
        t % 1000
    ))
}

fn fallback(name: &str, kind: &str) -> String {
    let label = match kind {
        "VACCINATION_BOOSTER" => "a vaccination booster",
        "ANNUAL_CHECKUP" => "an annual health check",
        "PARASITE_TREATMENT" => "parasite treatment",
        "DENTAL_CLEANING" => "a dental cleaning",
        "FOLLOW_UP" => "a follow-up appointment",
        "CUSTOM" => "a scheduled care appointment",
        _ => "care",
    };
    format!("{name} is due for {label}. Please book an appointment at your earliest convenience.")
}

fn page(
    store: &mut impl OwnerRead,
    owner: &Owner,
    limit: usize,
    after: Option<&Position>,
    clock: impl FnOnce() -> i64,
) -> Result<Page, Unavailable> {
    let mut result = Page {
        reminders: Vec::new(),
        next_cursor: None,
        has_more: false,
        limit,
    };
    let ids = store.active_permitted_ids(owner)?;
    if ids.is_empty() {
        return Ok(result);
    }
    if ids.iter().any(String::is_empty) {
        return Err(Unavailable);
    }
    let query = PageQuery {
        patient_ids: &ids,
        statuses: [Status::Pending, Status::Sent],
        after,
        take: limit + 1,
    };
    let mut rows = store.open_reminders(owner, query)?;
    let mut seen = HashSet::new();
    if rows.len() > query.take
        || rows
            .iter()
            .any(|r| !query.includes(r) || r.id.is_empty() || !seen.insert(&r.id))
        || rows
            .windows(2)
            .any(|w| (w[0].due_ms, &w[0].id) >= (w[1].due_ms, &w[1].id))
    {
        return Err(Unavailable);
    }
    if rows.is_empty() {
        return Ok(result);
    }
    // Advance past the last stored row even if its companion has disappeared.
    if rows.len() > limit {
        rows.truncate(limit);
        result.has_more = true;
        let last = &rows[limit - 1];
        result.next_cursor = Some(crate::keyset::encode(last.due_ms, &last.id));
    }
    let mut requested = Vec::new();
    for row in &rows {
        if !requested.contains(&row.patient_id.as_str()) {
            requested.push(row.patient_id.as_str());
        }
    }
    let mut names = HashMap::new();
    for (id, name) in store.companion_names(owner, NamesQuery { ids: &requested })? {
        if !requested.contains(&id.as_str()) || names.insert(id, name).is_some() {
            return Err(Unavailable);
        }
    }
    let now = clock();
    for row in rows {
        let Some(name) = names.get(&row.patient_id) else {
            continue;
        };
        let message = row
            .custom_message
            .unwrap_or_else(|| fallback(name, &row.reminder_type));
        result.reminders.push(Reminder {
            id: row.id,
            patient_id: row.patient_id,
            patient_name: name.clone(),
            organisation_id: row.organisation_id,
            reminder_type: row.reminder_type,
            message,
            due_date: iso(row.due_ms)?,
            overdue: row.due_ms < now,
            status: row.status,
            sent_at: row.sent_ms.map(iso).transpose()?,
        });
    }
    Ok(result)
}

fn error(status: u16, message: &str) -> Response {
    Response {
        status,
        body: serde_json::json!({"message":message}).to_string(),
    }
}

fn resolve(
    store: &mut impl OwnerRead,
    query: &Value,
    clock: impl FnOnce() -> i64,
) -> Result<Response, Unavailable> {
    let Some(verified_id) = store.verified_user()?.filter(|s| !s.is_empty()) else {
        return Ok(error(401, "Not authenticated: userId is missing."));
    };
    let Some(parent_id) = store.parent_for(&verified_id)?.filter(|s| !s.is_empty()) else {
        return Ok(error(404, "User not found."));
    };
    let cursor = match query["cursor"].as_str().filter(|s| !s.is_empty()) {
        None => None,
        Some(raw) => match decode(raw) {
            Some(position) => Some(position),
            None => {
                return Ok(error(
                    400,
                    "Unknown or malformed cursor. Use nextCursor from the previous response.",
                ));
            }
        },
    };
    let owner = Owner {
        verified_id,
        parent_id,
    };
    let result = page(
        store,
        &owner,
        limit(&query["limit"]),
        cursor.as_ref(),
        clock,
    )?;
    Ok(Response {
        status: 200,
        body: serde_json::to_string(&result).expect("serializable reminder page"),
    })
}

pub fn get_due(store: &mut impl OwnerRead, query: &Value, clock: impl FnOnce() -> i64) -> Response {
    resolve(store, query, clock).unwrap_or_else(|_| error(500, "Failed to list care reminders."))
}
