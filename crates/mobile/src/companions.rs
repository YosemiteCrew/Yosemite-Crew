//! Account-scoped companion reads and selection.
use serde_json::{Value as V, json};
use std::sync::Arc;
use yc_shared::companion::{Date, from_companion_request_dto_with_local};

const FAILED: &str = "Failed to fetch companions";
const INVALID: &str = "Invalid payload. Expected FHIR Patient resource.";

/// A parent and a unique sign-in generation, never a credential.
#[derive(Clone, PartialEq, Eq)]
pub struct Owner {
    pub parent: String,
    pub generation: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Online,
    Offline,
    Missing,
    Expired,
    Revoked,
    Replaced,
}

/// Revalidate owner and generation atomically at each effect, including cache
/// commits. GET must use a fixed authenticated origin without redirects and
/// enforce resource ownership. Return only safe display messages on failure.
/// Cache storage must be partitioned by account. Clock and image hooks are pure.
pub trait Host {
    fn access(&self, owner: &Owner) -> Access;
    fn get(&self, owner: &Owner, path: &str) -> Result<V, &'static str>;
    fn read(&self, owner: &Owner, key: &str) -> Result<Option<String>, &'static str>;
    fn write(&self, owner: &Owner, key: &str, json: &str) -> Result<(), &'static str>;
    fn now(&self) -> Date;
    fn resolve_local(&self, wall: &str) -> Option<Date>;
    fn image(&self, normalized: &str) -> String;
}

fn access(host: &impl Host, o: &Owner) -> Result<Access, &'static str> {
    match host.access(o) {
        a @ (Access::Online | Access::Offline) if !matches!(o.parent.as_str(), "" | "." | "..") => {
            Ok(a)
        }
        Access::Expired => Err("Your session expired. Please sign in again."),
        _ => Err("Missing access token. Please sign in again."),
    }
}

fn encode(parent: &str) -> String {
    let mut out = String::new();
    for b in parent.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char)
        } else {
            use std::fmt::Write;
            write!(out, "%{b:02X}").unwrap();
        }
    }
    out
}

fn image(value: &str) -> String {
    let lower = value
        .trim_start_matches(yc_shared::ecma_whitespace)
        .to_ascii_lowercase();
    if !lower.starts_with("https://") && !lower.starts_with("http://") {
        let path = value.split(['?', '#']).next().unwrap().replace('\\', "/");
        // The upload key must reach the end without crossing a line break.
        let path = path
            .rsplit(['\n', '\r', '\u{2028}', '\u{2029}'])
            .next()
            .unwrap();
        let lower = path.to_ascii_lowercase();
        if matches!(
            lower.rsplit_once('.').map(|x| x.1),
            Some("jpg" | "jpeg" | "png" | "webp" | "heic" | "heif")
        ) && let Some(i) = ["temp/uploads/", "companion/"]
            .iter()
            .filter_map(|s| lower.find(s))
            .min()
        {
            return format!("https://d2kyjiikho62xx.cloudfront.net/{}", &path[i..]);
        }
    }
    value.into()
}

fn present(v: &V) -> Option<&V> {
    (!v.is_null()).then_some(v)
}

