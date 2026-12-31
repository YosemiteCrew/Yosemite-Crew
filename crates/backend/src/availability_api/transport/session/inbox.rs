//! Companion notification list, seen and archive requests.
use super::{
    BodyExt, Bytes, Forward, Full, Method, MobileRegistration, SessionRequests, StorageError,
    Timestamp, message,
};
use crate::availability_api::{Response, transport::JsonResponse};
use crate::due_reminders;
use crate::notification_inbox::{Request, storage};
use postgres::Client;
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

fn with_account<C: std::ops::DerefMut<Target = Client>>(
    session: Session,
    current: impl Fn(&Session) -> Result<Option<MobileRegistration>, StorageError>,
    checkout: impl FnOnce() -> Result<C, StorageError>,
    action: impl FnOnce(&mut Client, &str, &'static str, &dyn Fn() -> bool) -> JsonResponse,
) -> JsonResponse {
    let binding = match current(&session) {
        Ok(Some(binding)) => binding,
        Ok(None) => return message(401, "Authentication required.").into(),
        Err(e) => return Response::from(e).into(),
    };
    let mut db = match checkout() {
        Ok(db) => db,
        Err(e) => return Response::from(e).into(),
    };
    action(
        &mut db,
        &session.app_user_id,
        binding.provider_name(),
        &|| matches!(current(&session), Ok(Some(latest)) if latest == binding),
    )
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
                return message(404, "Not found").into();
            };
            with_account(verified, current, checkout, |db, user, provider, valid| {
                storage::serve(db, user, provider, op, now.0, valid)
                    .unwrap_or_else(|_| message(500, op.failure_text()))
                    .into()
            })
        })
        .await
    }

    pub async fn serve_due_reminders<B, C>(
        &self,
        request: http::Request<B>,
        clock: impl FnOnce() -> Timestamp + Send + 'static,
        current: impl Fn(&Session) -> Result<Option<MobileRegistration>, StorageError> + Send + 'static,
        checkout: impl FnOnce() -> Result<C, StorageError> + Send + 'static,
    ) -> Result<http::Response<Full<Bytes>>, Forward>
    where
        B: BodyExt,
        B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
        C: std::ops::DerefMut<Target = Client>,
    {
        self.authenticated(request, REQUIRE_MOBILE_AUTH, move |input, uri, verified| {
            let path = uri.path().strip_suffix('/').unwrap_or(uri.path());
            if !matches!(input.method, Method::GET | Method::HEAD)
                || !path.eq_ignore_ascii_case(due_reminders::ENDPOINT)
            {
                return message(404, "Not found").into();
            }
            with_account(verified, current, checkout, |db, user, provider, valid| {
                due_reminders::storage::serve(
                    db,
                    user,
                    provider,
                    &input.query,
                    || crate::utc::millis(clock().0),
                    valid,
                )
            })
        })
        .await
    }
}
