//! Single-attempt submission of a validated appointment form.
mod session;
pub use session::{Session, Stored};

use super::screen::{Details, DisplayHost, Intent, Preview};
use super::*;
use std::cell::Cell;
use yc_shared::companion::Date;

const STALE: &str = "Form is no longer current";
const INVALID: &str = "Invalid submission response";
type Result<T> = std::result::Result<T, &'static str>;

/// The active profile and its linked pet parent.
#[derive(PartialEq)]
pub struct Identity {
    pub verified_user: Option<String>,
    pub profile_id: Option<String>,
    pub parent_id: Option<String>,
}
/// The visit, companion and form version selected in the editor.
pub struct Scope<'a> {
    pub account: &'a Account,
    pub appointment: &'a str,
    pub companion: Option<&'a str>,
    pub form: &'a V,
    pub version: &'a V,
}
pub struct Post<'a> {
    state: &'a State,
    pub scope: &'a Scope<'a>,
    pub identity: &'a Identity,
    pub path: &'a str,
    /// The complete UTF-8 QuestionnaireResponse, ready to send unchanged.
    pub payload: &'a str,
    pub submission: &'a V,
    pub schema: &'a V,
}
impl Post<'_> {
    /// Activity snapshot restricted to the current form.
    pub fn pending(&self) -> bool {
        self.state
            .form_submitting(self.scope.form["_id"].as_str().unwrap_or_default())
            && self.state.error.is_none()
    }
}
/// A local preparation failure permits a new user action. Once a request
/// may have left the device, the result must be reconciled before resubmitting.
pub enum PostFailure {
    NotDispatched(&'static str),
    Unconfirmed(&'static str),
}
pub trait SubmissionHost: DisplayHost + Session {
    /// Return None if the selection is no longer current.
    fn authorize(&self, scope: &Scope<'_>) -> Option<Identity>;
    /// Send only `payload` as the request body. Each submit action gets
    /// one attempt. Report whether a failure happened before sending.
    /// Reject a replaced handle before sending.
    fn post_once(
        &self,
        request: Post<'_>,
        handle: &Self::Handle,
    ) -> std::result::Result<V, PostFailure>;
}
#[derive(Debug, PartialEq)]
pub enum Next {
    Back,
    RequestSigning { submission_id: String },
}
struct Guard<'a, H> {
    host: &'a H,
    scope: Scope<'a>,
    identity: Identity,
    details: Details,
    stale: Cell<bool>,
    now: Date,
}
fn verify(h: &impl SubmissionHost, s: &Scope<'_>, d: &Details) -> Result<Identity> {
    check(h, s.account)?;
    let id = h.authorize(s).ok_or(STALE)?;
    check(h, s.account)?;
    let current = h.details(s.account, s.appointment);
    check(h, s.account)?;
    if current.as_ref() != Some(d) || h.authorize(s).as_ref() != Some(&id) {
        return Err(STALE);
    }
    check(h, s.account)?;
    Ok(id)
}
impl<H: SubmissionHost> Guard<'_, H> {
    fn current(&self) -> Result<()> {
        if self.stale.get() || verify(self.host, &self.scope, &self.details)? != self.identity {
            return Err(STALE);
        }
        Ok(())
    }
    fn checked<T>(&self, f: impl FnOnce() -> T) -> Option<T> {
        if self.current().is_ok() {
            let v = f();
            if self.current().is_ok() {
                return Some(v);
            }
        }
        self.stale.set(true);
        None
    }
}
impl<H: SubmissionHost> Clock for Guard<'_, H> {
    fn now(&self) -> Date {
        self.checked(|| self.host.now())
            .unwrap_or_else(|| self.now.clone())
    }
    fn resolve_local(&self, wall: &str) -> Option<Date> {
        self.checked(|| self.host.resolve_local(wall)).flatten()
    }
}
fn coerce(v: &V, c: &impl Clock) -> V {
    let date = if let Some(ms) = v.as_i64().filter(|n| *n != 0) {
        Date::from_unix_ms(ms)
    } else {
        v.as_str()
            .and_then(|s| Date::parse_with_local(s, &|wall| c.resolve_local(wall)))
    };
    json!(date.unwrap_or_else(|| c.now()))
}
fn identifier(v: &V) -> Result<String> {
    let id = if v.is_object() {
        if v["_id"].as_str().is_some_and(|s| !s.is_empty()) {
            &v["_id"]
        } else {
            &v["id"]
        }
    } else {
        v
    };
    id.as_str()
        .filter(|s| !s.trim().is_empty())
        .map(String::from)
        .ok_or(INVALID)
}
fn normalize(raw: &V, fallback: &V, schema: &V, c: &impl Clock) -> Result<V> {
    if raw["resourceType"] == "QuestionnaireResponse" {
        return from_questionnaire_response(raw, schema, c);
    }
    if !raw.is_object() || !raw["resourceType"].is_null() {
        return Err(INVALID);
    }
    let pick = |key: &str| {
        if raw[key].is_null() {
            &fallback[key]
        } else {
            &raw[key]
        }
    };
    let id = identifier(if raw["_id"].is_null() {
        &raw["id"]
    } else {
        &raw["_id"]
    })?;
    let mut answers = raw["answers"].as_object().cloned().unwrap_or_default();
    answers.values_mut().for_each(sanitize);
    let mut saved = json!({
        "_id":id, "formId":identifier(pick("formId"))?,
        "formVersion":pick("formVersion"), "appointmentId":pick("appointmentId")
    });
    if !pick("companionId").is_null() {
        saved["companionId"] = pick("companionId").clone()
    }
    saved["parentId"] = pick("parentId").clone();
    saved["submittedBy"] = pick("submittedBy").clone();
    saved["answers"] = V::Object(answers);
    saved["submittedAt"] = coerce(pick("submittedAt"), c);
    if !raw["signing"].is_null() {
        let mut info = raw["signing"].clone();
        if !info.is_object() {
            return Err(INVALID);
        }
        let date = &info["signedAt"];
        if !date.is_null() && date != "" && date != false && date != 0 {
            info["signedAt"] = coerce(date, c)
        }
        saved["signing"] = info;
    }
    Ok(saved)
}
fn related(saved: &V, body: &V, raw: &V, identity: &Identity) -> Result<()> {
    identifier(&saved["_id"])?;
    if saved["formId"] != body["formId"]
        || saved["formVersion"].as_f64() != body["formVersion"].as_f64()
    {
        return Err(INVALID);
    }
    for k in ["appointmentId", "parentId", "companionId"] {
        if !saved[k].is_null() && saved[k] != body[k] {
            return Err(INVALID);
        }
    }
    let author = &saved["submittedBy"];
    if !author.is_null() && author != "" && *author != body["submittedBy"] {
        // A mobile response can name the pet parent as the form's author.
        let parent = identity.parent_id.as_deref().ok_or(INVALID)?;
        if author != parent
            || raw["parentId"] != parent
            || raw["submittedBy"] != parent
            || raw["appointmentId"] != body["appointmentId"]
            || raw["formId"] != body["formId"]
            || raw["formVersion"] != body["formVersion"]
            || raw["companionId"] != body["companionId"]
            || (!raw["patientId"].is_null() && raw["patientId"] != body["companionId"])
        {
            return Err(INVALID);
        }
    }
    Ok(())
}
// Preserve DTO field order without changing the cached presentation schema.
fn order_fields(schema: &mut V) {
    if let Some(fields) = schema.as_array_mut() {
        for field in fields {
            if let Some(children) = field.get_mut("fields") {
                order_fields(children)
            }
            if let Some(map) = field.as_object_mut()
                && let Some(id) = map.get("id").cloned()
            {
                let rest = std::mem::take(map);
                map.insert("id".into(), id);
                map.extend(rest);
            }
        }
    }
}

