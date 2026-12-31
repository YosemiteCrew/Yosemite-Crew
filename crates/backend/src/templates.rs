//! Browse practice templates and choose the matching form for a visit.
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use std::cmp::Reverse;

const FORMS: &[&str] = &[
    "FORM",
    "SOAP_NOTE",
    "VITAL_RECORD",
    "PRESCRIPTION",
    "DISCHARGE_SUMMARY",
    "INVOICE",
];
const TASKS: &[&str] = &["TASK_TEMPLATE", "CARE_PATHWAY"];
const CONTRACT: &[&str] = &[
    "SOAP_NOTE",
    "VITAL_RECORD",
    "DISCHARGE_SUMMARY",
    "PRESCRIPTION",
    "FORM",
    "CONSENT",
    "INPATIENT_SCHEDULE",
    "TASK_ASSIGNMENT",
];
const STATUS: &[&str] = &["DRAFT", "PUBLISHED", "ARCHIVED"];
const SCOPE: &[&str] = &[
    "ORGANISATION",
    "SPECIALITY",
    "SERVICE",
    "APPOINTMENT_KIND",
    "INPATIENT",
    "OUTPATIENT",
];
const MODES: &[&str] = &["OUTPATIENT", "INPATIENT"];

pub struct Caller<'a> {
    pub practice: &'a str,
    pub user: &'a str,
    /// Forms and tasks visible in the selected practice.
    pub forms: bool,
    pub tasks: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum Ownership {
    #[serde(rename = "YC_LIBRARY")]
    Library,
    #[serde(rename = "ORG_TEMPLATE")]
    Organisation,
    #[serde(rename = "USER_TEMPLATE")]
    Personal,
}
use Ownership::*;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub id: String,
    pub template_id: String,
    pub version: i32,
    pub schema_snapshot: Json,
    pub render_config_snapshot: Json,
    pub validation_snapshot: Json,
    pub published_at: Option<String>,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    pub catalog_item_id: String,
}

/// Host projection. Date strings are canonical UTC ISO timestamps with milliseconds.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Template {
    pub id: String,
    pub organisation_id: Option<String>,
    pub owner_user_id: Option<String>,
    pub ownership: Ownership,
    pub kind: String,
    pub name: String,
    pub description: Option<String>,
    pub status: String,
    pub scope: String,
    pub rules: Json,
    pub latest_version: i32,
    pub published_version: Option<i32>,
    pub created_by: String,
    pub updated_by: String,
    pub created_at: String,
    pub updated_at: String,
    pub versions: Vec<Version>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog_links: Option<Vec<Link>>,
}

pub struct Filter<'a> {
    pub ownership: Ownership,
    pub practice: Option<&'a str>,
    pub owner: Option<&'a str>,
    /// None means unrestricted. Some(empty) means no permitted kinds.
    pub kinds: Option<Vec<&'a str>>,
    pub status: Option<&'a str>,
    pub scope: Option<&'a str>,
    pub search: Option<&'a str>,
}

pub struct Appointment {
    pub practice: String,
    pub id: String,
    pub encounter: Option<String>,
    pub inpatient: bool,
}
pub struct Encounter {
    pub practice: String,
    pub id: String,
}

