//! Speciality Organization wire format. Keep the order of repeating extensions.
use crate::{companion::Date, ecma_whitespace};
use serde_json::{Value as V, json};

const SYSTEM: &str = "http://example.org/fhir/NamingSystem/speciality-";
const URL: &str = "https://yosemitecrew.com/fhir/StructureDefinition/speciality-";
const IDS: [(&str, &str); 3] = [
    ("_id", "id"),
    ("organisationId", "organisation-id"),
    ("departmentMasterId", "department-master-id"),
];
const HEAD: [(&str, &str, &str); 3] = [
    ("headUserId", "userId", "valueString"),
    ("headName", "name", "valueString"),
    ("headProfilePicUrl", "profilePicture", "valueUrl"),
];
const COUNTS: [(&str, &str); 4] = [
    ("activeServiceCount", "active-service-count"),
    ("activePackageCount", "active-package-count"),
    ("archivedServiceCount", "archived-service-count"),
    ("archivedPackageCount", "archived-package-count"),
];
const TIMES: [(&str, &str); 2] = [("createdAt", "created-at"), ("updatedAt", "updated-at")];

#[derive(Debug)]
pub struct Malformed;
fn items(v: &V) -> Result<&[V], Malformed> {
    match v {
        V::Null => Ok(&[]),
        V::Array(a) => Ok(a),
        _ => Err(Malformed),
    }
}
fn instant(v: &V) -> Option<Date> {
    v.as_str()?.parse().ok()
}
fn first<'a>(a: &'a [V], key: &str, value: &str) -> &'a V {
    a.iter().find(|x| x[key] == value).unwrap_or(&V::Null)
}
/// Preserve unvalidated scalar values for the service's field-specific errors.
pub fn from_request(v: &V) -> Result<V, Malformed> {
    let ids = items(&v["identifier"])?;
    let ext = items(&v["extension"])?;
    if ids.iter().chain(ext).any(V::is_null) {
        return Err(Malformed);
    }
    let find = |suffix: &str| first(ext, "url", &format!("{URL}{suffix}"));
    let mut dto = json!({});
    for (k, s) in IDS {
        dto[k] = first(ids, "system", &format!("{SYSTEM}{s}"))["value"].clone();
    }
    if !v["id"].is_null() {
        dto["_id"] = v["id"].clone()
    }
    if !dto["_id"].is_null() {
        dto["id"] = dto["_id"].clone()
    }
    let reference = &v["partOf"]["reference"];
    if !reference.is_null() {
        let id = reference
            .as_str()
            .ok_or(Malformed)?
            .trim_matches(ecma_whitespace)
            .rsplit('/')
            .next()
            .unwrap();
        if !id.is_empty() {
            dto["organisationId"] = json!(id)
        }
    }
    if dto["organisationId"].is_null() {
        dto["organisationId"] = json!("")
    }
    dto["name"] = if v["name"].is_null() {
        json!("")
    } else {
        v["name"].clone()
    };
    dto["isActive"] = if v["active"].is_null() {
        json!(true)
    } else {
        v["active"].clone()
    };
    let head = items(&find("head")["extension"])?;
    for (key, url, field) in HEAD {
        dto[key] = first(head, "url", url)[field].clone()
    }
    for (key, url, child) in [
        ("services", "services", "service"),
        ("teamMemberIds", "team", "member"),
    ] {
        let mut values = vec![];
        for x in items(&find(url)["extension"])? {
            if x.is_null() {
                return Err(Malformed);
            }
            if x["url"] == child && !x["valueString"].is_null() {
                let s = x["valueString"]
                    .as_str()
                    .ok_or(Malformed)?
                    .trim_matches(ecma_whitespace);
                if !s.is_empty() {
                    values.push(s)
                }
            }
        }
        if !values.is_empty() {
            dto[key] = json!(values)
        }
    }
    for (k, url) in COUNTS {
        dto[k] = find(url)["valueInteger"].clone()
    }
    for (key, url) in TIMES {
        let e = find(url);
        dto[key] = json!(instant(if e["valueInstant"].is_null() {
            &e["valueDateTime"]
        } else {
            &e["valueInstant"]
        }));
    }
    if dto["updatedAt"].is_null() {
        dto["updatedAt"] = json!(instant(&v["meta"]["lastUpdated"]))
    }
    dto.as_object_mut().unwrap().retain(|_, x| !x.is_null());
    Ok(dto)
}

fn strings(out: &mut Vec<V>, values: &V, suffix: &str, child: &str) {
    if let Some(a) = values.as_array().filter(|a| !a.is_empty()) {
        let children: Vec<_> = a
            .iter()
            .filter_map(V::as_str)
            .filter(|s| !s.is_empty())
            .map(|s| json!({"url":child,"valueString":s}))
            .collect();
        out.push(json!({"url":format!("{URL}{suffix}"),"extension":children}))
    }
}
pub fn to_response(v: &V) -> V {
    let org = v["organisationId"].as_str().unwrap_or_default();
    let reference = if org.is_empty() || org.starts_with("Organization/") {
        org.to_owned()
    } else {
        format!("Organization/{org}")
    };
    let mut out = json!({"resourceType":"Organization","active":v["isActive"].as_bool().unwrap_or(true),"name":v["name"],"partOf":{"reference":reference,"type":"Organization"}});
    if let Some(id) = v.get("_id") {
        out["id"] = id.clone()
    }
    let mut ids = vec![];
    for (k, s) in IDS {
        if let Some(id) = v[k].as_str().filter(|s| !s.is_empty()) {
            ids.push(json!({"system":format!("{SYSTEM}{s}"),"value":id}))
        }
    }
    if !ids.is_empty() {
        out["identifier"] = V::Array(ids)
    }
    let mut ext = vec![];
    let mut head = vec![];
    for (k, url, field) in HEAD {
        if let Some(value) = v[k].as_str().filter(|s| !s.is_empty()) {
            head.push(json!({"url":url,(field):value}))
        }
    }
    if !head.is_empty() {
        ext.push(json!({"url":format!("{URL}head"),"extension":head}))
    }
    strings(&mut ext, &v["services"], "services", "service");
    for (k, url) in COUNTS {
        if !v[k].is_null() {
            ext.push(json!({"url":format!("{URL}{url}"),"valueInteger":v[k]}))
        }
    }
    strings(&mut ext, &v["teamMemberIds"], "team", "member");
    for (k, url) in TIMES {
        if let Some(t) = instant(&v[k]) {
            ext.push(json!({"url":format!("{URL}{url}"),"valueInstant":t}));
            out["meta"] = json!({"lastUpdated":t});
        }
    }
    if !ext.is_empty() {
        out["extension"] = V::Array(ext)
    }
    out
}
pub fn bundle(rows: &[V], base: &str, mode: Option<&str>) -> V {
    let prefix = if base.is_empty() {
        "Organization"
    } else {
        base.strip_suffix('/').unwrap_or(base)
    };
    let entries:Vec<_>=rows.iter().map(|row|{
 let id=row["_id"].as_str().unwrap_or_default();
 json!({"fullUrl":format!("{prefix}/{id}"),"search":{"mode":mode.unwrap_or("match")},"resource":to_response(row)})
 }).collect();
    json!({"resourceType":"Bundle","type":"searchset","total":rows.len(),"entry":entries})
}
