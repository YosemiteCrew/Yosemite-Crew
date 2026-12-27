//! Public site responses. Reuse SiteClient for uncached HTTPS reads.
mod client;
pub use client::SiteClient;
mod desktop;
mod stats;

use crate::platform_status::{self, decode, upstream};
use http::{Method, Request, Response, header};
use serde_json::{Value, json};
use std::cmp::Ordering;

const CACHE: &str = "public, s-maxage=300, stale-while-revalidate=300, max-age=0, must-revalidate";
const NO_STORE: &str = "no-store";
const USERS: &str = "/api/community/cloud-users";
const RELEASES: &str = "/api/community/github-releases";
const DOWNLOAD: &str = "/api/community/desktop-download";
const RELEASE_PAGE: &str =
    "https://api.github.com/repos/YosemiteCrew/Yosemite-Crew/releases?per_page=100";
const MEMBERS: &str = "/api/community/discord-members";
const STATS: &str = "/api/community/github-stats";
const HEALTH: &str = "/api/health";

type Reply = Response<Vec<u8>>;

pub struct Site<'a> {
    pub revision: Option<&'a str>,
    pub revision_source: Option<&'a str>,
    /// Use the same collation as the site when reporting rejected parameter names.
    pub compare: &'a (dyn Fn(&str, &str) -> Ordering + Sync),
}

fn json_response(status: u16, cache: &'static str, body: Value) -> Reply {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, cache)
        .body(body.to_string().into_bytes())
        .expect("fixed site response headers")
}

fn repository(url: &'static str) -> Request<()> {
    Request::get(url)
        .header(header::ACCEPT, "application/vnd.github+json")
        .header(
            header::USER_AGENT,
            "YosemiteCrew-Web (https://www.yosemitecrew.com, 1.0)",
        )
        .body(())
        .expect("fixed repository request")
}

fn release_fields(value: &Value) -> Value {
    Value::Object(
        ["tag_name", "html_url", "name", "published_at"]
            .into_iter()
            .filter_map(|k| value.get(k).map(|v| (k.to_owned(), v.clone())))
            .collect(),
    )
}

fn releases(list: bool, value: Value) -> Reply {
    if list {
        let entries = value
            .as_array()
            .filter(|rows| !rows.is_empty() && !rows.iter().any(Value::is_null));
        let Some(rows) = entries else {
            return json_response(200, NO_STORE, json!([]));
        };
        return json_response(
            200,
            CACHE,
            Value::Array(rows.iter().map(release_fields).collect()),
        );
    }
    let missing = match &value["tag_name"] {
        Value::Null => true,
        Value::Bool(v) => !v,
        Value::Number(v) => v.as_f64() == Some(0.0),
        Value::String(v) => v.is_empty(),
        _ => false,
    };
    if missing {
        json_response(200, NO_STORE, Value::Null)
    } else {
        json_response(200, CACHE, release_fields(&value))
    }
}

impl Site<'_> {
    fn reject(&self, query: &str, list: bool) -> Option<Reply> {
        if query.is_empty() || (list && query == "list=1") {
            return None;
        }
        let mut keys = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut allowed = false;
        for (key, value) in form_urlencoded::parse(query.as_bytes()) {
            if list && key == "list" && value == "1" && !allowed {
                allowed = true;
            } else if seen.insert(key.clone()) {
                keys.push(key);
            }
        }
        let error = if keys.is_empty() {
            "Unsupported query string".to_owned()
        } else {
            keys.sort_by(|l, r| (self.compare)(l, r));
            format!("Unsupported query parameter: {}", keys.join(", "))
        };
        Some(json_response(400, NO_STORE, json!({"error":error})))
    }

    fn health(&self) -> Reply {
        let sha = self
            .revision
            .map(|s| s.trim_matches(yc_shared::ecma_whitespace))
            .filter(|s| !s.is_empty());
        json_response(
            200,
            "no-store, no-cache, must-revalidate",
            json!({
                "status":"ok","buildSha":sha,"buildShaSource":self.revision_source.unwrap_or("unavailable")
            }),
        )
    }

    /// Return unmatched requests to the router, including methods other than GET and HEAD.
    pub async fn read<B, F, E>(
        &self,
        request: &Request<B>,
        now_ms: i64,
        fetch_uncached: impl Fn(Request<()>) -> F,
    ) -> Option<Reply>
    where
        F: Future<Output = Result<Reply, E>>,
    {
        if !matches!(*request.method(), Method::GET | Method::HEAD) {
            return None;
        }
        let path = request.uri().path();
        let query = request.uri().query().unwrap_or_default();
        let mut result = match path {
            HEALTH => self.health(),
            platform_status::PATH => platform_status::get(fetch_uncached).await,
            MEMBERS => members(fetch_uncached).await,
            USERS | STATS | RELEASES | DOWNLOAD => {
                if let Some(error) = self.reject(query, path == RELEASES) {
                    error
                } else if path == DOWNLOAD {
                    desktop::redirect(fetch_uncached).await
                } else if path == USERS {
                    let info = decode(
                        fetch_uncached(upstream("https://admin.yosemitecrew.com/api/cloud-users"))
                            .await,
                    );
                    let count = info["totalUsers"].as_f64().map(stats::count);
                    json_response(
                        200,
                        if count.is_some() { CACHE } else { NO_STORE },
                        json!({
                            "totalUsers": count, "latestSignupAt":info["latestSignupAt"].as_str()
                        }),
                    )
                } else if path == STATS {
                    stats::read(now_ms, fetch_uncached).await
                } else {
                    let list = query == "list=1";
                    let target = if list {
                        RELEASE_PAGE
                    } else {
                        "https://api.github.com/repos/YosemiteCrew/Yosemite-Crew/releases/latest"
                    };
                    releases(list, decode(fetch_uncached(repository(target)).await))
                }
            }
            _ => return None,
        };
        if request.method() == Method::HEAD {
            result.body_mut().clear();
        }
        Some(result)
    }
}

async fn members<F, E>(fetch: impl Fn(Request<()>) -> F) -> Reply
where
    F: Future<Output = Result<Reply, E>>,
{
    for url in [
        "https://discord.com/api/v10/invites/SwM6mX85KD?with_counts=true&with_expiration=true",
        "https://discord.com/api/v10/invites/yosemitecrew?with_counts=true&with_expiration=true",
    ] {
        let mut request = upstream(url);
        request.headers_mut().insert(
            header::USER_AGENT,
            header::HeaderValue::from_static("DiscordBot (https://www.yosemitecrew.com, 1.0)"),
        );
        let invite = decode(fetch(request).await);
        if let Some(n) = invite["approximate_member_count"].as_f64() {
            return json_response(
                200,
                "public, max-age=300, stale-while-revalidate=300",
                json!({"discordMembers":stats::count(n)}),
            );
        }
    }
    json_response(200, NO_STORE, json!({"discordMembers":null}))
}
