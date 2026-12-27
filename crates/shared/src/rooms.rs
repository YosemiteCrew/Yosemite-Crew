//! Location DTOs. Preserve optional fields and legacy scalar types until service validation.
use crate::ecma_whitespace;
use serde_json::{Value as V, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Room,
    Unit,
    Group,
}
use Kind::*;

const TYPES: [(&str, &str, &str); 13] = [
    ("EXAM_ROOM", "exam-room", "Exam Room"),
    ("TREATMENT", "treatment", "Treatment"),
    ("SURGERY", "surgery", "Surgery Room"),
    ("DENTAL", "dental", "Dental"),
    ("IMAGING", "imaging", "Imaging"),
    ("WAITING", "waiting", "Waiting Area"),
    ("GROOMING", "grooming", "Grooming"),
    ("ICU", "icu", "ICU"),
    ("INPATIENT", "inpatient", "Inpatient"),
    ("ISOLATION", "isolation", "Isolation"),
    ("BOARDING", "boarding", "Boarding"),
    ("RECEPTION", "reception", "Reception"),
    ("CONSULTATION", "consultation", "Consultation Room"),
];
const NS: &str = "http://example.org/fhir/NamingSystem/";
const EXT: &str = "https://yosemitecrew.com/fhir/StructureDefinition/";
const STRING: &str = "valueString";
const BOOL: &str = "valueBoolean";
const COUNT: &str = "valueInteger";

fn prefix(k: Kind) -> &'static str {
    match k {
        Room => "organisation-room",
        Unit => "room-unit",
        Group => "room-unit-group",
    }
}
fn url(k: Kind, s: &str) -> String {
    format!("{EXT}{}-{s}", prefix(k))
}
fn system(k: Kind) -> String {
    format!("{NS}{}-id", prefix(k))
}
fn first<'a>(xs: &'a [V], key: &str, value: &str) -> &'a V {
    xs.iter().find(|x| x[key] == value).unwrap_or(&V::Null)
}
fn put(v: &mut V, key: &str, x: &V) {
    if !x.is_null() {
        v[key] = x.clone()
    }
}
fn default(v: &V, fallback: V) -> V {
    if v.is_null() { fallback } else { v.clone() }
}
fn present(v: &V) -> bool {
    !v.is_null() && v != "" && v != false && v.as_f64() != Some(0.)
}
#[derive(Debug)]
pub struct Malformed;
type Result<T> = std::result::Result<T, Malformed>;
fn array(x: &V) -> Result<&[V]> {
    if x.is_null() {
        return Ok(&[]);
    }
    let a = x.as_array().ok_or(Malformed)?;
    if a.iter().any(V::is_null) {
        return Err(Malformed);
    }
    Ok(a)
}
fn trimmed(x: &V) -> Result<Option<&str>> {
    if x.is_null() {
        return Ok(None);
    }
    Ok(Some(
        x.as_str().ok_or(Malformed)?.trim_matches(ecma_whitespace),
    ))
}
fn reference(x: &V) -> Result<&str> {
    Ok(trimmed(&x["reference"])?
        .unwrap_or("")
        .rsplit('/')
        .next()
        .unwrap_or(""))
}
const MAPPINGS: [(&str, &str, &str); 2] = [
    ("assignedSpecialiteis", "specialities", "speciality"),
    ("assignedStaffs", "staffs", "staff"),
];
const ARRAYS: [(&str, &str, &str); 2] = [
    ("availabilityDays", "availability-days", "day"),
    ("capabilities", "capabilities", "capability"),
];
const TIMES: [(&str, &str); 2] = [
    ("availabilityStartTime", "availability-start-time"),
    ("availabilityEndTime", "availability-end-time"),
];

fn strings(
    out: &mut V,
    key: &str,
    items: &[V],
    selector: (&str, &str),
    keep_empty: bool,
) -> Result<()> {
    let mut values = vec![];
    for x in items {
        if x[selector.0] == selector.1
            && let Some(s) = trimmed(&x[STRING])?
            && (keep_empty || !s.is_empty())
        {
            values.push(s)
        }
    }
    if !values.is_empty() {
        out[key] = json!(values)
    }
    Ok(())
}

