pub mod transport;

use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Value, value::RawValue};

#[derive(Default, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub struct Settings {
    pub node_env: Option<String>,
    pub mobile_api_base_url: Option<String>,
    pub enable_review_login: Option<String>,
    pub enable_payments: Option<String>,
    pub stripe_publishable_key: Option<String>,
    pub sentry_dsn: Option<String>,
    pub force_liquid_glass_border: Option<String>,
    pub mobile_app_update_json: Option<String>,
    pub mobile_app_update: Option<String>,
}

pub struct Unavailable;

pub struct Response {
    pub status: u16,
    pub cache_control: Option<&'static str>,
    pub body: String,
    pub issues: Vec<String>,
}

fn trim(s: &str) -> &str {
    s.trim_matches(yc_shared::ecma_whitespace)
}

fn environment(s: &str) -> &'static str {
    match trim(s).to_ascii_lowercase().as_str() {
        "production" => "production",
        "prod" => "prod",
        "staging" => "staging",
        "development" => "development",
        _ => "dev",
    }
}

fn flag(s: &str) -> Option<bool> {
    match trim(s).to_ascii_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn integer(value: &Value, minimum: f64) -> Option<Box<RawValue>> {
    let n = match value {
        Value::String(s) if !trim(s).is_empty() => yc_shared::ecma_number(s)?,
        _ => value.as_f64()?,
    };
    if !n.is_finite() || n.fract() != 0.0 || n < minimum {
        return None;
    }
    let text = if n == 0.0 {
        "0".to_owned()
    } else if n >= 1e21 {
        format!("{n:e}").replace('e', "e+")
    } else {
        n.to_string()
    };
    RawValue::from_string(text).ok()
}

#[derive(Default)]
pub struct Policy(Vec<(&'static str, Box<RawValue>)>);

impl Serialize for Policy {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(self.0.len()))?;
        for (name, value) in &self.0 {
            map.serialize_entry(name, value)?;
        }
        map.end()
    }
}

fn field(name: &str, value: &Value) -> Option<Box<RawValue>> {
    match name {
        "enabled" | "force" => {
            let b = value.as_bool().or_else(|| flag(value.as_str()?))?;
            serde_json::value::to_raw_value(&b).ok()
        }
        "minimumSupportedBuildNumber" | "latestBuildNumber" => integer(value, 0.0),
        "remindAfterHours" => integer(value, 1.0),
        _ => {
            let s = trim(value.as_str()?);
            if s.is_empty() {
                return None;
            }
            serde_json::value::to_raw_value(s).ok()
        }
    }
}

fn normalize(input: &Value, path: &str, issues: &mut Vec<String>) -> Policy {
    let mut policy = Policy::default();
    let mut apply = |name: &'static str| {
        let Some(value) = input.get(name) else {
            return;
        };
        match field(name, value) {
            Some(v) => {
                if !policy.0.iter().any(|(key, _)| *key == name) {
                    policy.0.push((name, v));
                }
            }
            None => issues.push(format!("{path}.{name} is invalid")),
        }
    };
    for name in [
        "enabled",
        "force",
        "title",
        "message",
        "minimumSupportedVersion",
        "latestVersion",
        "minimumSupportedBuildNumber",
        "latestBuildNumber",
        "remindAfterHours",
        "storeUrl",
    ] {
        apply(name);
    }
    if path != "appUpdate.android" {
        apply("appStoreId");
    }
    if path == "appUpdate" {
        // Repeated invalid fields retain their original positions in the issue list.
        for name in ["iosStoreUrl", "androidStoreUrl", "storeUrl", "appStoreId"] {
            apply(name);
        }
    }
    policy
}

pub fn parse_app_update_config(input: &Value) -> (Option<Policy>, Vec<String>) {
    if !input.is_object() {
        return (None, vec!["appUpdate payload is not an object".into()]);
    }
    let mut issues = Vec::new();
    let mut base = normalize(input, "appUpdate", &mut issues);
    for platform in ["ios", "android"] {
        let Some(value) = input.get(platform) else {
            continue;
        };
        let path = format!("appUpdate.{platform}");
        if !value.is_object() {
            issues.push(format!("{path} must be an object"));
            continue;
        }
        let child = normalize(value, &path, &mut issues);
        if !child.0.is_empty() {
            base.0.push((
                platform,
                serde_json::value::to_raw_value(&child).expect("normalized policy"),
            ));
        }
    }
    ((!base.0.is_empty()).then_some(base), issues)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Config<'a> {
    env: &'static str,
    api_base_url: &'a str,
    enable_review_login: bool,
    enable_payments: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    stripe_publishable_key: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sentry_dsn: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    force_liquid_glass_border: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    app_update: Option<Policy>,
}

pub fn get_mobile_config(settings: Result<&Settings, Unavailable>) -> Response {
    let Ok(s) = settings else {
        return Response {
            status: 500,
            cache_control: None,
            body: r#"{"message":"Unable to load mobile config"}"#.into(),
            issues: Vec::new(),
        };
    };
    let raw = s
        .mobile_app_update_json
        .as_deref()
        .or(s.mobile_app_update.as_deref());
    let (app_update, mut issues) = match raw {
        None | Some("") => (None, Vec::new()),
        Some(text) => match serde_json::from_str(text) {
            Ok(input) => parse_app_update_config(&input),
            Err(_) => (
                None,
                vec!["mobile-config appUpdate JSON parse failed".into()],
            ),
        },
    };
    let border = s.force_liquid_glass_border.as_deref().and_then(flag);
    if s.force_liquid_glass_border.is_some() && border.is_none() {
        issues.push("mobile-config forceLiquidGlassBorder is invalid".into());
    }
    let config = Config {
        env: environment(s.node_env.as_deref().unwrap_or_default()),
        api_base_url: s.mobile_api_base_url.as_deref().unwrap_or_default(),
        enable_review_login: s
            .enable_review_login
            .as_deref()
            .and_then(flag)
            .unwrap_or(false),
        enable_payments: s.enable_payments.as_deref() == Some("true"),
        stripe_publishable_key: s.stripe_publishable_key.as_deref(),
        sentry_dsn: s.sentry_dsn.as_deref(),
        force_liquid_glass_border: border,
        app_update,
    };
    Response {
        status: 200,
        cache_control: Some("public, max-age=60, stale-while-revalidate=30"),
        body: serde_json::to_string(&config).expect("normalized mobile configuration"),
        issues,
    }
}
