#[path = "support/postgres.rs"]
mod fixture;
#[path = "support/practice.rs"]
mod practice;
#[path = "support/projection.rs"]
mod projection;

use fixture::Cluster;
use postgres::Client;
use serde_json::{Value, json};

const PATH: &str = "/v1/pms/organisation/org/patient-flags";
const NOW: &str = "1970-01-01T00:00:00.000Z";

fn setup(extra: &str) -> (Cluster, Client) {
    projection::start(&[
        "CREATE TYPE \"AuditEventType\" AS ENUM ();",
        include_str!(
            "../../../packages/database/prisma/migrations/20260630730000_add_patient_flag/migration.sql"
        ),
        include_str!("patient_flags/records.sql"),
        extra,
    ])
}

fn send(
    c: &Cluster,
    user: &'static str,
    method: &str,
    tail: &str,
    input: Option<Value>,
    status: u16,
) -> Value {
    let uri = format!("{PATH}{tail}");
    let (_, bytes) = practice::exchange(c, user, method, &uri, input.as_ref(), status);
    serde_json::from_slice(&bytes).unwrap()
}

fn entry(patient: &str) -> Value {
    json!({"patientId":patient,"title":"Example","flagType":"OTHER"})
}

fn counts(db: &mut Client) -> (i64, i64) {
    let row = db
        .query_one(
            r#"SELECT (SELECT count(*) FROM "PatientFlag"),(SELECT count(*) FROM "AuditTrail")"#,
            &[],
        )
        .unwrap();
    (row.get(0), row.get(1))
}

#[test]
fn view_and_edit_rights_are_distinct_and_require_a_web_membership() {
    let (c, mut db) = setup("");
    for (actor, status) in [
        ("anonymous", 401),
        ("parent", 403),
        ("editor", 403),
        ("inactive", 403),
    ] {
        send(&c, actor, "GET", "", None, status);
    }
    for (method, path) in [("POST", ""), ("PATCH", "/old"), ("POST", "/old/resolve")] {
        send(&c, "reader", method, path, Some(entry("p")), 403);
    }
    assert_eq!(counts(&mut db), (5, 0));
    assert_eq!(
        send(&c, "reader", "GET", "/old", None, 200)["title"],
        "Existing"
    );
    assert_eq!(
        send(&c, "editor", "POST", "", Some(entry("p")), 201)["createdBy"],
        Value::Null
    );
    assert_eq!(counts(&mut db), (6, 1));
}

#[test]
fn severity_then_creation_order_and_filter_combinations_are_stable() {
    let (c, _db) = setup("");
    for (filters, ids) in [
        ("", vec!["high", "new", "old", "done"]),
        ("?patientId=p", vec!["new", "old"]),
        ("?flagType=OTHER&isActive=true", vec!["high", "old"]),
        ("?severity=MEDIUM&flagType=VIP&patientId=p", vec!["new"]),
        ("?isActive=false", vec!["done"]),
        ("?isActive=unknown", vec!["high", "new", "old", "done"]),
        ("?patientId=p&severity=HIGH", vec![]),
    ] {
        let rows = send(&c, "reader", "GET", filters, None, 200);
        let actual: Vec<_> = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["id"].as_str().unwrap())
            .collect();
        assert_eq!(actual, ids, "{filters}");
    }
    for bad in [
        "?flagType=invalid",
        "?severity=none",
        "?patientId=p&patientId=p2",
        "?flagType=OTHER&flagType=VIP",
        "?severity=LOW&severity=HIGH",
    ] {
        assert_eq!(
            send(&c, "member", "GET", bad, None, 500),
            json!({"error":"Internal server error."})
        );
    }
}

#[test]
fn detail_and_head_include_the_same_record_and_preserve_milliseconds() {
    let (c, _db) = setup("");
    let path = "/V1/PMS/Organisation/org/Patient-Flags/high/";
    let (len, data) = practice::exchange(&c, "reader", "GET", path, None, 200);
    let (head, empty) = practice::exchange(&c, "reader", "HEAD", path, None, 200);
    assert_eq!(head, len);
    assert!(empty.is_empty());
    assert_eq!(
        serde_json::from_slice::<Value>(&data).unwrap(),
        json!({
            "id":"high","organisationId":"org","patientId":"p2","flagType":"OTHER","severity":"HIGH","title":"Urgent","description":null,
            "isActive":true,"createdBy":null,"resolvedAt":null,"resolvedBy":null,
            "createdAt":"2024-01-01T01:02:03.004Z","updatedAt":"2024-01-01T01:02:03.004Z"
        })
    );
    send(&c, "member", "GET", "/HIGH", None, 404);
    send(&c, "member", "GET", "/high/more", None, 404);
}

#[test]
fn foreign_flags_are_absent_even_when_the_actor_works_at_both_practices() {
    let (c, mut db) = setup("");
    for (method, tail) in [
        ("GET", "/outside"),
        ("PATCH", "/outside"),
        ("POST", "/outside/resolve"),
    ] {
        let body = send(
            &c,
            "member",
            method,
            tail,
            Some(json!({"title":"Sample"})),
            404,
        );
        assert_eq!(body, json!({"error":"Patient flag not found."}));
    }
    let (_, data) = practice::exchange(
        &c,
        "member",
        "GET",
        "/v1/pms/organisation/other/patient-flags/outside",
        None,
        200,
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&data).unwrap()["title"],
        "Elsewhere"
    );
    assert_eq!(counts(&mut db), (5, 0));
}

