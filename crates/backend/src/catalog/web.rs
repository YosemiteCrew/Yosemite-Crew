//! Catalog products and package details.
mod packages;
use super::persistence::{Error, Store};
use postgres::Transaction;
use serde_json::{Value, json};
use std::cell::RefCell;
use yc_shared::{
    catalog::fhir::{CatalogProduct, catalog_input, healthcare_service},
    ecma_whitespace,
};

pub struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a Value,
    pub body: &'a Value,
    pub organisation: Option<&'a str>,
    pub if_match: Option<&'a str>,
}

#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub body: Value,
    pub retryable: bool,
}

fn reply(status: u16, body: Value) -> Reply {
    Reply {
        status,
        body,
        retryable: false,
    }
}
fn message(status: u16, text: &str) -> Reply {
    reply(status, json!({"message":text}))
}
fn failure(e: Error, fallback: &str) -> Reply {
    if e.status >= 500 {
        return Reply {
            retryable: e.retryable(),
            ..message(500, fallback)
        };
    }
    if let Some(code) = e.code {
        let mut error = json!({"code":code,"message":e.message});
        if let Some(details) = e.details {
            error["details"] = *details
        }
        return reply(e.status, json!({"error":error}));
    }
    message(e.status, &e.message)
}

const FHIR: &str = "/fhir/v1/healthcare-service";
const JSON: &str = "/v1/catalog/products";
const MISMATCH: &str = "Organisation does not match the authorized organisation.";

#[derive(Clone, Copy)]
enum Action<'a> {
    Create,
    Update(&'a str),
    Read(&'a str),
    PackageRead(Option<&'a str>, &'a str),
    PackageCreate(&'a str, &'a str),
    PackageUpdate(&'a str, &'a str),
}
fn route<'a>(r: &Request<'a>) -> Option<Action<'a>> {
    let path = r.path.strip_suffix('/').unwrap_or(r.path);
    if let Some(rest) = path.strip_prefix("/v1/catalog/") {
        let parts: Vec<_> = rest.split('/').collect();
        if parts.contains(&"") {
            return None;
        }
        match (r.method, parts.as_slice()) {
            ("GET", ["packages", id]) => return Some(Action::PackageRead(None, id)),
            ("GET", ["organisations", org, "packages", id]) => {
                return Some(Action::PackageRead(Some(org), id));
            }
            ("PATCH", ["organisations", org, "packages", id]) => {
                return Some(Action::PackageUpdate(org, id));
            }
            ("POST", ["organisations", org, "specialities", speciality, "packages"]) => {
                return Some(Action::PackageCreate(org, speciality));
            }
            _ => {}
        }
    }
    let suffix = path
        .strip_prefix(FHIR)
        .or_else(|| path.strip_prefix(JSON))?;
    if r.method == "POST" && suffix.is_empty() {
        return Some(Action::Create);
    }
    let id = suffix.strip_prefix('/')?;
    if id.is_empty() || id.contains('/') || id.starts_with('$') {
        return None;
    }
    match r.method {
        "PATCH" => Some(Action::Update(id)),
        "GET" => Some(Action::Read(id)),
        _ => None,
    }
}

fn trimmed(value: &str) -> Option<&str> {
    let s = value.trim_matches(ecma_whitespace);
    (!s.is_empty()).then_some(s)
}
fn bare(value: &str) -> Option<&str> {
    let s = trimmed(value)?;
    trimmed(s.strip_prefix("Organization/").unwrap_or(s))
}
fn body_scope(body: &Value) -> Option<&str> {
    if let Some(rows) = body.as_array() {
        let mut ids = rows
            .iter()
            .filter_map(|v| v["organisationId"].as_str().and_then(trimmed));
        let first = ids.next()?;
        return ids.all(|id| id == first).then_some(first);
    }
    body["organisationId"].as_str().and_then(trimmed)
}
fn scope<'a>(r: &Request<'a>, action: Action<'a>) -> Result<&'a str, Reply> {
    let q = r.query;
    let param = if r.method == "GET" && r.path.starts_with(FHIR) {
        q["organization"]
            .as_str()
            .or_else(|| q["provided-by"].as_str())
            .and_then(trimmed)
    } else {
        None
    };
    let selected = match action {
        Action::PackageCreate(o, _)
        | Action::PackageUpdate(o, _)
        | Action::PackageRead(Some(o), _) => Some(o),
        _ => param,
    }
    .or_else(|| r.organisation.and_then(trimmed))
    .or_else(|| q["organisationId"].as_str().and_then(trimmed))
    .or_else(|| q["organizationId"].as_str().and_then(trimmed))
    .or_else(|| body_scope(r.body))
    .ok_or_else(|| message(400, "Missing userId or organisationId"))?;
    bare(selected)
        .filter(|id| !id.contains(['/', '$']) && !id.chars().any(char::is_control))
        .ok_or_else(|| message(400, "Organisation identifier is required."))
}