fn body(i: &Intent, id: &Identity, now: &Date) -> Result<V> {
    let user = id
        .verified_user
        .as_ref()
        .or(id.profile_id.as_ref())
        .ok_or(STALE)?;
    let parent = id
        .parent_id
        .as_ref()
        .or(id.profile_id.as_ref())
        .unwrap_or(user);
    if user.trim().is_empty() || parent.trim().is_empty() {
        return Err(STALE);
    }
    let mut v = json!({"_id":"","formId":i.form["_id"],"formVersion":i.version,"appointmentId":i.appointment});
    if let Some(c) = &i.companion {
        v["companionId"] = json!(c)
    }
    v["parentId"] = json!(parent);
    v["submittedBy"] = json!(user);
    v["answers"] = i.answers.clone();
    v["submittedAt"] = json!(now);
    Ok(v)
}
impl Forms {
    /// Consume the current preview once. Confirm the result of a pending
    /// submission before allowing another attempt.
    pub fn submit_appointment_form(
        &mut self,
        h: &impl SubmissionHost,
        preview: Preview,
    ) -> Result<Next> {
        self.validate(h)?;
        let (intent, details) = preview.consume(&self.state).ok_or(STALE)?;
        let id = identifier(&intent.form["_id"])?;
        if intent.epoch != self.account.epoch
            || intent.source != "appointment"
            || !intent.version.is_number()
            || intent.companion != details.companion_id
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
            || self.state.form_submitting(&id)
            || self
                .state
                .attempted
                .contains(&(intent.appointment.clone(), id.clone()))
        {
            return Err(STALE);
        }
        self.state.error = None;
        self.state.submitting_by_form.insert(id.clone(), true);
        let result = self.attempt(h, &intent, details, &id);
        if result.is_err() {
            self.validate(h)?;
        }
        self.state.submitting_by_form.insert(id, false);
        if let Err(e) = result {
            self.state.error = Some(e)
        }
        result
    }
    fn attempt(
        &mut self,
        h: &impl SubmissionHost,
        i: &Intent,
        details: Details,
        id: &str,
    ) -> Result<Next> {
        let prior = self
            .state
            .forms_for_appointment(&i.appointment)
            .iter()
            .find(|r| {
                r["form"] == i.form
                    && r["source"] == "appointment"
                    && r["formVersion"] == i.version
                    && r["status"] == "not_started"
                    && r["submission"].is_null()
            })
            .ok_or(STALE)?
            .clone();
        let handle = session::prepare(h, &self.account, self.state.form_submitting(id))?;
        let scope = Scope {
            account: &self.account,
            appointment: &i.appointment,
            companion: i.companion.as_deref(),
            form: &i.form,
            version: &i.version,
        };
        let identity = verify(h, &scope, &details)?;
        let guard = Guard {
            host: h,
            scope,
            identity,
            details,
            stale: Cell::new(false),
            now: h.now(),
        };
        guard.current()?;
        let submission = body(i, &guard.identity, &guard.now)?;
        let mut schema = i.form["schema"].clone();
        order_fields(&mut schema);
        let fields = schema.as_array().ok_or("Unable to submit form")?;
        let payload = yc_shared::form_response::submission(&submission, fields)
            .map_err(|_| "Unable to submit form")?;
        let raw = serde_json::value::to_raw_value(&payload).map_err(|_| "Unable to submit form")?;
        let payload =
            yc_shared::form_response::stringify(&raw).map_err(|_| "Unable to submit form")?;
        guard.current()?;
        let attempt = (i.appointment.clone(), id.to_owned());
        self.state.attempted.insert(attempt.clone());
        let raw = h.post_once(
            Post {
                state: &self.state,
                scope: &guard.scope,
                identity: &guard.identity,
                path: &format!("/fhir/v1/form/mobile/forms/{id}/submit"),
                payload: &payload,
                submission: &submission,
                schema: &schema,
            },
            &handle,
        );
        guard.current()?;
        let raw = match raw {
            Ok(response) => response,
            Err(PostFailure::NotDispatched(message)) => {
                self.state.attempted.remove(&attempt);
                return Err(message);
            }
            Err(PostFailure::Unconfirmed(message)) => return Err(message),
        };
        let saved = normalize(&raw, &submission, &schema, &guard);
        guard.current()?;
        let saved = saved?;
        related(&saved, &submission, &raw, &guard.identity)?;
        let sid = identifier(&saved["_id"])?;
        if self
            .state
            .by_appointment
            .values()
            .flatten()
            .any(|r| submission_id(r) == Some(&sid))
        {
            return Err(INVALID);
        }
        let next = if prior["signingRequired"] == true && prior["canSign"] == true {
            Next::RequestSigning { submission_id: sid }
        } else {
            Next::Back
        };
        let row = entry(
            json!({"form":i.form,"submission":saved,"formVersion":saved["formVersion"],
            "canSign":i.form["requiredSigner"]!="VET","signingRequested":prior["signingRequested"],"assignmentStatus":prior["assignmentStatus"]}),
        );
        self.state.loading.remove(&i.appointment);
        self.state.cache.insert(id.into(), i.form.clone());
        merge_entries(
            self.state
                .by_appointment
                .entry(i.appointment.clone())
                .or_default(),
            vec![row],
        );
        Ok(next)
    }
}