pub fn from_location(k: Kind, r: &V) -> Result<V> {
    let xs = array(&r["extension"])?;
    let ext = |name: &str| first(xs, "url", &url(k, name));
    let org = if k == Room && !present(&r["managingOrganization"]["reference"]) {
        ""
    } else {
        reference(&r["managingOrganization"])?
    };
    let mut v = json!({"id":default(&r["id"],json!("")),"organisationId":org});
    let name = default(&r["name"], json!(""));
    v[if k == Unit { "displayName" } else { "name" }] = name;
    if k != Group {
        v["code"] = default(&ext("code")[STRING], json!(""))
    }
    if k != Room {
        v["roomId"] = json!(reference(&r["partOf"])?);
        put(&mut v, "size", &ext("size")[STRING]);
        v["isActive"] = default(&ext("active")[BOOL], json!(true));
        strings(
            &mut v,
            "speciesConstraints",
            xs,
            ("url", &url(k, "species")),
            false,
        )?;
        if k == Unit {
            put(&mut v, "unitGroupId", &ext("group")[STRING]);
            put(&mut v, "isOccupied", &ext("occupied")[BOOL]);
        } else {
            v["unitCount"] = default(&ext("count")[COUNT], json!(0));
            strings(
                &mut v,
                "capabilities",
                xs,
                ("url", &url(k, "capability")),
                false,
            )?;
        }
        return Ok(v);
    }
    if r["id"].is_null() || org.is_empty() {
        let ids = array(&r["identifier"])?;
        if r["id"].is_null() {
            put(&mut v, "id", &first(ids, "system", &system(k))["value"])
        }
        if org.is_empty() {
            put(
                &mut v,
                "organisationId",
                &first(
                    ids,
                    "system",
                    &format!("{NS}organisation-room-organisation-id"),
                )["value"],
            )
        }
    }
    let code = &r["type"][0]["coding"][0]["code"];
    v["type"] = json!(
        TYPES
            .iter()
            .find(|t| code == t.1)
            .map_or("CONSULTATION", |t| t.0)
    );
    for (key, s) in TIMES.into_iter().chain([
        ("description", "description"),
        ("availabilityMode", "availability-mode"),
    ]) {
        put(&mut v, key, &ext(s)[STRING]);
    }
    put(&mut v, "availableNow", &ext("available-now")[BOOL]);
    for (key, s, child) in ARRAYS {
        strings(
            &mut v,
            key,
            array(&ext(s)["extension"])?,
            ("url", child),
            true,
        )?
    }
    for (key, s, _) in MAPPINGS {
        let mut values = vec![];
        for item in array(&ext(s)["extension"])? {
            let entries = array(&item["extension"])?;
            let get = |key: &str| trimmed(&first(entries, "url", key)[STRING]);
            if let (Some(id), Some(name)) = (get("id")?, get("name")?)
                && !id.is_empty()
                && !name.is_empty()
            {
                values.push(json!({"id":id,"name":name}))
            }
        }
        if !values.is_empty() {
            v[key] = json!(values)
        }
    }
    Ok(v)
}