fn invalid(body: &Value) -> Reply {
    let errors = if body.is_object() {
        json!({"formErrors":[],"fieldErrors":{"resourceType":["Invalid input: expected \"HealthcareService\""]}})
    } else {
        let received = match body {
            Value::Array(_) => "array",
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Number(_) => "number",
            _ => "string",
        };
        json!({"formErrors":[format!("Invalid input: expected object, received {received}")],"fieldErrors":{}})
    };
    reply(
        400,
        json!({"message":"Invalid payload. Expected FHIR HealthcareService resource.","errors":errors}),
    )
}

fn version(header: &str) -> Result<u64, Reply> {
    let tag = header.trim();
    let digits = tag.strip_prefix("W/").unwrap_or(tag);
    let digits = digits
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(tag);
    digits
        .parse::<u64>()
        .ok()
        .filter(|v| digits.bytes().all(|b| b.is_ascii_digit()) && *v <= 9_007_199_254_740_991)
        .ok_or_else(|| message(400, "Invalid If-Match header."))
}

fn payload(r: &Request<'_>, action: Action<'_>, org: &str) -> Result<Value, Reply> {
    if matches!(action, Action::Read(_) | Action::PackageRead(..)) {
        if r.query["organisationId"]
            .as_str()
            .and_then(bare)
            .is_some_and(|id| id != org)
        {
            return Err(message(403, MISMATCH));
        }
        return Ok(Value::Null);
    }
    if let Action::PackageCreate(_, speciality) = action {
        return packages::input(r.body, org, Some(speciality));
    }
    if matches!(action, Action::PackageUpdate(..)) {
        let mut data = packages::input(r.body, org, None)?;
        if let Some(tag) = r.if_match.filter(|v| !v.is_empty()) {
            data["expectedVersion"] = json!(version(tag)?);
        }
        return Ok(data);
    }
    let body = r.body;
    if body["resourceType"] != "HealthcareService" {
        return Err(invalid(body));
    }
    if !body["extension"].is_null()
        && !body["extension"]
            .as_array()
            .is_some_and(|a| a.iter().all(Value::is_object))
    {
        return Err(message(400, "Invalid extension."));
    }
    let mut input = catalog_input(body).map_err(|e| message(400, e))?;
    let reference = &body["providedBy"]["reference"];
    if !reference.is_null() && !reference.is_string() {
        return Err(message(400, "Invalid organisationId."));
    }
    let supplied = input["organisationId"].as_str().and_then(trimmed);
    if supplied.is_some_and(|id| id != org)
        || body["organisationId"]
            .as_str()
            .and_then(bare)
            .is_some_and(|id| id != org)
    {
        return Err(message(403, MISMATCH));
    }
    if supplied.is_none() && matches!(action, Action::Create) {
        return Err(message(400, "organisationId is required."));
    }
    input["organisationId"] = json!(org);
    if matches!(action, Action::Update(_))
        && let Some(tag) = r.if_match.filter(|v| !v.is_empty())
    {
        input["expectedVersion"] = json!(version(tag)?);
    }
    Ok(input)
}

pub fn handle(
    request: Request<'_>,
    tx: &RefCell<Transaction<'_>>,
    authorize: impl FnOnce(&str, &str) -> Result<(), (u16, &'static str)>,
) -> Reply {
    let Some(action) = route(&request) else {
        return message(404, "Not found.");
    };
    let org = match scope(&request, action) {
        Ok(id) => id,
        Err(e) => return e,
    };
    let permission = if matches!(action, Action::Read(_) | Action::PackageRead(..)) {
        "specialities:view:any"
    } else {
        "specialities:edit:any"
    };
    if let Err((status, text)) = authorize(org, permission) {
        return message(status, text);
    }
    let input = match payload(&request, action, org) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let fallback = match action {
        Action::PackageCreate(..) => "Unable to create package.",
        Action::PackageRead(..) => "Unable to fetch catalog package.",
        Action::PackageUpdate(..) => "Unable to update package.",
        Action::Create => "Unable to create catalog product.",
        Action::Read(_) => "Unable to fetch catalog product.",
        Action::Update(_) => "Unable to update catalog product.",
    };
    let result = Store::new(&mut tx.borrow_mut(), org).and_then(|mut store| match action {
        Action::PackageRead(_, id) => store.get_package_by_id(id),
        Action::Create | Action::PackageCreate(..) => store.create_product(&input),
        Action::Read(id) => store.get_product_by_id(id),
        Action::Update(id) | Action::PackageUpdate(_, id) => store.update_product(id, &input),
    });
    let value = match result {
        Ok(v) => v,
        Err(e) => return failure(e, fallback),
    };
    match action {
        Action::PackageRead(..) => return reply(200, packages::detail(value)),
        Action::PackageCreate(..) => return reply(201, value),
        Action::PackageUpdate(..) => return reply(200, value),
        _ => {}
    }
    match serde_json::from_value::<CatalogProduct>(value) {
        Ok(product) => reply(
            if matches!(action, Action::Create) {
                201
            } else {
                200
            },
            healthcare_service(&product),
        ),
        Err(_) => message(500, fallback),
    }
}
