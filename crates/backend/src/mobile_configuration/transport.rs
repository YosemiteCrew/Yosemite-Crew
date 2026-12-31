//! HTTP responses for mobile build settings.
use super::{Settings, Unavailable, get_mobile_config};
use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
use bytes::Bytes;
use http::{HeaderMap, Method, Request, Response, StatusCode, header};
use sha1::{Digest, Sha1};

const PATH: &str = "/v1/mobile-config";
const ALLOW: &str = "GET,HEAD";

fn matches_path(path: &str) -> bool {
    let base = path.trim_end_matches('/');
    path.len() - base.len() <= 2 && base.eq_ignore_ascii_case(PATH)
}

// Keep the weak HTTP validator stable across releases.
fn weak_tag(body: &[u8]) -> String {
    let hash = STANDARD_NO_PAD.encode(Sha1::digest(body));
    format!("W/\"{:x}-{hash}\"", body.len())
}

fn fresh(headers: &HeaderMap, tag: &str) -> bool {
    if headers
        .get_all(header::IF_MODIFIED_SINCE)
        .iter()
        .any(|v| !v.is_empty())
        || headers.get_all(header::CACHE_CONTROL).iter().any(|v| {
            v.as_bytes()
                .split(|&b| b == b',')
                .any(|directive| directive.trim_ascii() == b"no-cache")
        })
    {
        return false;
    }

    let values = headers.get_all(header::IF_NONE_MATCH);
    if values.iter().eq(["*"]) {
        return true;
    }
    values.iter().any(|v| {
        v.to_str().is_ok_and(|s| {
            s.split(',').any(|part| {
                let item = part.trim_matches(' ');
                item == tag
                    || tag.strip_prefix("W/") == Some(item)
                    || item.strip_prefix("W/") == Some(tag)
            })
        })
    })
}

/// Leave unmatched requests to the enclosing router without loading settings.
pub fn serve<'a, B>(
    request: &Request<B>,
    load: impl FnOnce() -> Result<&'a Settings, Unavailable>,
    report: impl FnOnce(&[String]),
) -> Option<Response<Bytes>> {
    if !matches_path(request.uri().path()) {
        return None;
    }
    let method = request.method();
    let mut reply = Response::builder();
    let (status, policy, content_type, body) = match *method {
        Method::OPTIONS => {
            reply = reply.header(header::ALLOW, ALLOW);
            (
                200,
                "no-store",
                "text/html; charset=utf-8",
                Bytes::from_static(ALLOW.as_bytes()),
            )
        }
        Method::GET | Method::HEAD => {
            let config = get_mobile_config(load());
            if !config.issues.is_empty() {
                report(&config.issues);
            }
            (
                config.status,
                config.cache_control.unwrap_or("no-store"),
                "application/json; charset=utf-8",
                Bytes::from(config.body),
            )
        }
        _ => return None,
    };
    let tag = weak_tag(&body);
    reply = reply
        .header(header::CACHE_CONTROL, policy)
        .header(header::ETAG, &tag);
    let response = if status == 200 && method != Method::OPTIONS && fresh(request.headers(), &tag) {
        reply.status(StatusCode::NOT_MODIFIED).body(Bytes::new())
    } else {
        reply
            .status(status)
            .header(header::CONTENT_TYPE, content_type)
            .header(header::CONTENT_LENGTH, body.len())
            .body(if method == Method::HEAD {
                Bytes::new()
            } else {
                body
            })
    };
    Some(response.expect("valid mobile configuration response"))
}
