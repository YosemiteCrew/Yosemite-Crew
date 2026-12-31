//! Convert the selected questionnaire fields and answers to a response.
use crate::companion::Date;
use serde::Deserialize;
use serde::{
    Deserializer, Serialize,
    de::{MapAccess, Visitor},
};
use serde_json::{Value as Json, json, value::RawValue};
use std::collections::HashMap;
use std::fmt;

pub const BASE: &str = "https://yosemitecrew.com/fhir";

#[derive(Debug, PartialEq, Eq)]
pub struct InvalidResponse;
type Read<T> = Result<T, InvalidResponse>;

pub fn ext(name: &str, key: &str, v: impl Serialize) -> Json {
    json!({"url":format!("{BASE}/StructureDefinition/form-{name}"),(key):v})
}
pub fn add(ex: &mut Vec<Json>, key: &str, v: &str) {
    if !v.is_empty() {
        ex.push(ext(key, "valueString", v))
    }
}

// Retain the original key order for nested form metadata.
struct Pairs;
impl<'de> Visitor<'de> for Pairs {
    type Value = Vec<(String, &'de RawValue)>;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("object")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut entries: Vec<(String, &RawValue)> = vec![];
        let mut positions = HashMap::<String, usize>::new();
        while let Some((key, value)) = map.next_entry::<String, &RawValue>()? {
            if let Some(&i) = positions.get(&key) {
                entries[i].1 = value
            } else {
                positions.insert(key.clone(), entries.len());
                entries.push((key, value))
            }
        }
        Ok(entries)
    }
}

pub fn pairs(v: &RawValue) -> Read<Vec<(String, &RawValue)>> {
    serde_json::Deserializer::from_str(v.get())
        .deserialize_map(Pairs)
        .map_err(|_| InvalidResponse)
}
pub fn elements(v: &RawValue) -> Read<Vec<&RawValue>> {
    serde_json::from_str(v.get()).map_err(|_| InvalidResponse)
}
pub fn value(v: &RawValue) -> Read<Json> {
    serde_json::from_str(v.get()).map_err(|_| InvalidResponse)
}
/// Format a finite JSON number using ECMAScript decimal and exponent rules.
pub fn number(n: f64) -> String {
    ryu_js::Buffer::new().format_finite(n).to_owned()
}

pub fn stringify(v: &RawValue) -> Read<String> {
    match v.get().as_bytes()[0] {
        b'{' => {
            let mut entries = pairs(v)?;
            entries.sort_by_key(|(k, _)| {
                k.parse::<u32>()
                    .ok()
                    .filter(|n| n.to_string() == *k)
                    .unwrap_or(u32::MAX)
            });
            let mut fields = Vec::new();
            for (key, child) in entries {
                fields.push(format!("{}:{}", json!(key), stringify(child)?))
            }
            Ok(format!("{{{}}}", fields.join(",")))
        }
        b'[' => {
            let fields = elements(v)?
                .into_iter()
                .map(stringify)
                .collect::<Read<Vec<_>>>()?;
            Ok(format!("[{}]", fields.join(",")))
        }
        _ => {
            let v = value(v)?;
            Ok(v.as_f64().map(number).unwrap_or_else(|| v.to_string()))
        }
    }
}
pub fn truthy(v: &Json) -> bool {
    match v {
        Json::Null => false,
        Json::Bool(b) => *b,
        Json::Number(n) => n.as_f64() != Some(0.0),
        Json::String(s) => !s.is_empty(),
        _ => true,
    }
}
pub fn project(out: &mut Json, key: &str, v: &Json, source: &str) {
    if let Some(x) = v.get(source) {
        out[key] = x.clone()
    }
}

/// Keep each answer in its original form until the field type is known.
#[derive(Clone, Default)]
pub struct Answers(Json);

impl std::ops::Deref for Answers {
    type Target = Json;
    fn deref(&self) -> &Json {
        &self.0
    }
}

impl<'de> Deserialize<'de> for Answers {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = Box::<RawValue>::deserialize(d)?;
        if !raw.get().starts_with('{') {
            return Ok(Self(Json::Null));
        }
        let fields = serde_json::from_str::<HashMap<String, &RawValue>>(raw.get())
            .map_err(serde::de::Error::custom)?;
        Ok(Self(Json::Object(
            fields
                .into_iter()
                .map(|(k, v)| (k, Json::String(v.get().into())))
                .collect(),
        )))
    }
}

