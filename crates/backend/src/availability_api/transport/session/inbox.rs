//! Companion notification list, seen and archive requests.
use super::{
    BodyExt, Bytes, Forward, Full, Method, MobileRegistration, SessionRequests, StorageError,
    Timestamp, message,
};
use crate::notification_inbox::{Request, storage};
use yc_auth::{REQUIRE_MOBILE_AUTH, Session};

fn endpoint<'a>(method: &Method, path: &'a str) -> Option<Request<'a>> {
    let path = path.strip_suffix('/').unwrap_or(path);
    let tail = path.strip_prefix("/v1/notification/mobile")?;
    if matches!(*method, Method::GET | Method::HEAD) && tail.is_empty() {
        return Some(Request::List);
    }
    if method != Method::POST {
        return None;
    }
    let (id, action) = tail.strip_prefix('/')?.split_once('/')?;
    if id.is_empty() {
        return None;
    }
    let notification_id = Some(id);
    match action {
        "seen" => Some(Request::Seen { notification_id }),
        "archive" => Some(Request::Archive { notification_id }),
        _ => None,
    }
}

impl SessionRequests {
    pub async fn serve_inbox<B, C>(
        &self,
        request: http::Request<B>,
        now: Timestamp,
        current: impl Fn(&Session) -> Result<Option<MobileRegistration>, StorageError> + Send + 'static,
        checkout: impl FnOnce() -> Result<C, StorageError> + Send + 'static,
    ) -> Result<http::Response<Full<Bytes>>, Forward>
    where
        B: BodyExt,
        B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
        C: std::ops::DerefMut<Target = postgres::Client>,
    {
        self.authenticated(request, REQUIRE_MOBILE_AUTH, move |input, _, verified| {
            let Some(op) = endpoint(&input.method, &input.path) else {
                return message(404, "Not found");
            };
            let binding = match current(&verified) {
                Ok(Some(binding)) => binding,
                Ok(None) => return message(401, "Authentication required."),
                Err(e) => return e.into(),
            };
            let mut db = match checkout() {
                Ok(db) => db,
                Err(e) => return e.into(),
            };
            storage::serve(
                &mut db,
                &verified.app_user_id,
                binding.provider_name(),
                op,
                now.0,
                &|| matches!(current(&verified), Ok(Some(latest)) if latest == binding),
            )
            .unwrap_or_else(|_| message(500, op.failure_text()))
        })
        .await
    }
}
