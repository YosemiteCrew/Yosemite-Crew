use serde_json::json;
use yc_web::{
    account::{Failure, Operation::*, Scope},
    billing::Action::{Checkout, Portal},
};
fn origin(s: &str) -> url::Origin {
    url::Url::parse(s).unwrap().origin()
}
#[test]
fn scoped_to_current_developer() {
    let mut s = json!({"userId":"a","epoch":1,"status":"authenticated","role":"developer"});
    let current = Scope::current(&s.to_string()).unwrap();
    for (field, value) in [
        ("epoch", json!(2)),
        ("userId", json!("b")),
        ("practiceId", json!("p")),
    ] {
        let mut other = s.clone();
        other[field] = value;
        assert!(Scope::current(&other.to_string()).unwrap() != current);
    }
    for (field, value) in [
        ("userId", json!(" ")),
        ("role", json!("staff")),
        ("status", json!("checking")),
        ("epoch", json!(null)),
        ("userId", json!(null)),
    ] {
        let mut other = s.clone();
        other[field] = value;
        assert!(Scope::current(&other.to_string()).is_none());
    }
    s["practiceId"] = json!(null);
    assert!(Scope::current(&s.to_string()).unwrap() == current);
}
#[test]
fn account_and_public_reads() {
    let o = origin("https://app.invalid");
    for (op, path) in [
        (Keys, "api-keys"),
        (Subscription, "billing"),
        (Usage(None), "usage"),
        (Usage(Some(String::new())), "usage"),
        (
            Usage(Some("A2 !~*'()-_.&/=中".into())),
            "usage?period=A2%20!~*'()-_.%26%2F%3D%E4%B8%AD",
        ),
    ] {
        let r = op.request(&o).unwrap();
        assert_eq!(r.path, format!("/v1/developers/{path}"));
        assert_eq!(r.method, "GET");
        assert!(r.body.is_none() && r.allow_refresh_replay);
        assert_eq!(r.credentials, "include");
        assert_eq!(r.timeout_ms, Some(60000));
    }
    let r = Status.request(&o).unwrap();
    assert_eq!(r.path, "/api/platform-status");
    assert_eq!(r.credentials, "same-origin");
    assert!(!r.allow_refresh_replay && r.timeout_ms.is_none());
    assert_eq!(
        Status.decode(json!({})).unwrap().for_view(),
        r#"{"status":"unknown"}"#
    );
    assert_eq!(
        Status
            .decode(json!({"status":"incident"}))
            .unwrap()
            .for_view(),
        r#"{"status":"incident"}"#
    );
}
#[test]
fn wrapped_data_and_display_fields() {
    for data in [json!({}), json!({"data":null}), json!({"data":[]})] {
        assert_eq!(Keys.decode(data).unwrap().for_view(), "[]")
    }
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(
            &Keys
                .decode(json!({"data":[{"status":"active","unused":42}]}))
                .unwrap()
                .for_view()
        )
        .unwrap(),
        json!([{"expiresAt":null,"status":"active"}])
    );
    assert!(matches!(
        Keys.decode(json!({"data":[{}]})),
        Err(Failure::Malformed)
    ));
    for (op, v) in [
        (
            Subscription,
            json!({"plan":"free","status":"active","id":null}),
        ),
        (Usage(None), json!({"callCount":0,"limit":null})),
    ] {
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(
                &op.decode(json!({"data":v})).unwrap().for_view()
            )
            .unwrap(),
            v
        );
        assert!(matches!(
            op.decode(json!({"data":{}})),
            Err(Failure::Malformed)
        ));
        assert!(matches!(op.decode(v), Err(Failure::Malformed)));
    }
}
#[test]
fn fixed_handoffs() {
    let o = origin("https://app.invalid:9443/path");
    let path = "https://app.invalid:9443/developers/billing";
    for (a, s, b, d) in [
        (
            Portal,
            "portal",
            json!({"returnUrl":path}),
            "https://billing.stripe.com/p/session/test",
        ),
        (
            Checkout,
            "checkout",
            json!({"cancelUrl":path,"successUrl":format!("{path}?upgraded=1")}),
            "https://checkout.stripe.com/c/pay/test",
        ),
    ] {
        let op = Handoff(a);
        let r = op.request(&o).unwrap();
        assert_eq!(r.path, format!("/v1/developers/billing/{s}"));
        assert_eq!(r.method, "POST");
        assert_eq!(r.body, Some(b));
        assert!(!r.allow_refresh_replay);
        assert_eq!(op.decode(json!({"data":{"url":d}})).unwrap().for_view(), d);
        assert!(matches!(
            op.decode(json!({"data":{"url":"https://other.invalid/"}})),
            Err(Failure::Denied)
        ));
        assert!(op.request(&origin("http://localhost")).is_ok());
        assert!(matches!(
            op.request(&origin("http://other.invalid")),
            Err(Failure::Denied)
        ));
    }
}
#[test]
fn bounded_read_retries() {
    for n in [429, 500, 502, 503, 504] {
        assert_eq!(Keys.retry(0, Some(n), false, " +20s", 0), Some(15000.));
    }
    assert_eq!(
        Subscription.retry(1, None, true, "-1", 1 << 31),
        Some(1500.)
    );
    assert_eq!(Usage(None).retry(2, None, true, "", 0), Some(2400.));
    assert_eq!(Keys.retry(0, Some(429), false, "-0", 0), Some(0.));
    for (op, n, status, timeout) in [
        (Keys, 3, None, true),
        (Keys, 0, None, false),
        (Subscription, 0, Some(401), true),
        (Status, 0, Some(503), false),
        (Handoff(Checkout), 0, None, true),
        (Handoff(Portal), 0, Some(429), false),
    ] {
        assert_eq!(op.retry(n, status, timeout, "1", 0), None);
    }
    assert_eq!(
        Failure::Unsaved.message(),
        "Your session was refreshed. Review your unsaved changes and save again."
    );
    assert_eq!(Failure::Transport.message(), "Account request failed");
    assert_eq!(Failure::Denied.message(), "Developer session unavailable");
    assert_eq!(Failure::Malformed.message(), "Invalid account response");
}
