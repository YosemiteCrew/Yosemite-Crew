//! Request handling for the signed-in user's portal, practice and companion app.
mod feedback;
mod inbox;
mod portal;

use super::{Bytes, Full, HeaderMap, Method, Response, Timestamp, encode, message, read};
use crate::availability_api::{
    StorageError,
    persistence::{NameOrder, identity::Principal, web},
};
use http_body_util::BodyExt;
use std::{num::NonZeroU16, sync::Arc};
use tokio::sync::Semaphore;
use yc_auth::{Context, Grace, Outcome, Primary, Provider, REQUIRE_WEB_AUTH, Session, guard};

/// The host must pass this outcome to the provider's error handler.
pub struct Forward {
    pub error: yc_auth::Error,
    pub headers: HeaderMap,
}

#[derive(PartialEq, Eq)]
pub struct Registration {
    pub provider: Provider,
    pub generation: u64,
}

impl Registration {
    fn provider_name(&self) -> &'static str {
        provider_name(&self.provider)
    }
}

fn provider_name(provider: &Provider) -> &'static str {
    match provider {
        Provider::Cognito => "cognito",
        Provider::Firebase => "firebase",
        Provider::SuperTokens => "supertokens",
    }
}

pub use Registration as MobileRegistration;
pub use SessionRequests as StaffRequests;

pub struct SessionRequests {
    primary: Arc<dyn Primary + Send>,
    grace: Option<Arc<Grace>>,
    slots: Arc<Semaphore>,
    name_order: Option<Arc<NameOrder>>,
}

fn principal(session: Session) -> Principal {
    match session.provider {
        Provider::SuperTokens => Principal::SuperTokens {
            user_id: session.app_user_id,
            recipe_user_id: session.provider_user_id,
            verified_email: session
                .email
                .filter(|_| session.email_verified == Some(true)),
        },
        Provider::Cognito | Provider::Firebase => Principal::Mapped(session.app_user_id),
    }
}

fn session_headers(source: HeaderMap) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for key in [
        "set-cookie",
        "anti-csrf",
        "front-token",
        "st-access-token",
        "st-refresh-token",
        "access-control-expose-headers",
    ] {
        for value in source.get_all(key) {
            let mut value = value.clone();
            value.set_sensitive(true);
            headers.append(key, value);
        }
    }
    headers
}

impl SessionRequests {
    pub fn new(
        primary: impl Primary + Send + 'static,
        grace: Option<Grace>,
        capacity: NonZeroU16,
    ) -> Self {
        Self {
            primary: Arc::new(primary),
            grace: grace.map(Arc::new),
            slots: Arc::new(Semaphore::new(usize::from(capacity.get()))),
            name_order: None,
        }
    }

    /// Use the practice host's name ordering before applying page boundaries.
    pub fn with_name_order(
        mut self,
        compare: impl Fn(&str, &str) -> std::cmp::Ordering + Send + Sync + 'static,
    ) -> Self {
        self.name_order = Some(Arc::new(compare));
        self
    }

    pub async fn serve<B, C>(
        &self,
        request: http::Request<B>,
        now: Timestamp,
        checkout: impl FnOnce() -> Result<C, StorageError> + Send + 'static,
    ) -> Result<http::Response<Full<Bytes>>, Forward>
    where
        B: BodyExt,
        B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
        C: std::ops::DerefMut<Target = postgres::Client>,
    {
        let name_order = self.name_order.clone();
        self.authenticated(request, REQUIRE_WEB_AUTH, move |input, uri, session| {
            let request = input.request(now);
            if session.app_user_id.is_empty()
                && request.method == "GET"
                && (crate::practice_search::Route::parse(request.path).is_some()
                    || crate::dashboard_metrics::Metric::route(request.path).is_some())
            {
                return message(400, "Missing userId or organisationId");
            }
            match portal::Report::route(request.method, uri.path()) {
                Some(report) => report.read(checkout(), &session, request),
                None => match checkout() {
                    Ok(mut db) => web(
                        &mut db,
                        request,
                        &principal(session),
                        &input.organisations,
                        name_order.as_deref(),
                    ),
                    Err(error) => error.into(),
                },
            }
        })
        .await
    }

    async fn authenticated<B, R: Into<super::JsonResponse>>(
        &self,
        request: http::Request<B>,
        policy: yc_auth::Route,
        dispatch: impl FnOnce(&super::Input<HeaderMap>, &http::Uri, Session) -> R + Send + 'static,
    ) -> Result<http::Response<Full<Bytes>>, Forward>
    where
        B: BodyExt,
        B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        let head = request.method() == Method::HEAD;
        let uri = request.uri().clone();
        let input = match read(request, |headers| Ok(headers.clone())).await {
            Ok(input) => input,
            Err(error) => return Ok(encode(error, head)),
        };
        let primary = Arc::clone(&self.primary);
        let grace = self.grace.clone();
        let permit = Arc::clone(&self.slots)
            .acquire_owned()
            .await
            .expect("private request semaphore remains open");
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut pending = HeaderMap::new();
            let mut ctx = Context {
                method: &input.method,
                uri: &uri,
                headers: &input.auth,
                response: &mut pending,
            };
            let decision = guard(&mut ctx, policy, Some(primary.as_ref()), grace.as_deref());
            let headers = session_headers(pending);
            let result = match decision {
                Outcome::Next(Some(session)) => dispatch(&input, &uri, *session).into(),
                Outcome::Next(None) => message(401, "Authentication required").into(),
                Outcome::Reply(status, body) => Response { status, body }.into(),
                Outcome::Forward(error) => return Err(Forward { error, headers }),
            };
            let mut response = encode(result, head);
            response.headers_mut().extend(headers);
            Ok(response)
        })
        .await
        .unwrap_or_else(|_| Ok(encode(message(500, "Internal server error."), head)))
    }
}