#[derive(Debug)]
pub struct Unavailable;
pub type Read<T> = Result<T, Unavailable>;
/// Return complete projections or fail on overflow. Apply predicates before
/// the bound. Equal timestamps preserve the host's stable input order.
pub const LIMIT: usize = 1024;
pub trait Reader {
    fn list(&mut self, filter: &Filter<'_>, limit: usize) -> Read<Vec<Template>>;
    fn by_id(&mut self, caller: &Caller<'_>, id: &str) -> Read<Option<Template>>;
    fn version(&mut self, caller: &Caller<'_>, id: &str, number: i32) -> Read<Option<Version>>;
    /// First appointment in this practice matching either supplied identifier.
    fn appointment(
        &mut self,
        practice: &str,
        id: Option<&str>,
        encounter: Option<&str>,
    ) -> Read<Option<Appointment>>;
    fn encounter(&mut self, practice: &str, id: &str) -> Read<Option<Encounter>>;
    /// Return the scoped encounter key only when an admission exists.
    fn admission(&mut self, practice: &str, encounter: &str) -> Read<Option<Encounter>>;
}

pub type Response = (u16, Json);
type ResultBody<T> = Result<T, Response>;
fn error(code: u16, message: &str) -> Response {
    (code, json!({"message":message}))
}
impl From<Unavailable> for Response {
    fn from(_: Unavailable) -> Self {
        error(500, "Internal Server Error")
    }
}
fn forbidden() -> Response {
    error(403, "Forbidden")
}
fn missing() -> Response {
    error(404, "Template not found")
}
fn storage(kind: &str) -> &str {
    match kind {
        "TASK_ASSIGNMENT" => "TASK_TEMPLATE",
        "INPATIENT_SCHEDULE" => "CARE_PATHWAY",
        _ => kind,
    }
}
fn contract(kind: &str) -> &str {
    match kind {
        "TASK_TEMPLATE" => "TASK_ASSIGNMENT",
        "CARE_PATHWAY" => "INPATIENT_SCHEDULE",
        _ => kind,
    }
}
fn source(owner: Ownership) -> &'static str {
    match owner {
        Library => "YC_LIBRARY",
        Organisation => "ORGANISATION",
        Personal => "USER",
    }
}

fn field<'a>(q: &'a Json, key: &str) -> Option<&'a str> {
    q[key].as_str()
}

fn validate(q: &Json, resolve: bool) -> ResultBody<Json> {
    let mut out = json!({});
    let mut issues = vec![];
    let fields: &[(&str, &[&str])] = if resolve {
        &[
            ("organisationId", &[]),
            ("kind", CONTRACT),
            ("appointmentId", &[]),
            ("encounterId", &[]),
            ("companionId", &[]),
            ("species", &[]),
            ("serviceId", &[]),
            ("packageId", &[]),
            ("mode", MODES),
            ("ownerUserId", &[]),
        ]
    } else {
        &[
            ("kind", CONTRACT),
            ("status", STATUS),
            ("scope", SCOPE),
            ("search", &[]),
        ]
    };
    for &(key, allowed) in fields {
        let required = resolve && matches!(key, "organisationId" | "kind");
        if !required && (q.get(key).is_none() || (key == "ownerUserId" && q[key].is_null())) {
            continue;
        }
        let value = field(q, key);
        let message = if !resolve && key == "kind" {
            if value.is_some_and(|s| CONTRACT.contains(&s) || TASKS.contains(&s) || s == "INVOICE")
            {
                out[key] = q[key].clone();
                continue;
            }
            "Invalid input".into()
        } else if !allowed.is_empty() {
            if value.is_some_and(|s| allowed.contains(&s)) {
                out[key] = q[key].clone();
                continue;
            }
            format!(
                "Invalid option: expected one of \"{}\"",
                allowed.join("\"|\"")
            )
        } else if let Some(s) = value {
            if !resolve || !s.trim().is_empty() {
                out[key] = json!(s.trim());
                continue;
            }
            "Too small: expected string to have >=1 characters".into()
        } else {
            let got = match q.get(key) {
                None => "undefined",
                Some(Json::Array(_)) => "array",
                Some(Json::Bool(_)) => "boolean",
                Some(Json::Number(_)) => "number",
                Some(Json::Null) => "null",
                _ => "object",
            };
            format!("Invalid input: expected string, received {got}")
        };
        issues.push(json!({"path":key,"message":message}));
    }
    if issues.is_empty() {
        Ok(out)
    } else {
        Err((
            400,
            json!({"message":"Invalid template payload.","issues":issues}),
        ))
    }
}

