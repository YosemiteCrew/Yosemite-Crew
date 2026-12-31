use serde_json::{Value, json};
use yc_web::{
    account::{Failure, Operation},
    keys::{
        Draft, Dropdown,
        Environment::{Live, Test},
        LIMIT_MESSAGE, PATH, Row,
    },
};

fn request(op: &Operation) -> yc_web::account::Request {
    op.request(
        &url::Url::parse("https://portal.example.invalid")
            .unwrap()
            .origin(),
    )
    .unwrap()
}

#[test]
fn guided_form_and_keyboard_choose_the_environment() {
    let (mut menu, scope) = Dropdown::open_form(true);
    assert_eq!(scope, "appointments:read");
    assert_eq!(menu.selected.label(), "Test");
    assert!(!menu.key("Home"));
    assert!(menu.key("ArrowDown") && menu.highlighted == Some(Test));
    assert!(menu.key("ArrowUp") && menu.highlighted == Some(Live));
    assert!(menu.key("ArrowUp") && menu.highlighted == Some(Test));
    assert!(menu.key("Home") && menu.highlighted == Some(Live));
    assert!(menu.key("Escape") && menu.highlighted.is_none());
    assert!(menu.selected == Test);
    assert!(menu.key(" ") && menu.key("ArrowDown") && menu.key("Enter"));
    assert_eq!(menu.selected.label(), "Live");
    assert!(menu.highlighted.is_none());
    let (mut menu, scope) = Dropdown::open_form(false);
    assert_eq!(scope, "");
    assert!(menu.selected == Live);
    assert!(menu.key("Enter") && menu.key("End") && menu.key(" "));
    assert!(menu.selected == Test);
}

#[test]
fn creation_uses_the_trimmed_form_and_never_replays_a_write() {
    assert!(Draft::new("\u{feff} ", Test, "a").is_none());
    assert!(Draft::new(&"🐾".repeat(51), Live, "").is_none());
    assert!(Draft::new(&"🐾".repeat(50), Live, "").is_some());
    let draft = Draft::new("  Alpha\u{feff} ", Test, " a, , a, b\t,").unwrap();
    let issue = Operation::Issue(draft);
    let r = request(&issue);
    assert_eq!(
        (r.path.as_str(), r.method),
        ("/v1/developers/api-keys", "POST")
    );
    assert_eq!(
        r.body,
        Some(json!({"name":"Alpha","environment":"test","scopes":["a","a","b"]}))
    );
    assert!(!r.allow_refresh_replay);
    assert_eq!(issue.retry(0, Some(503), false, "2", 1), None);
    assert_eq!(issue.retry(0, None, true, "", 2), None);
    let live = Operation::Issue(Draft::new(" Live ", Live, ", ,, ").unwrap());
    assert_eq!(
        request(&live).body,
        Some(json!({"name":"Live","environment":"live"}))
    );
    assert_eq!(Failure::KeyLimit.message(), LIMIT_MESSAGE);
    assert!(LIMIT_MESSAGE.contains("25 active API keys"));
}

#[test]
fn key_list_displays_expiry_and_only_fields_needed_for_the_table() {
    let list = Operation::KeyTable;
    let r = request(&list);
    assert_eq!((r.path.as_str(), r.method), (PATH, "GET"));
    assert!(r.allow_refresh_replay && r.body.is_none());
    assert_eq!(list.retry(0, Some(503), false, "1", 0), Some(1000.));
    for empty in [json!({}), json!({"data":null}), json!({"data":[]})] {
        assert_eq!(list.decode(empty).unwrap().for_view(), "[]");
    }
    assert!(matches!(
        list.decode(json!({"data":[{}]})),
        Err(Failure::Malformed)
    ));
    let item = json!({"name":"A < B","id":"one","prefix":"demo","last4":"0000","status":"active",
        "environment":"test","expiresAt":"2026-08-25T00:00:00.000Z","createdAt":"2026-01-01",
        "extra":"discard this", "scopes":["appointments:read"]});
    let view = list.decode(json!({"data":[item]})).unwrap().for_view();
    assert!(!view.contains("discard this") && !view.contains("appointments:read"));
    let mut row = serde_json::from_str::<Vec<Row>>(&view).unwrap().remove(0);
    assert_eq!(row.name, "A < B");
    assert_eq!(row.display_status(10., |_| 11.), "active");
    assert_eq!(row.display_status(10., |_| 10.), "expired");
    assert_eq!(row.display_status(10., |_| 9.), "expired");
    assert!(row.revocable());
    assert_eq!(row.display_status(10., |_| f64::NAN), "active");
    row.status = "revoked".into();
    assert!(!row.revocable());
    assert_eq!(row.display_status(10., |_| 0.), "revoked");
    row.status = "active".into();
    row.expires_at = None;
    assert_eq!(row.display_status(10., |_| 0.), "active");
    row.expires_at = Some(String::new());
    assert_eq!(row.display_status(10., |_| 0.), "active");
}

#[test]
fn issued_value_comes_only_from_the_creation_response() {
    let op = Operation::Issue(Draft::new("sample", Test, "").unwrap());
    let label = "synthetic clipboard label";
    let reply = op.decode(json!({"apiKey":label})).unwrap();
    assert_eq!(reply.for_view(), label);
    for malformed in [
        json!([]),
        json!({"data":{"apiKey":label}}),
        json!({"apiKey":""}),
        json!({"apiKey":null}),
    ] {
        assert!(matches!(op.decode(malformed), Err(Failure::Malformed)));
    }
}

#[test]
fn revocation_keeps_the_selected_id_in_one_path_segment() {
    let page = url::Url::parse("https://portal.example.invalid")
        .unwrap()
        .origin();
    for invalid in ["", ".", "..", "  ", "row\n"] {
        assert!(matches!(
            Operation::Revoke(invalid.into()).request(&page),
            Err(Failure::Denied)
        ));
    }
    let revoke = Operation::Revoke("first".into());
    let r = request(&revoke);
    assert_eq!(
        (r.path.as_str(), r.method),
        ("/v1/developers/api-keys/first", "DELETE")
    );
    assert!(!r.allow_refresh_replay && r.body.is_none());
    assert_eq!(
        request(&Operation::Revoke("a/b?#".into())).path,
        format!("{PATH}/a%2Fb%3F%23")
    );
    assert_eq!(revoke.retry(0, Some(429), false, "", 0), None);
    assert_eq!(revoke.decode(Value::Null).unwrap().for_view(), "");
}
