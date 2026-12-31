//! Pure codec for the mobile Redux Persist root. The host owns the original
//! bytes. An error means keep those bytes intact, including on a downgrade.
//! Decoding never writes. Only encode a successfully upgraded, current state.

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value, json};
use std::fmt;

pub const STORAGE_KEY: &str = "persist:root";
pub const PERSIST_VERSION: u8 = 11;

pub const WHITELIST: [&str; 15] = [
    "auth",
    "theme",
    "documents",
    "companion",
    "expenses",
    "tasks",
    "appointments",
    "businesses",
    "coParent",
    "linkedBusinesses",
    "notifications",
    "forms",
    "preferences",
    "parasiteRisk",
    "appLock",
];

const LISTS: [&str; 4] = ["tasks", "appointments", "expenses", "notifications"];
type Object = Map<String, Value>;

/// Never retain a parser error, key, value, or fragment of the input.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Malformed,
    UnsupportedVersion,
    UnknownSlice,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Malformed => "Malformed persisted record",
            Self::UnsupportedVersion => "Unsupported persistence version",
            Self::UnknownSlice => "Unrecognized persisted slice",
        })
    }
}

impl std::error::Error for Error {}

// A plain Value decoder silently replaces duplicate members. Reject ambiguous
// records at either layer, before any metadata or user choice can be lost.
struct Unique(Value);

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(JsonVisitor)
    }
}

struct JsonVisitor;

impl<'de> Visitor<'de> for JsonVisitor {
    type Value = Unique;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value with unique object keys")
    }

    fn visit_unit<E>(self) -> Result<Unique, E> {
        Ok(Unique(Value::Null))
    }

    fn visit_bool<E>(self, value: bool) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }

    fn visit_str<E>(self, value: &str) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Unique, A::Error> {
        let mut array = Vec::new();
        while let Some(Unique(value)) = seq.next_element()? {
            array.push(value);
        }
        Ok(Unique(Value::Array(array)))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Unique, A::Error> {
        let mut object = Object::new();
        while let Some((key, Unique(value))) = map.next_entry::<String, Unique>()? {
            if object.insert(key, value).is_some() {
                return Err(de::Error::invalid_value(
                    de::Unexpected::Other("duplicate member"),
                    &self,
                ));
            }
        }
        Ok(Unique(Value::Object(object)))
    }
}

fn parse(input: &str) -> Result<Value, Error> {
    serde_json::from_str::<Unique>(input)
        .map(|v| v.0)
        .map_err(|_| Error::Malformed)
}

fn keep(key: &str) -> Result<bool, Error> {
    match key {
        "passport" | "assistant" | "appLockStatus" => Ok(false),
        "_persist" => Ok(true),
        _ if WHITELIST.contains(&key) => Ok(true),
        // A new slice might be durable. Never silently filter it on rollback.
        _ => Err(Error::UnknownSlice),
    }
}

fn version(state: &Object) -> Result<u8, Error> {
    let meta = state
        .get("_persist")
        .and_then(Value::as_object)
        .ok_or(Error::Malformed)?;
    if meta
        .get("rehydrated")
        .is_some_and(|flag| !flag.is_boolean())
    {
        return Err(Error::Malformed);
    }
    let from = meta
        .get("version")
        .and_then(Value::as_f64)
        .ok_or(Error::Malformed)?;
    if from.fract() != 0.0 || from < 1.0 || from > f64::from(PERSIST_VERSION) {
        return Err(Error::UnsupportedVersion);
    }
    Ok(from as u8)
}

fn validate_slice(key: &str, value: &Value) -> Result<(), Error> {
    // Identity is opaque. Other persisted reducers have object-shaped state.
    if key != "auth" && !value.is_object() && !value.is_null() {
        return Err(Error::Malformed);
    }
    Ok(())
}

/// Parse the string-of-strings envelope, restore the risk slice, then run
/// every outstanding step. Advance only the version, retaining other metadata.
pub fn decode_record(record: &str) -> Result<Value, Error> {
    let Value::Object(envelope) = parse(record)? else {
        return Err(Error::Malformed);
    };
    let mut state = Object::new();
    for (key, entry) in envelope {
        let value = parse(entry.as_str().ok_or(Error::Malformed)?)?;
        if keep(&key)? {
            state.insert(key, value);
        }
    }
    let from = version(&state)?;
    if let Some(risk) = state.get_mut("parasiteRisk") {
        transform(risk, Direction::Restore)?;
    }
    for step in from..PERSIST_VERSION {
        migrate(&mut state, step);
    }
    // A legacy falsy placeholder can be replaced by an applicable initializer.
    // Reject malformed slices that remain after those explicit repairs.
    for (key, value) in &state {
        validate_slice(key, value)?;
    }
    state.get_mut("_persist").ok_or(Error::Malformed)?["version"] = PERSIST_VERSION.into();
    Ok(Value::Object(state))
}

/// Build a candidate record without changing the caller's in-memory state.
/// Refuse older input here so no path can label unmigrated data as current.
pub fn encode_record(state: &Value) -> Result<String, Error> {
    let state = state.as_object().ok_or(Error::Malformed)?;
    if version(state)? != PERSIST_VERSION {
        return Err(Error::UnsupportedVersion);
    }
    let mut envelope = Object::new();
    for (key, value) in state {
        if !keep(key)? {
            continue;
        }
        validate_slice(key, value)?;
        let mut risk;
        let saved = if key == "parasiteRisk" {
            risk = value.clone();
            transform(&mut risk, Direction::Save)?;
            &risk
        } else {
            value
        };
        let entry = serde_json::to_string(saved).map_err(|_| Error::Malformed)?;
        envelope.insert(key.clone(), Value::String(entry));
    }
    serde_json::to_string(&envelope).map_err(|_| Error::Malformed)
}

