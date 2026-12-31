//! Mobile organisation ratings and appointment feedback.
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Value, json};
use std::collections::HashMap;
use yc_shared::ecma_whitespace;

pub mod persistence;

#[derive(Debug)]
pub struct Unavailable;
pub type Outcome<T> = Result<T, Unavailable>;

#[derive(Debug)]
pub struct Parent {
    pub provider_user_id: String,
    pub id: String,
    pub revision: String,
}
#[derive(Debug, Deserialize)]
pub struct Lead {
    pub id: String,
    pub name: String,
}

/// A visit changes when its family, patient, clinician or completion status changes.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Appointment {
    pub id: String,
    pub parent_id: String,
    pub organisation_id: String,
    pub patient_id: String,
    pub status: String,
    pub lead: Option<Lead>,
    pub revision: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub appointment_id: String,
    pub user_id: String,
    pub rating: Option<u8>,
    pub review: Option<String>,
    pub practitioner_name: Option<String>,
}
pub struct Target<'a> {
    pub parent: &'a Parent,
    pub appointment: &'a Appointment,
}
pub struct Existing {
    pub appointment_id: String,
    pub user_id: String,
    pub id: String,
    pub revision: String,
}
/// On update preserve the original practitioner, even if the current lead changed.
pub enum Write<'a> {
    Create {
        practitioner_id: &'a str,
        practitioner_name: &'a str,
    },
    Update(&'a Existing),
}
pub struct FeedbackWrite<'a> {
    pub operation: Write<'a>,
    pub rating: u8,
    pub review: Option<&'a str>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Audit<'a> {
    pub organisation_id: &'a str,
    pub patient_id: &'a str,
    pub event_type: &'static str,
    pub actor_type: &'static str,
    pub actor_id: &'a str,
    pub entity_type: &'static str,
    pub entity_id: &'a str,
    pub metadata: Metadata<'a>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Metadata<'a> {
    pub feedback_id: &'a str,
}

#[derive(Clone, Copy)]
pub struct Practice<'a> {
    pub organisation_id: &'a str,
    pub parent: &'a Parent,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PracticeRating {
    pub organization_id: String,
    pub user_id: String,
    pub rating: serde_json::Number,
    pub review: Option<String>,
}
pub struct Aggregate {
    pub organisation_id: String,
    pub average: Option<f64>,
    pub count: Option<u64>,
    pub revision: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Statistics {
    pub average_rating: f64,
    pub rating_count: u64,
}

/// Read and update feedback for the family's current visits and practices.
pub trait Host {
    fn verified_user(&mut self) -> Outcome<Option<String>>;
    fn parent(&mut self, provider_user_id: &str) -> Outcome<Option<Parent>>;
    /// Missing and inaccessible appointments both return None.
    fn appointment(&mut self, parent: &Parent, id: &str) -> Outcome<Option<Appointment>>;
    fn appointments(&mut self, parent: &Parent) -> Outcome<Vec<Appointment>>;
    fn feedback(&mut self, target: &Target<'_>) -> Outcome<Option<Saved>>;
    fn feedback_batch(
        &mut self,
        parent: &Parent,
        appointments: &[&Appointment],
    ) -> Outcome<Vec<Saved>>;
    /// Only the id and version for this appointment and parent.
    fn existing(&mut self, target: &Target<'_>) -> Outcome<Option<Existing>>;
    /// Save a new review or edit the expected version. A stale edit returns None
    /// and must never create a second review.
    fn save(&mut self, target: &Target<'_>, data: FeedbackWrite<'_>) -> Outcome<Option<String>>;
    fn audit_safely(&mut self, intent: Audit<'_>) -> Outcome<()>;
    /// Keep one rating per family and practice. None preserves the existing review.
    fn rate(
        &mut self,
        key: Practice<'_>,
        rating: &serde_json::Number,
        review: Option<&str>,
    ) -> Outcome<()>;
    fn practice_rating(&mut self, key: Practice<'_>) -> Outcome<Option<PracticeRating>>;
    /// Calculate the average and number of ratings for the practice.
    fn aggregate(&mut self, key: Practice<'_>) -> Outcome<Aggregate>;
    /// A stale average must never overwrite newer statistics.
    fn publish_statistics(
        &mut self,
        key: Practice<'_>,
        revision: &str,
        data: Statistics,
    ) -> Outcome<()>;
}

#[derive(Serialize)]
pub struct Response {
    pub status: u16,
    pub body: Body,
}
#[derive(Serialize)]
#[serde(untagged)]
pub enum Body {
    Json(Value),
    Batch {
        #[serde(rename = "feedbackByAppointment")]
        feedback: Batch,
    },
}
pub struct Batch(Vec<(String, Value)>);
impl Serialize for Batch {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_map(self.0.iter().map(|(k, v)| (k, v)))
    }
}
fn ok(value: Value) -> Response {
    Response {
        status: 200,
        body: Body::Json(value),
    }
}
fn message(status: u16, text: &str) -> Response {
    Response {
        status,
        body: Body::Json(json!({"message":text})),
    }
}
fn trim(s: &str) -> &str {
    s.trim_matches(ecma_whitespace)
}
fn eligible(a: &Appointment) -> Option<(&str, &str)> {
    let lead = a.lead.as_ref()?;
    let (id, name) = (trim(&lead.id), trim(&lead.name));
    (!id.is_empty() && !name.is_empty()).then_some((id, name))
}
fn view(saved: Option<&Saved>, name: &str) -> Value {
    json!({
        "isRated": saved.is_some(),
        "rating": saved.and_then(|s| s.rating),
        "review": saved.and_then(|s| s.review.as_ref()),
        "practitionerName": saved.and_then(|s| s.practitioner_name.as_deref()).unwrap_or(name)
    })
}

fn batch(h: &mut impl Host, p: &Parent) -> Outcome<Response> {
    if trim(&p.id).is_empty() {
        return Ok(message(400, "Invalid parent"));
    }
    let rows = h.appointments(p)?;
    let mut visits = Vec::new();
    let mut names = HashMap::new();
    let mut ids = Vec::new();
    for a in &rows {
        if a.parent_id != p.id || a.id.is_empty() || a.status != "COMPLETED" {
            continue;
        }
        if let Some((_, name)) = eligible(a) {
            visits.push(a);
            if names.insert(a.id.as_str(), name).is_none() {
                ids.push(a.id.as_str());
            }
        }
    }
    let mut saved = HashMap::new();
    if !visits.is_empty() {
        for row in h.feedback_batch(p, &visits)? {
            if row.user_id == p.id && names.contains_key(row.appointment_id.as_str()) {
                saved.insert(row.appointment_id.clone(), row);
            }
        }
    }
    // JS objects enumerate array indices first, then other keys in insertion order.
    ids.sort_by_key(|s| {
        s.parse::<u32>()
            .ok()
            .filter(|n| n.to_string() == *s)
            .unwrap_or(u32::MAX)
    });
    let entries = ids
        .into_iter()
        .map(|id| (id.to_owned(), view(saved.get(id), names[id])))
        .collect();
    Ok(Response {
        status: 200,
        body: Body::Batch {
            feedback: Batch(entries),
        },
    })
}

fn single(
    h: &mut impl Host,
    p: &Parent,
    id: &str,
    input: Option<(u8, Option<&str>)>,
) -> Outcome<Response> {
    if trim(id).is_empty() || trim(&p.id).is_empty() {
        return Ok(message(400, "Invalid appointment"));
    }
    let Some(a) = h
        .appointment(p, id)?
        .filter(|a| a.id == id && a.parent_id == p.id)
    else {
        return Ok(message(404, "Appointment not found"));
    };
    if a.status != "COMPLETED" {
        return Ok(message(
            409,
            "Feedback is available after a completed appointment.",
        ));
    }
    let Some((practitioner_id, practitioner_name)) = eligible(&a) else {
        return Ok(message(
            409,
            "This appointment has no veterinarian to review.",
        ));
    };
    let target = Target {
        parent: p,
        appointment: &a,
    };
    let Some((rating, review)) = input else {
        let saved = h.feedback(&target)?;
        if saved
            .as_ref()
            .is_some_and(|s| s.appointment_id != id || s.user_id != p.id)
        {
            return Err(Unavailable);
        }
        return Ok(ok(
            json!({"feedback":view(saved.as_ref(),practitioner_name)}),
        ));
    };
    let review = review.map(trim).filter(|s| !s.is_empty());
    if a.revision.is_empty() {
        return Err(Unavailable);
    }
    let prior = h.existing(&target)?;
    if prior.as_ref().is_some_and(|s| {
        s.appointment_id != id || s.user_id != p.id || s.revision.is_empty() || s.id.is_empty()
    }) {
        return Err(Unavailable);
    }
    let operation = match &prior {
        Some(old) => Write::Update(old),
        None => Write::Create {
            practitioner_id,
            practitioner_name,
        },
    };
    let Some(saved) = h.save(
        &target,
        FeedbackWrite {
            operation,
            rating,
            review,
        },
    )?
    else {
        return Ok(message(409, "Appointment feedback changed."));
    };
    if saved.is_empty() || prior.as_ref().is_some_and(|x| x.id != saved) {
        return Err(Unavailable);
    }
    h.audit_safely(Audit {
        organisation_id: &a.organisation_id,
        patient_id: &a.patient_id,
        event_type: if prior.is_some() {
            "PRACTITIONER_FEEDBACK_UPDATED"
        } else {
            "PRACTITIONER_FEEDBACK_SUBMITTED"
        },
        actor_type: "PARENT",
        actor_id: &p.id,
        entity_type: "APPOINTMENT",
        entity_id: id,
        metadata: Metadata {
            feedback_id: &saved,
        },
    })?;
    Ok(message(200, "Feedback saved."))
}

// Number(x.toFixed(1)) rounds exact halves away from zero. At one decimal
// place the only binary-exact halfway fractions are .25 and .75.
fn rounded(n: f64) -> Outcome<f64> {
    if !n.is_finite() {
        return Err(Unavailable);
    }
    if matches!(n.fract().abs(), 0.25 | 0.75) {
        return Ok((n * 10.0).round() / 10.0);
    }
    format!("{n:.1}").parse().map_err(|_| Unavailable)
}
fn practice(h: &mut impl Host, key: Practice<'_>, input: Option<&Value>) -> Outcome<Response> {
    if trim(key.organisation_id).is_empty() || trim(&key.parent.id).is_empty() {
        return Err(Unavailable);
    }
    if let Some(body) = input {
        let Value::Number(rating) = &body["rating"] else {
            return Err(Unavailable);
        };
        let review = match &body["review"] {
            Value::Null => None,
            Value::String(s) => Some(s.as_str()),
            _ => return Err(Unavailable),
        };
        h.rate(key, rating, review)?;
        let stats = h.aggregate(key)?;
        if stats.organisation_id != key.organisation_id || stats.revision.is_empty() {
            return Err(Unavailable);
        }
        let rating_count = stats.count.unwrap_or(0);
        let average_rating = if rating_count == 0 {
            0.0
        } else {
            rounded(stats.average.unwrap_or(0.0))?
        };
        h.publish_statistics(
            key,
            &stats.revision,
            Statistics {
                average_rating,
                rating_count,
            },
        )?;
        Ok(message(200, "Rating submitted successfully."))
    } else {
        let row = h.practice_rating(key)?;
        if row
            .as_ref()
            .is_some_and(|r| r.user_id != key.parent.id || r.organization_id != key.organisation_id)
        {
            return Err(Unavailable);
        }
        Ok(ok(json!({"hasRated":{
            "isRated": row.is_some(),
            "rating": row.as_ref().map(|r| &r.rating),
            "review": row.as_ref().and_then(|r| r.review.as_ref())
        }})))
    }
}

enum Route<'a> {
    Batch,
    Lookup,
    Save(&'a str),
    Rate(&'a str),
    Status(&'a str),
}
/// Pass the decoded path without query parameters.
pub fn handle(h: &mut impl Host, method: &str, path: &str, body: &Value) -> Response {
    routed(method, path, |route| dispatch(h, route, body))
}

fn routed(method: &str, path: &str, run: impl FnOnce(Route<'_>) -> Outcome<Response>) -> Response {
    let path = path.strip_suffix('/').unwrap_or(path);
    let parts: Vec<_> = path.split('/').collect();
    let route = match (method, parts.as_slice()) {
        (
            "POST",
            [
                "",
                "v1",
                "organisation-rating",
                "practitioner-feedback",
                "batch",
            ],
        ) => Route::Batch,
        ("POST", ["", "v1", "organisation-rating", "practitioner-feedback"]) => Route::Lookup,
        (
            "PUT",
            [
                "",
                "v1",
                "organisation-rating",
                "appointment",
                id,
                "practitioner-feedback",
            ],
        ) if !id.is_empty() => Route::Save(id),
        ("POST", ["", "v1", "organisation-rating", id]) if !id.is_empty() => Route::Rate(id),
        ("GET", ["", "v1", "organisation-rating", id, "is-rated"]) if !id.is_empty() => {
            Route::Status(id)
        }
        _ => return message(404, "Not Found"),
    };
    let failure = match route {
        Route::Batch | Route::Lookup => "Unable to load feedback.",
        Route::Save(_) => "Unable to save feedback.",
        Route::Status(_) => "Unable to check rating status.",
        Route::Rate(_) => "Unable to rate.",
    };
    run(route).unwrap_or_else(|_| message(500, failure))
}

fn dispatch(h: &mut impl Host, route: Route<'_>, body: &Value) -> Outcome<Response> {
    let verified = h.verified_user()?;
    let user = trim(verified.as_deref().unwrap_or_default());
    if user.is_empty() {
        return Ok(message(401, "Authentication required."));
    }
    let parent = h.parent(user)?;
    if matches!(route, Route::Rate(_)) {
        if body.is_null() {
            return Err(Unavailable);
        }
        let v = &body["rating"];
        if v.is_null() || v == false || v == "" || v.as_f64() == Some(0.0) {
            return Ok(message(400, "Rating is required."));
        }
    }
    let Some(p) =
        parent.filter(|p| p.provider_user_id == user && !p.id.is_empty() && !p.revision.is_empty())
    else {
        return Ok(message(400, "Parent not found for user."));
    };
    let invalid = || message(400, "Invalid feedback request.");
    match route {
        Route::Rate(org) | Route::Status(org) => practice(
            h,
            Practice {
                parent: &p,
                organisation_id: org,
            },
            matches!(route, Route::Rate(_)).then_some(body),
        ),
        Route::Batch if body.as_object().is_some_and(|o| o.is_empty()) => batch(h, &p),
        Route::Batch => Ok(invalid()),
        Route::Lookup => {
            let Some(id) = body["appointmentId"].as_str().filter(|id| !id.is_empty()) else {
                return Ok(invalid());
            };
            if body.as_object().is_none_or(|o| o.len() != 1) {
                return Ok(invalid());
            }
            single(h, &p, id, None)
        }
        Route::Save(id) => {
            let invalid = || message(400, "Invalid feedback.");
            let Some(rating) = body["rating"]
                .as_f64()
                .filter(|r| r.fract() == 0.0 && (1.0..=5.0).contains(r))
            else {
                return Ok(invalid());
            };
            if body
                .as_object()
                .is_some_and(|o| o.keys().any(|k| k != "rating" && k != "review"))
            {
                return Ok(invalid());
            }
            let review = match body.get("review") {
                None => None,
                Some(Value::String(s)) if s.chars().nth(1000).is_none() => Some(s.as_str()),
                _ => return Ok(invalid()),
            };
            if review.is_some_and(|s| s.encode_utf16().nth(1000).is_some()) {
                return Ok(message(400, "Review must be 1000 characters or fewer."));
            }
            single(h, &p, id, Some((rating as u8, review)))
        }
    }
}
