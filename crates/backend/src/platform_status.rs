//! Server-side platform status used by the footer, navigation and phone views.
use http::{Request, Response, header};
use serde_json::{Value, json};

pub const PATH: &str = "/api/platform-status";
const STATUS: &str = "https://api.openstatus.dev/public/status/yosemite-crew";
const SUMMARY: &str = "https://yosemite-crew.openstatus.dev/api/status/summary.json";

pub(super) fn upstream(url: &'static str) -> Request<()> {
    Request::get(url)
        .header(header::ACCEPT, "application/json")
        .body(())
        .expect("fixed status request")
}

pub(super) fn decode<E>(result: Result<Response<Vec<u8>>, E>) -> Value {
    let Ok(response) = result else {
        return Value::Null;
    };
    if !response.status().is_success() {
        return Value::Null;
    }
    let bytes = response.body();
    let data = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    serde_json::from_str(&String::from_utf8_lossy(data)).unwrap_or_default()
}

/// The host must bypass its response cache for both reads. Cache only the
/// combined answer, so a failed lookup is retried on the next request.
pub async fn get<F, E>(fetch_uncached: impl Fn(Request<()>) -> F) -> Response<Vec<u8>>
where
    F: Future<Output = Result<Response<Vec<u8>>, E>>,
{
    let (report, summary) = tokio::join!(
        fetch_uncached(upstream(STATUS)),
        fetch_uncached(upstream(SUMMARY))
    );
    let report = decode(report);
    let summary = decode(summary);
    let monitored = summary["components"]
        .as_array()
        .is_some_and(|items| !items.is_empty());
    let (status, cache) = match report["status"].as_str() {
        None => ("unknown", false),
        Some("operational") if !monitored => ("unknown", !summary.is_null()),
        Some(status) => (status, true),
    };
    let policy = if cache {
        "public, max-age=60, stale-while-revalidate=60"
    } else {
        "no-store"
    };
    Response::builder()
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, policy)
        .body(json!({ "status": status }).to_string().into_bytes())
        .expect("fixed platform status headers")
}