fn applies(rules: &Json) -> Json {
    let raw = rules
        .get("appliesTo")
        .filter(|v| v.is_object())
        .unwrap_or(rules);
    let mut result = Json::Null;
    for key in [
        "serviceIds",
        "packageIds",
        "species",
        "encounterModes",
        "organisationTypes",
        "specialityIds",
    ] {
        let mut values = Vec::new();
        for s in raw[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
        {
            let s = s.trim().to_lowercase();
            if !s.is_empty() && !values.contains(&s) {
                values.push(s)
            }
        }
        if !values.is_empty() {
            result[key] = json!(values)
        }
    }
    if raw["defaultForKind"].is_boolean() {
        result["defaultForKind"] = raw["defaultForKind"].clone()
    }
    result
}
fn check(t: &Template, c: &Caller<'_>) -> ResultBody<()> {
    let practice = (t.ownership != Library).then_some(c.practice);
    let owner = (t.ownership == Personal).then_some(c.user);
    if t.owner_user_id.as_deref() != owner {
        return Err(error(403, "Template does not belong to user"));
    }
    if t.organisation_id.as_deref() != practice {
        return Err(error(403, "Template does not belong to organisation"));
    }
    if t.versions.len() > LIMIT
        || t.catalog_links
            .as_ref()
            .is_some_and(|links| links.len() > LIMIT)
        || t.versions.iter().any(|v| v.template_id != t.id)
    {
        return Err(Unavailable.into());
    }
    Ok(())
}

fn decorate(mut t: Template) -> Json {
    t.versions.sort_by_key(|v| Reverse(v.version));
    let mut out = json!(&t);
    out["kind"] = json!(contract(&t.kind));
    out["source"] = json!(source(t.ownership));
    out["appliesTo"] = applies(&t.rules);
    out["catalogItemIds"] = json!(
        t.catalog_links
            .into_iter()
            .flatten()
            .map(|link| link.catalog_item_id)
            .collect::<Vec<_>>()
    );
    out
}

fn list(
    r: &mut impl Reader,
    c: &Caller<'_>,
    q: &Json,
    ownership: Ownership,
    resolving: bool,
) -> ResultBody<Vec<Template>> {
    let kind = field(q, "kind").map(storage);
    let kinds = if ownership == Library && !resolving {
        Some(
            FORMS
                .iter()
                .copied()
                .filter(|_| c.forms)
                .chain(TASKS.iter().copied().filter(|_| c.tasks))
                .filter(|&k| kind.is_none_or(|v| k == v))
                .collect(),
        )
    } else if resolving && kind == Some("CONSENT") {
        Some(vec!["CONSENT", "FORM"])
    } else {
        kind.map(|k| vec![k])
    };
    let f = Filter {
        ownership,
        practice: (ownership != Library).then_some(c.practice),
        owner: (ownership == Personal).then_some(c.user),
        kinds,
        status: if resolving {
            Some("PUBLISHED")
        } else {
            field(q, "status")
        },
        scope: field(q, "scope"),
        search: field(q, "search").filter(|s| !s.is_empty()),
    };
    let mut rows = r.list(&f, LIMIT)?;
    if rows.len() > LIMIT {
        return Err(Unavailable.into());
    }
    for t in &rows {
        check(t, c)?;
        if t.ownership != ownership {
            return Err(forbidden());
        }
    }
    rows.retain(|t| {
        f.kinds
            .as_ref()
            .is_none_or(|ks| ks.contains(&t.kind.as_str()))
            && f.status.is_none_or(|s| s == t.status)
            && f.scope.is_none_or(|s| s == t.scope)
            && f.search.is_none_or(|s| {
                let needle = s.to_lowercase();
                t.name.to_lowercase().contains(&needle)
                    || t.description
                        .as_ref()
                        .is_some_and(|d| d.to_lowercase().contains(&needle))
            })
    });
    rows.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(rows)
}

fn infer_mode(r: &mut impl Reader, c: &Caller<'_>, q: &mut Json) -> ResultBody<()> {
    let id = field(q, "appointmentId");
    let encounter = field(q, "encounterId");
    if field(q, "mode").is_some() || (id.is_none() && encounter.is_none()) {
        return Ok(());
    }
    let appointment = r.appointment(c.practice, id, encounter)?;
    if let Some(a) = &appointment {
        if a.practice != c.practice
            || !(id == Some(&a.id) || encounter.is_some() && encounter == a.encounter.as_deref())
        {
            return Err(forbidden());
        }
        if a.inpatient {
            q["mode"] = json!("INPATIENT");
            return Ok(());
        }
    }
    let linked = appointment
        .as_ref()
        .and_then(|a| a.encounter.as_deref())
        .filter(|s| !s.is_empty());
    let Some(e) = linked.or(encounter) else {
        return Ok(());
    };
    if linked.is_none() {
        let Some(owned) = r.encounter(c.practice, e)? else {
            return Ok(());
        };
        if owned.practice != c.practice || owned.id != e {
            return Err(forbidden());
        }
    }
    q["mode"] = json!(if let Some(admitted) = r.admission(c.practice, e)? {
        if admitted.practice != c.practice || admitted.id != e {
            return Err(forbidden());
        }
        "INPATIENT"
    } else {
        "OUTPATIENT"
    });
    Ok(())
}

fn ids<'a>(rules: &'a Json, key: &str) -> impl Iterator<Item = &'a str> {
    rules[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
}

