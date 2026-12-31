//! List form assignments and their current status for a practice.
use crate::templates::LIMIT;
use serde_json::{Value as Json, json};
use std::cmp::Reverse;
use std::collections::HashMap;

const ORG_LIMIT: usize = 500;
const STATUSES: [&str; 7] = [
    "DRAFT",
    "SENT",
    "VIEWED",
    "SUBMITTED",
    "SIGNED",
    "EXPIRED",
    "CANCELLED",
];

/// The staff member and practice viewing the list.
pub struct Principal<'a> {
    pub user: &'a str,
    pub practice: &'a str,
}
pub struct Membership {
    pub user: String,
    pub practice: String,
    pub active: bool,
    /// Whether this staff member can view the practice's forms.
    pub forms_view_any: bool,
}

/// UTC epoch milliseconds and the corresponding ISO timestamp.
pub trait Time {
    fn now_ms(&self) -> i64;
    fn iso(&self, ms: i64) -> Read<String>;
}

#[derive(Debug)]
pub struct Unavailable;
pub type Read<T> = Result<T, Unavailable>;
pub type Response = (u16, Json);
type Outcome<T> = Result<T, Response>;

/// Practice and staff context for the assignment list.
pub struct Scope<'a> {
    pub practice: &'a str,
    pub user: &'a str,
}
pub struct Filter<'a> {
    pub appointment: Option<&'a str>,
    pub companion: Option<&'a str>,
    pub parent: Option<&'a str>,
    /// Empty means no status predicate.
    pub statuses: Vec<String>,
    pub organisation_list: bool,
    pub take: usize,
}
pub trait Reader {
    fn membership(&mut self, caller: &Principal<'_>, at_ms: i64) -> Read<Option<Membership>>;
    /// Apply practice and filter predicates before ordering by updated then
    /// created descending. Fail on overflow for non-truncating detail lists.
    fn assignments(&mut self, scope: &Scope<'_>, filter: &Filter<'_>) -> Read<Vec<Assignment>>;
    /// Read only assignment metadata scoped by practice and these two ID sets.
    /// Bound before materialization, failing on overflow.
    fn submissions(
        &mut self,
        scope: &Scope<'_>,
        forms: &[&str],
        appointments: &[&str],
        limit: usize,
    ) -> Read<Vec<Submission>>;
}

pub struct Related {
    pub practice: String,
    pub id: String,
    pub name: Option<String>,
}
pub struct Patient {
    pub id: Option<String>,
    pub name: Option<String>,
    pub parent_id: Option<String>,
    pub parent_name: Option<String>,
}
pub struct Appointment {
    pub practice: String,
    pub id: String,
    pub patient: Option<Patient>,
}
/// A library template belongs to no individual practice.
pub enum TemplateName {
    Library { id: String, name: String },
    Practice(Related),
}
#[derive(Default)]
pub struct Signer {
    pub user_id: Option<String>,
    pub name: Option<String>,
    pub email: Option<String>,
    pub role: Option<String>,
}
#[derive(Default)]
pub struct Events {
    pub sent: Option<i64>,
    pub viewed: Option<i64>,
    pub submitted: Option<i64>,
    pub signed: Option<i64>,
    pub expired: Option<i64>,
    pub cancelled: Option<i64>,
}
pub struct Assignment {
    pub id: String,
    pub practice: String,
    pub template_id: String,
    pub version: i32,
    pub appointment_id: Option<String>,
    pub encounter_id: Option<String>,
    pub companion_id: Option<String>,
    pub signer: Signer,
    pub mobile_visible: bool,
    pub signing_required: bool,
    pub status: String,
    pub events: Events,
    pub created_by: Option<String>,
    pub updated_by: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub template: Option<TemplateName>,
    pub companion: Option<Related>,
    pub appointment: Option<Appointment>,
}
/// References used in the assignment summary.
pub struct SigningMetadata {
    pub status: String,
    pub document_id: Option<String>,
}
pub struct Submission {
    pub practice: String,
    pub form_id: String,
    pub version: i32,
    pub appointment_id: String,
    pub patient_id: Option<String>,
    pub parent_id: Option<String>,
    pub submitted_at: i64,
    pub signing: Option<SigningMetadata>,
}

fn error(code: u16, message: &str) -> Response {
    (code, json!({"message":message}))
}
fn deny() -> Response {
    error(403, "Forbidden")
}
impl From<Unavailable> for Response {
    fn from(_: Unavailable) -> Self {
        error(500, "Internal Server Error")
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Route {
    Appointment,
    Organisation,
    Companion,
}
/// The fourth registration is shadowed by the second. The first matching
/// handler always completes the response, even on validation failure.
pub const GET_PATHS: [&str; 4] = [
    "/v1/forms/organisations/:organisationId/appointments/:appointmentId/assignments",
    "/v1/forms/organisations/:organisationId/assignments",
    "/v1/forms/organisations/:organisationId/companions/:companionId/assignments",
    "/v1/forms/organisations/:organisationId/assignments",
];
fn route(path: &str) -> Outcome<(Route, &str, Option<&str>)> {
    let path = path.strip_suffix('/').unwrap_or(path);
    for (pattern, kind) in GET_PATHS.iter().zip([
        Route::Appointment,
        Route::Organisation,
        Route::Companion,
        Route::Organisation,
    ]) {
        let mut actual = path.split('/');
        let mut practice = "";
        let mut id = None;
        let matches = pattern.split('/').all(|segment| {
            let Some(value) = actual.next() else {
                return false;
            };
            if segment == ":organisationId" {
                practice = value;
                !value.is_empty()
            } else if segment.starts_with(':') {
                id = Some(value);
                !value.is_empty()
            } else {
                segment.eq_ignore_ascii_case(value)
            }
        });
        if matches && actual.next().is_none() {
            return Ok((kind, practice, id));
        }
    }
    Err(error(404, "Not found"))
}

fn query(q: &Json) -> Outcome<Filter<'_>> {
    let mut issues = vec![];
    let mut values = [None; 3];
    for (slot, key) in values.iter_mut().zip(["parentId", "companionId", "status"]) {
        let Some(value) = q.get(key) else { continue };
        let message = if let Some(s) = value.as_str() {
            let s = if key == "status" { s.trim() } else { s };
            if !s.is_empty() {
                *slot = Some(s);
                continue;
            }
            "Too small: expected string to have >=1 characters".into()
        } else {
            let got = match value {
                Json::Array(_) => "array",
                Json::Number(_) => "number",
                Json::Bool(_) => "boolean",
                Json::Null => "null",
                _ => "object",
            };
            format!("Invalid input: expected string, received {got}")
        };
        issues.push(json!({"path":key,"message":message}));
    }
    if !issues.is_empty() {
        return Err((
            400,
            json!({"message":"Invalid form assignment request.","issues":issues}),
        ));
    }
    let [parent, companion, status] = values;
    let mut statuses = Vec::new();
    for part in status.unwrap_or_default().split(',') {
        let key = part.trim().to_uppercase();
        if key.is_empty() {
            continue;
        }
        if !STATUSES.contains(&key.as_str()) {
            return Err(error(400, "Invalid assignment status"));
        }
        if !statuses.contains(&key) {
            statuses.push(key)
        }
    }
    Ok(Filter {
        appointment: None,
        companion,
        parent,
        statuses,
        organisation_list: true,
        take: ORG_LIMIT,
    })
}

fn clean(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|s| !s.is_empty())
}
impl Assignment {
    fn patient(&self) -> Option<&Patient> {
        self.appointment.as_ref()?.patient.as_ref()
    }
    fn parent(&self) -> Option<&str> {
        self.patient()?.parent_id.as_deref()
    }
    fn companion_key(&self) -> Option<&str> {
        self.companion_id
            .as_deref()
            .or_else(|| clean(self.patient()?.id.as_deref()))
    }
    fn validate(&self, s: &Scope<'_>) -> Outcome<()> {
        if self.practice != s.practice {
            return Err(deny());
        }
        if let Some(a) = &self.appointment
            && (a.practice != s.practice || Some(&a.id) != self.appointment_id.as_ref())
        {
            return Err(deny());
        }
        if let Some(c) = &self.companion
            && (c.practice != s.practice || Some(&c.id) != self.companion_id.as_ref())
        {
            return Err(deny());
        }
        let valid = match &self.template {
            Some(TemplateName::Practice(t)) => t.practice == s.practice && t.id == self.template_id,
            Some(TemplateName::Library { id, .. }) => id == &self.template_id,
            None => true,
        };
        if !valid {
            return Err(deny());
        }
        Ok(())
    }
    fn matches(&self, f: &Filter<'_>) -> bool {
        f.appointment
            .is_none_or(|a| Some(a) == self.appointment_id.as_deref())
            && f.companion
                .is_none_or(|c| Some(c) == self.companion_id.as_deref())
            && f.parent.is_none_or(|p| Some(p) == self.parent())
            && (f.statuses.is_empty() || f.statuses.contains(&self.status))
    }
    fn base(&self, time: &impl Time) -> Outcome<Json> {
        let status = self.status.to_uppercase();
        let e = &self.events;
        let mut body = json!({
        "id":self.id,"templateId":self.template_id,"templateVersion":self.version,
        "appointmentId":self.appointment_id,"mobileVisible":self.mobile_visible,"signingRequired":self.signing_required,
        "status":if STATUSES.contains(&status.as_str()){status.as_str()}else{"DRAFT"}
        });
        for (key, stamp) in [
            ("sentAt", e.sent),
            ("viewedAt", e.viewed),
            ("submittedAt", e.submitted),
            ("signedAt", e.signed),
            ("expiredAt", e.expired),
            ("cancelledAt", e.cancelled),
        ] {
            body[key] = json!(stamp.map(|ms| time.iso(ms)).transpose()?);
        }
        Ok(body)
    }
    fn detail(&self, time: &impl Time) -> Outcome<Json> {
        let mut body = self.base(time)?;
        let signer = &self.signer;
        let status = body["status"].as_str().unwrap_or_default().to_lowercase();
        let values = [&signer.user_id, &signer.name, &signer.email, &signer.role];
        body["signerIdentity"] = if values
            .iter()
            .any(|v| v.as_ref().is_some_and(|s| !s.is_empty()))
        {
            json!({"userId":signer.user_id,"name":signer.name,"email":signer.email,"role":signer.role})
        } else {
            Json::Null
        };
        for (key, value) in ["signerUserId", "signerName", "signerEmail", "signerRole"]
            .into_iter()
            .zip(values)
        {
            body[key] = json!(value);
        }
        body["status"] = json!(status);
        body["assignmentId"] = json!(self.id);
        body["organisationId"] = json!(self.practice);
        body["encounterId"] = json!(self.encounter_id);
        body["companionId"] = json!(self.companion_id);
        body["createdBy"] = json!(self.created_by);
        body["updatedBy"] = json!(self.updated_by);
        body["createdAt"] = json!(time.iso(self.created_at)?);
        body["updatedAt"] = json!(time.iso(self.updated_at)?);
        Ok(body)
    }
    fn summary(&self, time: &impl Time, doc: Option<&str>) -> Outcome<Json> {
        let mut body = self.base(time)?;
        let name = match &self.template {
            Some(TemplateName::Library { name, .. }) => name,
            Some(TemplateName::Practice(t)) => t.name.as_deref().unwrap_or(""),
            None => "",
        };
        let companion = self
            .companion
            .as_ref()
            .and_then(|c| c.name.as_deref())
            .or_else(|| clean(self.patient()?.name.as_deref()));
        body["templateName"] = json!(name);
        body["templateTitle"] = json!(name);
        body["companionId"] = json!(self.companion_key());
        body["companionName"] = json!(companion);
        body["parentId"] = json!(clean(self.parent()));
        body["parentName"] = json!(clean(self.patient().and_then(|p| p.parent_name.as_deref())));
        body["signedDocument"] = json!(doc.map(|id| json!({"documentId":id,"pdfUrl":null})));
        Ok(body)
    }
}

// Tuple boundaries prevent collisions between identifiers containing colons.
type Key<'a> = (&'a str, i32, &'a str, &'a str, &'a str);
fn summaries(
    r: &mut impl Reader,
    scope: &Scope<'_>,
    time: &impl Time,
    rows: &[Assignment],
) -> Outcome<Json> {
    let mut forms = Vec::new();
    let mut appointments = Vec::new();
    for row in rows {
        let form = row.template_id.as_str();
        if !forms.contains(&form) {
            forms.push(form)
        }
        if let Some(id) = row.appointment_id.as_deref().filter(|id| !id.is_empty())
            && !appointments.contains(&id)
        {
            appointments.push(id)
        }
    }
    let mut submissions = if appointments.is_empty() {
        vec![]
    } else {
        r.submissions(scope, &forms, &appointments, LIMIT)?
    };
    if submissions.len() > LIMIT {
        return Err(Unavailable.into());
    }
    submissions.sort_by_key(|s| Reverse(s.submitted_at));
    let mut documents: HashMap<Key<'_>, &str> = HashMap::new();
    for sub in &submissions {
        if sub.practice != scope.practice
            || !forms.contains(&sub.form_id.as_str())
            || !appointments.contains(&sub.appointment_id.as_str())
        {
            return Err(deny());
        }
        if let Some(metadata) = &sub.signing
            && metadata.status == "SIGNED"
            && let Some(id) = &metadata.document_id
        {
            let key = (
                &*sub.form_id,
                sub.version,
                &*sub.appointment_id,
                sub.patient_id.as_deref().unwrap_or_default(),
                sub.parent_id.as_deref().unwrap_or_default(),
            );
            documents.entry(key).or_insert(id);
        }
    }
    let mut results = Vec::new();
    for row in rows {
        let key = (
            &*row.template_id,
            row.version,
            row.appointment_id.as_deref().unwrap_or_default(),
            row.companion_key().unwrap_or_default(),
            clean(row.parent()).unwrap_or_default(),
        );
        results.push(row.summary(time, documents.get(&key).copied())?);
    }
    Ok(Json::Array(results))
}

fn read(
    r: &mut impl Reader,
    time: &impl Time,
    caller: Option<&Principal<'_>>,
    path: &str,
    q: &Json,
) -> Outcome<Json> {
    let (kind, practice, id) = route(path)?;
    let c = caller
        .filter(|p| !p.user.trim().is_empty() && !p.practice.trim().is_empty())
        .ok_or_else(|| error(401, "Unauthorized"))?;
    if practice != c.practice {
        return Err(deny());
    }
    let member = r.membership(c, time.now_ms())?.ok_or_else(deny)?;
    if !member.active
        || !member.forms_view_any
        || member.practice != c.practice
        || member.user != c.user
    {
        return Err(deny());
    }
    let scope = Scope {
        practice: c.practice,
        user: c.user,
    };
    let filter = if kind == Route::Organisation {
        query(q)?
    } else {
        Filter {
            appointment: if kind == Route::Appointment { id } else { None },
            companion: if kind == Route::Companion { id } else { None },
            parent: None,
            statuses: vec![],
            organisation_list: false,
            take: LIMIT,
        }
    };
    let mut rows = r.assignments(&scope, &filter)?;
    if rows.len() > LIMIT {
        return Err(Unavailable.into());
    }
    for row in &rows {
        row.validate(&scope)?
    }
    rows.retain(|row| row.matches(&filter));
    rows.sort_by_key(|row| Reverse((row.updated_at, row.created_at)));
    rows.truncate(filter.take);
    if filter.organisation_list {
        summaries(r, &scope, time, &rows)
    } else {
        Ok(Json::Array(
            rows.iter()
                .map(|row| row.detail(time))
                .collect::<Outcome<_>>()?,
        ))
    }
}

/// Read the assignments visible to this staff member at the time of the request.
pub fn get(
    reader: &mut impl Reader,
    time: &impl Time,
    caller: Option<&Principal<'_>>,
    path: &str,
    query: &Json,
) -> Response {
    match read(reader, time, caller, path, query) {
        Ok(body) => (200, body),
        Err(response) => response,
    }
}
