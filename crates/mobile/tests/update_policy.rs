use serde_json::{Value, json};
use yc_mobile::update_policy::*;

fn identity(platform: Platform) -> AppIdentity<'static> {
    AppIdentity {
        platform,
        version: Some("1.2.0"),
        build_number: Some("10"),
        bundle_id: Some("fixture.invalid"),
    }
}

fn prompt(platform: Platform, policy: Value) -> Option<Prompt> {
    evaluate_app_update_prompt(&json!({"appUpdate":policy}), &identity(platform))
}

#[test]
fn selected_non_text_destination_never_falls_through_to_another_store() {
    for platform in [Platform::Ios, Platform::Android] {
        let choice = json!({
            "force": true,
            "storeUrl": "market://details?id=fixture.invalid",
            "android": { "storeUrl": 17 },
            "ios": { "storeUrl": 17 }
        });
        let result = prompt(platform, choice).unwrap();
        assert_eq!(result.kind, Kind::Required);
        assert!(result.update_target().is_none());
        assert_eq!(json!(result)["storeUrl"], 17);
    }
}

#[test]
fn explicit_false_and_null_have_distinct_store_meanings() {
    for (value, required) in [
        (json!(false), false),
        (json!(0), false),
        (json!({}), true),
        (json!([]), true),
    ] {
        let result = prompt(
            Platform::Android,
            json!({"force":true,"androidStoreUrl":value}),
        )
        .unwrap();
        assert_eq!(result.kind == Kind::Required, required);
        assert_eq!(json!(result)["storeUrl"], value);
        assert!(result.update_target().is_none());
    }
    let inherited=prompt(Platform::Android, json!({"force":true,"androidStoreUrl":null,"storeUrl":"market://details?id=fixture.invalid"})).unwrap();
    assert_eq!(
        inherited.update_target(),
        Some("market://details?id=fixture.invalid")
    );
    let fallback = prompt(
        Platform::Ios,
        json!({"force":true,"iosStoreUrl":false,"appStoreId":"123"}),
    )
    .unwrap();
    assert_eq!(
        fallback.update_target(),
        Some("itms-apps://itunes.apple.com/app/id123")
    );
}

#[test]
fn installed_build_exactly_at_the_minimum_needs_no_update() {
    let installed = AppIdentity {
        build_number: Some("0x1000000000000081"),
        ..identity(Platform::Ios)
    };
    let config =
        json!({"appUpdate": {"minimumSupportedBuildNumber": 1_152_921_504_606_847_200_u64}});
    assert!(evaluate_app_update_prompt(&config, &installed).is_none());
}

#[test]
fn version_comparison_uses_four_ascii_digit_components() {
    for (a, b, expected) in [
        ("v1.2", "1.2.0.0", 0),
        ("1.2.0.1.0", "1.2.0.1.9", 0),
        ("1.2.0.1", "1.2", 1),
        ("1.02b3", "1.22", 1),
        ("1.20", "1.100", -1),
        ("..", "", 0),
        ("1.９", "1.1", -1),
        ("1.0-alpha", "1.0", 0),
        ("1.3.8", "2.0", -1),
    ] {
        assert_eq!(compare_versions(a, b), expected);
        assert_eq!(compare_versions(b, a), -expected);
    }
    assert_eq!(compare_versions(&"9".repeat(400), "0"), 0);
}

#[test]
fn no_prompt_for_absent_disabled_or_current_release() {
    assert!(evaluate_app_update_prompt(&json!({}), &identity(Platform::Ios)).is_none());
    for v in [
        Value::Null,
        json!([]),
        json!({}),
        json!({"enabled":"yes","latestVersion":"9"}),
        json!({"enabled":false,"latestBuildNumber":11}),
        json!({"enabled":"true","latestVersion":"1.2","latestBuildNumber":10}),
        json!({"enabled":true,"latestVersion":"1.1","latestBuildNumber":"bad"}),
        json!({"minimumSupportedVersion":"1.2","minimumSupportedBuildNumber":10}),
    ] {
        assert!(prompt(Platform::Ios, v).is_none());
    }
}

#[test]
fn minimums_and_force_apply_even_when_suggestions_disabled() {
    for v in [
        json!({"minimumSupportedVersion":" 1.2.0.1 "}),
        json!({"enabled":false,"minimumSupportedBuildNumber":"11"}),
        json!({"enabled":"false","force":" tRue "}),
        json!({"force":true,"latestVersion":"0"}),
    ] {
        assert_eq!(prompt(Platform::Android, v).unwrap().kind, Kind::Required);
    }
}

#[test]
fn version_or_build_alone_can_suggest_an_update() {
    for v in [
        json!({"enabled":"true","latestVersion":"1.3","latestBuildNumber":0}),
        json!({"enabled":true,"latestVersion":"1","latestBuildNumber":"0xB"}),
    ] {
        let p = prompt(Platform::Android, v).unwrap();
        assert_eq!(p.kind, Kind::Optional);
        assert_eq!(
            p.update_target(),
            Some("market://details?id=fixture.invalid")
        );
    }
}