fn slice<'a>(state: &'a mut Object, key: &str) -> Option<&'a mut Object> {
    state.get_mut(key)?.as_object_mut()
}

/// TypeScript's nullish coalescing preserves false, zero and empty strings.
fn default_field(object: &mut Object, key: &str, value: Value) {
    if object.get(key).is_none_or(Value::is_null) {
        object.insert(key.into(), value);
    }
}

// Whole-slice initializers use !state[key], unlike the field-level ?? checks.
fn initialize(state: &mut Object, key: &str, value: Value) {
    if state.get(key).is_none_or(|old| {
        old.is_null()
            || old.as_bool() == Some(false)
            || old.as_f64() == Some(0.0)
            || old.as_str() == Some("")
    }) {
        state.insert(key.into(), value);
    }
}

fn list_defaults(state: &mut Object, keys: &[&str]) {
    for name in LISTS {
        if let Some(list) = slice(state, name) {
            for key in keys {
                default_field(list, key, json!({}));
            }
        }
    }
}

fn migrate(state: &mut Object, from: u8) {
    match from {
        // The original v1 step only logs. It does not create companion.
        1 => {}
        2 => {
            if let Some(businesses) = slice(state, "businesses") {
                // Invalidate the entire pre-description cache, then v4 adds services.
                *businesses = Object::from_iter([
                    ("businesses".into(), json!([])),
                    ("employees".into(), json!([])),
                    ("availability".into(), json!([])),
                    ("loading".into(), false.into()),
                    ("error".into(), Value::Null),
                ]);
            }
        }
        3 => initialize(
            state,
            "notifications",
            json!({
                "items": [], "loading": false, "error": null, "unreadCount": 0,
                "hydratedCompanions": {}, "filter": "all", "sortBy": "new"
            }),
        ),
        4 => {
            if let Some(businesses) = slice(state, "businesses") {
                default_field(businesses, "services", json!([]));
            }
        }
        5 => {
            if let Some(companion) = slice(state, "companion")
                && !companion.get("companions").is_some_and(Value::is_array)
            {
                companion.insert("companions".into(), json!([]));
            }
        }
        6 => initialize(
            state,
            "preferences",
            json!({
                "weightOverride": null, "distanceOverride": null, "currencyOverride": null
            }),
        ),
        7 => {
            list_defaults(
                state,
                &["hydratedCompanions", "failedCompanions", "activeRequests"],
            );
            if let Some(companion) = slice(state, "companion") {
                default_field(companion, "hasLoaded", false.into());
                default_field(companion, "loadError", Value::Null);
            }
        }
        8 => {
            list_defaults(state, &["activeRequests", "lastLoadedAt"]);
            if let Some(expenses) = slice(state, "expenses") {
                default_field(expenses, "summaryFailedCompanions", json!({}));
            }
            initialize(
                state,
                "parasiteRisk",
                json!({
                    "location": null, "reading": null, "recentLocations": [], "subscriptions": [],
                    "loading": false, "subscriptionsLoading": false, "error": null,
                    "disclaimerAcknowledged": false, "latestRiskRequestId": null
                }),
            );
        }
        9 => initialize(
            state,
            "appLock",
            json!({
                "enabled": false, "timeoutMs": 60_000, "ownerId": null
            }),
        ),
        10 => {
            if let Some(appointments) = slice(state, "appointments") {
                default_field(appointments, "visitPreparationDrafts", json!({}));
            }
        }
        _ => unreachable!("version range checked before migration"),
    }
}

enum Direction {
    Save,
    Restore,
}

fn transform(risk: &mut Value, direction: Direction) -> Result<(), Error> {
    let risk = risk.as_object_mut().ok_or(Error::Malformed)?;
    snap_location(risk.entry("location").or_insert(Value::Null))?;
    let recent = risk
        .get_mut("recentLocations")
        .and_then(Value::as_array_mut)
        .ok_or(Error::Malformed)?;
    for item in recent {
        snap_location(item)?;
    }
    for (key, initial) in [
        ("loading", false.into()),
        ("subscriptionsLoading", false.into()),
        ("latestRiskRequestId", Value::Null),
    ] {
        match direction {
            Direction::Save => {
                risk.remove(key);
            }
            Direction::Restore => {
                risk.insert(key.into(), initial);
            }
        }
    }
    Ok(())
}

fn snap_location(location: &mut Value) -> Result<(), Error> {
    if location.is_null() {
        return Ok(());
    }
    let object = location.as_object_mut().ok_or(Error::Malformed)?;
    for (axis, limit) in [("lat", 90.0), ("lon", 180.0)] {
        let slot = object.get_mut(axis).ok_or(Error::Malformed)?;
        let value = slot.as_f64().ok_or(Error::Malformed)?;
        if !(-limit..=limit).contains(&value) {
            return Err(Error::Malformed);
        }
        // Every quarter-degree cell centre is an exact multiple of 0.125,
        // so rounding the centre to three decimal places changes nothing.
        const CELL: f64 = 0.25;
        let cell = (value / CELL).floor() * CELL;
        *slot = (cell + CELL / 2.0).min(limit - CELL / 2.0).into();
    }
    Ok(())
}