fn map(host: &impl Host, o: &Owner, mut data: V, old: &V) -> Result<V, &'static str> {
    const PREFIX: &str = "https://yosemitecrew.com/fhir/StructureDefinition/";
    let mut insurance = V::Null;
    if let Some(ext) = data.get_mut("extension").and_then(V::as_array_mut) {
        for e in ext.iter_mut() {
            if let Some(key) = e["url"]
                .as_str()
                .and_then(|s| s.strip_prefix("http://example.org/fhir/StructureDefinition/"))
            {
                e["url"] = json!(format!("{PREFIX}{key}"));
            }
        }
        if let Some(e) = ext.iter().find(|e| {
            e["url"] == "https://yosemitecrew.com/fhir/StructureDefinition/companion-insurance"
        }) {
            insurance = e["extension"].clone();
        }
    }
    let dto = serde_json::from_value(data).map_err(|_| INVALID)?;
    let c = from_companion_request_dto_with_local(Some(&dto), &|s| host.resolve_local(s))?;
    let updated = c.updated_at.clone().unwrap_or_else(|| host.now());
    let a = serde_json::to_value(c).map_err(|_| INVALID)?;
    let field = |key: &str, fallback: &str| present(&a[key]).unwrap_or(&old[fallback]);
    let insurance_field = |key: &str, fallback: &str| {
        insurance
            .as_array()
            .and_then(|v| v.iter().find(|e| e["url"] == key))
            .and_then(|e| present(&e["valueString"]))
            .unwrap_or(&old[fallback])
    };
    let (category, label) = match a["type"].as_str() {
        Some("horse") => ("horse", "Horse"),
        Some("cat") => ("cat", "Cat"),
        _ => ("dog", "Dog"),
    };
    let mut breed = json!({
        "speciesId": 0, "speciesName": label, "breedId": -1, "breedName": a["breed"]
    });
    let gender = match a["gender"].as_str() {
        Some("female") => "female",
        Some("male") => "male",
        _ => old["gender"].as_str().unwrap_or("male"),
    };
    let photo = field("photoUrl", "profileImage")
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|s| host.image(&image(s)));
    let mut row = json!({
        "userId": o.parent,
        "category": category,
        "name": a["name"],
        "dateOfBirth": a["dateOfBirth"],
        "updatedAt": updated,
        "createdAt": present(&old["createdAt"]).cloned().unwrap_or(json!(updated)),
        "gender": gender,
        "neuteredStatus": if a["isneutered"] == true { "neutered" } else { "not-neutered" },
        "insuredStatus": if a["isInsured"] == true { "insured" } else { "not-insured" },
        "insuranceCompany": insurance_field("companyName", "insuranceCompany"),
        "insurancePolicyNumber": insurance_field("policyNumber", "insurancePolicyNumber"),
        "origin": a["source"].as_str().unwrap_or("unknown").replace('_', "-"),
        "color": field("colour", "color"),
        "allergies": field("allergy", "allergies"),
        "profileImage": photo
    });
    row["id"] = present(field("id", "id")).unwrap_or(&a["name"]).clone();
    for key in [
        "speciesCode",
        "breedCode",
        "currentWeight",
        "ageWhenNeutered",
        "bloodGroup",
        "microchipNumber",
        "passportNumber",
        "countryOfOrigin",
    ] {
        row[key] = field(key, key).clone();
    }
    for key in ["speciesCode", "breedCode"] {
        if !row[key].is_null() {
            breed[key] = row[key].clone();
        }
    }
    row["breed"] = breed;
    Ok(row)
}

fn remote(host: &impl Host, o: &Owner, path: &str) -> Result<V, &'static str> {
    if access(host, o)? != Access::Online {
        return Err(FAILED);
    }
    let result = host.get(o, path);
    access(host, o)?;
    result
}

/// The detail endpoint returns the Patient directly. Only use a fallback
/// from the same account and companion.
pub fn get_by_id(
    host: &impl Host,
    o: &Owner,
    id: &str,
    fallback: Option<&V>,
) -> Result<V, &'static str> {
    if id.is_empty()
        || id.split('/').any(|s| {
            matches!(
                s.to_ascii_lowercase().replace("%2e", ".").as_str(),
                "." | ".."
            )
        })
        || id.contains(['?', '#', '\\'])
    {
        return Err(INVALID);
    }
    let old = fallback
        .filter(|v| v["userId"] == o.parent && v["id"] == id)
        .unwrap_or(&V::Null);
    let body = remote(host, o, &format!("/fhir/v1/companion/{id}"))?;
    let row = map(host, o, body, old)?;
    access(host, o)?;
    Ok(row)
}

