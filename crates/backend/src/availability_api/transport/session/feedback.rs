//! Practice ratings and clinician feedback from the companion app.
use super::{
    BodyExt, Bytes, Forward, Full, Method, MobileRegistration, Response, SessionRequests,
    StorageError,
};
use crate::feedback::{
    Outcome,
    persistence::{self, Subject},
};
use yc_auth::{REQUIRE_MOBILE_AUTH, Session};

struct Binding<F> {
    verified: Session,
    current: F,
}

impl<F> persistence::Session for Binding<F>
where
    F: Fn(&Session) -> Outcome<Option<MobileRegistration>>,
{
    fn current(&self) -> Outcome<Option<Subject>> {
        let registration = (self.current)(&self.verified)?;
        Ok(registration.map(|binding| Subject {
            provider: binding.provider_name().into(),
            user: self.verified.app_user_id.clone(),
            generation: binding.generation,
        }))
    }
}

impl SessionRequests {
    /// Handle practice ratings and visit feedback for the current companion account.
    pub async fn serve_feedback<B, C>(
        &self,
        request: http::Request<B>,
        current: impl Fn(&Session) -> Outcome<Option<MobileRegistration>> + Send + 'static,
        checkout: impl FnOnce() -> Result<C, StorageError> + Send + 'static,
    ) -> Result<http::Response<Full<Bytes>>, Forward>
    where
        B: BodyExt,
        B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
        C: std::ops::DerefMut<Target = postgres::Client>,
    {
        self.authenticated(request, REQUIRE_MOBILE_AUTH, move |input, _, verified| {
            let mut db = match checkout() {
                Ok(db) => db,
                Err(error) => return error.into(),
            };
            let method = if input.method == Method::HEAD {
                "GET"
            } else {
                input.method.as_str()
            };
            let result = persistence::serve(
                &mut db,
                &Binding { verified, current },
                method,
                &input.path,
                &input.body,
            );
            Response {
                status: result.status,
                body: serde_json::json!(result.body),
            }
        })
        .await
    }
}
