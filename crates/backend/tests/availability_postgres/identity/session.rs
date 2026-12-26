use super::super::{NOW, http_request};
use super::{bound, setup};
use bytes::Bytes;
use http::{HeaderValue, Request, Response};
use http_body_util::{BodyExt, Full};
use postgres::{Client, Config, NoTls};
use serde_json::{Value, json};
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use yc_auth::{
    AuthProvider, AuthService, Context, Error, Policy, Primary, Profile, Provider, Session,
    Verified,
};
use yc_backend::availability_api::{StorageError, Timestamp, transport::session::StaffRequests};

fn now() -> Timestamp {
    serde_json::from_value(json!(NOW)).unwrap()
}

fn get() -> Request<Full<Bytes>> {
    http_request("GET", "a/base?day=1", Value::Null)
}

fn never() -> Result<Box<Client>, StorageError> {
    panic!("unexpected checkout")
}

fn requests(provider: impl Primary + Send + 'static) -> StaffRequests {
    StaffRequests::new(provider, None, NonZeroU16::MIN)
}

struct Staff {
    recipe: &'static str,
    profile: &'static str,
    verified: bool,
}

impl AuthProvider for Staff {
    type Handle = ();
    fn verify(
        &self,
        ctx: &mut Context<'_>,
        policy: Policy,
    ) -> yc_auth::Result<Option<Verified<()>>> {
        assert_eq!(ctx.method.as_str(), "GET");
        assert_eq!(ctx.uri.path(), "/fhir/v1/availability/a/base");
        assert_eq!(ctx.uri.query(), Some("day=1"));
        assert_eq!(ctx.headers["content-type"], "application/json");
        assert_eq!(policy, Policy::Global);
        let claims = json!({
            "authProfile":self.profile,
            "sessionEmail":"shared@example.test",
            "st-ev":{"v":self.verified}
        });
        Ok(Some(Verified {
            handle: (),
            user_id: "current".into(),
            recipe_id: self.recipe.into(),
            claims: claims.as_object().unwrap().clone(),
        }))
    }
    fn revoke(&self, _: (), _: &mut Context<'_>) -> yc_auth::Result<()> {
        unreachable!()
    }
}

fn staff(verified: bool) -> StaffRequests {
    requests(AuthService(Staff {
        recipe: "new",
        profile: "pims_web",
        verified,
    }))
}

struct Previous;
impl Primary for Previous {
    fn get(&self, _: &mut Context<'_>) -> yc_auth::Result<Option<Session>> {
        Ok(Some(Session {
            provider: Provider::Cognito,
            provider_user_id: "old".into(),
            app_user_id: "staff".into(),
            auth_profile: Some(Profile::Web),
            login_method: "unknown".into(),
            email: None,
            email_verified: None,
            first_name: None,
            last_name: None,
            roles: vec![],
            permissions: vec![],
            claims: Default::default(),
            mfa: None,
        }))
    }
}

