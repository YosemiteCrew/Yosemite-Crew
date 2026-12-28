//! View, add and resolve a patient's flags in the current practice.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use yc_shared::{companion::Date, ecma_whitespace};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FlagType {
    Aggression,
    EscapeRisk,
    AllergyWarning,
    Anxiety,
    SpecialHandling,
    BillingNote,
    Vip,
    Quarantine,
    Other,
}

/// Preserve the original severity order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Severity {
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Flag {
    pub id: String,
    pub organisation_id: String,
    pub patient_id: String,
    pub flag_type: FlagType,
    pub severity: Severity,
    pub title: String,
    pub description: Option<String>,
    pub is_active: bool,
    pub created_by: Option<String>,
    pub resolved_at: Option<Date>,
    pub resolved_by: Option<String>,
    pub created_at: Date,
    pub updated_at: Date,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewFlag {
    pub organisation_id: String,
    pub patient_id: String,
    pub flag_type: FlagType,
    pub severity: Severity,
    pub title: String,
    pub description: Option<String>,
    pub created_by: Option<String>,
    pub is_active: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Patch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flag_type: Option<FlagType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity: Option<Severity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}
#[derive(Debug, Serialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
pub enum Change {
    Edit(Patch),
    Resolve {
        is_active: bool,
        resolved_at: Date,
        resolved_by: Option<String>,
    },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Filter {
    pub organisation_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patient_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flag_type: Option<FlagType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity: Option<Severity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_active: Option<bool>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Audit<'a> {
    pub organisation_id: &'a str,
    pub patient_id: &'a str,
    pub event_type: &'static str,
    pub actor_type: &'static str,
    pub actor_id: Option<&'a str>,
    pub entity_type: &'static str,
    pub entity_id: &'a str,
    pub metadata: Metadata<'a>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Metadata<'a> {
    pub flag_id: &'a str,
    pub flag_type: FlagType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity: Option<Severity>,
}

pub struct Snapshot {
    pub flag: Flag,
    /// Opaque version, changed atomically on every write, including same-clock edits.
    pub revision: String,
}
pub enum Access {
    Anonymous,
    Inactive,
    Active {
        organisation_id: String,
        user_id: String,
        permissions: Vec<String>,
    },
}
#[derive(Debug)]
pub struct Unavailable;
pub type ResultOf<T> = Result<T, Unavailable>;
pub enum Write {
    Applied(Box<Flag>),
    Missing,
    Stale,
}

/// Return the saved flags for this practice and patient. Apply changes only
/// while both the staff member and patient are still linked to the practice.
pub trait Store {
    /// What the current staff member can do in this practice.
    fn practice(&mut self, organisation: &str) -> ResultOf<Access>;
    fn active_patient(&mut self, organisation: &str, patient: &str) -> ResultOf<bool>;
    /// Atomically require the active patient link again. None means it disappeared.
    fn insert(&mut self, data: &NewFlag) -> ResultOf<Option<Flag>>;
    fn find(&mut self, organisation: &str, id: &str) -> ResultOf<Option<Snapshot>>;
    /// Apply every filter and order by severity then creation time descending.
    fn list(&mut self, filter: &Filter) -> ResultOf<Vec<Flag>>;
    /// Save only if this practice and patient still have the same active flag
    /// at the displayed revision. A late edit must not overwrite a newer change.
    fn compare_and_write(&mut self, expected: &Snapshot, change: &Change) -> ResultOf<Write>;
    fn now(&self) -> Date;
    fn record_safely(&mut self, intent: Audit<'_>) -> ResultOf<()>;
}

#[derive(Debug, Serialize)]
pub struct Response {
    pub status: u16,
    pub body: Value,
}
fn reply(status: u16, body: Value) -> Response {
    Response { status, body }
}
fn error(status: u16, message: &str) -> Response {
    reply(status, json!({"error":message}))
}
fn denied(status: u16, message: &str) -> Response {
    reply(status, json!({"message":message}))
}
fn missing() -> Response {
    error(404, "Patient flag not found.")
}
fn unlinked() -> Response {
    error(404, "Companion not found.")
}
fn internal() -> Response {
    error(500, "Internal server error.")
}
impl From<serde_json::Error> for Response {
    fn from(_: serde_json::Error) -> Self {
        internal()
    }
}
impl From<Unavailable> for Response {
    fn from(_: Unavailable) -> Self {
        internal()
    }
}

const TYPES: &[&str] = &[
    "AGGRESSION",
    "ESCAPE_RISK",
    "ALLERGY_WARNING",
    "ANXIETY",
    "SPECIAL_HANDLING",
    "BILLING_NOTE",
    "VIP",
    "QUARANTINE",
    "OTHER",
];
const LEVELS: &[&str] = &["LOW", "MEDIUM", "HIGH", "CRITICAL"];
fn received(v: Option<&Value>) -> &'static str {
    match v {
        None => "undefined",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    }
}

fn validate(v: &Value, create: bool) -> Result<(), Response> {
    let mut forms = Vec::new();
    let mut fields = json!({});
    if v.is_object() {
        for k in [
            "patientId",
            "flagType",
            "severity",
            "title",
            "description",
            "createdBy",
        ] {
            if !create && matches!(k, "patientId" | "createdBy") {
                continue;
            }
            let value = v.get(k);
            if value.is_none() && !(create && matches!(k, "patientId" | "flagType" | "title")) {
                continue;
            }
            let choices = match k {
                "flagType" => TYPES,
                "severity" => LEVELS,
                _ => &[],
            };
            let text = value.and_then(Value::as_str);
            let message = if !choices.is_empty() {
                if text.is_some_and(|s| choices.contains(&s)) {
                    continue;
                }
                format!(
                    "Invalid option: expected one of \"{}\"",
                    choices.join("\"|\"")
                )
            } else {
                match text {
                    None => format!(
                        "Invalid input: expected string, received {}",
                        received(value)
                    ),
                    Some("") if matches!(k, "patientId" | "title") => {
                        "Too small: expected string to have >=1 characters".into()
                    }
                    Some(s) if k == "title" && s.chars().nth(200).is_some() => {
                        "Too big: expected string to have <=200 characters".into()
                    }
                    _ => continue,
                }
            };
            // The length check also reports an issue after a string type error.
            fields[k] = if matches!(k, "patientId" | "title")
                && matches!(value, Some(Value::Array(items)) if items.is_empty())
            {
                json!([message, "Too small: expected array to have >=1 items"])
            } else {
                json!([message])
            };
        }
    } else {
        forms.push(format!(
            "Invalid input: expected object, received {}",
            received(Some(v))
        ));
    }
    if forms.is_empty() && fields == json!({}) {
        return Ok(());
    }
    Err(reply(
        400,
        json!({"error":{"formErrors":forms,"fieldErrors":fields}}),
    ))
}

fn filter(org: &str, q: &Value) -> Result<Filter, Response> {
    let value = |k: &str| match q.get(k) {
        None | Some(Value::Null | Value::Bool(false)) => Ok(None),
        Some(Value::String(s)) => Ok((!s.is_empty()).then_some(s.clone())),
        Some(Value::Number(n)) if n.as_f64() == Some(0.0) => Ok(None),
        _ => Err(internal()),
    };
    Ok(Filter {
        organisation_id: org.into(),
        patient_id: value("patientId")?,
        flag_type: value("flagType")?
            .map(|s| serde_json::from_value(Value::String(s)))
            .transpose()?,
        severity: value("severity")?
            .map(|s| serde_json::from_value(Value::String(s)))
            .transpose()?,
        is_active: match q["isActive"].as_str() {
            Some("true") => Some(true),
            Some("false") => Some(false),
            _ => None,
        },
    })
}
impl Filter {
    fn matches(&self, f: &Flag) -> bool {
        f.organisation_id == self.organisation_id
            && self.patient_id.as_ref().is_none_or(|p| p == &f.patient_id)
            && self.flag_type.is_none_or(|t| t == f.flag_type)
            && self.severity.is_none_or(|s| s == f.severity)
            && self.is_active.is_none_or(|a| a == f.is_active)
    }
}
fn audit(store: &mut impl Store, f: &Flag, created: bool, actor: Option<&str>) -> ResultOf<()> {
    store.record_safely(Audit {
        organisation_id: &f.organisation_id,
        patient_id: &f.patient_id,
        event_type: if created {
            "PATIENT_FLAG_CREATED"
        } else {
            "PATIENT_FLAG_RESOLVED"
        },
        actor_type: "PMS_USER",
        actor_id: actor,
        entity_type: "COMPANION",
        entity_id: &f.patient_id,
        metadata: Metadata {
            flag_id: &f.id,
            flag_type: f.flag_type,
            severity: created.then_some(f.severity),
        },
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Create {
    patient_id: String,
    flag_type: FlagType,
    severity: Option<Severity>,
    title: String,
    description: Option<String>,
    created_by: Option<String>,
}
fn create(
    store: &mut impl Store,
    org: &str,
    user: &str,
    body: &Value,
) -> Result<Response, Response> {
    validate(body, true)?;
    let c: Create = serde_json::from_value(body.clone())?;
    if !store.active_patient(org, &c.patient_id)? {
        return Err(unlinked());
    }
    let data = NewFlag {
        organisation_id: org.into(),
        patient_id: c.patient_id,
        flag_type: c.flag_type,
        severity: c.severity.unwrap_or(Severity::Medium),
        title: c.title,
        description: c.description,
        created_by: c.created_by.map(|_| user.into()),
        is_active: true,
    };
    let f = store.insert(&data)?.ok_or_else(unlinked)?;
    if f.organisation_id != org || f.patient_id != data.patient_id {
        return Err(internal());
    }
    audit(store, &f, true, data.created_by.as_deref())?;
    Ok(reply(201, json!(f)))
}

enum Route<'a> {
    Create,
    List,
    Get(&'a str),
    Edit(&'a str),
    Resolve(&'a str),
}
/// Supply a decoded path and parsed JSON. Repeated query keys are arrays.
/// Use an empty object for an empty resolve request.
pub fn handle(
    store: &mut impl Store,
    method: &str,
    path: &str,
    query: &Value,
    body: &Value,
) -> Response {
    try_handle(store, method, path, query, body).unwrap_or_else(|| error(404, "Not Found"))
}

pub(crate) fn try_handle(
    store: &mut impl Store,
    method: &str,
    path: &str,
    q: &Value,
    body: &Value,
) -> Option<Response> {
    let path = path.strip_suffix('/').unwrap_or(path);
    let mut parts = path.strip_prefix('/')?.split('/');
    for expected in ["v1", "pms", "organisation"] {
        if !parts.next()?.eq_ignore_ascii_case(expected) {
            return None;
        }
    }
    let org = parts.next()?;
    if org.is_empty() || !parts.next()?.eq_ignore_ascii_case("patient-flags") {
        return None;
    }
    let route = match (method, parts.next(), parts.next(), parts.next()) {
        ("GET", None, None, None) => Route::List,
        ("POST", None, None, None) => Route::Create,
        ("GET", Some(id), None, None) if !id.is_empty() => Route::Get(id),
        ("PATCH", Some(id), None, None) if !id.is_empty() => Route::Edit(id),
        ("POST", Some(id), Some(action), None)
            if !id.is_empty() && action.eq_ignore_ascii_case("resolve") =>
        {
            Route::Resolve(id)
        }
        _ => return None,
    };
    Some(dispatch(store, org, route, q, body).unwrap_or_else(|e| e))
}

fn dispatch(
    store: &mut impl Store,
    org: &str,
    route: Route<'_>,
    q: &Value,
    body: &Value,
) -> Result<Response, Response> {
    if org.trim_matches(ecma_whitespace) != org {
        return Err(denied(400, "Missing userId or organisationId"));
    }
    let (actor, permissions) = match store
        .practice(org)
        .map_err(|_| denied(500, "Failed to resolve permissions"))?
    {
        Access::Anonymous => return Err(denied(401, "Unauthorized")),
        Access::Active {
            organisation_id,
            user_id,
            permissions,
        } if organisation_id == org && !user_id.trim_matches(ecma_whitespace).is_empty() => {
            (user_id, permissions)
        }
        _ => return Err(denied(403, "You are not associated with this organisation")),
    };
    let permission = match route {
        Route::List | Route::Get(_) => "companions:view:any",
        _ => "companions:edit:any",
    };
    if !permissions.iter().any(|p| p == permission) {
        return Err(denied(403, "Forbidden – insufficient permissions"));
    }
    let id = match route {
        Route::Create => return create(store, org, &actor, body),
        Route::List => {
            let where_ = filter(org, q)?;
            let mut rows = store.list(&where_)?;
            rows.retain(|f| where_.matches(f));
            rows.sort_by(|a, b| {
                b.severity
                    .cmp(&a.severity)
                    .then_with(|| b.created_at.as_iso().cmp(a.created_at.as_iso()))
            });
            return Ok(reply(200, json!(rows)));
        }
        Route::Get(id) | Route::Edit(id) | Route::Resolve(id) => id,
    };
    let edit = if matches!(route, Route::Edit(_)) {
        validate(body, false)?;
        Some(serde_json::from_value::<Patch>(body.clone())?)
    } else {
        None
    };
    if matches!(route, Route::Resolve(_)) && body.is_null() {
        return Err(internal());
    }
    let snapshot = store
        .find(org, id)?
        .filter(|s| s.flag.organisation_id == org && s.flag.id == id)
        .ok_or_else(missing)?;
    let old = &snapshot.flag;
    if matches!(route, Route::Get(_)) {
        return Ok(reply(200, json!(old)));
    }
    let conflict = if edit.is_some() {
        "Cannot update a resolved flag."
    } else {
        "Flag is already resolved."
    };
    if !old.is_active {
        return Err(error(409, conflict));
    }
    let change = if let Some(patch) = edit {
        Change::Edit(patch)
    } else {
        let resolved_by = match body.get("resolvedBy") {
            None | Some(Value::Null) => None,
            Some(Value::String(_)) => Some(actor),
            _ => return Err(internal()),
        };
        Change::Resolve {
            is_active: false,
            resolved_at: store.now(),
            resolved_by,
        }
    };
    let flag = match store.compare_and_write(&snapshot, &change)? {
        Write::Missing => return Err(missing()),
        Write::Stale => return Err(error(409, "Patient flag changed.")),
        Write::Applied(f) => f,
    };
    if flag.organisation_id != org || flag.id != id || flag.patient_id != old.patient_id {
        return Err(internal());
    }
    if let Change::Resolve { resolved_by, .. } = change {
        audit(store, old, false, resolved_by.as_deref())?
    }
    Ok(reply(200, json!(flag)))
}