fn score(t: &Template, q: &Json, rules: &Json) -> usize {
    let mut catalog: Vec<_> = t
        .catalog_links
        .iter()
        .flatten()
        .map(|l| l.catalog_item_id.as_str())
        .filter(|id| !id.is_empty())
        .collect();
    if catalog.is_empty() {
        catalog.extend(ids(rules, "serviceIds").chain(ids(rules, "packageIds")))
    }
    [
        ("serviceId", "serviceIds"),
        ("packageId", "packageIds"),
        ("species", "species"),
        ("mode", "encounterModes"),
    ]
    .into_iter()
    .filter(|&(key, group)| {
        let Some(value) = field(q, key) else {
            return false;
        };
        let value = value.to_lowercase();
        ids(rules, group).any(|s| s == value)
            || (matches!(key, "serviceId" | "packageId")
                && catalog.iter().any(|s| s.trim().to_lowercase() == value))
    })
    .count()
}

fn reason(owner: Ownership, linked: bool, default: bool, matched: bool) -> String {
    let who = match owner {
        Personal => "user",
        Organisation => "organisation",
        Library => "YC library",
    };
    if linked {
        let suffix = if default {
            "default for kind"
        } else {
            "linked to service/species/mode"
        };
        format!("Matched {who} template {suffix}.")
    } else {
        let why = if matched { "linked" } else { "default" };
        format!("Matched {who} default template for kind ({why}).")
    }
}

fn best(
    r: &mut impl Reader,
    c: &Caller<'_>,
    q: &Json,
    rows: &[Template],
    linked: bool,
) -> ResultBody<Option<Json>> {
    // Stable list order breaks exact ties. Specificity precedes the default bit.
    let winner = rows
        .iter()
        .filter_map(|t| {
            let rules = applies(&t.rules);
            let n = score(t, q, &rules);
            let default = rules["defaultForKind"] == true;
            let eligible = if linked { n > 0 } else { default };
            eligible.then_some((Reverse((n, default)), t, rules))
        })
        .min_by_key(|item| item.0);
    let Some((Reverse((n, default)), t, mut rules)) = winner else {
        return Ok(None);
    };
    // A winner without rules necessarily matched via a nonempty catalog link.
    // Only the resolver exposes those raw IDs as fallback service metadata.
    if rules.is_null() {
        let links = t
            .catalog_links
            .iter()
            .flatten()
            .map(|link| &link.catalog_item_id)
            .filter(|id| !id.is_empty())
            .collect::<Vec<_>>();
        rules = json!({"serviceIds":links});
    }
    let number = t.published_version.unwrap_or(t.latest_version);
    let v = r
        .version(c, &t.id, number)?
        .ok_or_else(|| error(404, "Template version not found"))?;
    if v.template_id != t.id || v.version != number {
        return Err(Unavailable.into());
    }
    let schema = if v.schema_snapshot.is_null() {
        json!({"sections":[]})
    } else {
        v.schema_snapshot
    };
    Ok(Some(json!({
        "templateId": t.id,
        "templateVersion": number,
        "templateVersionId": v.id,
        "source": source(t.ownership),
        "ownerUserId": t.owner_user_id,
        "kind": q["kind"],
        "name": t.name,
        "schemaSnapshot": schema,
        "renderConfigSnapshot": v.render_config_snapshot,
        "validationSnapshot": v.validation_snapshot,
        "appliesTo": rules,
        "reason": reason(t.ownership, linked, default, n > 0)
    })))
}

