use serde_json::json;
use url::{Origin, Url};
use yc_web::{
    account::{Endpoint, Failure, Operation::*, Scope},
    billing::Action::{Checkout, Portal},
};

fn page() -> Origin {
    Url::parse("https://app.example.invalid/developers/home")
        .unwrap()
        .origin()
}

fn developer(practice: Option<&str>) -> Scope {
    Scope::current(
        &json!({
            "status":"authenticated", "role":"developer", "epoch":1,
            "userId":"example", "practiceId":practice
        })
        .to_string(),
    )
    .unwrap()
}

fn endpoint() -> Endpoint {
    Endpoint::new(
        "https://api.example.invalid:443/product/v2///",
        "https://api.example.invalid",
    )
    .unwrap()
}

#[test]
fn configured_path_and_active_practice_apply_only_to_account_requests() {
    let client = endpoint();
    let snapshot = developer(Some("west"));
    for (op, route) in [
        (Keys, "api-keys"),
        (Subscription, "billing"),
        (
            Usage(Some("2026/12&next=?".into())),
            "usage?period=2026%2F12%26next%3D%3F",
        ),
    ] {
        let wire = client.prepare(&page(), &snapshot, &op).unwrap();
        assert_eq!(
            wire.url,
            format!("https://api.example.invalid/product/v2/v1/developers/{route}")
        );
        assert_eq!(wire.practice, Some("west"));
        assert_eq!(wire.request.timeout_ms, Some(60000));
        assert!(wire.request.allow_refresh_replay);
    }
    let status = client.prepare(&page(), &snapshot, &Status).unwrap();
    assert_eq!(
        status.url,
        "https://app.example.invalid/api/platform-status"
    );
    assert_eq!(status.request.credentials, "same-origin");
    assert!(status.practice.is_none());
    assert!(status.request.timeout_ms.is_none());
}

#[test]
fn account_handoffs_use_the_page_for_return_and_the_api_for_submission() {
    let client = endpoint();
    for practice in [None, Some("")] {
        let scope = developer(practice);
        for (action, suffix, field) in [
            (Portal, "portal", "returnUrl"),
            (Checkout, "checkout", "cancelUrl"),
        ] {
            let item = client.prepare(&page(), &scope, &Handoff(action)).unwrap();
            assert_eq!(
                item.url,
                format!("https://api.example.invalid/product/v2/v1/developers/billing/{suffix}")
            );
            assert_eq!(item.request.method, "POST");
            assert_eq!(
                item.request.body.unwrap()[field],
                "https://app.example.invalid/developers/billing"
            );
            assert!(item.practice.is_none());
            assert!(!item.request.allow_refresh_replay);
        }
    }
}

#[test]
fn invalid_api_settings_never_fall_back_to_the_current_page() {
    for base in [
        "/relative",
        "https://unrelated.invalid",
        "https://example.invalid:444",
        "https://guest@example.invalid",
        "https://:guest@example.invalid",
        "https://example.invalid?query",
        "https://example.invalid#section",
        "https://example.invalid/a\\b",
        "https://example.invalid/\nnext",
    ] {
        assert!(matches!(
            Endpoint::new(base, "https://example.invalid"),
            Err(Failure::Denied)
        ));
    }
    for (origin, ok) in [
        ("http://example.invalid", false),
        ("http://localhost:3000", true),
        ("http://127.0.0.1:8080", true),
        ("http://[::1]", true),
        ("http://localhost.example.invalid", false),
    ] {
        assert_eq!(Endpoint::new(origin, origin).is_ok(), ok);
    }
    let insecure = Url::parse("http://example.invalid").unwrap().origin();
    assert!(matches!(
        endpoint().prepare(&insecure, &developer(None), &Keys),
        Err(Failure::Denied)
    ));
}

#[test]
fn malformed_practice_values_cannot_change_the_selected_account() {
    for id in [" west", "east ", "a\r\nb", "a\0b", "a\tb"] {
        let snapshot = developer(Some(id));
        assert!(matches!(
            endpoint().prepare(&page(), &snapshot, &Subscription),
            Err(Failure::Denied)
        ));
        assert!(
            endpoint()
                .prepare(&page(), &snapshot, &Status)
                .unwrap()
                .practice
                .is_none()
        );
    }
}
