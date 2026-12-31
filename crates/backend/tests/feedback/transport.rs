#[path = "client.rs"]
mod client;

use super::{BATCH, SAVE, VISIT, setup, total};
use bytes::Bytes;
use http::{HeaderValue, Request};
use http_body_util::{BodyExt, Full};
use postgres::Client;
use serde_json::{Value, json};
use std::num::NonZeroU16;
use std::sync::atomic::{AtomicU64, Ordering};
use yc_auth::{
    AuthProvider, AuthService, Context, Identity, Policy, Profile, Provider, Session, Verified,
};
use yc_backend::availability_api::{
    StorageError,
    transport::session::{MobileRegistration, SessionRequests},
};
use yc_backend::feedback::Outcome;

struct Login(&'static str);

impl AuthProvider for Login {
    type Handle = ();

    fn verify(
        &self,
        ctx: &mut Context<'_>,
        policy: Policy,
    ) -> yc_auth::Result<Option<Verified<()>>> {
        assert_eq!(policy, Policy::Global);
        assert!(ctx.uri.path().starts_with("/v1/organisation-rating/"));
        ctx.response.insert(
            "access-control-expose-headers",
            HeaderValue::from_static("content-length"),
        );
        ctx.response
            .insert("x-internal", HeaderValue::from_static("ignored"));
        match self.0 {
            "none" => return Ok(None),
            "refresh" => return Err(yc_auth::Error::Refresh),
            _ => {}
        }
        Ok(Some(Verified {
            handle: (),
            user_id: "current".into(),
            recipe_id: "device".into(),
            claims: json!({"authProfile":self.0}).as_object().unwrap().clone(),
        }))
    }
    fn resolve(&self, input: Identity<'_>) -> yc_auth::Result<Option<String>> {
        assert_eq!(input.user_id, "current");
        Ok(Some("mobile".into()))
    }
    fn revoke(&self, _: (), _: &mut Context<'_>) -> yc_auth::Result<()> {
        unreachable!()
    }
}

fn host(profile: &'static str) -> SessionRequests {
    SessionRequests::new(AuthService(Login(profile)), None, NonZeroU16::MIN)
}
fn request(method: &str, path: &str, body: Value) -> Request<Full<Bytes>> {
    Request::builder()
        .method(method)
        .uri(format!("/v1/organisation-rating/{path}?userId=unlinked"))
        .header("content-type", "application/json")
        .header("x-user-id", "ambiguous")
        .body(Full::new(if body.is_null() {
            Bytes::new()
        } else {
            Bytes::from(body.to_string())
        }))
        .unwrap()
}
fn registration(s: &Session) -> Outcome<Option<MobileRegistration>> {
    assert_eq!(s.auth_profile, Some(Profile::Mobile));
    assert_eq!(s.app_user_id, "mobile");
    assert_eq!(s.provider_user_id, "device");
    Ok(Some(MobileRegistration {
        provider: Provider::Cognito,
        generation: 1,
    }))
}
fn no_connection() -> Result<Box<Client>, StorageError> {
    panic!("unexpected database checkout")
}

#[tokio::test]
async fn only_the_mobile_profile_reaches_the_rating_store() {
    for (profile, code) in [("pims_web", 403), ("none", 401), ("pet_parent_mobile", 500)] {
        let response = host(profile)
            .serve_feedback(
                request("GET", "alias/is-rated", Value::Null),
                registration,
                move || {
                    if profile != "pet_parent_mobile" {
                        return no_connection();
                    }
                    Err(StorageError("Please retry."))
                },
            )
            .await
            .ok()
            .unwrap();
        assert_eq!(response.status(), code);
        assert!(!response.headers().contains_key("x-internal"));
        assert!(
            response
                .headers()
                .contains_key("access-control-expose-headers")
        );
        if code == 500 {
            assert_eq!(
                response.into_body().collect().await.unwrap().to_bytes(),
                r#"{"message":"Please retry."}"#
            );
        }
    }
    let failure = host("refresh")
        .serve_feedback(
            request("POST", BATCH, json!({})),
            registration,
            no_connection,
        )
        .await
        .err()
        .unwrap();
    assert_eq!(failure.error, yc_auth::Error::Refresh);
    assert!(failure.headers["access-control-expose-headers"].is_sensitive());
    assert!(!failure.headers.contains_key("x-internal"));
}

#[test]
fn the_mobile_account_reads_and_edits_its_own_feedback() {
    let (cluster, mut db) = setup("");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let service = host("pet_parent_mobile");
    let send = |method: &str, path: &str, input: Value| {
        let connection = Box::new(cluster.session(false));
        let req = request(method, path, input);
        runtime.block_on(async {
            let reply = service
                .serve_feedback(req, registration, move || Ok(connection))
                .await
                .ok()
                .unwrap();
            assert_eq!(reply.status(), 200, "{method} {path}");
            assert_eq!(reply.headers()["cache-control"], "no-store");
            let size = reply.headers()["content-length"]
                .to_str()
                .unwrap()
                .parse::<usize>()
                .unwrap();
            let body = reply.into_body().collect().await.unwrap().to_bytes();
            if method == "HEAD" {
                assert!(body.is_empty());
                (Value::Null, size)
            } else {
                assert_eq!(body.len(), size);
                (serde_json::from_slice::<Value>(&body).unwrap(), size)
            }
        })
    };
    let status = "alias/is-rated";
    assert_eq!(
        send("GET", status, Value::Null).0["hasRated"]["isRated"],
        false
    );
    send("POST", "alias", json!({"rating":4,"review":"practice"}));
    let (practice, bytes) = send("GET", status, Value::Null);
    assert_eq!(
        practice["hasRated"],
        json!({"isRated":true,"rating":4,"review":"practice"})
    );
    assert_eq!(send("HEAD", status, Value::Null).1, bytes);
    send("PUT", SAVE, json!({"rating":3,"review":"  kind  "}));
    let single = send("POST", VISIT, json!({"appointmentId":"visit"})).0;
    assert_eq!(single["feedback"]["review"], "kind");
    let list = send("POST", BATCH, json!({})).0;
    assert_eq!(single["feedback"], list["feedbackByAppointment"]["visit"]);
    assert_eq!(total(&mut db), (4, 1));
}

#[test]
fn an_unavailable_registration_cannot_confirm_a_review() {
    let (cluster, mut db) = setup("");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let service = host("pet_parent_mobile");
    for fail_at in [0, 1] {
        let calls = AtomicU64::new(0);
        let connection = Box::new(cluster.session(false));
        let response = runtime.block_on(async {
            let reply = service
                .serve_feedback(
                    request("PUT", SAVE, json!({"rating":5})),
                    move |session| {
                        if calls.fetch_add(1, Ordering::Relaxed) == fail_at {
                            Err(yc_backend::feedback::Unavailable)
                        } else {
                            registration(session)
                        }
                    },
                    move || Ok(connection),
                )
                .await
                .ok()
                .unwrap();
            assert_eq!(reply.status(), 500);
            reply.into_body().collect().await.unwrap().to_bytes()
        });
        assert_eq!(response, r#"{"message":"Unable to save feedback."}"#);
        assert_eq!(total(&mut db), (2, 0));
    }
}

#[test]
fn a_new_registration_cannot_complete_an_older_request() {
    let (cluster, mut db) = setup("");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let service = host("pet_parent_mobile");
    for variant in ["changed", "absent", "firebase", "new"] {
        let generation = AtomicU64::new(0);
        let connection = Box::new(cluster.session(false));
        let reply = runtime
            .block_on(service.serve_feedback(
                request("PUT", SAVE, json!({"rating":5})),
                move |session| {
                    let mut binding = registration(session)?.unwrap();
                    match variant {
                        "absent" => return Ok(None),
                        "changed" => {
                            binding.generation = generation.fetch_add(1, Ordering::Relaxed)
                        }
                        "firebase" => binding.provider = Provider::Firebase,
                        _ => binding.provider = Provider::SuperTokens,
                    }
                    Ok(Some(binding))
                },
                move || Ok(connection),
            ))
            .ok()
            .unwrap();
        assert_eq!(
            reply.status(),
            match variant {
                "firebase" => 404,
                "new" => 400,
                _ => 401,
            }
        );
        assert_eq!(total(&mut db), (2, 0));
    }
}