// String(array) joins recursively, with an empty slot for null.
fn answer_string(v: &Json) -> String {
    match v {
        Json::String(s) => s.clone(),
        Json::Number(n) => number(n.as_f64().expect("finite JSON number")),
        Json::Object(_) => "[object Object]".into(),
        Json::Array(values) => values
            .iter()
            .map(|v| {
                if v.is_null() {
                    String::new()
                } else {
                    answer_string(v)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        _ => v.to_string(),
    }
}

pub fn answer_items(fields: &[Json], answers: &Answers) -> Read<Vec<Json>> {
    let mut items = vec![];
    for f in fields.iter().filter(|f| f.is_object()) {
        let mut item = json!({});
        project(&mut item, "linkId", f, "id");
        project(&mut item, "text", f, "label");
        let field = &answers[f["id"].as_str().unwrap_or_default()];
        if f["type"] == "group" {
            let children = answer_items(f["fields"].as_array().ok_or(InvalidResponse)?, answers)?;
            if !children.is_empty() {
                item["item"] = Json::Array(children)
            }
        } else if let Some(raw) = field.as_str().filter(|s| *s != "null") {
            let raw: &RawValue = serde_json::from_str(raw).map_err(|_| InvalidResponse)?;
            let values = if raw.get().starts_with('[') {
                elements(raw)?
            } else {
                vec![raw]
            };
            let mut out = vec![];
            for entry in values {
                let a = &value(entry)?;
                let text = match a {
                    Json::Array(_) | Json::Object(_) if f["type"] == "date" => a.to_string(),
                    _ => answer_string(a),
                };
                let converted = match f["type"].as_str().unwrap_or_default() {
                    "boolean" => json!({"valueBoolean":truthy(a)}),
                    "date" => {
                        let date = if let Some(ms) = a.as_i64() {
                            Date::from_unix_ms(ms)
                        } else {
                            text.parse::<Date>().ok()
                        };
                        let Some(d) = date.filter(|_| truthy(a)) else {
                            continue;
                        };
                        json!({"valueDate":d.as_iso().split('T').next()})
                    }
                    "number" => {
                        let n = match a {
                            Json::Bool(b) => Some(u8::from(*b) as f64),
                            Json::Null => Some(0.0),
                            Json::Number(n) => n.as_f64(),
                            _ => crate::ecma_number(&text),
                        };
                        if let Some(n) = n {
                            json!({"valueDecimal":if n == 0.0 {0.0} else {n}})
                        } else {
                            json!({"valueString":text})
                        }
                    }
                    "dropdown" | "radio" | "checkbox" => {
                        let mut coding = json!({"system":format!("{BASE}/CodeSystem/form-field-option"),"code":text});
                        if let Some(opt) = f["options"]
                            .as_array()
                            .ok_or(InvalidResponse)?
                            .iter()
                            .find(|o| o["value"] == text)
                        {
                            project(&mut coding, "display", opt, "label")
                        }
                        json!({"valueCoding":coding})
                    }
                    "signature" => {
                        let mut att = json!({});
                        for k in ["url", "title", "contentType"] {
                            project(&mut att, k, a, k)
                        }
                        if truthy(&a["data"]) {
                            let data = a["data"].as_str().ok_or(InvalidResponse)?;
                            att["data"] = json!(data.split(',').nth(1).unwrap_or(data))
                        }
                        json!({"valueAttachment":att})
                    }
                    _ => {
                        let literal = if a.is_string() {
                            text
                        } else {
                            stringify(entry)?
                        };
                        json!({"valueString":literal})
                    }
                };
                out.push(converted);
            }
            if !out.is_empty() {
                item["answer"] = Json::Array(out)
            }
        }
        items.push(item)
    }
    Ok(items)
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Draft<'a> {
    #[serde(rename = "_id")]
    id: &'a str,
    form_id: &'a str,
    form_version: i32,
    appointment_id: &'a str,
    submitted_at: &'a str,
    companion_id: Option<&'a str>,
    parent_id: Option<&'a str>,
    submitted_by: Option<&'a str>,
    answers: Answers,
}

/// Encode a mobile draft using the questionnaire's field order.
/// Preserve the order of nested objects supplied by the editor.
pub fn submission(draft: &Json, fields: &[Json]) -> Result<Json, InvalidResponse> {
    let d = Draft::deserialize(draft).map_err(|_| InvalidResponse)?;
    if !d.id.is_empty()
        || d.form_id.trim_matches(crate::ecma_whitespace).is_empty()
        || d.appointment_id
            .trim_matches(crate::ecma_whitespace)
            .is_empty()
        || !d.answers.is_object()
        || !d.submitted_at.contains('T')
    {
        return Err(InvalidResponse);
    }
    let at = d
        .submitted_at
        .parse::<Date>()
        .map_err(|_| InvalidResponse)?;
    let mut extensions = vec![
        ext("response-version", "valueInteger", d.form_version),
        ext("response-appointment", "valueString", d.appointment_id),
    ];
    for (name, id) in [
        ("response-companion", d.companion_id),
        ("response-parent", d.parent_id),
        ("response-submitted-by", d.submitted_by),
    ] {
        if let Some(id) = id {
            add(&mut extensions, name, id);
        }
    }
    extensions.push(ext("response-submitted-at", "valueDateTime", &at));
    Ok(json!({
        "resourceType":"QuestionnaireResponse",
        "id":d.id,
        "questionnaire":format!("Questionnaire/{}",d.form_id),
        "status":"completed",
        "authored":at,
        "extension":extensions,
        "item":answer_items(fields,&d.answers)?
    }))
}
