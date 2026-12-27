//! Inbound FHIR forms and responses. Dates are serialized as UTC instants.
use crate::companion::Date;
use serde_json::{Value as V, json};
use std::collections::HashMap;

pub trait Clock {
    fn now(&self) -> Date;
    fn resolve_local(&self, wall: &str) -> Option<Date>;
}

const PREFIX: &str = "https://yosemitecrew.com/fhir/StructureDefinition/form-";
fn array(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn text(v: &V) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty())
}
fn put(v: &mut V, k: &str, x: Option<&V>) {
    if let Some(x) = x {
        v[k] = x.clone()
    }
}
fn matches(e: &V, key: &str) -> bool {
    e["url"].as_str().and_then(|s| s.strip_prefix(PREFIX)) == Some(key)
}
fn ext<'a>(v: &'a V, key: &str) -> &'a V {
    array(&v["extension"])
        .iter()
        .find(|e| matches(e, key))
        .unwrap_or(&V::Null)
}
fn string<'a>(v: &'a V, key: &str) -> Option<&'a V> {
    ext(v, key).get("valueString")
}
fn date(c: &impl Clock, v: &V) -> Option<Date> {
    Date::parse_with_local(v.as_str()?, &|s| c.resolve_local(s))
}
fn instant(c: &impl Clock, v: &V) -> Date {
    date(c, v).unwrap_or_else(|| c.now())
}

fn option(v: &V) -> Option<V> {
    let code = &v["valueCoding"];
    if !code.is_null() {
        let id = code["code"].as_str();
        let label = code["display"].as_str();
        return Some(
            json!({"label":label.or(id).unwrap_or_default(),"value":id.or(label).unwrap_or_default()}),
        );
    }
    text(&v["valueString"]).map(|s| json!({"label":s,"value":s}))
}

fn field(v: &V) -> V {
    let kind =
        text(&ext(v, "field-type")["valueString"]).unwrap_or_else(|| match v["type"].as_str() {
            Some("text") => "textarea",
            Some("decimal" | "integer") => "number",
            Some("choice") if v["repeats"] == true => "checkbox",
            Some("choice") => "dropdown",
            Some("boolean") => "boolean",
            Some("date") => "date",
            Some("attachment") => "signature",
            Some("group") => "group",
            _ => "input",
        });
    let mut out = json!({"type":kind});
    put(&mut out, "id", v.get("linkId"));
    put(
        &mut out,
        "label",
        v.get("text")
            .filter(|x| text(x).is_some())
            .or(v.get("linkId")),
    );
    put(&mut out, "required", v.get("required"));
    put(&mut out, "placeholder", string(v, "field-placeholder"));
    put(&mut out, "order", ext(v, "field-order").get("valueInteger"));
    put(&mut out, "group", string(v, "field-group"));
    if let Some(meta) = string(v, "field-meta")
        .and_then(V::as_str)
        .and_then(|s| serde_json::from_str::<V>(s).ok())
        .filter(|x| x.is_array() || x.is_object() || x.is_null())
    {
        out["meta"] = meta;
    }
    if kind == "group" {
        out["fields"] = schema(v)
    }
    if matches!(kind, "dropdown" | "radio" | "checkbox") {
        out["options"] = V::Array(
            array(&v["answerOption"])
                .iter()
                .filter_map(option)
                .collect(),
        );
        put(&mut out, "multiple", v.get("repeats"));
    }
    out
}
fn schema(v: &V) -> V {
    V::Array(array(&v["item"]).iter().map(field).collect())
}

fn validate_items(v: &V) -> Result<(), &'static str> {
    if !v["item"].is_null() {
        for child in v["item"].as_array().ok_or("Expected an item array.")? {
            if !child.is_object() {
                return Err("Expected a questionnaire item.");
            }
            validate_items(child)?;
        }
    }
    Ok(())
}

