//! Developer account reads and billing handoffs.
use crate::{
    billing::Action,
    guard::{self, Screen, Session},
    keys,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[cfg(target_arch = "wasm32")]
pub(crate) mod browser;
mod session;
pub use session::{Endpoint, Outbound};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scope {
    user_id: String,
    practice_id: Option<String>,
    epoch: u64,
}
impl Scope {
    pub fn current(snapshot: &str) -> Option<Self> {
        let session: Session = serde_json::from_str(snapshot).ok()?;
        let scope: Self = serde_json::from_str(snapshot).ok()?;
        (!scope.user_id.trim().is_empty()
            && guard::decide(Some(guard::MCP), &session) == Screen::Developer)
            .then_some(scope)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum Operation {
    Keys,
    KeyTable,
    Issue(keys::Draft),
    Revoke(String),
    Usage(Option<String>),
    Subscription,
    Status,
    Handoff(Action),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub method: &'static str,
    pub path: String,
    pub credentials: &'static str,
    pub timeout_ms: Option<u32>,
    pub body: Option<Value>,
    pub allow_refresh_replay: bool,
}

#[derive(PartialEq, Eq, Debug)]
pub enum Failure {
    Malformed,
    KeyLimit,
    Denied,
    Unsaved,
    Transport,
}
impl Failure {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Unsaved => {
                "Your session was refreshed. Review your unsaved changes and save again."
            }
            Self::Malformed => "Invalid account response",
            Self::KeyLimit => keys::LIMIT_MESSAGE,
            Self::Denied => "Developer session unavailable",
            Self::Transport => "Account request failed",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyStatus {
    pub status: String,
    pub expires_at: Option<String>,
}

/// Keep optional billing fields intact, including explicit nulls.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub call_count: u64,
    #[serde(flatten)]
    pub details: serde_json::Map<String, Value>,
}

#[derive(Deserialize, Serialize)]
pub struct Subscription {
    pub plan: String,
    pub status: String,
    #[serde(flatten)]
    pub details: serde_json::Map<String, Value>,
}

pub enum Reply {
    Keys(Vec<KeyStatus>),
    KeyTable(Vec<keys::Row>),
    Issued(String),
    Revoked,
    Usage(Usage),
    Subscription(Subscription),
    Status(String),
    Destination(String),
}
impl Reply {
    pub fn for_view(self) -> String {
        match self {
            Self::Keys(items) => json!(items).to_string(),
            Self::KeyTable(rows) => json!(rows).to_string(),
            Self::Issued(value) => value,
            Self::Revoked => String::new(),
            Self::Subscription(v) => json!(v).to_string(),
            Self::Usage(v) => json!(v).to_string(),
            Self::Status(status) => json!({"status":status}).to_string(),
            Self::Destination(url) => url,
        }
    }
}
impl Operation {
    fn method(&self) -> &'static str {
        match self {
            Self::Handoff(_) | Self::Issue(_) => "POST",
            Self::Revoke(_) => "DELETE",
            _ => "GET",
        }
    }

    fn replayable(&self) -> bool {
        self.method() == "GET" && *self != Self::Status
    }

    pub fn request(&self, origin: &url::Origin) -> Result<Request, Failure> {
        let mut body = None;
        let path = match self {
            Self::Keys | Self::KeyTable => keys::PATH.into(),
            Self::Issue(draft) => {
                body = Some(json!(draft));
                keys::PATH.into()
            }
            Self::Revoke(id) => {
                if matches!(id.as_str(), "" | "." | "..")
                    || crate::trim(id) != id
                    || id.chars().any(char::is_control)
                {
                    return Err(Failure::Denied);
                }
                format!("{}/{}", keys::PATH, crate::encode(id))
            }
            Self::Subscription => "/v1/developers/billing".into(),
            Self::Status => "/api/platform-status".into(),
            Self::Usage(period) => {
                let mut path = String::from("/v1/developers/usage");
                if let Some(s) = period.as_ref().filter(|s| !s.is_empty()) {
                    path.push_str("?period=");
                    path.push_str(&crate::encode(s));
                }
                path
            }
            Self::Handoff(action) => {
                let host = origin.ascii_serialization();
                if !session::allowed(origin) {
                    return Err(Failure::Denied);
                }
                let path = format!("{host}{}", crate::billing::PATH);
                match action {
                    Action::Checkout => {
                        body = Some(
                            json!({"successUrl":format!("{path}?upgraded=1"),"cancelUrl":path}),
                        );
                        "/v1/developers/billing/checkout".into()
                    }
                    Action::Portal => {
                        body = Some(json!({"returnUrl":path}));
                        "/v1/developers/billing/portal".into()
                    }
                }
            }
        };
        let public = *self == Self::Status;
        Ok(Request {
            method: self.method(),
            path,
            credentials: if public { "same-origin" } else { "include" },
            timeout_ms: (!public).then_some(60000),
            allow_refresh_replay: self.replayable(),
            body,
        })
    }
    pub fn decode(&self, mut raw: Value) -> Result<Reply, Failure> {
        let data = raw.get_mut("data").map(Value::take).unwrap_or_default();
        match self {
            Self::KeyTable if data.is_null() => Ok(Reply::KeyTable(vec![])),
            Self::KeyTable => serde_json::from_value(data)
                .map(Reply::KeyTable)
                .map_err(|_| Failure::Malformed),
            Self::Issue(_) => match raw.get_mut("apiKey").map(Value::take) {
                Some(Value::String(value)) if !value.is_empty() => Ok(Reply::Issued(value)),
                _ => Err(Failure::Malformed),
            },
            Self::Revoke(_) => Ok(Reply::Revoked),
            Self::Keys if data.is_null() => Ok(Reply::Keys(vec![])),
            Self::Keys => serde_json::from_value(data)
                .map(Reply::Keys)
                .map_err(|_| Failure::Malformed),
            Self::Usage(_) => serde_json::from_value(data)
                .map(Reply::Usage)
                .map_err(|_| Failure::Malformed),
            Self::Subscription => serde_json::from_value(data)
                .map(Reply::Subscription)
                .map_err(|_| Failure::Malformed),
            Self::Status => Ok(Reply::Status(
                raw["status"].as_str().unwrap_or("unknown").into(),
            )),
            Self::Handoff(action) => data["url"]
                .as_str()
                .and_then(|s| action.destination(s))
                .map(Reply::Destination)
                .ok_or(Failure::Denied),
        }
    }
    /// Delay before the next attempt, in milliseconds. Entropy comes from the host.
    pub fn retry(
        &self,
        attempt: u32,
        status: Option<u16>,
        timeout: bool,
        after: &str,
        entropy: u32,
    ) -> Option<f64> {
        if !self.replayable()
            || attempt >= 3
            || !status.map_or(timeout, |n| matches!(n, 429 | 500 | 502 | 503 | 504))
        {
            return None;
        }
        let raw = crate::trim(after);
        let digits = raw.strip_prefix(['+', '-']).unwrap_or(raw);
        let digits = &digits[..digits.bytes().take_while(u8::is_ascii_digit).count()];
        if let Ok(seconds) = digits.parse::<f64>()
            && seconds.is_finite()
            && (!raw.starts_with('-') || seconds == 0.)
        {
            return Some((seconds * 1000.).min(15000.));
        }
        Some(600. * (f64::from(1 << attempt) + f64::from(entropy) / 4294967296.))
    }
}
