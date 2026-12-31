//! Appointment forms, submissions and the return from document review.
pub mod handoff;
pub mod screen;
pub mod submission;
use serde_json::{Value as V, json};
use std::{collections::HashMap, sync::Arc};
use yc_shared::questionnaire::{Clock, from_questionnaire, from_questionnaire_response};

pub struct Account {
    pub id: String,
    pub epoch: u64,
}
pub enum Access {
    Active,
    Missing,
    Expired,
    Revoked,
    Replaced,
    Unavailable,
}
pub enum Read<'a> {
    Appointment {
        account: &'a Account,
        path: &'a str,
        body: V,
    },
    Public {
        account: Option<&'a Account>,
        path: &'a str,
    },
}
/// Use the configured origin without redirects. Recheck account, epoch and
/// resource ownership at dispatch. Authenticate only account-bound requests.
/// Failures must contain only safe display text.
pub trait Host: Clock {
    fn access(&self, account: &Account) -> Access;
    fn read(&self, request: Read<'_>) -> Result<V, &'static str>;
}
fn check(h: &impl Host, a: &Account) -> Result<(), &'static str> {
    match h.access(a) {
        Access::Active if !a.id.is_empty() => Ok(()),
        Access::Expired => Err("Your session expired. Please sign in again."),
        Access::Unavailable => Err("Unable to load forms"),
        _ => Err("Missing access token. Please sign in again."),
    }
}
fn valid(id: &str) -> Result<(), &'static str> {
    if id.is_empty()
        || id.contains(['?', '#', '\\'])
        || id.chars().any(char::is_control)
        || id.split('/').any(|p| {
            matches!(
                p.to_ascii_lowercase().replace("%2e", ".").as_str(),
                "." | ".."
            )
        })
    {
        Err("Invalid resource ID")
    } else {
        Ok(())
    }
}

pub fn fetch_form_by_id(
    h: &impl Host,
    account: Option<&Account>,
    id: &str,
) -> Result<V, &'static str> {
    valid(id)?;
    if let Some(a) = account {
        check(h, a)?
    }
    let data = h.read(Read::Public {
        account,
        path: &format!("/fhir/v1/form/public/{id}"),
    });
    let form = data.and_then(|v| from_questionnaire(&v, h));
    if let Some(a) = account {
        check(h, a)?
    }
    form
}

pub struct Query {
    pub appointment_id: String,
    pub service_id: Option<String>,
    pub species: Option<String>,
}
pub fn fetch_forms_for_appointment(
    h: &impl Host,
    a: &Account,
    q: &Query,
) -> Result<V, &'static str> {
    check(h, a)?;
    valid(&q.appointment_id)?;
    let mut body = json!({"isPMS":false});
    for (k, v) in [("serviceId", &q.service_id), ("species", &q.species)] {
        if let Some(s) = v.as_ref().filter(|s| !s.is_empty()) {
            body[k] = json!(s)
        }
    }
    let path = format!(
        "/fhir/v1/form/mobile/appointments/{}/forms",
        q.appointment_id
    );
    let result = h.read(Read::Appointment {
        account: a,
        path: &path,
        body,
    });
    check(h, a)?;
    result
}

pub fn map_appointment_form_item(v: &V, c: &impl Clock) -> Result<V, &'static str> {
    let form = from_questionnaire(&v["questionnaire"], c)?;
    let mut submission = V::Null;
    if !v["questionnaireResponse"].is_null() {
        submission = from_questionnaire_response(&v["questionnaireResponse"], &form["schema"], c)?;
        if v["status"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("completed"))
            && submission["signing"].is_object()
        {
            submission["signing"]["status"] = json!("SIGNED");
        }
    }
    let assignment = match &v["assignmentStatus"] {
        V::Null => None,
        V::String(s) => Some(s.to_lowercase()),
        _ => return Err("Invalid assignment status"),
    };
    let mut out = json!({
    "form":form,"submission":submission,"canSign":v["canSign"]==true,
    "assignmentStatus":assignment,"signingRequested":v["signingRequired"].as_bool()
    });
    if !submission.is_null() {
        out["formVersion"] = submission["formVersion"].clone()
    }
    Ok(out)
}

