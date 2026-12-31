//! Show the selected patient's history and vital signs in the current practice.
mod cursor;
mod feed;
mod vitals;
pub use feed::*;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::cmp::Ordering;
pub use vitals::*;
use yc_shared::{companion::Date, ecma_whitespace};

pub const ROUTE: &str =
    "/v1/companion-history/pms/organisation/:organisationId/companion/:patientId";
pub const VITALS_ROUTE: &str =
    "/v1/companion-history/pms/organisation/:organisationId/companion/:patientId/vitals";

#[derive(Debug, Clone, Copy)]
pub struct Unavailable;
pub type Read<T> = Result<T, Unavailable>;
pub type Rows<T> = Read<Vec<Row<T>>>;

/// Keep the original practice and patient on every history item.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Row<T> {
    pub organisation_id: String,
    pub patient_id: String,
    pub value: T,
}
#[derive(Clone, Copy, Debug)]
pub struct Scope<'a> {
    pub organisation_id: &'a str,
    pub patient_id: &'a str,
}
impl Scope<'_> {
    fn select<T>(self, rows: Vec<Row<T>>) -> Vec<T> {
        rows.into_iter()
            .filter(|r| {
                r.organisation_id == self.organisation_id && r.patient_id == self.patient_id
            })
            .map(|r| r.value)
            .collect()
    }
}

pub enum Access {
    Anonymous,
    Inactive,
    Active {
        organisation_id: String,
        permissions: Vec<String>,
    },
}

