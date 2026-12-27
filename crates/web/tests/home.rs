use serde_json::{Value, json};
use yc_web::{
    guard::{REJECTION, Session},
    home::{Counts, desktop, phone, ssr},
};

fn greeting_name(page: &str) -> &str {
    let (_, greeting) = page.split_once("Welcome back,</span>").unwrap();
    greeting
        .split_once("</h1>")
        .unwrap()
        .0
        .trim_end_matches([' ', '\n', '\r', '\t'])
}

#[test]
fn session_before_attributes() {
    let mut s = Session {
        status: "checking".into(),
        epoch: 1,
        role: Some("developer".into()),
        roles: None,
    };
    let forbidden = || panic!("private read");
    assert_eq!(ssr(None, forbidden), "");
    assert_eq!(ssr(Some(&s), forbidden), "");
    s.status = "authenticated".into();
    s.roles = Some(vec![Some("viewer".into())]);
    assert_eq!(ssr(Some(&s), forbidden), REJECTION);
    s.roles = None;
    let page = ssr(
        Some(&s),
        || json!({"given_name":"  Pat","family_name":"Sam  ","email":"ignored"}),
    );
    assert_eq!(greeting_name(&page), "Pat Sam");
    assert_eq!(page.matches('—').count(), 2);
    assert!(page.contains("Manage API keys"));
    assert_eq!(page.matches("yc-card-surface").count(), 3);
    let (_, link) = page
        .split_once(r#"href="https://github.com/YosemiteCrew""#)
        .unwrap();
    let attributes: Vec<_> = link
        .split_once('>')
        .unwrap()
        .0
        .split_ascii_whitespace()
        .collect();
    assert!(attributes.contains(&r#"target="_blank""#));
    assert!(attributes.contains(&r#"rel="noreferrer""#));
    assert!(!page.contains("Recent activity"));
}

#[test]
fn navigation_uses_the_bundled_artwork_in_link_order() {
    let icons: Value = serde_json::from_str(include_str!(
        "../../../apps/frontend/src/app/ui/icons/offlineIcons.json"
    ))
    .unwrap();
    let wide = desktop(&Value::Null, &Counts::default(), u64::to_string);
    let small = phone(&Value::Null, "unknown");
    let expected = [
        ("book-outline", 16, ""),
        ("rocket-outline", 16, "dev-link-icon"),
        ("people-outline", 16, "dev-link-icon"),
        ("shield-checkmark-outline", 16, "dev-link-icon"),
        ("logo-github", 16, "dev-link-icon"),
        ("arrow-forward", 14, ""),
        ("cube-outline", 15, ""),
        ("code-slash-outline", 15, ""),
        ("key-outline", 15, ""),
        ("card-outline", 15, ""),
        ("desktop-outline", 14, "dev-ph-note-icon"),
    ];
    assert_eq!(wide.matches("<svg ").count(), 6);
    assert_eq!(small.matches("<svg ").count(), 5);
    let pages = [wide, small].concat();
    for (svg, (id, pixels, class)) in pages.split("<svg ").skip(1).zip(expected) {
        let (attrs, rest) = svg.split_once('>').unwrap();
        let body = rest.split_once("</svg>").unwrap().0;
        let item = &icons[format!("ion:{id}")];
        let size = item["size"].as_u64().unwrap();
        assert_eq!(body, item["body"].as_str().unwrap(), "{id}");
        assert!(attrs.contains(r#"aria-hidden="true" role="img""#));
        assert!(attrs.contains(&format!(r#"width="{pixels}" height="{pixels}""#)));
        assert!(attrs.contains(&format!(r#"viewBox="0 0 {size} {size}""#)));
        if class.is_empty() {
            assert!(!attrs.contains("class="));
        } else {
            assert!(attrs.contains(&format!(r#"class="{class}""#)));
        }
    }
}

#[test]
fn safe_fallbacks() {
    for (attrs, expected) in [
        (Value::Null, "Developer"),
        (
            json!({"given_name":"\u{feff}","family_name":"\u{a0}","email":"<a>&"}),
            "&lt;a&gt;&amp;",
        ),
        (json!({"family_name":"\u{85}"}), "\u{85}"),
        (
            json!({"given_name":"{calls} <script>"}),
            "{calls} &lt;script&gt;",
        ),
    ] {
        assert!(phone(&attrs, "").contains(&format!("dev-ph-greet-name\">{expected}</span>")));
        assert_eq!(
            greeting_name(&desktop(&attrs, &Counts::default(), u64::to_string)),
            expected
        );
    }
}

#[test]
fn usable_at_settlement() {
    let keys = json!([{"status":"revoked"},{"status":"active","expiresAt":"99"},{"status":"active","expiresAt":"100"},{"status":"active","expiresAt":"101"},{"status":"active","expiresAt":"invalid"},{"status":"active","expiresAt":null}]);
    let counts = Counts::settled(&keys, &json!({"callCount":12345}), 100., |s| {
        s.parse().unwrap_or(f64::NAN)
    });
    let page = desktop(&Value::Null, &counts, |n| match n {
        12345 => "12.345".into(),
        _ => n.to_string(),
    });
    assert!(page.contains("dev-tabular\">3</strong>"));
    assert!(page.contains("dev-tabular\">12.345</strong>"));
    assert!(page.contains("Manage API keys"));
}

#[test]
fn independent_failures() {
    let show = |keys, usage| {
        desktop(
            &Value::Null,
            &Counts::settled(&keys, &usage, 0., |_| unreachable!()),
            u64::to_string,
        )
    };
    let empty = show(json!([]), Value::Null);
    assert!(empty.contains("You have no active keys yet."));
    assert!(empty.contains("dev-card-action\">Create an API key"));
    assert!(empty.contains("dev-tabular\">0</strong>"));
    assert_eq!(empty.matches('—').count(), 1);
    let missing = show(Value::Null, json!({"callCount":0}));
    assert!(missing.contains("Manage API keys"));
    assert_eq!(missing.matches('—').count(), 1);
    assert!(missing.contains("dev-tabular\">0</strong>"));
    assert_eq!(show(Value::Null, Value::Null).matches('—').count(), 2);
}

#[test]
fn phone_status_and_navigation() {
    for (state, tone, label) in [
        ("operational", "success", "All systems operational"),
        ("degraded_performance", "warning", "Degraded performance"),
        ("partial_outage", "danger", "Partial outage"),
        ("major_outage", "danger", "Major outage"),
        ("incident", "danger", "Active incident"),
        ("under_maintenance", "warning", "Under maintenance"),
        ("<script>", "neutral", "Status unavailable"),
    ] {
        let p = phone(&Value::Null, state);
        assert!(p.contains(&format!("dev-ph-status-live-{tone}\"")));
        let (_, status) = p.split_once("dev-ph-status-live-dot").unwrap();
        let (_, value) = status.split_once("</span>").unwrap();
        let (actual, close) = value.split_once("</span").unwrap();
        assert_eq!(actual, label);
        assert!(close.trim_start().starts_with('>'));
        assert!(p.contains("aria-label=\"Platform status\""));
        assert_eq!(p.matches("class=\"dev-ph-tile\"").count(), 4);
        for path in ["integrations", "connect", "api-keys", "billing"] {
            assert!(p.contains(&format!("/developers/{path}\"")));
        }
        assert!(!p.contains("Quick status"));
    }
}