fn signature(schema: &V) -> bool {
    schema.as_array().is_some_and(|fields| {
        fields
            .iter()
            .any(|f| f["type"] == "signature" || signature(&f["fields"]))
    })
}

fn sanitize(v: &mut V) {
    match v {
        V::Array(values) => values.iter_mut().for_each(sanitize),
        V::Object(obj) => {
            let value =
                if let Some(url) = obj.get("url").and_then(V::as_str).filter(|s| !s.is_empty()) {
                    url.to_owned()
                } else if obj.is_empty() {
                    String::new()
                } else {
                    v.to_string()
                };
            *v = V::String(value);
        }
        _ => {}
    }
}

fn status(sub: &V, required: bool, assignment: &V) -> &'static str {
    if assignment == "signed" {
        return "signed";
    }
    if sub.is_null() {
        return if assignment == "submitted" {
            "submitted"
        } else {
            "not_started"
        };
    }
    if !required {
        return "completed";
    }
    let info = &sub["signing"];
    let state = info["status"].as_str().unwrap_or_default();
    if state == "SIGNED"
        || state.eq_ignore_ascii_case("completed")
        || !info["signedAt"].is_null()
        || info["pdf"]["url"].as_str().is_some_and(|s| !s.is_empty())
    {
        "signed"
    } else if matches!(state, "IN_PROGRESS" | "NOT_STARTED") {
        "signing"
    } else {
        "submitted"
    }
}

fn entry(mut row: V) -> V {
    if let Some(sub) = row["submission"].as_object_mut() {
        sub.remove("patientId");
        for key in ["appointmentId", "companionId", "parentId"] {
            if sub.get(key) == Some(&V::Null) {
                sub.remove(key);
            }
        }
        if let Some(values) = sub.get_mut("answers").and_then(V::as_object_mut) {
            values.values_mut().for_each(sanitize)
        }
    }
    let form = &row["form"];
    let required = row["signingRequested"].as_bool().unwrap_or_else(|| {
        row["submission"]["signing"]["required"] == true
            || form["category"]
                .as_str()
                .unwrap_or_default()
                .to_lowercase()
                .contains("consent")
            || signature(&form["schema"])
    });
    row["status"] = json!(status(
        &row["submission"],
        required,
        &row["assignmentStatus"]
    ));
    row["signingRequired"] = json!(required);
    row["signingUrl"] = V::Null;
    row["source"] = json!("appointment");
    // A non-finite version serializes as null. Only absence selects the default.
    if row.get("formVersion").is_none() {
        row["formVersion"] = json!(1)
    }
    row
}
fn submission_id(v: &V) -> Option<&str> {
    v["submission"]["_id"].as_str().filter(|s| !s.is_empty())
}
/// Keep the first insertion position for repeated pending forms. A submission
/// with an ID replaces every earlier entry for that form, regardless of source.
pub fn merge_entries(existing: &mut Vec<V>, incoming: Vec<V>) {
    let mut rows = Vec::<V>::new();
    for mut v in existing.drain(..).chain(incoming) {
        let same = |x: &V| x["form"]["_id"] == v["form"]["_id"];
        let id = submission_id(&v);
        if id.is_some() {
            rows.retain(|x| !same(x))
        } else if rows.iter().any(|x| same(x) && !x["submission"].is_null()) {
            continue;
        }
        let current = rows.iter_mut().find(|x| {
            if id.is_some() {
                submission_id(x) == id
            } else {
                submission_id(x).is_none() && same(x) && x["source"] == v["source"]
            }
        });
        if let Some(old) = current {
            for k in ["submission", "signingUrl", "signingRequired"] {
                if v[k].is_null()
                    && (old.get(k).is_some() || matches!(k, "submission" | "signingUrl"))
                {
                    v[k] = old[k].clone()
                }
            }
            if let (Some(previous), Some(next)) = (old.as_object_mut(), v.as_object()) {
                previous.extend(next.clone());
            }
        } else {
            rows.push(v)
        }
    }
    *existing = rows;
}

