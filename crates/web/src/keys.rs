//! Developer key list and creation form.
use crate::{OPS, trim};
use serde::{Deserialize, Serialize};

#[cfg(target_arch = "wasm32")]
mod browser;

pub const PATH: &str = "/v1/developers/api-keys";
pub const LIMIT_MESSAGE: &str =
    "You already have 25 active API keys. Revoke one before creating another.";

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Environment {
    #[default]
    Live,
    Test,
}

impl Environment {
    pub fn label(self) -> &'static str {
        match self {
            Self::Live => "Live",
            Self::Test => "Test",
        }
    }
}

#[derive(Default)]
pub struct Dropdown {
    pub selected: Environment,
    pub highlighted: Option<Environment>,
}

impl Dropdown {
    pub fn open_form(guided: bool) -> (Self, &'static str) {
        let mut menu = Self::default();
        if guided {
            menu.selected = Environment::Test;
            let scope = OPS
                .iter()
                .find(|op| op.id == "listAppointments")
                .map_or("", |op| op.scope);
            return (menu, scope);
        }
        (menu, "")
    }

    pub fn choose(&mut self, value: Environment) {
        self.selected = value;
        self.highlighted = None;
    }

    pub fn key(&mut self, key: &str) -> bool {
        use Environment::{Live, Test};
        self.highlighted = match (key, self.highlighted) {
            ("Escape", _) => None,
            (" " | "Enter", Some(value)) => {
                self.choose(value);
                return true;
            }
            (" " | "Enter" | "ArrowDown" | "ArrowUp", None) => Some(self.selected),
            ("Home", Some(_)) | ("ArrowDown" | "ArrowUp", Some(Test)) => Some(Live),
            ("End", Some(_)) | ("ArrowDown" | "ArrowUp", Some(Live)) => Some(Test),
            _ => return false,
        };
        true
    }
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Draft {
    name: String,
    environment: Environment,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    scopes: Vec<String>,
}

impl Draft {
    pub fn new(name: &str, environment: Environment, scopes: &str) -> Option<Self> {
        let name = trim(name);
        if name.is_empty() || name.encode_utf16().count() > 100 {
            return None;
        }
        Some(Self {
            name: name.into(),
            environment,
            scopes: scopes
                .split(',')
                .map(trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect(),
        })
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub id: String,
    pub name: String,
    pub prefix: String,
    pub last4: String,
    pub environment: Environment,
    pub status: String,
    pub expires_at: Option<String>,
    pub last_used_at: Option<String>,
    pub created_at: String,
}

impl Row {
    pub fn revocable(&self) -> bool {
        self.status == "active"
    }

    pub fn display_status(&self, now: f64, parse: impl FnOnce(&str) -> f64) -> &str {
        if self.revocable()
            && let Some(expiry) = self.expires_at.as_deref().filter(|s| !s.is_empty())
            && parse(expiry) <= now
        {
            "expired"
        } else {
            &self.status
        }
    }
}