/// Preserve item order, including repeated services and nested groups.
pub fn from_questionnaire(q: &V, c: &impl Clock) -> Result<V, &'static str> {
    if q["resourceType"] != "Questionnaire" {
        return Err("Invalid payload. Expected FHIR Questionnaire resource.");
    }
    validate_items(q)?;
    let org = array(&q["identifier"])
        .iter()
        .find(|v| v["system"] == "https://yosemitecrew.com/fhir/NamingSystem/form-organisation")
        .and_then(|v| text(&v["value"]));
    let updated = &ext(q, "updated-at")["valueDateTime"];
    let status = match q["status"].as_str() {
        Some("active") => "published",
        Some("retired") => "archived",
        _ => "draft",
    };
    let mut out = json!({
        "_id": q["id"].as_str().unwrap_or_default(),
        "orgId": org.unwrap_or_default(),
        "name": text(&q["title"]).or(text(&q["name"])).unwrap_or_default(),
        "category": string(q, "category").and_then(text).or(text(&q["code"][0]["code"])).unwrap_or_default(),
        "visibilityType": string(q, "visibility").and_then(text).unwrap_or("Internal"),
        "status": status,
        "schema": schema(q),
        "createdBy": string(q, "created-by").and_then(text).unwrap_or_default(),
        "updatedBy": string(q, "updated-by").and_then(text).unwrap_or_default(),
        "createdAt": instant(c, &ext(q, "created-at")["valueDateTime"]),
        "updatedAt": instant(c, if text(updated).is_some(){updated} else {&q["meta"]["lastUpdated"]})
    });
    put(&mut out, "description", q.get("description"));
    put(&mut out, "businessType", string(q, "business-type"));
    put(&mut out, "requiredSigner", string(q, "required-signer"));
    for (key, name) in [
        ("service", "serviceId"),
        ("species-filter", "speciesFilter"),
    ] {
        let values: Vec<_> = array(&q["extension"])
            .iter()
            .filter(|v| matches(v, key))
            .filter_map(|v| text(&v["valueString"]))
            .collect();
        if !values.is_empty() {
            out[name] = if key == "service" && values.len() == 1 {
                json!(values[0])
            } else {
                json!(values)
            }
        }
    }
    Ok(out)
}

fn answer(v: &V, c: &impl Clock) -> Option<V> {
    for key in ["valueBoolean", "valueDecimal", "valueInteger"] {
        if let Some(x) = v.get(key) {
            return Some(x.clone());
        }
    }
    for key in ["valueDate", "valueDateTime"] {
        if let Some(x) = v.get(key) {
            return Some(date(c, x).map_or_else(|| x.clone(), |d| json!(d)));
        }
    }
    if let Some(a) = v.get("valueAttachment") {
        let mut out = json!({});
        for key in ["url", "title", "contentType"] {
            put(&mut out, key, a.get(key))
        }
        if let Some(data) = text(&a["data"]) {
            out["data"] = json!(data.split(',').nth(1).unwrap_or(data))
        }
        return Some(out);
    }
    if let Some(x) = v.get("valueCoding") {
        return x
            .get("code")
            .filter(|s| !s.is_null())
            .or(x.get("display"))
            .cloned();
    }
    v.get("valueString").cloned()
}

fn index<'a>(fields: &'a V, lookup: &mut HashMap<&'a str, bool>) {
    for f in array(fields) {
        if let Some(id) = text(&f["id"]) {
            lookup.insert(id, f["type"] == "checkbox" || f["multiple"] == true);
        }
        index(&f["fields"], lookup);
    }
}
fn safe(id: &str) -> bool {
    !matches!(id, "__proto__" | "prototype" | "constructor")
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:/#?=&@~+,;%-".contains(&b))
}
fn collect(v: &V, lookup: &HashMap<&str, bool>, c: &impl Clock, out: &mut V) {
    for item in array(&v["item"]) {
        if let Some(id) = text(&item["linkId"]).filter(|id| safe(id)) {
            let mut values: Vec<_> = array(&item["answer"])
                .iter()
                .filter_map(|a| answer(a, c))
                .collect();
            if !values.is_empty() {
                out[id] = if values.len() == 1 && lookup.get(id) != Some(&true) {
                    values.remove(0)
                } else {
                    V::Array(values)
                }
            }
        }
        collect(item, lookup, c, out);
    }
}