#[derive(Default)]
pub struct State {
    screen: Option<screen::Editor>,
    attempted: std::collections::HashSet<(String, String)>,
    by_appointment: HashMap<String, Vec<V>>,
    loading: HashMap<String, Arc<()>>,
    pub cache: HashMap<String, V>,
    /// Host activity snapshots for display only.
    pub submitting_by_form: HashMap<String, bool>,
    pub signing_by_submission: HashMap<String, bool>,
    pub error: Option<&'static str>,
}
impl State {
    pub fn form_submitting(&self, id: &str) -> bool {
        self.submitting_by_form.get(id) == Some(&true)
    }
    pub fn signing_status(&self, id: &str) -> bool {
        self.signing_by_submission.get(id) == Some(&true)
    }
    pub fn forms_for_appointment(&self, id: &str) -> &[V] {
        self.by_appointment
            .get(id)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
    pub fn loading(&self, id: &str) -> bool {
        self.loading.contains_key(id)
    }
}
pub struct Pending {
    query: Query,
    ticket: Arc<()>,
}
pub struct Forms {
    account: Account,
    state: State,
}
impl Forms {
    pub fn new(account: Account) -> Self {
        Self {
            account,
            state: State::default(),
        }
    }
    pub fn reset(&mut self) {
        self.state = State::default()
    }
    fn validate(&mut self, h: &impl Host) -> Result<(), &'static str> {
        check(h, &self.account).inspect_err(|&e| {
            self.reset();
            self.state.error = Some(e)
        })
    }
    pub fn state(&mut self, h: &impl Host) -> Result<&State, &'static str> {
        self.validate(h)?;
        Ok(&self.state)
    }
    pub fn begin(&mut self, h: &impl Host, query: Query) -> Result<Pending, &'static str> {
        self.validate(h)?;
        valid(&query.appointment_id)?;
        let ticket = Arc::new(());
        self.state.error = None;
        self.state
            .loading
            .insert(query.appointment_id.clone(), ticket.clone());
        Ok(Pending { query, ticket })
    }
    /// Execute queued reads serially. Only the newest request per appointment
    /// may run. A bad item drops this batch but retains preceding cache updates.
    pub fn fetch_appointment_forms(
        &mut self,
        h: &impl Host,
        p: Pending,
    ) -> Result<Vec<V>, &'static str> {
        let id = &p.query.appointment_id;
        if !self
            .state
            .loading
            .get(id)
            .is_some_and(|t| Arc::ptr_eq(t, &p.ticket))
        {
            return Err("Stale request");
        }
        self.validate(h)?;
        let data = fetch_forms_for_appointment(h, &self.account, &p.query).unwrap_or_default();
        self.validate(h)?;
        self.state.loading.remove(id);
        if data["appointmentId"].as_str().is_some_and(|s| s != id) {
            return Err("Appointment mismatch");
        }
        let mut rows = vec![];
        let mut cache = HashMap::new();
        for item in data["items"].as_array().into_iter().flatten() {
            let Ok(mapped) = map_appointment_form_item(item, h) else {
                rows.clear();
                break;
            };
            let v = entry(mapped);
            if v["submission"]["appointmentId"]
                .as_str()
                .is_some_and(|s| s != id)
            {
                return Err("Appointment mismatch");
            }
            cache.insert(
                v["form"]["_id"].as_str().unwrap_or_default().to_owned(),
                v["form"].clone(),
            );
            rows.push(v);
        }
        self.validate(h)?;
        self.state.cache.extend(cache);
        merge_entries(
            self.state.by_appointment.entry(id.clone()).or_default(),
            rows.clone(),
        );
        Ok(rows)
    }
}
