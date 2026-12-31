use serde_json::json;
use yc_shared::task_schedule::*;
#[test]
fn parameters_and_tasks() {
    let p=parameters(&json!({"resourceType":"Parameters","parameter":[{"name":"force","valueBoolean":true},{"name":"force","valueBoolean":false},{"name":"notify","valueBoolean":false},{"name":"deferUntil","valueDateTime":"2027-01-01T00:30+01:00"}]})).unwrap();
    assert!(p.force);
    assert_eq!(p.notify, Some(false));
    assert_eq!(p.defer_until.unwrap().as_iso(), "2026-12-31T23:30:00.000Z");
    assert!(parameters(&json!({"resourceType":"Parameters","parameter":[null]})).is_err());
    assert_eq!(parameters(&json!({"resourceType":"Parameters","parameter":[{"name":"deferUntil","valueDateTime":"bad"}]})).unwrap(),Options::default());
    assert_eq!(parameters(&json!({})).unwrap(), Options::default());
    assert!(instant(&"-000001".parse().unwrap()) < instant(&"0000".parse().unwrap()));
    let mut r:Schedule=serde_json::from_value(json!({"id":"s","templateInstanceId":"i","templateId":"t","templateVersion":1,"templateKind":"TASK_TEMPLATE","organisationId":"o","createdBy":"u","status":"unknown","scheduleInput":"label","materializedSeeds":[],"generatedTaskIds":[false,"a"],"metadata":null})).unwrap();
    let task = r.task(&[]);
    assert_eq!(task["status"], "draft");
    assert!(task.get("lastModified").is_none());
    assert_eq!(task["description"], "task template schedule");
    assert_eq!(task["extension"][6]["valueString"], "null");
    assert_eq!(task["extension"][7]["valueString"], "label");
    assert_eq!(task["output"][0]["valueReference"]["reference"], "Task/a");
    r.metadata =
        json!({"templateKind":"TASK_TEMPLATE","ownership":"USER_TEMPLATE","skippedSeeds":1});
    assert_eq!(
        r.task(&[])["extension"][10]["valueString"],
        r#"{"templateKind":"TASK_TEMPLATE","ownership":"USER_TEMPLATE","skippedSeeds":1}"#
    );
    r.activated_at = Some("2026".parse().unwrap());
    for (s, v) in [
        ("ACTIVE", "accepted"),
        ("COMPLETED", "completed"),
        ("CANCELLED", "cancelled"),
        ("PAUSED", "on-hold"),
    ] {
        r.status = s.into();
        let task = r.task(&["b".into()]);
        assert_eq!(task["status"], v);
        assert_eq!(task["authoredOn"], "2026-01-01T00:00:00.000Z");
        assert_eq!(task["output"][0]["valueReference"]["reference"], "Task/b");
    }
    let b = bundle([r].into_iter());
    assert_eq!(b["total"], 1);
    assert_eq!(b["entry"][0]["resource"]["status"], "on-hold")
}

#[test]
fn extensions_retain_the_stored_field_order_and_number_spelling() {
    let mut row: Schedule = serde_json::from_value(json!({
        "id":"a", "templateInstanceId":"i", "templateId":"t", "templateVersion":2,
        "templateKind":"TASK_TEMPLATE", "organisationId":"o", "createdBy":"u",
        "status":"ACTIVE", "scheduleInput":{"b":1.0, "a":[0.000001,1e21,0.0,true,null]},
        "materializedSeeds":[], "generatedTaskIds":[],
        "metadata":{"ownership":"ORG_TEMPLATE","templateKind":"TASK_TEMPLATE"}
    }))
    .unwrap();
    let task = row.task(&[]);
    assert_eq!(
        task["extension"][7]["valueString"],
        r#"{"b":1,"a":[0.000001,1e+21,0,true,null]}"#
    );
    assert_eq!(
        task["extension"][10]["valueString"],
        r#"{"ownership":"ORG_TEMPLATE","templateKind":"TASK_TEMPLATE"}"#
    );
    row.metadata = json!({"b":0,"42":"x","02":2,"2":3,"4294967295":4,"a":{"b":1,"a":2}});
    assert_eq!(
        row.task(&[])["extension"][10]["valueString"],
        r#"{"2":3,"42":"x","b":0,"02":2,"4294967295":4,"a":{"b":1,"a":2}}"#
    );
}