#[test]
fn recording_requires_an_active_link_to_the_current_practice() {
    let (c, mut db) = setup("");
    for id in ["pending", "away", "unknown"] {
        assert_eq!(
            send(&c, "member", "POST", "", Some(entry(id)), 404),
            json!({"error":"Companion not found."})
        );
    }
    db.execute(
        r#"UPDATE "PatientOrganisation" SET status='PENDING' WHERE id='a'"#,
        &[],
    )
    .unwrap();
    send(
        &c,
        "member",
        "PATCH",
        "/new",
        Some(json!({"description":"Edit"})),
        404,
    );
    send(&c, "member", "POST", "/old/resolve", Some(json!({})), 404);
    assert_eq!(
        send(&c, "reader", "GET", "/new", None, 200)["description"],
        "Short note"
    );
    assert_eq!(counts(&mut db), (5, 0));
    let active = send(&c, "member", "POST", "", Some(entry("p2")), 201);
    assert_eq!(active["patientId"], "p2");
    assert_eq!(counts(&mut db), (6, 1));
}

#[test]
fn create_edit_resolve_preserve_identity_details_and_both_history_entries() {
    let (c, mut db) = setup("");
    let mut input = entry("p");
    input["createdBy"] = json!("member");
    let flag = send(&c, "member", "POST", "", Some(input), 201);
    let id = flag["id"].as_str().unwrap();
    assert_eq!(uuid::Uuid::parse_str(id).unwrap().get_version_num(), 4);
    let path = format!("/{id}");
    assert_eq!(
        flag,
        json!({
            "id":id,"organisationId":"org","patientId":"p","flagType":"OTHER","severity":"MEDIUM",
            "title":"Example","description":null,"isActive":true,"createdBy":"member","resolvedAt":null,"resolvedBy":null,
            "createdAt":NOW,"updatedAt":NOW
        })
    );
    let edited = send(
        &c,
        "member",
        "PATCH",
        &path,
        Some(json!({
            "patientId":"away","organisationId":"other","description":"","severity":"CRITICAL","title":"Edited","flagType":"ANXIETY"
        })),
        200,
    );
    assert_eq!(edited["description"], "");
    assert_eq!(edited["title"], "Edited");
    assert_eq!(edited["organisationId"], "org");
    assert_eq!(edited["patientId"], "p");
    assert_eq!(edited["severity"], "CRITICAL");
    assert_eq!(edited["flagType"], "ANXIETY");
    let action = format!("{path}/resolve");
    let resolved = send(
        &c,
        "member",
        "POST",
        &action,
        Some(json!({"resolvedBy":"member"})),
        200,
    );
    assert_eq!(resolved["isActive"], false);
    assert_eq!(resolved["resolvedBy"], "member");
    assert_eq!(resolved["resolvedAt"], NOW);
    assert_eq!(send(&c, "reader", "GET", &path, None, 200), resolved);
    assert_eq!(
        send(
            &c,
            "member",
            "PATCH",
            &path,
            Some(json!({"title":"Late"})),
            409
        ),
        json!({"error":"Cannot update a resolved flag."})
    );
    assert_eq!(
        send(&c, "member", "POST", &action, Some(json!({})), 409),
        json!({"error":"Flag is already resolved."})
    );
    assert_eq!(counts(&mut db), (6, 2));
    let events=db.query(r#"SELECT "eventType"::text,"actorId","actorName","organisationId","patientId","entityId",metadata FROM "AuditTrail" ORDER BY 1"#,&[]).unwrap();
    for row in &events {
        for (index, expected) in [
            (1, "member"),
            (2, "Sample Staff"),
            (3, "org"),
            (4, "p"),
            (5, "p"),
        ] {
            assert_eq!(row.get::<_, String>(index), expected);
        }
    }
    assert_eq!(events[0].get::<_, String>(0), "PATIENT_FLAG_CREATED");
    assert_eq!(
        events[0].get::<_, Value>(6),
        json!({"flagId":id,"flagType":"OTHER","severity":"MEDIUM"})
    );
    assert_eq!(events[1].get::<_, String>(0), "PATIENT_FLAG_RESOLVED");
    assert_eq!(
        events[1].get::<_, Value>(6),
        json!({"flagId":id,"flagType":"ANXIETY"})
    );
}

#[test]
fn empty_edit_keeps_the_saved_timestamp_and_unset_values() {
    let (c, mut db) = setup("");
    let before = send(&c, "member", "GET", "/old", None, 200);
    assert_eq!(
        send(
            &c,
            "member",
            "PATCH",
            "/old",
            Some(json!({"ignored":"x"})),
            200
        ),
        before
    );
    assert_eq!(
        send(
            &c,
            "member",
            "PATCH",
            "/old",
            Some(json!({"title":"Changed"})),
            200
        )["updatedAt"],
        NOW
    );
    let after = send(&c, "member", "POST", "/old/resolve", Some(json!({})), 200);
    assert!(after["resolvedBy"].is_null());
    assert_eq!(after["title"], "Changed");
    assert_eq!(counts(&mut db), (5, 1));
}

#[test]
fn an_unrecorded_change_is_rolled_back() {
    let (c, mut db) = setup(r#"ALTER TABLE "AuditTrail" ADD CONSTRAINT unavailable CHECK (false)"#);
    for tail in ["", "/old/resolve"] {
        send(&c, "member", "POST", tail, Some(entry("p")), 500);
        assert_eq!(counts(&mut db), (5, 0));
    }
    assert_eq!(
        send(&c, "member", "GET", "/old", None, 200)["isActive"],
        true
    );
}

#[test]
fn a_suppressed_update_cannot_look_like_a_success() {
    let (c, mut db) = setup(
        r#"
        CREATE FUNCTION keep_original() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NULL; END $$;
        CREATE TRIGGER keep_original BEFORE UPDATE ON "PatientFlag" FOR EACH ROW EXECUTE FUNCTION keep_original();
    "#,
    );
    let result = send(
        &c,
        "member",
        "PATCH",
        "/old",
        Some(json!({"title":"Later"})),
        409,
    );
    assert_eq!(result, json!({"error":"Patient flag changed."}));
    assert_eq!(
        send(&c, "member", "GET", "/old", None, 200)["title"],
        "Existing"
    );
    assert_eq!(counts(&mut db), (5, 0));
}

#[test]
fn unavailable_membership_is_not_treated_as_denied_access() {
    let (c, _db) = setup(r#"ALTER TABLE "UserOrganization" RENAME TO unavailable"#);
    let response = send(&c, "member", "GET", "", None, 500);
    assert_eq!(response, json!({"message":"Failed to resolve permissions"}));
}

#[test]
fn unavailable_patient_links_leave_flags_unchanged() {
    let (c, mut db) = setup(r#"ALTER TABLE "PatientOrganisation" RENAME TO unavailable"#);
    for (method, tail) in [("POST", ""), ("PATCH", "/old"), ("POST", "/old/resolve")] {
        let response = send(&c, "member", method, tail, Some(entry("p")), 500);
        assert_eq!(response, json!({"error":"Internal server error."}));
    }
    assert_eq!(counts(&mut db), (5, 0));
    assert_eq!(
        send(&c, "member", "GET", "/old", None, 200)["title"],
        "Existing"
    );
}

#[test]
fn an_unavailable_flag_store_is_neither_a_missing_record_nor_an_empty_list() {
    let (c, _db) = setup(r#"ALTER TABLE "PatientFlag" RENAME TO unavailable"#);
    for tail in ["", "/old"] {
        assert_eq!(
            send(&c, "member", "GET", tail, None, 500),
            json!({"error":"Internal server error."})
        );
    }
}

#[test]
fn rejected_changes_leave_neither_partial_writes_nor_history() {
    let (c, mut db) = setup(
        r#"ALTER TABLE "PatientFlag" ADD CONSTRAINT accepted_title CHECK (title <> 'Example')"#,
    );
    for (method, tail) in [("POST", ""), ("PATCH", "/new")] {
        let response = send(&c, "member", method, tail, Some(entry("p")), 500);
        assert_eq!(response, json!({"error":"Internal server error."}));
    }
    assert_eq!(counts(&mut db), (5, 0));
    assert_eq!(
        send(&c, "member", "GET", "/new", None, 200)["title"],
        "Recent"
    );
}

#[test]
fn an_insert_with_no_returned_row_is_not_reported_as_a_missing_patient() {
    let (c, mut db) = setup(
        r#"
        CREATE FUNCTION cancel_addition() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NULL; END $$;
        CREATE TRIGGER cancel_addition BEFORE INSERT ON "PatientFlag" FOR EACH ROW EXECUTE FUNCTION cancel_addition();
    "#,
    );
    assert_eq!(
        send(&c, "member", "POST", "", Some(entry("p")), 500),
        json!({"error":"Internal server error."})
    );
    assert_eq!(counts(&mut db), (5, 0));
}

#[test]
fn unreadable_flag_dates_cannot_be_omitted_from_a_successful_response() {
    let (c, _db) = setup(r#"UPDATE "PatientFlag" SET "createdAt"='infinity' WHERE id='old'"#);
    for tail in ["", "/old"] {
        assert_eq!(
            send(&c, "member", "GET", tail, None, 500),
            json!({"error":"Internal server error."})
        );
    }
    assert_eq!(
        send(&c, "member", "GET", "/new", None, 200)["title"],
        "Recent"
    );
}

#[test]
fn invalid_patient_references_cannot_be_saved_without_history() {
    let (c, mut db) = setup(
        r#"INSERT INTO "PatientOrganisation" VALUES ('invalid','bad.patient','org','ACTIVE')"#,
    );
    send(&c, "member", "POST", "", Some(entry("bad.patient")), 500);
    assert_eq!(counts(&mut db), (5, 0));
}