#[test]
fn the_current_binding_and_membership_decide_access_for_every_request() {
    let (cluster, mut db) = setup();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let send = |service: &StaffRequests| {
        let socket = cluster.folder.path().join("data");
        let response = runtime
            .block_on(service.serve(get(), now(), move || {
                Config::new()
                    .host(socket.to_str().unwrap())
                    .dbname("postgres")
                    .connect(NoTls)
                    .map(Box::new)
                    .map_err(|_| StorageError("Unavailable"))
            }))
            .ok()
            .unwrap();
        response.status().as_u16()
    };
    assert_eq!(send(&staff(false)), 403);
    assert_eq!(bound(&mut db, "new"), None);
    assert_eq!(send(&requests(Previous)), 200);
    let service = staff(true);
    assert_eq!(send(&service), 200);
    assert_eq!(bound(&mut db, "new").as_deref(), Some("staff"));
    db.batch_execute(r#"UPDATE "UserOrganization" SET active=false WHERE id='member'"#)
        .unwrap();
    assert_eq!(send(&service), 403);
    assert_eq!(send(&requests(Previous)), 403);
}

struct Missing(Option<Error>);

impl Primary for Missing {
    fn get(&self, ctx: &mut Context<'_>) -> yc_auth::Result<Option<Session>> {
        for cookie in ["first=; Max-Age=0", "second=; Max-Age=0"] {
            ctx.response
                .append("set-cookie", HeaderValue::from_static(cookie));
        }
        ctx.response
            .insert("front-token", HeaderValue::from_static("remove"));
        ctx.response
            .insert("cache-control", HeaderValue::from_static("public"));
        ctx.response
            .insert("content-length", HeaderValue::from_static("123"));
        ctx.response
            .insert("location", HeaderValue::from_static("/other"));
        match self.0 {
            Some(error) => Err(error),
            None => Ok(None),
        }
    }
}

async fn body(response: Response<Full<Bytes>>) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn session_cleanup_retains_both_cookies_and_preserves_http_framing() {
    let response = requests(Missing(None))
        .serve(get(), now(), never)
        .await
        .ok()
        .unwrap();
    assert_eq!(response.status(), 401);
    let headers = response.headers();
    let cookies: Vec<_> = headers.get_all("set-cookie").iter().collect();
    assert_eq!(cookies, ["first=; Max-Age=0", "second=; Max-Age=0"]);
    assert!(cookies.iter().all(|v| v.is_sensitive()));
    assert_eq!(headers["front-token"], "remove");
    assert_eq!(headers["cache-control"], "no-store");
    assert!(!headers.contains_key("location"));
    let expected = json!({"message":"Authentication required"});
    assert_eq!(
        headers["content-length"],
        expected.to_string().len().to_string()
    );
    assert_eq!(body(response).await, expected);
}

#[tokio::test]
async fn refresh_and_cookie_errors_reach_the_provider_without_a_checkout() {
    for error in [
        Error::Refresh,
        Error::Csrf,
        Error::Unavailable,
        Error::InvalidClaims,
        Error::Inactive,
    ] {
        let reply = requests(Missing(Some(error)))
            .serve(get(), now(), never)
            .await
            .err()
            .unwrap();
        assert_eq!(reply.error, error);
        assert_eq!(reply.headers["front-token"], "remove");
        assert!(!reply.headers.contains_key("location"));
    }
}

#[tokio::test]
async fn non_staff_sessions_and_unreadable_bodies_cannot_start_a_transaction() {
    let mobile = requests(AuthService(Staff {
        recipe: "old",
        profile: "pet_parent_mobile",
        verified: true,
    }));
    let wrong = mobile.serve(get(), now(), never).await.ok().unwrap();
    assert_eq!(wrong.status(), 403);
    let mut invalid = get();
    *invalid.body_mut() = Full::new(Bytes::from_static(b"{"));
    let malformed = mobile.serve(invalid, now(), never).await.ok().unwrap();
    assert_eq!(malformed.status(), 500);
    assert_eq!(
        body(malformed).await,
        json!({"message":"Internal server error."})
    );
    let mut head = http_request("HEAD", "a/base", Value::Null);
    head.headers_mut()
        .append("anti-csrf", HeaderValue::from_static("one"));
    head.headers_mut()
        .append("anti-csrf", HeaderValue::from_static("two"));
    let error = mobile.serve(head, now(), never).await.err().unwrap();
    assert_eq!(error.error, Error::Csrf);
}

#[tokio::test]
async fn checkout_and_worker_failures_preserve_the_generic_response() {
    let unavailable = || Err::<Box<Client>, _>(StorageError("Unavailable"));
    let failed = staff(true)
        .serve(get(), now(), unavailable)
        .await
        .ok()
        .unwrap();
    assert_eq!(failed.status(), 500);
    let panic = staff(true).serve(get(), now(), never).await.ok().unwrap();
    assert_eq!(panic.status(), 500);
    assert_eq!(
        body(panic).await,
        json!({"message":"Internal server error."})
    );
}

type Signals = (
    tokio::sync::oneshot::Sender<()>,
    std::sync::mpsc::Receiver<()>,
);
struct Pause(Mutex<Option<Signals>>);
impl Primary for Pause {
    fn get(&self, _: &mut Context<'_>) -> yc_auth::Result<Option<Session>> {
        let first = self.0.lock().unwrap().take();
        if let Some((entered, release)) = first {
            entered.send(()).unwrap();
            release.recv_timeout(Duration::from_secs(8)).unwrap();
        }
        Ok(None)
    }
}

#[tokio::test]
async fn cancelled_requests_hold_their_slot_until_the_provider_returns() {
    use tokio::time::timeout;
    let (entered, wait) = tokio::sync::oneshot::channel();
    let (release, recv) = std::sync::mpsc::channel();
    let api = Arc::new(requests(Pause(Mutex::new(Some((entered, recv))))));
    let launch = || {
        let api = Arc::clone(&api);
        tokio::spawn(async move { api.serve(get(), now(), never).await.ok().unwrap().status() })
    };
    let first = launch();
    timeout(Duration::from_secs(4), wait)
        .await
        .unwrap()
        .unwrap();
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    let mut next = launch();
    assert!(
        timeout(Duration::from_millis(150), &mut next)
            .await
            .is_err()
    );
    release.send(()).unwrap();
    assert_eq!(
        timeout(Duration::from_secs(4), next)
            .await
            .unwrap()
            .unwrap(),
        401
    );
}