fn coding(system: &str, code: &str, label: &str) -> V {
    json!({"coding":[{"system":system,"code":code,"display":label}],"text":label})
}
fn field(url: String, kind: &str, value: Option<&V>) -> V {
    let mut f = json!({"url":url});
    if let Some(x) = value {
        f[kind] = x.clone()
    }
    f
}
fn entries(v: &V) -> impl Iterator<Item = &V> {
    v.as_array().into_iter().flatten()
}
fn room_extensions(v: &V) -> Vec<V> {
    let mut xs = vec![];
    for (key, s, child) in MAPPINGS {
        if entries(&v[key]).next().is_some() {
            let nested:Vec<_>=entries(&v[key]).filter(|x|present(&x["id"])&&present(&x["name"])).map(|x|json!({"url":child,"extension":[{"url":"id","valueString":x["id"]},{"url":"name","valueString":x["name"]}]})).collect();
            xs.push(json!({"url":url(Room,s),"extension":nested}))
        }
    }
    if v["availableNow"].is_boolean() {
        xs.push(field(
            url(Room, "available-now"),
            BOOL,
            v.get("availableNow"),
        ))
    }
    for (key, s) in [
        ("availabilityMode", "availability-mode"),
        ("availabilityDays", "availability-days"),
        TIMES[0],
        TIMES[1],
        ("capabilities", "capabilities"),
        ("code", "code"),
        ("description", "description"),
    ] {
        if let Some((_, _, child)) = ARRAYS.iter().find(|t| t.0 == key) {
            if entries(&v[key]).next().is_some() {
                let nested: Vec<_> = entries(&v[key])
                    .filter(|x| present(x))
                    .map(|x| json!({"url":child,"valueString":x}))
                    .collect();
                xs.push(json!({"url":url(Room,s),"extension":nested}))
            }
        } else if present(&v[key]) {
            xs.push(field(url(Room, s), STRING, v.get(key)))
        }
    }
    xs
}
fn unit_extensions(k: Kind, v: &V) -> Vec<V> {
    let mut xs = vec![];
    if k == Unit {
        xs.push(field(url(k, "code"), STRING, v.get("code")));
        if present(&v["unitGroupId"]) {
            xs.push(field(url(k, "group"), STRING, v.get("unitGroupId")))
        }
    }
    if present(&v["size"]) {
        xs.push(field(url(k, "size"), STRING, v.get("size")))
    }
    if k == Group {
        xs.push(field(url(k, "count"), COUNT, v.get("unitCount")))
    }
    for (key, s) in [
        ("speciesConstraints", "species"),
        ("capabilities", "capability"),
    ] {
        if k == Group || s == "species" {
            xs.extend(entries(&v[key]).map(|x| field(url(k, s), STRING, Some(x))))
        }
    }
    xs.push(field(
        url(k, "active"),
        BOOL,
        Some(&default(&v["isActive"], json!(true))),
    ));
    if k == Unit && v["isOccupied"].is_boolean() {
        xs.push(field(url(k, "occupied"), BOOL, v.get("isOccupied")))
    }
    xs
}
fn text(v: Option<&V>) -> String {
    match v {
        Some(V::String(s)) => s.clone(),
        Some(x) => x.to_string(),
        None => "undefined".into(),
    }
}
pub fn to_location(k: Kind, v: &V) -> V {
    let mut r = json!({"resourceType":"Location"});
    for key in ["id", "name"] {
        let src = if k == Unit && key == "name" {
            "displayName"
        } else {
            key
        };
        if let Some(x) = v.get(src) {
            r[key] = x.clone()
        }
    }
    let org = text(v.get("organisationId"));
    let mut ids = vec![];
    if k != Room || present(&v["id"]) {
        let mut id = json!({"system":system(k)});
        if let Some(x) = v.get("id") {
            id["value"] = x.clone()
        }
        ids.push(id)
    }
    if k == Room {
        if present(&v["organisationId"]) {
            ids.push(json!({"system":format!("{NS}organisation-room-organisation-id"),"value":v["organisationId"]}))
        }
        let reference = if !present(&v["organisationId"]) {
            String::new()
        } else if org.starts_with("Organization/") {
            org
        } else {
            format!("Organization/{org}")
        };
        r["managingOrganization"] = json!({"reference":reference,"type":"Organization"});
        if let Some((_, code, label)) = TYPES.iter().find(|t| v["type"] == t.0) {
            r["type"] = json!([coding(
                "http://example.org/fhir/CodeSystem/organisation-room-type",
                code,
                label
            )])
        }
        r["physicalType"] = coding(
            "http://terminology.hl7.org/CodeSystem/location-physical-type",
            "ro",
            "Room",
        );
        let xs = room_extensions(v);
        if !xs.is_empty() {
            r["extension"] = json!(xs)
        }
    } else {
        r["managingOrganization"] = json!({"reference":format!("Organization/{org}")});
        r["partOf"] = json!({"reference":format!("Location/{}",text(v.get("roomId")))});
        let (code, label) = if k == Group {
            ("unit-group", "Unit Group")
        } else {
            ("unit", "Unit")
        };
        r["physicalType"] = coding("http://example.org/fhir/CodeSystem/room-unit", code, label);
        r["extension"] = json!(unit_extensions(k, v));
    }
    if !ids.is_empty() {
        r["identifier"] = json!(ids)
    }
    r
}
