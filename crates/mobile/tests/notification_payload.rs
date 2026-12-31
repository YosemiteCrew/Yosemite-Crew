use serde_json::{Value, json};
use yc_mobile::notification_navigation::{
    Blob, Codec, Json, JsonValue, Link, Params, RawParams, Record, Text, build,
};
use yc_mobile::notification_payload::Payload;

fn fields(values: &[(&str, &str)]) -> Payload {
    Payload::received(
        Record(5),
        values.iter().map(|(k, v)| (k.to_string(), v.to_string())),
    )
}

#[test]
fn queued_data_preserves_unknown_fields_and_partial_navigation_overrides() {
    let source = fields(&[
        ("navigationId", "appointments"),
        ("root", ""),
        ("tab", "Documents"),
        ("screen", "DocumentDetails"),
        ("params", r#"{"nested":[false,2,"🍁"]}"#),
        ("extra", "one\ntwo"),
    ]);
    let blob = source.serialize(source.data().unwrap()).unwrap();
    let encoded = source.encoded(blob).unwrap();
    let object: Value = serde_json::from_str(&encoded).unwrap();
    assert_eq!(object["extra"], "one\ntwo");
    let stored = Payload::stored(Record(6), encoded);
    let data = stored.parse_record(Blob(6)).unwrap();
    assert_eq!(data.navigation_id, Some("appointments"));
    let intent = build(data, &stored).unwrap();
    assert_eq!(intent.root.as_deref(), Some(""));
    assert_eq!(intent.tab.as_deref(), Some("Documents"));
    assert_eq!(intent.stack_screen.as_deref(), Some("DocumentDetails"));
    let expected = Some(json!({"nested":[false,2,"🍁"]}));
    assert_eq!(stored.params(intent.params).unwrap(), expected);
    assert_eq!(stored.params(intent.params).unwrap(), expected);
}

#[test]
fn links_obey_field_precedence_even_when_an_earlier_field_is_empty() {
    for (record, expected) in [
        (r#"{"deepLink":"a","deeplink":"b","url":"c"}"#, "a"),
        (r#"{"deeplink":"b","url":"c"}"#, "b"),
        (r#"{"url":"c"}"#, "c"),
    ] {
        let payload = Payload::stored(Record(7), record.into());
        let intent = build(payload.data().unwrap(), &payload).unwrap();
        assert_eq!(payload.link(intent.deep_link.unwrap()).unwrap(), expected);
    }
    let empty = fields(&[("deepLink", ""), ("url", "other")]);
    let data = empty.data().unwrap();
    assert!(data.deep_link == Some(Text::Empty));
    assert!(build(data, &empty).is_none());
    assert!(empty.link(Link(5)).is_err());
}

#[test]
fn navigation_preserves_absence_null_scalars_and_malformed_text() {
    for (raw, expected) in [
        (None, None),
        (Some(""), None),
        (Some("null"), Some(Value::Null)),
        (Some("true"), Some(json!(true))),
        (Some("0"), Some(json!(0))),
        (Some(r#""quoted""#), Some(json!("quoted"))),
        (Some("[]"), Some(json!([]))),
        (Some("  "), Some(json!({"value":"  "}))),
        (Some("{bad"), Some(json!({"value":"{bad"}))),
    ] {
        let mut data = vec![("navigationId", "home")];
        if let Some(text) = raw {
            data.push(("params", text));
        }
        let payload = fields(&data);
        let intent = build(payload.data().unwrap(), &payload).unwrap();
        assert_eq!(payload.params(intent.params).unwrap(), expected);
    }
}

#[test]
fn callbacks_cannot_resolve_another_payloads_aliases() {
    let a = fields(&[("url", "a"), ("params", "false")]);
    let b = Payload::stored(Record(2), r#"{"url":"b","params":"true"}"#.into());
    let data = a.data().unwrap();
    let intent = build(data, &a).unwrap();
    assert!(b.link(intent.deep_link.unwrap()).is_err());
    assert!(b.serialize(data).is_err());
    assert!(b.parse_record(Blob(5)).is_err());
    assert!(b.encoded(Blob(5)).is_err());
    assert!(b.parse_params(RawParams(5)).is_err());
    assert!(b.params(intent.params).is_err());
    assert!(
        b.params(Params::Wrapped {
            value: RawParams(5)
        })
        .is_err()
    );
    assert_eq!(
        b.params(Params::Parsed(Json::Value(JsonValue(2)))).unwrap(),
        Some(json!(true))
    );
    assert!(fields(&[]).parse_params(RawParams(5)).is_err());
    assert!(
        fields(&[("params", "")])
            .parse_params(RawParams(5))
            .is_err()
    );
}

#[test]
fn nested_numeric_params_follow_the_runtime_while_string_ids_remain_exact() {
    let source = fields(&[
        ("navigationId", "home"),
        (
            "params",
            r#"{"id":"9007199254740993","rows":[9007199254740993,-9007199254740993]}"#,
        ),
    ]);
    let intent = build(source.data().unwrap(), &source).unwrap();
    let expected =
        json!({"id":"9007199254740993","rows":[9007199254740992_i64,-9007199254740992_i64]});
    assert_eq!(source.params(intent.params).unwrap(), Some(expected));
}

#[test]
fn platform_fields_match_the_text_seen_by_navigation_and_deferred_storage() {
    let source = Payload::from_json(
        Record(7),
        r#"{"navigationId":"tasks","params":{"v":[1e-6,1e21,0.2]},"screen":null,"flag":false,"url":5,"8":0,"1":"v"}"#,
    )
    .unwrap();
    let data = source.data().unwrap();
    assert_eq!(data.screen, Some(""));
    let intent = build(data, &source).unwrap();
    assert_eq!(source.link(intent.deep_link.unwrap()).unwrap(), "5");
    let stored = source.encoded(source.serialize(data).unwrap()).unwrap();
    assert_eq!(
        stored,
        r#"{"1":"v","8":"0","navigationId":"tasks","params":"{\"v\":[0.000001,1e+21,0.2]}","screen":"","flag":"false","url":"5"}"#
    );
    let absent = Payload::from_json(Record(8), "null").unwrap();
    assert!(build(absent.data().unwrap(), &absent).is_none());
    for invalid in ["{", "2", "[]"] {
        assert!(Payload::from_json(Record(9), invalid).is_err());
    }
}

#[test]
fn invalid_deferred_records_never_become_navigation_requests() {
    for bad in [
        "",
        "broken",
        "[]",
        "false",
        "null",
        r#"{"url":42}"#,
        r#"{"params":{}}"#,
    ] {
        let payload = Payload::stored(Record(3), bad.into());
        assert!(payload.parse_record(Blob(3)).is_err());
        assert!(payload.encoded(Blob(3)).is_err());
        assert!(payload.link(Link(3)).is_err());
        assert!(payload.parse_params(RawParams(3)).is_err());
    }
}
