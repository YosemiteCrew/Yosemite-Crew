//! Developer home. Account reads are scoped to a single portal session.
use crate::guard::{self, Screen, Session};
use serde_json::Value;
use std::{collections::BTreeMap, sync::LazyLock};

#[cfg(target_arch = "wasm32")]
mod browser;

pub const PATH: &str = "/developers/home";

#[derive(serde::Deserialize)]
struct Artwork {
    size: u16,
    body: String,
}

fn icon(name: &'static str, pixels: u8, class: &'static str) -> String {
    static ICONS: LazyLock<BTreeMap<String, Artwork>> = LazyLock::new(|| {
        serde_json::from_str(include_str!(
            "../../../apps/frontend/src/app/ui/icons/offlineIcons.json"
        ))
        .expect("bundled icon data")
    });
    let Artwork { size, body } = &ICONS[name];
    let style = if class.is_empty() {
        String::new()
    } else {
        format!(r#" class="{class}""#)
    };
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" aria-hidden="true" role="img"{style} width="{pixels}" height="{pixels}" viewBox="0 0 {size} {size}">{body}</svg>"#
    )
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn greeting(attributes: &Value) -> String {
    let field = |k: &str| attributes[k].as_str().unwrap_or_default();
    let name = format!("{} {}", field("given_name"), field("family_name"));
    match (crate::trim(&name), field("email")) {
        ("", "") => "Developer".into(),
        ("", email) => escape(email),
        (full, _) => escape(full),
    }
}

#[derive(Default)]
pub struct Counts {
    keys: Option<u64>,
    calls: Option<u64>,
}

impl Counts {
    /// Use the browser's date parser and a single observation time.
    pub fn settled(keys: &Value, usage: &Value, now: f64, parse: impl Fn(&str) -> f64) -> Self {
        let keys = keys.as_array().map(|items| {
            items
                .iter()
                .filter(|key| {
                    key["status"] == "active"
                        && key["expiresAt"].as_str().is_none_or(|date| {
                            let end = parse(date);
                            end.is_nan() || end > now
                        })
                })
                .count() as u64
        });
        Self {
            keys,
            calls: usage["callCount"].as_u64(),
        }
    }

    fn action(&self) -> (&'static str, &'static str) {
        if self.keys == Some(0) {
            (
                "You have no active keys yet. Create one to authenticate an integration.",
                "Create an API key",
            )
        } else {
            (
                "Create, review and revoke the keys your integrations authenticate with.",
                "Manage API keys",
            )
        }
    }
}

pub fn desktop(attributes: &Value, counts: &Counts, localize: impl Fn(&u64) -> String) -> String {
    let format_count = |n: Option<u64>| n.map_or_else(|| "—".to_owned(), |v| escape(&localize(&v)));
    let (description, action) = counts.action();
    format!(
        include_str!("home/desktop.html"),
        book = icon("ion:book-outline", 16, ""),
        rocket = icon("ion:rocket-outline", 16, "dev-link-icon"),
        people = icon("ion:people-outline", 16, "dev-link-icon"),
        shield = icon("ion:shield-checkmark-outline", 16, "dev-link-icon"),
        github = icon("ion:logo-github", 16, "dev-link-icon"),
        arrow = icon("ion:arrow-forward", 14, ""),
        name = greeting(attributes),
        keys = format_count(counts.keys),
        calls = format_count(counts.calls),
        description = description,
        action = action
    )
}

fn status(value: &str) -> (&'static str, &'static str) {
    match value {
        "operational" => ("success", "All systems operational"),
        "degraded_performance" => ("warning", "Degraded performance"),
        "partial_outage" => ("danger", "Partial outage"),
        "major_outage" => ("danger", "Major outage"),
        "under_maintenance" => ("warning", "Under maintenance"),
        "incident" => ("danger", "Active incident"),
        _ => ("neutral", "Status unavailable"),
    }
}

pub fn phone(attributes: &Value, platform: &str) -> String {
    let (tone, label) = status(platform);
    format!(
        include_str!("home/phone.html"),
        cube = icon("ion:cube-outline", 15, ""),
        code = icon("ion:code-slash-outline", 15, ""),
        key = icon("ion:key-outline", 15, ""),
        card = icon("ion:card-outline", 15, ""),
        monitor = icon("ion:desktop-outline", 14, "dev-ph-note-icon"),
        name = greeting(attributes),
        tone = tone,
        label = label
    )
}

/// Initial desktop view before the browser evaluates the phone breakpoint.
pub fn ssr(session: Option<&Session>, attributes: impl FnOnce() -> Value) -> String {
    match session.map(|s| guard::decide(Some(PATH), s)) {
        Some(Screen::Developer) => desktop(&attributes(), &Counts::default(), u64::to_string),
        Some(Screen::Rejected) => guard::REJECTION.into(),
        _ => String::new(),
    }
}