#[test]
fn platform_false_zero_and_blank_override_fields_independently() {
    let v = json!({"force":true,"enabled":false,"title":"base","message":"shared",
        "minimumSupportedVersion":" 1 ","minimumSupportedBuildNumber":50,"latestVersion":" 2 ","latestBuildNumber":42,
        "remindAfterHours":1,"android":{"force":false,"enabled":"TRUE","title":"","latestVersion":" ",
        "minimumSupportedBuildNumber":0,"latestBuildNumber":"bad","remindAfterHours":"2.5","message":null}});
    let p = prompt(Platform::Android, v.clone()).unwrap();
    assert_eq!(
        serde_json::to_string(&p).unwrap(),
        r#"{"kind":"optional","title":"","message":"shared","storeUrl":"market://details?id=fixture.invalid","remindAfterHours":2.5,"currentVersion":"1.2.0","currentBuildNumber":10,"latestVersion":"2","minimumSupportedVersion":"1","minimumSupportedBuildNumber":0}"#
    );
    assert_eq!(prompt(Platform::Ios, v).unwrap().kind, Kind::Required);
}

#[test]
fn ios_direct_store_precedes_id_and_platform_precedes_global() {
    let mut v = json!({"force":true,"storeUrl":"https://apps.apple.com/base","iosStoreUrl":"https://apps.apple.com/ios",
        "appStoreId":"global","ios":{"appStoreId":" item ","storeUrl":"https://itunes.apple.com/local"}});
    for (expected, clear) in [
        ("https://itunes.apple.com/local", "/ios/storeUrl"),
        ("https://apps.apple.com/ios", "/iosStoreUrl"),
        ("https://apps.apple.com/base", "/storeUrl"),
        ("itms-apps://itunes.apple.com/app/iditem", "/ios/appStoreId"),
        ("itms-apps://itunes.apple.com/app/idglobal", "/appStoreId"),
    ] {
        assert_eq!(
            prompt(Platform::Ios, v.clone()).unwrap().update_target(),
            Some(expected)
        );
        *v.pointer_mut(clear).unwrap() = Value::Null;
    }
}

#[test]
fn ios_search_escapes_utf8_without_downgrading_force() {
    let mut id = identity(Platform::Ios);
    id.bundle_id = Some("X!~*'()_-. /?%&é🙂");
    let p = evaluate_app_update_prompt(&json!({"appUpdate":{"force":true,"appStoreId":"  "}}), &id)
        .unwrap();
    assert_eq!(p.kind, Kind::Required);
    assert_eq!(
        p.update_target(),
        Some("https://apps.apple.com/search?term=X!~*'()_-.%20%2F%3F%25%26%C3%A9%F0%9F%99%82")
    );
}

#[test]
fn android_url_order_includes_explicit_empty_override() {
    let mut v = json!({"force":true,"storeUrl":"market://details?base","androidStoreUrl":"market://details?android",
        "android":{"storeUrl":"market://details?local"}});
    let target = |policy: Value| {
        prompt(Platform::Android, policy)
            .unwrap()
            .update_target()
            .map(str::to_owned)
    };
    assert_eq!(target(v.clone()).unwrap(), "market://details?local");
    v["android"]["storeUrl"] = json!("");
    let empty = prompt(Platform::Android, v.clone()).unwrap();
    assert_eq!(empty.kind, Kind::Optional);
    assert_eq!(empty.update_target(), None);
    v["android"] = Value::Null;
    assert_eq!(target(v.clone()).unwrap(), "market://details?android");
    v["androidStoreUrl"] = Value::Null;
    assert_eq!(target(v).unwrap(), "market://details?base");
}

#[test]
fn other_platform_requires_a_resolved_target_for_required_kind() {
    let p = prompt(
        Platform::Other,
        json!({"minimumSupportedBuildNumber":99,"iosStoreUrl":"https://apps.apple.com/"}),
    )
    .unwrap();
    assert_eq!(p.kind, Kind::Optional);
    assert_eq!(json!(p)["storeUrl"], Value::Null);
    let p = prompt(
        Platform::Other,
        json!({"force":true,"storeUrl":"market://details?x"}),
    )
    .unwrap();
    assert_eq!(p.kind, Kind::Required);
    assert_eq!(p.update_target(), Some("market://details?x"));
}

#[test]
fn store_allowlist_is_anchored_and_keeps_path_delimiters() {
    for url in [
        "HTTPS://Apps.Apple.Com/",
        "https://itunes.apple.com/x",
        "itms-apps://itunes.apple.com/app/idfixture",
        "https://play.google.com/STORE/APPS/test",
        "MARKET://DETAILS?",
    ] {
        assert!(is_trusted_store_url(url));
    }
    for url in [
        "http://apps.apple.com/",
        "https://apps.apple.com",
        "https://apps.apple.com.invalid/",
        "https://itunes.apple.com@fixture.invalid/",
        "https://play.google.com/store/app/",
        "https://play.google.com/store/apps",
        " market://details?id=test",
        "market://detailsX",
        "itms-apps://apps.apple.com/",
        "fixture:market://details?",
        "https://apps.apple.com:443/",
        "🙂",
    ] {
        assert!(!is_trusted_store_url(url));
    }
}

