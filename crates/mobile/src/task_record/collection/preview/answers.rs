//! Preserve the field order and the text of structured responses.
use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use std::fmt;

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Answer {
    Null,
    Boolean(bool),
    Number(f64),
    Text(String),
    List(Vec<Answer>),
    Object(#[serde(deserialize_with = "ordered")] Vec<(String, Answer)>),
}

// Numeric property names precede the remaining keys in the original response.
fn ordered<'de, D: Deserializer<'de>>(input: D) -> Result<Vec<(String, Answer)>, D::Error> {
    struct Fields;
    impl<'de> Visitor<'de> for Fields {
        type Value = Vec<(String, Answer)>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("answer fields")
        }
        fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            let mut rows = Vec::new();
            while let Some(row) = map.next_entry::<String, Answer>()? {
                rows.push(row);
            }
            rows.sort_by_key(|(key, _)| {
                key.parse::<u32>()
                    .ok()
                    .filter(|v| v.to_string() == *key)
                    .unwrap_or(u32::MAX)
            });
            Ok(rows)
        }
    }
    input.deserialize_map(Fields)
}

fn number(n: f64) -> String {
    if n == 0.0 {
        return "0".into();
    }
    if (1e-6..1e21).contains(&n.abs()) {
        return n.to_string();
    }
    let scientific = format!("{n:e}");
    if n.abs() >= 1e21 {
        scientific.replace('e', "e+")
    } else {
        scientific
    }
}

fn quote(s: &str) -> String {
    serde_json::to_string(s).expect("a string is valid JSON")
}

impl Answer {
    fn display(&self, as_json: bool, nested: bool) -> String {
        match self {
            Self::Null if as_json => "null".into(),
            Self::Null => String::new(),
            Self::Boolean(b) => b.to_string(),
            Self::Number(n) => number(*n),
            Self::Text(s) if as_json => quote(s),
            Self::Text(s) => s.clone(),
            Self::List(values) => {
                let text = values
                    .iter()
                    .map(|v| v.display(as_json, true))
                    .collect::<Vec<_>>()
                    .join(if as_json || nested { "," } else { ", " });
                if as_json { format!("[{text}]") } else { text }
            }
            Self::Object(_) if nested && !as_json => "[object Object]".into(),
            Self::Object(fields) => {
                let text = fields
                    .iter()
                    .map(|(k, v)| format!("{}:{}", quote(k), v.display(true, true)))
                    .collect::<Vec<_>>()
                    .join(",");
                format!("{{{text}}}")
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Responses {
    List(Vec<Answer>),
    Object(#[serde(deserialize_with = "ordered")] Vec<(String, Answer)>),
}

impl Responses {
    pub(super) fn rows(self) -> Vec<(String, String)> {
        let fields = match self {
            Self::Object(fields) => fields,
            Self::List(values) => values
                .into_iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
        };
        fields
            .into_iter()
            .map(|(k, v)| (k, v.display(false, false)))
            .collect()
    }
}