fn signing(v: &V, c: &impl Clock) -> Option<V> {
    let e = ext(v, "response-signing");
    e["extension"].as_array()?;
    let mut out = json!({"required":true,"signer":{},"pdf":{}});
    for (group, key, suffix) in [
        ("", "status", "status"),
        ("", "provider", "provider"),
        ("", "documentId", "document-id"),
        ("signer", "role", "signer-role"),
        ("signer", "email", "signer-email"),
        ("pdf", "url", "pdf-url"),
        ("pdf", "sha256", "pdf-hash"),
    ] {
        let dest = if group.is_empty() {
            &mut out
        } else {
            &mut out[group]
        };
        put(dest, key, string(e, &format!("response-signing-{suffix}")));
    }
    if let Some(d) = date(c, &ext(e, "response-signing-signed-at")["valueDateTime"]) {
        out["signedAt"] = json!(d)
    }
    Some(out)
}

// Keep the leading 53 significant bits and round once, using the next bit
// and the entire remaining tail to distinguish ties from larger remainders.
fn radix_number(digits: &str, width: u32) -> Option<f64> {
    if digits.is_empty() {
        return None;
    }
    let mut leading = 0_u64;
    let mut bits = 0_u32;
    let mut guard = false;
    let mut sticky = false;
    for ch in digits.chars() {
        let digit = ch.to_digit(1 << width)?;
        for shift in (0..width).rev() {
            let bit = (digit >> shift) & 1;
            if bits == 0 && bit == 0 {
                continue;
            }
            bits = bits.saturating_add(1);
            match bits {
                1..=53 => leading = (leading << 1) | u64::from(bit),
                54 => guard = bit != 0,
                _ => sticky |= bit != 0,
            }
        }
    }
    // Validate even digits beyond the overflow point.
    if bits > 1024 {
        return Some(f64::INFINITY);
    }
    if guard && (sticky || leading & 1 != 0) {
        leading += 1;
    }
    Some(leading as f64 * 2.0_f64.powi(bits.saturating_sub(53) as i32))
}

fn reference_version(raw: &str) -> Option<f64> {
    if raw.is_empty() {
        return None;
    }
    let value = raw.trim_matches(crate::ecma_whitespace);
    match value.as_bytes() {
        [] => Some(0.0),
        [b'0', b'b' | b'B', ..] => radix_number(&value[2..], 1),
        [b'0', b'o' | b'O', ..] => radix_number(&value[2..], 3),
        [b'0', b'x' | b'X', ..] => radix_number(&value[2..], 4),
        _ => match value {
            "Infinity" | "+Infinity" => Some(f64::INFINITY),
            "-Infinity" => Some(f64::NEG_INFINITY),
            _ if value.bytes().all(|b| b"0123456789+-.eE".contains(&b)) => value.parse().ok(),
            _ => None,
        },
    }
}

/// Pass the converted form's schema to preserve single checkbox answers as arrays.
pub fn from_questionnaire_response(r: &V, fields: &V, c: &impl Clock) -> Result<V, &'static str> {
    if r["resourceType"] != "QuestionnaireResponse" {
        return Err("Invalid payload. Expected FHIR QuestionnaireResponse.");
    }
    validate_items(r)?;
    let mut lookup = HashMap::new();
    index(fields, &mut lookup);
    let mut answers = json!({});
    collect(r, &lookup, c, &mut answers);
    let mut parts = r["questionnaire"].as_str().unwrap_or_default().split('|');
    let id = parts.next().unwrap().rsplit('/').next().unwrap();
    let version = ext(r, "response-version")
        .get("valueInteger")
        .filter(|x| !x.is_null())
        .cloned()
        .unwrap_or_else(|| {
            let n = parts.next().and_then(reference_version).unwrap_or(1.0);
            if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
                json!(n as i64)
            } else {
                json!(n)
            }
        });
    let authored = if text(&r["authored"]).is_some() {
        &r["authored"]
    } else {
        &ext(r, "response-submitted-at")["valueDateTime"]
    };
    let mut out = json!({
        "_id": r["id"].as_str().unwrap_or_default(), "formId":id, "formVersion":version,
        "submittedBy": string(r, "response-submitted-by").and_then(text).unwrap_or_default(),
        "answers": answers, "submittedAt":instant(c, authored)
    });
    for (key, name) in [
        ("appointmentId", "response-appointment"),
        ("patientId", "response-companion"),
        ("companionId", "response-companion"),
        ("parentId", "response-parent"),
    ] {
        put(&mut out, key, string(r, name))
    }
    if let Some(info) = signing(r, c) {
        out["signing"] = info
    }
    Ok(out)
}
