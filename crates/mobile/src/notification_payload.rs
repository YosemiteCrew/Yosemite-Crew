//! Adapter for one normalized notification or one deferred read. Give each
//! payload a distinct alias until all its navigation callbacks have settled.
//! The caller owns its lifetime and checks destinations before following them.

use crate::notification_navigation::{
    Blob, Codec, Data, Failed, Json, JsonValue, Link, Params, RawParams, Record, Text,
};
use serde_json::{Map, Value, json};
use std::cell::OnceCell;
use yc_shared::form_response::stringify;

type Fields = Map<String, Value>;

fn wire(value: &impl serde::Serialize) -> Result<String, Failed> {
    let raw = serde_json::value::to_raw_value(value).map_err(|_| Failed)?;
    stringify(&raw).map_err(|_| Failed)
}

pub struct Payload {
    id: Record,
    stored: String,
    fields: OnceCell<Option<Fields>>,
    params: OnceCell<Option<Value>>,
}

impl Payload {
    /// Normalize a JSON object received from the platform, retaining extra fields.
    pub fn from_json(id: Record, input: &str) -> Result<Self, Failed> {
        let mut fields = serde_json::from_str::<Option<Fields>>(input)
            .map_err(|_| Failed)?
            .unwrap_or_default();
        for field in fields.values_mut() {
            let text = match field {
                Value::String(_) => continue,
                Value::Null => String::new(),
                _ => wire(field)?,
            };
            *field = Value::String(text);
        }
        Ok(Self::from_fields(id, fields))
    }

    pub fn received(id: Record, fields: impl IntoIterator<Item = (String, String)>) -> Self {
        let fields = fields
            .into_iter()
            .map(|(key, value)| (key, Value::String(value)))
            .collect();
        Self::from_fields(id, fields)
    }

    fn from_fields(id: Record, fields: Fields) -> Self {
        Self {
            id,
            stored: String::new(),
            fields: OnceCell::from(Some(fields)),
            params: OnceCell::new(),
        }
    }

    /// Keep the read opaque until the router has confirmed removal.
    pub fn stored(id: Record, stored: String) -> Self {
        Self {
            id,
            stored,
            fields: OnceCell::new(),
            params: OnceCell::new(),
        }
    }

    fn fields(&self) -> Result<&Fields, Failed> {
        self.fields
            .get_or_init(|| {
                serde_json::from_str::<Fields>(&self.stored)
                    .ok()
                    .filter(|m| m.values().all(Value::is_string))
            })
            .as_ref()
            .ok_or(Failed)
    }

    pub fn data(&self) -> Result<Data<'_>, Failed> {
        let fields = self.fields()?;
        let get = |key: &str| fields.get(key).and_then(Value::as_str);
        let link = |key| get(key).map(|s| token(s, Link(self.id.0)));
        Ok(Data {
            record: self.id,
            deep_link: link("deepLink"),
            deeplink: link("deeplink"),
            url: link("url"),
            navigation_id: get("navigationId"),
            root: get("root"),
            tab: get("tab"),
            screen: get("screen"),
            params: get("params").map(|s| token(s, RawParams(self.id.0))),
        })
    }

    pub fn encoded(&self, blob: Blob) -> Result<String, Failed> {
        self.check(blob.0)?;
        wire(self.fields()?)
    }

    pub fn link(&self, link: Link) -> Result<&str, Failed> {
        self.check(link.0)?;
        let fields = self.fields()?;
        ["deepLink", "deeplink", "url"]
            .iter()
            .find_map(|key| fields.get(*key))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or(Failed)
    }

    fn check(&self, id: u64) -> Result<(), Failed> {
        (self.id.0 == id).then_some(()).ok_or(Failed)
    }

    fn raw(&self, raw: RawParams) -> Result<&str, Failed> {
        self.check(raw.0)?;
        self.fields()?
            .get("params")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or(Failed)
    }

    fn parsed(&self, raw: RawParams) -> Result<&Value, Failed> {
        let text = self.raw(raw)?;
        self.params
            .get_or_init(|| {
                // JSON.parse uses binary64 numbers even for integer tokens.
                let value = serde_json::from_str::<Value>(text).ok()?;
                serde_json::from_str(&wire(&value).ok()?).ok()
            })
            .as_ref()
            .ok_or(Failed)
    }

    /// Absence and an explicit JSON null produce different navigation calls.
    pub fn params(&self, params: Params) -> Result<Option<Value>, Failed> {
        match params {
            Params::Undefined => Ok(None),
            Params::Parsed(Json::Null) => Ok(Some(Value::Null)),
            Params::Parsed(Json::Value(id)) => Ok(Some(self.parsed(RawParams(id.0))?.clone())),
            Params::Wrapped { value } => Ok(Some(json!({ "value": self.raw(value)? }))),
        }
    }
}

fn token<T>(text: &str, value: T) -> Text<T> {
    if text.is_empty() {
        Text::Empty
    } else {
        Text::Value(value)
    }
}

impl Codec for Payload {
    fn parse_params(&self, raw: RawParams) -> Result<Json, Failed> {
        if self.parsed(raw)?.is_null() {
            Ok(Json::Null)
        } else {
            Ok(Json::Value(JsonValue(raw.0)))
        }
    }

    fn serialize(&self, data: Data<'_>) -> Result<Blob, Failed> {
        self.check(data.record.0)?;
        Ok(Blob(data.record.0))
    }

    fn parse_record(&self, stored: Blob) -> Result<Data<'_>, Failed> {
        self.check(stored.0)?;
        self.data()
    }
}