fn resolve(r: &mut impl Reader, c: &Caller<'_>, mut q: Json) -> ResultBody<Json> {
    if q["organisationId"] != c.practice || field(&q, "ownerUserId").is_some_and(|u| u != c.user) {
        return Err(forbidden());
    }
    infer_mode(r, c, &mut q)?;
    let personal = list(r, c, &q, Personal, true)?;
    if let Some(v) = best(r, c, &q, &personal, true)? {
        return Ok(v);
    }
    let org = list(r, c, &q, Organisation, true)?;
    if let Some(v) = best(r, c, &q, &org, true)? {
        return Ok(v);
    }
    let defaults = list(r, c, &q, Personal, true)?;
    if let Some(v) = best(r, c, &q, &defaults, false)? {
        return Ok(v);
    }
    if let Some(v) = best(r, c, &q, &org, false)? {
        return Ok(v);
    }
    let library = list(r, c, &q, Library, true)?;
    best(r, c, &q, &library, false)?.ok_or_else(missing)
}

/// Read templates for the current practice.
pub fn get(r: &mut impl Reader, caller: Option<&Caller<'_>>, path: &str, query: &Json) -> Response {
    match dispatch(r, caller, path, query) {
        Ok(body) => (200, body),
        Err(response) => response,
    }
}

fn dispatch(
    r: &mut impl Reader,
    caller: Option<&Caller<'_>>,
    path: &str,
    q: &Json,
) -> ResultBody<Json> {
    let c = caller
        .filter(|c| !c.user.trim().is_empty() && !c.practice.trim().is_empty())
        .ok_or_else(|| error(401, "Unauthorized"))?;
    let route = path
        .strip_prefix("/v1/templates/pms/")
        .ok_or_else(missing)?;
    if !(c.forms || route == "templates/library" && c.tasks) {
        return Err(forbidden());
    }
    // List and detail views share the same practice.
    for (key, trusted) in [
        ("organisationId", c.practice),
        ("ownerUserId", c.user),
        ("userId", c.user),
    ] {
        if route == "resolve" && key != "userId" {
            continue;
        }
        if q.get(key)
            .is_some_and(|v| v.as_str().map(str::trim) != Some(trusted))
        {
            return Err(forbidden());
        }
    }
    if route == "resolve" {
        return resolve(r, c, validate(q, true)?);
    }
    let parts: Vec<_> = route.split('/').collect();
    let ownership = match parts.as_slice() {
        ["templates", "library"] => Library,
        ["templates", "organisation", org, tail @ ..] => {
            if *org != c.practice {
                return Err(forbidden());
            }
            match tail {
                [] => Organisation,
                ["users", "me"] => Personal,
                [id] => {
                    let id = id.trim();
                    if id.is_empty() {
                        return Err(error(400, "Invalid templateId"));
                    }
                    let t = r.by_id(c, id)?.ok_or_else(missing)?;
                    check(&t, c)?;
                    if t.id != id {
                        return Err(forbidden());
                    }
                    return Ok(decorate(t));
                }
                _ => return Err(missing()),
            }
        }
        _ => return Err(missing()),
    };
    let rows = list(r, c, &validate(q, false)?, ownership, false)?;
    Ok(Json::Array(rows.into_iter().map(decorate).collect()))
}

pub mod fhir;
