//! HTTP access to practice data and the developer's current usage.
use super::{Bytes, Full, HeaderMap, Method, Response, Timestamp, encode, message, read};
use crate::availability_api::{
    Request, StorageError, data,
    persistence::developer::{Read, dispatch, failed},
};
use crate::developer_meter as meter;
use http_body_util::BodyExt;
use std::{num::NonZeroU16, sync::Arc};
use tokio::sync::Semaphore;
use yc_shared::ecma_whitespace;

struct Presented {
    value: String,
    practice: Option<String>,
}

fn single<'a>(headers: &'a HeaderMap, name: &'static str) -> Result<Option<&'a str>, Response> {
    let invalid = || message(400, "Invalid request headers");
    let mut values = headers.get_all(name).iter();
    let value = values
        .next()
        .map(|v| v.to_str().map_err(|_| invalid()))
        .transpose()?;
    if values.next().is_some() {
        return Err(invalid());
    }
    Ok(value)
}

fn presented(headers: &HeaderMap) -> Result<Presented, Response> {
    let auth = single(headers, "authorization")?;
    let alternate = single(headers, "x-api-key")?;
    let key = auth
        .and_then(|v| v.strip_prefix("Bearer "))
        .or(alternate)
        .map(|v| v.trim_matches(ecma_whitespace))
        .filter(|v| !v.is_empty())
        .ok_or_else(|| message(401, "Missing API key"))?;
    Ok(Presented {
        value: key.to_owned(),
        practice: single(headers, "x-org-id")?.map(String::from),
    })
}

enum Endpoint {
    Usage,
    Organizations,
    Appointments,
    Appointment,
}

fn endpoint(path: &str) -> Option<Endpoint> {
    let path = path.strip_suffix('/').unwrap_or(path);
    let mut parts = path.strip_prefix('/')?.split('/');
    if !parts.next()?.eq_ignore_ascii_case("v1") || !parts.next()?.eq_ignore_ascii_case("developer")
    {
        return None;
    }
    let route = parts.next()?;
    let item = parts.next();
    if parts.next().is_some() {
        return None;
    }
    if route.eq_ignore_ascii_case("appointments") {
        return match item {
            Some("") => None,
            Some(_) => Some(Endpoint::Appointment),
            None => Some(Endpoint::Appointments),
        };
    }
    if item.is_some() {
        return None;
    }
    if route.eq_ignore_ascii_case("organizations") {
        Some(Endpoint::Organizations)
    } else if route.eq_ignore_ascii_case("usage") {
        Some(Endpoint::Usage)
    } else {
        None
    }
}

fn handle(
    db: &mut postgres::Client,
    req: Request<'_>,
    action: Endpoint,
    presented: Presented,
    digest: &Digest,
) -> Response {
    let Some(now) = req.now.system_time() else {
        return failed();
    };
    let verified = meter::verify(db, &presented.value, now, digest);
    drop(presented.value);
    let identity = match verified {
        Ok(Some(key)) => key,
        Ok(None) => return message(401, "Invalid or expired API key"),
        Err(_) => return failed(),
    };
    let owner = identity.owner();
    if matches!(action, Endpoint::Usage) {
        return meter::get_usage(db, &identity, None, now)
            .map(data)
            .unwrap_or_else(|_| failed());
    }
    // A repeated read after a concurrent edit must count as one request.
    match meter::increment_and_check(db, &identity, now) {
        Ok(usage) if usage.allowed => {}
        Ok(_) => {
            return message(
                429,
                "Monthly API quota exceeded. Upgrade to Pro to continue.",
            );
        }
        Err(_) => return failed(),
    }
    if matches!(action, Endpoint::Organizations) {
        return dispatch(db, &req, owner, Read::Organizations);
    }
    if !identity
        .scopes()
        .iter()
        .any(|s| s == "*" || s == "appointments:read")
    {
        return message(403, "Insufficient scope for this API key");
    }
    let task = if matches!(action, Endpoint::Appointment) {
        let path = req.path.strip_suffix('/').unwrap_or(req.path);
        Read::Appointment(path.rsplit('/').next().unwrap_or_default())
    } else {
        Read::Appointments(presented.practice.as_deref())
    };
    dispatch(db, &req, owner, task)
}

type Digest = dyn Fn(&str) -> Option<[u8; 32]> + Send + Sync;
type Reply = http::Response<Full<Bytes>>;

pub struct DeveloperRequests {
    digest: Arc<Digest>,
    slots: Arc<Semaphore>,
}
impl DeveloperRequests {
    pub fn new(
        digest: impl Fn(&str) -> Option<[u8; 32]> + Send + Sync + 'static,
        capacity: NonZeroU16,
    ) -> Self {
        Self {
            digest: Arc::new(digest),
            slots: Arc::new(Semaphore::new(usize::from(capacity.get()))),
        }
    }

    /// Leave other routes and their request bodies to the caller.
    pub async fn route<B, C>(
        &self,
        request: http::Request<B>,
        now: Timestamp,
        checkout: impl FnOnce() -> Result<C, StorageError> + Send + 'static,
    ) -> Result<Reply, Box<http::Request<B>>>
    where
        B: BodyExt,
        B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
        C: std::ops::DerefMut<Target = postgres::Client>,
    {
        let head = request.method() == Method::HEAD;
        let action = match endpoint(request.uri().path()) {
            Some(endpoint) if head || request.method() == Method::GET => endpoint,
            _ => return Err(Box::new(request)),
        };
        let input = match read(request, presented).await {
            Ok(input) => input,
            Err(response) => return Ok(encode(response, head)),
        };
        let digest = Arc::clone(&self.digest);
        let permit = Arc::clone(&self.slots)
            .acquire_owned()
            .await
            .expect("request semaphore remains open");
        let response = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let Ok(mut db) = checkout() else {
                return failed();
            };
            let super::Input {
                path,
                query,
                body,
                auth,
                ..
            } = input;
            let req = Request {
                method: "GET",
                path: &path,
                query: &query,
                body: &body,
                now,
            };
            handle(&mut db, req, action, auth, digest.as_ref())
        })
        .await
        .unwrap_or_else(|_| failed());
        Ok(encode(response, head))
    }
}
