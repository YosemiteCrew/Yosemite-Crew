//! HTTP request and response handling for practitioner availability.
pub mod developer;
pub mod session;

use super::{Request, Response, Storage, Timestamp, WebAuth, handle, message};
use bytes::Bytes;
use http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use http_body_util::{BodyExt, Full, Limited};
use percent_encoding::percent_decode_str;
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::error::Error;

const MAX_BODY_BYTES: usize = 100 * 1024;

fn decode_path(raw: &str) -> Option<Cow<'_, str>> {
    for (i, _) in raw.match_indices('%') {
        let pair = raw.as_bytes().get(i + 1..i + 3)?;
        if !pair.iter().all(u8::is_ascii_hexdigit) || pair.eq_ignore_ascii_case(b"2f") {
            return None;
        }
    }
    let decoded = percent_decode_str(raw).decode_utf8().ok()?;
    if decoded.contains('\\') || decoded.chars().any(char::is_control) {
        return None;
    }
    Some(decoded)
}

fn filters(raw: &str, repeated_values: bool) -> Value {
    let mut params = Map::new();
    for (key, value) in form_urlencoded::parse(raw.as_bytes()) {
        let next = Value::String(value.into_owned());
        match params.entry(key.into_owned()) {
            serde_json::map::Entry::Vacant(slot) => {
                slot.insert(next);
            }
            serde_json::map::Entry::Occupied(mut slot) => {
                let current = slot.get_mut();
                if !repeated_values {
                    *current = Value::Null;
                } else if let Value::Array(values) = current {
                    values.push(next);
                } else {
                    *current = Value::Array(vec![current.take(), next]);
                }
            }
        }
    }
    Value::Object(params)
}

fn json_input(headers: &HeaderMap, bytes: &[u8]) -> Result<Value, Response> {
    let invalid = || message(500, "Internal server error.");
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    let mut content_types = headers.get_all(header::CONTENT_TYPE).iter();
    let media = content_types
        .next()
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if content_types.next().is_some() {
        return Err(invalid());
    }
    let mut parts = media.split(';').map(str::trim);
    if !parts
        .next()
        .is_some_and(|s| s.eq_ignore_ascii_case("application/json"))
    {
        return Ok(Value::Null);
    }
    for (key, value) in parts.filter_map(|s| s.split_once('=')) {
        if key.trim().eq_ignore_ascii_case("charset")
            && !value.trim().trim_matches('"').eq_ignore_ascii_case("utf-8")
        {
            return Err(invalid());
        }
    }
    if headers
        .get_all(header::CONTENT_ENCODING)
        .iter()
        .any(|v| !v.as_bytes().eq_ignore_ascii_case(b"identity"))
    {
        return Err(invalid());
    }
    match serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)) {
        Ok(v @ (Value::Object(_) | Value::Array(_))) => Ok(v),
        _ => Err(invalid()),
    }
}

/// Routes that already have a JSON body can keep its original field order.
pub struct JsonResponse {
    pub status: u16,
    pub body: String,
}

impl From<Response> for JsonResponse {
    fn from(result: Response) -> Self {
        Self {
            status: result.status,
            body: result.body.to_string(),
        }
    }
}

fn encode(result: impl Into<JsonResponse>, head: bool) -> http::Response<Full<Bytes>> {
    let result = result.into();
    let bytes = Bytes::from(result.body);
    let length = bytes.len();
    let mut response = http::Response::new(Full::new(if head { Bytes::new() } else { bytes }));
    *response.status_mut() =
        StatusCode::from_u16(result.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    response
}

struct Input<A> {
    method: Method,
    path: String,
    query: Value,
    body: Value,
    organisations: Vec<HeaderValue>,
    auth: A,
}

impl<A> Input<A> {
    fn request(&self, now: Timestamp) -> Request<'_> {
        Request {
            method: if self.method == Method::HEAD {
                "GET"
            } else {
                self.method.as_str()
            },
            path: &self.path,
            query: &self.query,
            body: &self.body,
            now,
        }
    }
}

async fn read<B, A>(
    request: http::Request<B>,
    session: impl FnOnce(&HeaderMap) -> Result<A, Response>,
) -> Result<Input<A>, Response>
where
    B: BodyExt,
    B::Error: Into<Box<dyn Error + Send + Sync>>,
{
    let (parts, stream) = request.into_parts();
    let bytes = Limited::new(stream, MAX_BODY_BYTES)
        .collect()
        .await
        .map_err(|_| message(500, "Internal server error."))?
        .to_bytes();
    let body = json_input(&parts.headers, &bytes)?;
    let auth = session(&parts.headers)?;
    let path = decode_path(parts.uri.path()).ok_or_else(|| message(400, "Invalid path"))?;
    Ok(Input {
        method: parts.method,
        query: filters(
            parts.uri.query().unwrap_or_default(),
            crate::practice_search::Route::parse(&path).is_some()
                || crate::dashboard_metrics::Metric::route(&path).is_some(),
        ),
        path: path.into_owned(),
        body,
        organisations: parts
            .headers
            .get_all("x-org-id")
            .iter()
            .take(2)
            .cloned()
            .collect(),
        auth,
    })
}

/// Handle one incoming request with its own practitioner context.
pub async fn serve<B, A>(
    request: http::Request<B>,
    now: Timestamp,
    session: impl FnOnce(&HeaderMap) -> Result<A, Response>,
    store: &mut impl Storage,
) -> http::Response<Full<Bytes>>
where
    B: BodyExt,
    B::Error: Into<Box<dyn Error + Send + Sync>>,
    A: WebAuth,
{
    let head = request.method() == Method::HEAD;
    let result = match read(request, session).await {
        Ok(input) => handle(input.request(now), &input.auth, store),
        Err(error) => error,
    };
    encode(result, head)
}

/// The identity and product profile supplied by the session provider.
pub struct VerifiedSession {
    pub principal: super::persistence::identity::Principal,
    pub auth_profile: Option<String>,
}

/// Resolve practice membership and the requested availability on one connection.
pub async fn serve_postgres<B, C>(
    request: http::Request<B>,
    now: Timestamp,
    session: impl FnOnce(&HeaderMap) -> Result<Option<VerifiedSession>, Response>,
    checkout: impl FnOnce() -> Result<C, super::StorageError> + Send + 'static,
) -> http::Response<Full<Bytes>>
where
    B: BodyExt,
    B::Error: Into<Box<dyn Error + Send + Sync>>,
    C: std::ops::DerefMut<Target = postgres::Client>,
{
    let head = request.method() == Method::HEAD;
    let resolve = |headers: &HeaderMap| {
        let session = session(headers)?.ok_or_else(|| message(401, "Authentication required"))?;
        if session.auth_profile.as_deref() != Some("pims_web") {
            return Err(message(403, "Session not valid for this resource"));
        }
        Ok(session.principal)
    };
    let result = match read(request, resolve).await {
        Err(error) => error,
        Ok(input) => tokio::task::spawn_blocking(move || match checkout() {
            Ok(mut client) => super::persistence::web(
                &mut client,
                input.request(now),
                &input.auth,
                &input.organisations,
                None,
            ),
            Err(error) => error.into(),
        })
        .await
        .unwrap_or_else(|_| message(500, "Internal server error.")),
    };
    encode(result, head)
}
