use serde_json::{Value, json};
use yc_backend::mobile_configuration::*;

fn response(raw: &str) -> Response {
    get_mobile_config(Ok(&Settings {
        mobile_app_update_json: Some(raw.into()),
        ..Settings::default()
    }))
}

fn body(s: &str) -> Value {
    serde_json::from_str(s).unwrap()
}

#[test]
fn large_build_number_keeps_the_final_bit_when_rounding() {
    let update = response(r#"{"latestBuildNumber":"0x1000000000000081"}"#);
    assert!(update.issues.is_empty());
    assert_eq!(
        body(&update.body)["appUpdate"]["latestBuildNumber"],
        1_152_921_504_606_847_200_u64
    );
}

#[test]
fn empty_settings_have_ordered_defaults_and_public_cache() {
    let r = get_mobile_config(Ok(&Settings::default()));
    assert_eq!(r.status, 200);
    assert_eq!(
        r.cache_control,
        Some("public, max-age=60, stale-while-revalidate=30")
    );
    assert_eq!(
        r.body,
        r#"{"env":"dev","apiBaseUrl":"","enableReviewLogin":false,"enablePayments":false}"#
    );
    assert!(r.issues.is_empty());
}

#[test]
fn unavailable_settings_return_only_the_generic_error() {
    let r = get_mobile_config(Err(Unavailable));
    assert_eq!(r.status, 500);
    assert_eq!(r.cache_control, None);
    assert_eq!(r.body, r#"{"message":"Unable to load mobile config"}"#);
    assert!(r.issues.is_empty());
}

#[test]
fn environments_normalize_without_collapsing_aliases() {
    for (input, expected) in [
        ("\u{feff} PROD\t", "prod"),
        (" production", "production"),
        ("Staging", "staging"),
        ("DeVeLoPmEnT", "development"),
        ("dev", "dev"),
        ("preview", "dev"),
        ("\u{85}prod", "dev"),
    ] {
        let r = get_mobile_config(Ok(&Settings {
            node_env: Some(input.into()),
            ..Settings::default()
        }));
        assert_eq!(body(&r.body)["env"], expected);
    }
}

#[test]
fn distinct_flag_rules_and_blank_optional_fields_are_preserved() {
    let mut s = Settings {
        mobile_api_base_url: Some("  placeholder  ".into()),
        enable_payments: Some(" True ".into()),
        enable_review_login: Some(" TRUE ".into()),
        stripe_publishable_key: Some("".into()),
        sentry_dsn: Some("fixture".into()),
        force_liquid_glass_border: Some(" fAlSe ".into()),
        ..Settings::default()
    };
    let r = get_mobile_config(Ok(&s));
    assert_eq!(
        r.body,
        r#"{"env":"dev","apiBaseUrl":"  placeholder  ","enableReviewLogin":true,"enablePayments":false,"stripePublishableKey":"","sentryDsn":"fixture","forceLiquidGlassBorder":false}"#
    );
    s.enable_payments = Some("true".into());
    s.enable_review_login = Some("1".into());
    let v = body(&get_mobile_config(Ok(&s)).body);
    assert_eq!(v["enablePayments"], true);
    assert_eq!(v["enableReviewLogin"], false);
    assert!(serde_json::from_str::<Settings>(r#"{"OTHER":"x"}"#).is_err());
}

#[test]
fn primary_is_selected_even_when_empty_or_malformed() {
    let mut s = Settings {
        mobile_app_update: Some(r#"{"force":true}"#.into()),
        ..Settings::default()
    };
    assert_eq!(
        body(&get_mobile_config(Ok(&s)).body)["appUpdate"]["force"],
        true
    );
    s.mobile_app_update_json = Some(r#"{"force":false}"#.into());
    assert_eq!(
        body(&get_mobile_config(Ok(&s)).body)["appUpdate"]["force"],
        false
    );
    for raw in ["", " ", "{", "{bad}"] {
        s.mobile_app_update_json = Some(raw.into());
        let r = get_mobile_config(Ok(&s));
        assert_eq!(r.status, 200);
        assert!(body(&r.body).get("appUpdate").is_none());
        if raw.is_empty() {
            assert!(r.issues.is_empty());
        } else {
            assert_eq!(r.issues, ["mobile-config appUpdate JSON parse failed"]);
        }
    }
}

#[test]
fn nonobjects_and_unrecognized_fields_do_not_produce_a_policy() {
    for raw in ["null", "0", "false", "[]", r#""policy""#] {
        let r = response(raw);
        assert!(body(&r.body).get("appUpdate").is_none());
        assert_eq!(r.issues, ["appUpdate payload is not an object"]);
    }
    for raw in [
        "{}",
        r#"{"noise":1,"ios":{},"android":{"appStoreId":false}}"#,
    ] {
        let r = response(raw);
        assert!(body(&r.body).get("appUpdate").is_none());
        assert!(r.issues.is_empty());
    }
}

#[test]
fn full_policy_is_emitted_in_normalizer_order() {
    let input = json!({
        "android":{"appStoreId":"ignored","force":" false ","storeUrl":" android "},
        "ios":{"title":"i","appStoreId":" x "},
        "androidStoreUrl":" d ","iosStoreUrl":" i ","storeUrl":" u ","appStoreId":" id ",
        "title":" α ","message":" notice ","latestVersion":" v2 ","minimumSupportedVersion":" 1 ",
        "enabled":true,"force":" FaLsE ","latestBuildNumber":"003","minimumSupportedBuildNumber":0,"remindAfterHours":"1.0"
    });
    let (config, issues) = parse_app_update_config(&input);
    assert!(issues.is_empty());
    assert_eq!(
        serde_json::to_string(&config.unwrap()).unwrap(),
        r#"{"enabled":true,"force":false,"title":"α","message":"notice","minimumSupportedVersion":"1","latestVersion":"v2","minimumSupportedBuildNumber":0,"latestBuildNumber":3,"remindAfterHours":1,"storeUrl":"u","appStoreId":"id","iosStoreUrl":"i","androidStoreUrl":"d","ios":{"title":"i","appStoreId":"x"},"android":{"force":false,"storeUrl":"android"}}"#
    );
}

#[test]
fn issue_sequence_includes_repeat_checks_and_border_last() {
    let s=Settings{force_liquid_glass_border:Some("no".into()),mobile_app_update_json:Some(json!({
        "android":[],"ios":{"message":null,"latestBuildNumber":-1,"appStoreId":false},
        "enable":0,"force":"no","enabled":1,"title":null,"message":" ","minimumSupportedVersion":[],"latestVersion":42,
        "minimumSupportedBuildNumber":"-2","latestBuildNumber":1.5,"remindAfterHours":0,
        "storeUrl":false,"appStoreId":0,"iosStoreUrl":" ","androidStoreUrl":{},
    }).to_string()),..Settings::default()};
    let r = get_mobile_config(Ok(&s));
    let mut expected: Vec<_> = [
        "enabled",
        "force",
        "title",
        "message",
        "minimumSupportedVersion",
        "latestVersion",
        "minimumSupportedBuildNumber",
        "latestBuildNumber",
        "remindAfterHours",
        "storeUrl",
        "appStoreId",
        "iosStoreUrl",
        "androidStoreUrl",
        "storeUrl",
        "appStoreId",
        "ios.message",
        "ios.latestBuildNumber",
        "ios.appStoreId",
    ]
    .map(|n| format!("appUpdate.{n} is invalid"))
    .into();
    expected.push("appUpdate.android must be an object".into());
    expected.push("mobile-config forceLiquidGlassBorder is invalid".into());
    assert_eq!(r.issues, expected);
    assert!(body(&r.body).get("appUpdate").is_none());
    assert!(body(&r.body).get("forceLiquidGlassBorder").is_none());
}

#[test]
fn valid_siblings_survive_invalid_fields_and_platforms() {
    let r = response(
        r#"{"ios":null,"android":{"title":"x","appStoreId":0,"enabled":false},"force":"0","latestBuildNumber":"-0","remindAfterHours":"0"}"#,
    );
    assert_eq!(
        r.issues,
        [
            "appUpdate.force is invalid",
            "appUpdate.remindAfterHours is invalid",
            "appUpdate.ios must be an object"
        ]
    );
    assert_eq!(
        body(&r.body)["appUpdate"],
        json!({"latestBuildNumber":0,"android":{"title":"x","enabled":false}})
    );
}

#[test]
fn integer_normalization_preserves_js_radices_and_exponents() {
    for (input, expected) in [
        ("0x10", "16"),
        ("0B101", "5"),
        (" 0o12 ", "10"),
        ("1.2e2", "120"),
        ("1e21", "1e+21"),
        ("9007199254740993", "9007199254740992"),
    ] {
        let r = response(&json!({"remindAfterHours":input}).to_string());
        assert!(r.issues.is_empty());
        assert!(
            r.body
                .ends_with(&format!("\"remindAfterHours\":{expected}}}}}"))
        );
    }
    for value in [
        json!("-1"),
        json!(false),
        json!("0o8"),
        json!("1e309"),
        json!(""),
        json!("NaN"),
        json!(0.9),
        json!([]),
    ] {
        let r = response(&json!({"latestBuildNumber":value}).to_string());
        assert_eq!(r.issues, ["appUpdate.latestBuildNumber is invalid"]);
    }
}