/// Read history visible to the current staff member. Related records must
/// belong to the same practice and patient.
pub trait Host {
    fn practice(&mut self, organisation_id: &str) -> Read<Access>;
    fn companion_exists(&mut self, scope: Scope<'_>) -> Read<bool>;
    fn active_patient_link(&mut self, scope: Scope<'_>) -> Read<bool>;
    fn appointments(&mut self, scope: Scope<'_>) -> Rows<Appointment>;
    fn tasks(&mut self, scope: Scope<'_>) -> Rows<Task>;
    fn submissions(&mut self, scope: Scope<'_>) -> Rows<Submission>;
    fn documents(&mut self, scope: Scope<'_>) -> Rows<Document>;
    fn idexx_results(&mut self, scope: Scope<'_>) -> Rows<LabResult>;
    fn idexx_orders(&mut self, scope: Scope<'_>) -> Rows<LabOrder>;
    fn invoices(&mut self, scope: Scope<'_>) -> Rows<Invoice>;
    fn appointment_ids(&mut self, scope: Scope<'_>) -> Rows<String>;
    fn encounter_ids(&mut self, scope: Scope<'_>) -> Rows<String>;
    /// Return eligible artifacts for these visits, newest first, up to take.
    fn vital_records(
        &mut self,
        scope: Scope<'_>,
        visits: &Visits,
        take: usize,
    ) -> Rows<VitalRecord>;
    /// Project numeric decimals to numbers, newest observations first, up to take.
    fn monitoring(&mut self, scope: Scope<'_>, take: usize) -> Rows<Monitoring>;
    fn now(&self) -> Date;
    /// Local en-US short month, numeric day and year.
    fn date_label(&self, date: &Date) -> String;
    /// Ascending locale comparison of two canonical ISO strings.
    fn collate(&self, a: &str, b: &str) -> Ordering;
}

#[derive(Serialize, Debug)]
#[serde(untagged)]
pub enum Body {
    History(Page),
    Vitals(Vitals),
    Error { message: &'static str },
}
#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub body: Body,
}
type Error = (u16, &'static str);
const BAD: Error = (400, "Invalid query parameters");
const INTERNAL: Error = (500, "Internal Server Error");
const FORBIDDEN: Error = (403, "Forbidden – insufficient permissions");

/// Pass a decoded path without the query. Represent repeated query keys as arrays.
pub fn handle(
    host: &mut impl Host,
    method: &str,
    path: &str,
    query: &Map<String, Value>,
) -> Response {
    match dispatch(host, method, path, query) {
        Ok(body) => Response { status: 200, body },
        Err((status, message)) => Response {
            status,
            body: Body::Error { message },
        },
    }
}

fn object_id(s: &str) -> bool {
    s.len() == 24 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn uuid(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 36
        || !b.iter().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
    {
        return false;
    }
    (matches!(b[14], b'1'..=b'8')
        && matches!(b[19].to_ascii_lowercase(), b'8' | b'9' | b'a' | b'b'))
        || s == "00000000-0000-0000-0000-000000000000"
        || s.eq_ignore_ascii_case("ffffffff-ffff-ffff-ffff-ffffffffffff")
}

fn trim(s: &str) -> &str {
    s.trim_matches(ecma_whitespace)
}
fn number(s: &str) -> Option<f64> {
    for (prefix, radix) in [("0x", 16), ("0b", 2), ("0o", 8)] {
        if s.get(..2).is_some_and(|p| p.eq_ignore_ascii_case(prefix)) {
            if s[2..].starts_with('+') {
                return None;
            }
            return u32::from_str_radix(&s[2..], radix).ok().map(f64::from);
        }
    }
    s.parse().ok()
}
fn limit(q: &Map<String, Value>, vitals: bool) -> Result<usize, Error> {
    let n = match q.get("limit") {
        Some(Value::String(s)) if !trim(s).is_empty() => number(trim(s)),
        Some(Value::Number(n)) if !vitals => n.as_f64(),
        _ => return Ok(if vitals { 200 } else { 50 }),
    }
    .ok_or(BAD)?;
    let cap = if vitals { 500.0 } else { 100.0 };
    if n.fract() != 0.0 || !(1.0..=cap).contains(&n) {
        return Err(BAD);
    }
    Ok(n as usize)
}

fn dispatch(
    h: &mut impl Host,
    method: &str,
    path: &str,
    q: &Map<String, Value>,
) -> Result<Body, Error> {
    let parts: Vec<_> = path.strip_suffix('/').unwrap_or(path).split('/').collect();
    let [
        "",
        "v1",
        "companion-history",
        "pms",
        "organisation",
        org,
        "companion",
        patient,
        tail @ ..,
    ] = parts.as_slice()
    else {
        return Err((404, "Not Found"));
    };
    if method != "GET" || org.is_empty() || patient.is_empty() || !matches!(tail, [] | ["vitals"]) {
        return Err((404, "Not Found"));
    }
    let vitals = !tail.is_empty();
    let grants = match h
        .practice(org)
        .map_err(|_| (500, "Failed to resolve permissions"))?
    {
        Access::Anonymous => return Err((401, "Unauthorized")),
        Access::Active {
            organisation_id,
            permissions,
        } if organisation_id == *org => permissions,
        _ => return Err((403, "You are not associated with this organisation")),
    };
    let has = |p: &str| grants.iter().any(|g| g == p);
    if vitals && !(has("companions:view:any") && has("forms:view:any")) {
        return Err((403, "Forbidden: missing required permissions"));
    }
    if !has("companions:view:any") {
        return Err(FORBIDDEN);
    }
    if !object_id(org) || !(object_id(patient) || uuid(patient)) {
        return Err((400, "Invalid route parameters"));
    }
    let scope = Scope {
        organisation_id: org,
        patient_id: patient,
    };
    let count = limit(q, vitals)?;
    let filter = if vitals {
        None
    } else {
        Some(Filter::parse(q, has("labs:view:any"))?)
    };
    if !h.companion_exists(scope).map_err(|_| INTERNAL)?
        || !h.active_patient_link(scope).map_err(|_| INTERNAL)?
    {
        return Err((404, "Companion not found"));
    }
    match filter {
        Some(f) => Ok(Body::History(feed::list(h, scope, f, count))),
        None => vitals::list(h, scope, count, has("appointments:view:any"))
            .map(Body::Vitals)
            .map_err(|_| INTERNAL),
    }
}
