use serde::{Serialize, Serializer};
use serde_json::{Value, value::RawValue};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Ios,
    Android,
    Other,
}

pub struct AppIdentity<'a> {
    pub platform: Platform,
    pub version: Option<&'a str>,
    pub build_number: Option<&'a str>,
    pub bundle_id: Option<&'a str>,
}

#[derive(Clone, Copy, Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Optional,
    Required,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Prompt {
    pub kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    store_url: Value,
    #[serde(serialize_with = "write_number")]
    pub remind_after_hours: f64,
    pub current_version: String,
    #[serde(serialize_with = "write_number")]
    pub current_build_number: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_version: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "write_optional"
    )]
    pub latest_build_number: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum_supported_version: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "write_optional"
    )]
    pub minimum_supported_build_number: Option<f64>,
}

impl Prompt {
    pub(crate) fn has_store_url(&self) -> bool {
        has_destination(&self.store_url)
    }

    /// The update action has a destination only for a trusted store URL.
    pub fn update_target(&self) -> Option<&str> {
        self.store_url.as_str().filter(|s| is_trusted_store_url(s))
    }
}

fn write_number<S: Serializer>(n: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    let text = if *n == 0.0 {
        "0".to_owned()
    } else if n.abs() >= 1e21 {
        format!("{n:e}").replace('e', "e+")
    } else if n.abs() < 1e-6 {
        format!("{n:e}")
    } else {
        n.to_string()
    };
    RawValue::from_string(text)
        .map_err(serde::ser::Error::custom)?
        .serialize(serializer)
}

fn write_optional<S: Serializer>(n: &Option<f64>, s: S) -> Result<S::Ok, S::Error> {
    write_number(n.as_ref().expect("absent numbers are omitted"), s)
}

fn trim(s: &str) -> &str {
    s.trim_matches(yc_shared::ecma_whitespace)
}

pub(crate) fn enabled(v: &Value) -> bool {
    v.as_bool().unwrap_or_else(|| {
        v.as_str()
            .is_some_and(|s| trim(s).eq_ignore_ascii_case("true"))
    })
}

fn numeric_string(s: &str) -> Option<f64> {
    if trim(s).is_empty() {
        return None;
    }
    yc_shared::ecma_number(s).filter(|n| n.is_finite())
}

fn number(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| numeric_string(v.as_str()?))
}

fn version_parts(s: &str) -> [f64; 4] {
    let mut parts = [0.0; 4];
    for (out, part) in parts.iter_mut().zip(s.split('.')) {
        let digits: String = part.chars().filter(char::is_ascii_digit).collect();
        *out = digits
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .unwrap_or_default();
    }
    parts
}

pub fn compare_versions(left: &str, right: &str) -> i8 {
    version_parts(left)
        .partial_cmp(&version_parts(right))
        .expect("finite components") as i8
}

pub fn is_trusted_store_url(url: &str) -> bool {
    [
        "https://apps.apple.com/",
        "https://itunes.apple.com/",
        "itms-apps://itunes.apple.com/",
        "https://play.google.com/store/apps/",
        "market://details?",
    ]
    .iter()
    .any(|prefix| {
        url.get(..prefix.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
    })
}

fn apple_search(bundle: &str) -> String {
    use std::fmt::Write;
    let mut url = String::from("https://apps.apple.com/search?term=");
    for b in bundle.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            url.push(char::from(b));
        } else {
            write!(url, "%{b:02X}").expect("writing to a string");
        }
    }
    url
}

// A configured destination controls the prompt even when it cannot be opened.
pub(crate) fn has_destination(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

struct Policy<'a> {
    base: &'a Value,
    platform_overrides: &'a Value,
}

impl<'a> Policy<'a> {
    fn field(&self, name: &str) -> &'a Value {
        self.platform_overrides
            .get(name)
            .filter(|v| !v.is_null())
            .unwrap_or(&self.base[name])
    }

    fn version(&self, name: &str) -> Option<String> {
        [&self.platform_overrides[name], &self.base[name]]
            .into_iter()
            .filter_map(Value::as_str)
            .map(trim)
            .find(|s| !s.is_empty())
            .map(str::to_owned)
    }

    fn url(&self, platform: Platform, bundle: &str) -> Value {
        let generic = &self.base["storeUrl"];
        let key = match platform {
            Platform::Ios => "iosStoreUrl",
            Platform::Android => "androidStoreUrl",
            Platform::Other => return generic.clone(),
        };
        let chosen = [&self.platform_overrides["storeUrl"], &self.base[key]]
            .into_iter()
            .find(|value| !value.is_null())
            .unwrap_or(generic);
        if platform == Platform::Android {
            return if chosen.is_null() {
                Value::String(format!("market://details?id={bundle}"))
            } else {
                chosen.clone()
            };
        }
        if has_destination(chosen) {
            return chosen.clone();
        }
        let id = self
            .field("appStoreId")
            .as_str()
            .map(trim)
            .filter(|s| !s.is_empty());
        Value::String(match id {
            Some(id) => format!("itms-apps://itunes.apple.com/app/id{id}"),
            None => apple_search(bundle),
        })
    }
}

