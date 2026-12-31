use super::fixture::Cluster;
use bytes::Bytes;
use http::Request;
use http_body_util::{BodyExt, Full};
use std::num::NonZeroU16;
use yc_auth::{Context, Primary, Profile, Provider, Session};
use yc_backend::availability_api::{Timestamp, transport::session::StaffRequests};

struct SignedIn(&'static str);

impl Primary for SignedIn {
    fn get(&self, _: &mut Context<'_>) -> yc_auth::Result<Option<Session>> {
        if self.0 == "anonymous" {
            return Ok(None);
        }
        Ok(Some(Session {
            provider: Provider::Cognito,
            provider_user_id: "old".into(),
            app_user_id: self.0.into(),
            auth_profile: Some(if self.0 == "parent" {
                Profile::Mobile
            } else {
                Profile::Web
            }),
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

pub(super) fn exchange(
    cluster: &Cluster,
    actor: &'static str,
    method: &str,
    uri: &str,
    payload: Option<&serde_json::Value>,
    expected: u16,
) -> (usize, Bytes) {
    exchange_ordered(cluster, actor, method, uri, payload, expected, None)
}

pub(super) fn exchange_ordered(
    cluster: &Cluster,
    actor: &'static str,
    method: &str,
    uri: &str,
    payload: Option<&serde_json::Value>,
    expected: u16,
    order: Option<fn(&str, &str) -> std::cmp::Ordering>,
) -> (usize, Bytes) {
    let mut route = StaffRequests::new(SignedIn(actor), None, NonZeroU16::MIN);
    if let Some(compare) = order {
        route = route.with_name_order(compare);
    }
    let mut request = Request::builder().method(method).uri(uri);
    let body = payload.map_or_else(Bytes::new, |v| Bytes::from(v.to_string()));
    if payload.is_some() {
        request = request.header("content-type", "application/json");
    }
    let request = request.body(Full::new(body)).unwrap();
    let client =
        (!matches!(actor, "anonymous" | "parent")).then(|| Box::new(cluster.session(false)));
    let (parts, raw) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let reply = route
                .serve(request, Timestamp::from_millis(0).unwrap(), move || {
                    Ok(client.expect("no checkout before web sign-in"))
                })
                .await
                .ok()
                .unwrap();
            let (parts, body) = reply.into_parts();
            (parts, body.collect().await.unwrap().to_bytes())
        });
    assert_eq!(parts.status, expected, "{method} {uri}: {raw:?}");
    assert_eq!(
        parts.headers["content-type"],
        "application/json; charset=utf-8"
    );
    let len = parts.headers["content-length"]
        .to_str()
        .unwrap()
        .parse::<usize>()
        .unwrap();
    if method == "HEAD" {
        assert!(raw.is_empty())
    } else {
        assert_eq!(len, raw.len())
    }
    (len, raw)
}
