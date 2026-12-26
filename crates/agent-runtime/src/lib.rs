//! Appointment briefing execution. Run blocking provider calls on a worker.
//! Callers supply scoped storage, clinical tools and a transport with deadlines.
mod provider;
mod runtime;
pub use provider::*;
pub use runtime::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const WORKFLOW: &str = "appointment-briefing";
pub const INSTRUCTIONS: &str = concat!(
    "Summarise one upcoming appointment for the attending practice. Use only the ",
    "supplied tools. Mark anything you cannot read as unavailable, anything absent ",
    "from the record as unknown, and anything the species or visit type rules out ",
    "as not-applicable. Never state a finding without its source."
);

pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    pub permission: &'static str,
}
pub const TOOLS: [Tool; 2] = [
    Tool {
        name: "appointment.read",
        description: "Read one scheduled appointment the actor may already see.",
        permission: "appointment:read",
    },
    Tool {
        name: "patient.history.read",
        description: "Read the companion clinical history for that appointment.",
        permission: "patient:read",
    },
];

#[derive(Debug, Copy, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Code {
    BudgetExceeded,
    Cancelled,
    CapabilityUnsupported,
    ConfigurationInvalid,
    CredentialExpired,
    CredentialRevoked,
    MalformedOutput,
    PermissionDenied,
    ProviderUnavailable,
    UnknownRun,
}
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Error {
    pub code: Code,
    pub retryable: bool,
}
impl From<Code> for Error {
    fn from(code: Code) -> Self {
        Self {
            code,
            retryable: code == Code::ProviderUnavailable,
        }
    }
}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct Source {
    pub kind: String,
    pub id: String,
    pub version: String,
}
#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    Known,
    NotApplicable,
    Unavailable,
    Unknown,
}
#[derive(Serialize, Deserialize, Debug)]
pub struct Section {
    pub heading: String,
    pub state: State,
    pub body: Option<String>,
    pub sources: Vec<Source>,
}
#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Briefing {
    pub appointment_id: String,
    pub sections: Vec<Section>,
}

// ECMAScript WhiteSpace + LineTerminator includes BOM but excludes NEXT LINE.
fn blank(text: &str) -> bool {
    text.chars()
        .all(|c| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace()))
}

/// Require an explicit body (including null), and object-shaped references.
/// Serde's derived struct deserializer alone also accepts positional arrays.
pub fn validate(value: Value) -> Result<Briefing> {
    let malformed = Code::MalformedOutput;
    let sections = value["sections"].as_array().ok_or(malformed)?;
    for section in sections {
        if section.get("body").is_none()
            || !section["sources"]
                .as_array()
                .is_some_and(|s| s.iter().all(Value::is_object))
        {
            return Err(malformed.into());
        }
    }
    let briefing: Briefing = serde_json::from_value(value).map_err(|_| malformed)?;
    if blank(&briefing.appointment_id)
        || briefing.sections.is_empty()
        || briefing
            .sections
            .iter()
            .any(|s| blank(&s.heading) || (s.state == State::Known && s.sources.is_empty()))
    {
        return Err(malformed.into());
    }
    Ok(briefing)
}