pub fn evaluate_app_update_prompt(config: &Value, app: &AppIdentity<'_>) -> Option<Prompt> {
    let base = config.get("appUpdate")?.as_object()?;
    let platform_overrides = match app.platform {
        Platform::Ios => base.get("ios"),
        Platform::Android => base.get("android"),
        Platform::Other => None,
    };
    let policy = Policy {
        base: &config["appUpdate"],
        platform_overrides: platform_overrides.unwrap_or(&Value::Null),
    };
    let current = app.version.unwrap_or("0.0.0");
    let build = app.build_number.and_then(numeric_string).unwrap_or(0.0);
    let minimum_supported_version = policy.version("minimumSupportedVersion");
    let minimum_supported_build_number = number(policy.field("minimumSupportedBuildNumber"));
    let latest_version = policy.version("latestVersion");
    let latest_build_number = number(policy.field("latestBuildNumber"));
    let behind = |v: &str| compare_versions(current, v) < 0;
    let required = enabled(policy.field("force"))
        || minimum_supported_version.as_deref().is_some_and(behind)
        || minimum_supported_build_number.is_some_and(|n| build < n);
    let suggested = enabled(policy.field("enabled"))
        && (latest_version.as_deref().is_some_and(behind)
            || latest_build_number.is_some_and(|n| build < n));
    if !required && !suggested {
        return None;
    }
    let store_url = policy.url(app.platform, app.bundle_id.unwrap_or("unknown.bundle.id"));
    let kind = if required && has_destination(&store_url) {
        Kind::Required
    } else {
        Kind::Optional
    };
    Some(Prompt {
        kind,
        title: policy.field("title").as_str().map(str::to_owned),
        message: policy.field("message").as_str().map(str::to_owned),
        store_url,
        remind_after_hours: number(policy.field("remindAfterHours"))
            .filter(|n| *n > 0.0)
            .unwrap_or(24.0),
        current_version: current.into(),
        current_build_number: build,
        latest_version,
        latest_build_number,
        minimum_supported_version,
        minimum_supported_build_number,
    })
}

fn digits(s: &str, len: usize) -> Option<i64> {
    if s.len() != len || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn offset(s: &str) -> Option<i64> {
    let (h, m) = match s.split_once(':') {
        Some(pair) => pair,
        None => s.split_at_checked(2)?,
    };
    let hours = digits(h, 2)?;
    let minutes = digits(m, 2)?;
    (hours < 24 && minutes < 60).then_some((hours * 60 + minutes) * 60000)
}

fn time_of_day(s: &str) -> Option<i64> {
    let (time, zone) = if let Some(t) = s.strip_suffix(['Z', 'z']) {
        (t, 0)
    } else if let Some((t, z)) = s.split_once('+') {
        (t, offset(z)?)
    } else if let Some((t, z)) = s.split_once('-') {
        (t, -offset(z)?)
    } else {
        (s, 0)
    };
    let mut parts = time.split(':');
    let hour = digits(parts.next()?, 2)?;
    let minute = digits(parts.next()?, 2)?;
    let seconds = parts.next().unwrap_or("00");
    let (sec, ms) = if let Some((sec, f)) = seconds.split_once('.') {
        if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        (sec, digits(&format!("{f:0<3}")[..3], 3)?)
    } else {
        (seconds, 0)
    };
    let second = digits(sec, 2)?;
    if parts.next().is_some()
        || minute >= 60
        || second >= 60
        || hour > 24
        || (hour == 24 && minute + second + ms != 0)
    {
        return None;
    }
    Some(((hour * 60 + minute) * 60 + second) * 1000 + ms - zone)
}

fn iso_millis(s: &str) -> Option<i64> {
    let (date, time) = match s.split_once(['T', 't']) {
        Some((d, t)) => (d, time_of_day(t)?),
        None => (s.strip_suffix(['Z', 'z']).unwrap_or(s), 0),
    };
    let signed = date.starts_with(['-', '+']);
    let mut fields = date[usize::from(signed)..].split('-');
    let year = digits(fields.next()?, if signed { 6 } else { 4 })?;
    let year = if date.starts_with('-') { -year } else { year };
    let month = digits(fields.next().unwrap_or("01"), 2)?;
    let day = digits(fields.next().unwrap_or("01"), 2)?;
    if fields.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Count complete Gregorian years from March so leap days fall at the end.
    let y = year - i64::from(month <= 2);
    let m = (month + 9) % 12;
    let days =
        365 * y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (153 * m + 2) / 5 + day
            - 1
            - 719468;
    let value = days * 86_400_000 + time;
    (value.abs() <= 8_640_000_000_000_000).then_some(value)
}

pub fn should_show_optional_prompt(
    last_prompted_at_iso: Option<&str>,
    remind_after_hours: f64,
    now_ms: i64,
) -> bool {
    let Some(last) = last_prompted_at_iso.and_then(iso_millis) else {
        return true;
    };
    now_ms as f64 >= last as f64 + remind_after_hours * 60.0 * 60.0 * 1000.0
}