#[test]
fn untrusted_remote_choice_never_becomes_an_action() {
    let p=prompt(Platform::Ios,json!({"force":true,"ios":{"storeUrl":"https://fixture.invalid/"},"storeUrl":"https://apps.apple.com/"})).unwrap();
    assert_eq!(p.kind, Kind::Required);
    assert_eq!(json!(p)["storeUrl"], "https://fixture.invalid/");
    assert_eq!(p.update_target(), None);
}

#[test]
fn metadata_defaults_and_numeric_formats_match_the_client() {
    let c = json!({"appUpdate":{"force":true,"latestBuildNumber":"0b11","minimumSupportedBuildNumber":"0o10"}});
    let mut id = AppIdentity {
        platform: Platform::Android,
        version: None,
        build_number: None,
        bundle_id: None,
    };
    let p = evaluate_app_update_prompt(&c, &id).unwrap();
    assert_eq!(p.current_version, "0.0.0");
    assert_eq!(p.current_build_number, 0.0);
    assert_eq!(p.latest_build_number, Some(3.0));
    assert_eq!(p.minimum_supported_build_number, Some(8.0));
    assert_eq!(
        p.update_target(),
        Some("market://details?id=unknown.bundle.id")
    );
    for (raw, expected) in [
        ("bad", 0.0),
        (" 1.2e2 ", 120.0),
        ("1e309", 0.0),
        ("0b2", 0.0),
        ("-3", -3.0),
    ] {
        id.build_number = Some(raw);
        assert_eq!(
            evaluate_app_update_prompt(&c, &id)
                .unwrap()
                .current_build_number,
            expected
        );
    }
}

#[test]
fn reminder_hours_fall_back_only_if_not_positive_and_finite() {
    for v in [
        json!(false),
        json!(""),
        json!("-1"),
        json!(0),
        json!("1e309"),
        json!("bad"),
    ] {
        assert_eq!(
            prompt(Platform::Ios, json!({"force":true,"remindAfterHours":v}))
                .unwrap()
                .remind_after_hours,
            24.0
        );
    }
    for (v, wire) in [("0.25", "0.25"), ("1e-7", "1e-7"), ("1e21", "1e+21")] {
        let p = prompt(Platform::Ios, json!({"force":true,"remindAfterHours":v})).unwrap();
        assert!(
            serde_json::to_string(&p)
                .unwrap()
                .contains(&format!("\"remindAfterHours\":{wire},"))
        );
    }
}

#[test]
fn reminder_includes_exact_clock_boundary_and_truncates_milliseconds() {
    let last = Some("1970-01-01T00:00:00.1239Z");
    assert!(!should_show_optional_prompt(last, 0.5, 1_800_122));
    assert!(should_show_optional_prompt(last, 0.5, 1_800_123));
    assert!(!should_show_optional_prompt(last, 0.5, 0));
    assert!(should_show_optional_prompt(
        Some("1969-12-31T23:59:59.999Z"),
        0.0,
        -1
    ));
}

#[test]
fn offsets_leap_days_and_midnight_are_elapsed_time() {
    for raw in [
        "1970",
        "1970-01",
        "1970-01-01",
        "1970-01-01T00:00",
        "1970-01-01T05:30+05:30",
        "1969-12-31T20:00:00-0400",
        "1969-12-31T24:00Z",
        "+001970-01-01T00:00z",
    ] {
        assert!(!should_show_optional_prompt(Some(raw), 1.0, 3_599_999));
        assert!(should_show_optional_prompt(Some(raw), 1.0, 3_600_000));
    }
    let leap = Some("2024-02-29T00:00:00Z");
    assert!(!should_show_optional_prompt(leap, 24.0, 1_709_251_199_999));
    assert!(should_show_optional_prompt(leap, 24.0, 1_709_251_200_000));
    assert!(!should_show_optional_prompt(
        Some("-000001-01-01T00:00Z"),
        1.0,
        -62_198_755_200_000
    ));
}

#[test]
fn invalid_or_absent_reminder_dates_prompt_immediately() {
    assert!(should_show_optional_prompt(None, 24.0, 0));
    for raw in [
        "",
        "not-a-date",
        "2024-00-01",
        "2024-10-32",
        "2024-02-01T24:01Z",
        "2024-02-01T23:59:60Z",
        "2024-02-01T11:10:01.xZ",
        "2024-02-01T10:00+24:00",
        "2024-02-01T10:00-0",
        "2024-02-01T10:00:00:1Z",
        "2024-02-01Txy:00Z",
        "+999999-01-01T00:00Z",
    ] {
        assert!(should_show_optional_prompt(Some(raw), 24.0, 0));
    }
}