pub fn list_by_parent(host: &impl Host, o: &Owner) -> Result<Vec<V>, &'static str> {
    let v = remote(
        host,
        o,
        &format!("/fhir/v1/parent/{}/companions", encode(&o.parent)),
    )?;
    let rows = [
        &v,
        &v["companions"],
        &v["data"],
        &v["data"]["companions"],
        &v["results"],
    ]
    .into_iter()
    .find_map(V::as_array);
    let result = rows
        .into_iter()
        .flatten()
        .map(|v| map(host, o, v.clone(), &V::Null))
        .collect();
    access(host, o)?;
    result
}

fn cached(raw: &str, o: &Owner) -> Option<Vec<V>> {
    let mut rows: Vec<V> = serde_json::from_str(raw).ok()?;
    for v in &mut rows {
        if !v.is_object() || present(&v["userId"]).is_some_and(|id| id != &o.parent) {
            return None;
        }
        let id = [
            &v["id"],
            &v["_id"],
            &v["companionId"],
            &v["userId"],
            &v["identifier"][0]["value"],
            &v["name"],
        ]
        .into_iter()
        .find(|v| !v.is_null())
        .cloned()
        .unwrap_or(json!(""));
        v["id"] = id;
    }
    (!rows.is_empty()).then_some(rows)
}

fn fetch(host: &impl Host, o: &Owner) -> Result<Vec<V>, &'static str> {
    let key = format!("companions_{}", o.parent);
    let result = list_by_parent(host, o).and_then(|rows| {
        access(host, o)?;
        host.write(o, &key, &V::Array(rows.clone()).to_string())?;
        Ok(rows)
    });
    match result {
        Ok(rows) => Ok(rows),
        Err(error) => {
            access(host, o)?;
            host.read(o, &key)
                .ok()
                .flatten()
                .and_then(|raw| cached(&raw, o))
                .ok_or(error)
        }
    }
}

#[derive(Default)]
pub struct State {
    pub companions: Vec<V>,
    pub selected_companion_id: Option<String>,
    pub loading: bool,
    pub error: Option<&'static str>,
    pub has_loaded: bool,
    pub load_error: Option<&'static str>,
}

pub struct Request(Arc<()>);
/// Serialize effects on one owner-bound collection. A later refresh or reset
/// invalidates any queued request before it can touch transport or storage.
pub struct Companions {
    owner: Owner,
    state: State,
    current: Option<Arc<()>>,
}
impl Companions {
    pub fn new(owner: Owner) -> Self {
        Self {
            owner,
            state: State::default(),
            current: None,
        }
    }
    pub fn reset(&mut self) {
        self.state = State::default();
        self.current = None;
    }
    fn validate(&mut self, host: &impl Host) -> Result<(), &'static str> {
        access(host, &self.owner)
            .map(|_| ())
            .inspect_err(|_| self.reset())
    }
    pub fn state(&mut self, host: &impl Host) -> Result<&State, &'static str> {
        self.validate(host)?;
        Ok(&self.state)
    }
    pub fn select(&mut self, host: &impl Host, id: Option<String>) -> Result<(), &'static str> {
        self.validate(host)?;
        self.state.selected_companion_id = id;
        Ok(())
    }
    pub fn clear_error(&mut self) {
        self.state.error = None
    }
    pub fn begin(&mut self, host: &impl Host) -> Result<Request, &'static str> {
        self.validate(host)?;
        self.state.loading = true;
        self.state.error = None;
        self.state.load_error = None;
        let id = Arc::new(());
        self.current = Some(id.clone());
        Ok(Request(id))
    }
    pub fn fetch_companions(
        &mut self,
        host: &impl Host,
        request: Request,
    ) -> Result<(), &'static str> {
        if !self
            .current
            .as_ref()
            .is_some_and(|id| Arc::ptr_eq(id, &request.0))
        {
            return Err("Stale request");
        }
        self.current = None;
        let result = fetch(host, &self.owner);
        self.validate(host)?;
        self.state.loading = false;
        match result {
            Ok(rows) => {
                self.state.companions = rows;
                self.state.has_loaded = true;
                Ok(())
            }
            Err(e) => {
                self.state.error = Some(e);
                self.state.load_error = Some(e);
                Err(e)
            }
        }
    }
}