#[test]
fn regenerate_reads_only_notification_and_defer_options() {
    let body = json!({"resourceType":"Parameters","parameter":[
        {"name":"notify","valueBoolean":false},
        {"name":"deferUntil","valueDateTime":"2025-03-30T02:30:00"},
        null
    ]});
    assert!(parameters(&body).is_err());
    assert_eq!(
        parameters_with_local(&body, true, &|_| None),
        Err("Missing time zone")
    );
    let result = parameters_with_local(&body, true, &|value| {
        assert_eq!(value, "2025-03-30T02:30:00");
        "2025-03-30T01:30:00Z".parse().ok()
    })
    .unwrap();
    assert!(result.force);
    assert_eq!(result.notify, Some(false));
    assert_eq!(
        result.defer_until.unwrap().as_iso(),
        "2025-03-30T01:30:00.000Z"
    );
    assert!(
        parameters_with_local(&json!({}), true, &|_| None)
            .unwrap()
            .force
    );
}

#[test]
fn default_clock_preserves_utc_wall_time() {
    let body = json!({"resourceType":"Parameters","parameter":[
        {"name":"deferUntil","valueDateTime":"2027-03-28T02:30:00"}
    ]});
    assert_eq!(
        parameters(&body).unwrap().defer_until.unwrap().as_iso(),
        "2027-03-28T02:30:00.000Z"
    );
}

fn deferred(value: serde_json::Value) -> serde_json::Value {
    json!({"resourceType":"Parameters","parameter":[{"name":"deferUntil","valueDateTime":value}]})
}

#[test]
fn legacy_midnight_uses_service_zone_only_for_local_dates() {
    for s in ["03/30/2025", "2025-03-30 ", "  2025-03-30"] {
        let body = deferred(json!(s));
        assert_eq!(
            parameters_with_local(&body, true, &|_| None),
            Err("Missing time zone")
        );
        let opts = parameters_with_local(&body, false, &|clock| {
            assert_eq!(clock, "2025-03-30T00:00:00");
            "2025-03-29T23:00Z".parse().ok()
        })
        .unwrap();
        assert_eq!(
            opts.defer_until.unwrap().as_iso(),
            "2025-03-29T23:00:00.000Z"
        );
    }
    let opts = parameters_with_local(&deferred(json!("2025-03-30")), false, &|_| None).unwrap();
    assert_eq!(
        opts.defer_until.unwrap().as_iso(),
        "2025-03-30T00:00:00.000Z"
    );
}

#[test]
fn canonical_gmt_checks_weekday_and_clock() {
    for (s, iso) in [
        ("Tue, 29 Feb 2000 23:59:59 GMT", "2000-02-29T23:59:59.000Z"),
        ("Fri, 31 Dec 9999 00:01:02 GMT", "9999-12-31T00:01:02.000Z"),
    ] {
        let opts = parameters_with_local(&deferred(json!(s)), true, &|_| None).unwrap();
        assert_eq!(opts.defer_until.unwrap().as_iso(), iso);
    }
    for s in [
        "Mon, 29 Feb 2000 23:59:59 GMT",
        "Tue, 29 Feb 2000 24:00:00 GMT",
        "Tue, 29 Feb 2000 23:59:59 +0000",
        "Tue, 29 Feb 2000 23:59:59 GMT ",
        "Tue, 29 Foo 2000 23:59:59 GMT",
        "Sat, 31 Apr 2021 00:00:00 GMT",
        "Sun, 01 Jan 0099 00:00:00 GMT",
        "Tue, 29 Feb 2000 25:00:00 GMT",
    ] {
        assert!(parameters(&deferred(json!(s))).is_err(), "{s}");
    }
}

#[test]
fn fresh_apply_rejects_unresolved_deferrals() {
    for value in [
        json!("04/31/2026"),
        json!("02/29/1900"),
        json!("01/01/0099"),
        json!("1/2/2026"),
        json!("01/2026"),
        json!("2025-02-29 "),
        json!("2025-01-01\t"),
        json!("bad"),
        json!(1),
        json!(false),
        json!({}),
        json!([]),
    ] {
        assert!(parameters_with_local(&deferred(value), false, &|s| s.parse().ok()).is_err());
    }
    assert!(
        parameters(&deferred(json!("01/01/0100")))
            .unwrap()
            .defer_until
            .is_some()
    );
}
