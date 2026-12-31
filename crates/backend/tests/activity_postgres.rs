#[path = "support/postgres.rs"]
mod fixture;
#[path = "support/practice.rs"]
mod practice;
#[path = "support/projection.rs"]
mod projection;

use fixture::Cluster;
use serde_json::{Value, json};

const FEED: &str = "/v1/audit-trail/organisation?organisationId=practice";
const PATIENT: &str = "/v1/audit-trail/companion?organisationId=practice";
const VISIT: &str = "/v1/audit-trail/appointment?organisationId=practice";

fn setup(extra: &str) -> Cluster {
    projection::start(&[include_str!("activity_history/records.sql"), extra]).0
}

fn read(db: &Cluster, path: &str, body: Option<&Value>, status: u16) -> Value {
    let (_, bytes) = practice::exchange(db, "member", "POST", path, body, status);
    serde_json::from_slice(&bytes).unwrap()
}

fn id(n: u8) -> String {
    format!("00000000-0000-4000-8000-{n:012}")
}

fn ids(page: &Value) -> Vec<&str> {
    page["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect()
}

#[test]
fn empty_request_returns_only_the_practice_summary_fields() {
    let db = setup("");
    let page = read(&db, FEED, None, 200);
    assert_eq!(ids(&page), [id(4), id(3), id(2), id(1)]);
    assert_eq!(
        page["entries"][1],
        json!({
            "id":id(3), "patientId":"p2", "eventType":"APPOINTMENT_APPROVED",
            "actorType":null, "actorName":null, "entityType":"TASK",
            "occurredAt":"1970-01-01T00:00:00.000Z"
        })
    );
    assert_eq!(page["entries"][2]["actorName"], "Sample");
    assert_eq!(page["entries"][3]["occurredAt"], "1969-12-31T23:59:59.999Z");
    assert_eq!(page.get("nextCursor"), Some(&Value::Null));
}

#[test]
fn a_page_can_break_between_events_at_the_same_instant() {
    let db = setup("");
    let first = read(&db, FEED, Some(&json!({"limit":2})), 200);
    assert_eq!(ids(&first), [id(4), id(3)]);
    let cursor = first["nextCursor"].as_str().unwrap();
    let second = read(&db, FEED, Some(&json!({"cursor":cursor,"limit":2})), 200);
    assert_eq!(ids(&second), [id(2), id(1)]);
    assert_eq!(second.get("nextCursor"), Some(&Value::Null));
}

#[test]
fn appointment_links_match_the_entity_and_related_metadata_once() {
    let db = setup("");
    let visit = read(&db, VISIT, Some(&json!({"appointmentId":"a"})), 200);
    let mut matched = ids(&visit);
    matched.sort_unstable();
    assert_eq!(matched, [id(2), id(3)]);
    let single = read(&db, VISIT, Some(&json!({"appointmentId":"b"})), 200);
    assert_eq!(ids(&single), [id(4)]);
    assert_eq!(single["nextCursor"], "2024-12-25T01:23:45.678Z");
    assert_eq!(
        single["entries"][0]["metadata"],
        json!({"appointmentId":"b"})
    );
    assert_eq!(
        single["entries"][0]["createdAt"],
        "2024-12-25T00:00:00.000Z"
    );
    let unrelated = read(&db, VISIT, Some(&json!({"appointmentId":"step"})), 200);
    assert_eq!(unrelated, json!({"entries":[],"nextCursor":null}));
}

#[test]
fn patient_history_intersects_filters_and_accepts_old_link_names() {
    let db = setup("");
    let filters = json!({"patientId":"p", "eventTypes":"COMPANION_ORG_LINK_CREATED,APPOINTMENT_CREATED",
                         "entityTypes":["PATIENT_ORGANISATION"]});
    let records = read(&db, PATIENT, Some(&filters), 200);
    assert_eq!(ids(&records), [id(1)]);
    assert_eq!(
        records["entries"][0]["eventType"],
        "PATIENT_ORG_LINK_CREATED"
    );
    assert_eq!(
        records["entries"][0]["updatedAt"],
        "1970-01-01T00:00:00.000Z"
    );
    let only = json!({"patientId":"p", "eventTypes":["APPOINTMENT_REQUESTED"]});
    assert_eq!(ids(&read(&db, PATIENT, Some(&only), 200)), [id(4)]);
}

#[test]
fn patient_history_resumes_strictly_before_the_returned_time() {
    let db = setup("");
    let query = json!({"patientId":"p","before":"2024-12-20T12:00:00","limit":1});
    let page = read(&db, PATIENT, Some(&query), 200);
    assert_eq!(ids(&page), [id(2)]);
    let next = json!({"patientId":"p","before":page["nextCursor"]});
    let older = read(&db, PATIENT, Some(&next), 200);
    assert_eq!(ids(&older), [id(1)]);
    assert_eq!(older["nextCursor"], "1969-12-31T23:59:59.999Z");
}

#[test]
fn resuming_a_page_requires_current_access_to_the_requested_practice() {
    let db = setup("");
    let page = read(&db, FEED, Some(&json!({"limit":1})), 200);
    let request = json!({"cursor":page["nextCursor"].as_str().unwrap()});
    for (actor, status) in [
        ("anonymous", 401),
        ("parent", 403),
        ("inactive", 403),
        ("reader", 403),
    ] {
        practice::exchange(&db, actor, "POST", FEED, Some(&request), status);
    }
    let other = "/v1/audit-trail/organisation?organisationId=other";
    assert_eq!(
        read(&db, other, Some(&request), 403),
        json!({"message":"Forbidden – insufficient permissions"})
    );
    read(&db, "/v1/audit-trail/organisation", Some(&request), 400);
    let (_, raw) = practice::exchange(
        &db,
        "member",
        "GET",
        "/v1/audit-trail/companion/p?organisationId=practice",
        None,
        405,
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&raw).unwrap(),
        json!({"message":"Use POST with patientId in request body."})
    );
}

#[test]
fn history_checks_the_utc_year_after_resolving_the_calendar_date() {
    let db = setup("");
    for before in [
        "-000001-01-01",
        "+010000-01-01T00:00:00Z",
        "+010000-01-03T12:00:00",
        "-010000-05-01T00:00:00",
    ] {
        let request = json!({"patientId":"p", "before":before});
        assert_eq!(
            read(&db, PATIENT, Some(&request), 500),
            json!({"message":"Unable to fetch audit trail."})
        );
    }
    let start = json!({"patientId":"p","before":"0000-01-01"});
    assert_eq!(
        read(&db, PATIENT, Some(&start), 200),
        json!({"entries":[],"nextCursor":null})
    );
    let end = json!({"patientId":"p","before":"+010000-01-01T00:00:00+01:00"});
    assert_eq!(
        ids(&read(&db, PATIENT, Some(&end), 200)),
        [id(4), id(2), id(1)]
    );
}

#[test]
fn page_dates_outside_the_history_range_are_not_empty_pages() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let db = setup("");
    for millis in [-62_167_219_200_001_i64, 253_402_300_800_000] {
        let cursor = URL_SAFE_NO_PAD.encode(format!("{millis}|{}", id(3)));
        assert_eq!(
            read(&db, FEED, Some(&json!({"cursor":cursor})), 500),
            json!({"message":"Unable to fetch audit trail."})
        );
    }
}

#[test]
fn failed_reads_are_distinct_from_an_empty_timeline() {
    let db = setup("");
    let empty = read(&db, PATIENT, Some(&json!({"patientId":"missing"})), 200);
    assert_eq!(empty, json!({"entries":[],"nextCursor":null}));
    let error = json!({"message":"Unable to fetch audit trail."});
    let bad = json!({"patientId":"p","entityTypes":["UNKNOWN"]});
    assert_eq!(read(&db, PATIENT, Some(&bad), 500), error);
    drop(db);
    let unavailable = setup(r#"REVOKE SELECT ON "AuditTrail" FROM test_app;"#);
    assert_eq!(read(&unavailable, FEED, None, 500), error);
    assert_eq!(
        read(
            &unavailable,
            VISIT,
            Some(&json!({"appointmentId":"a"})),
            500
        ),
        error
    );
}

#[test]
fn an_unreadable_event_cannot_silently_truncate_a_page() {
    let db = setup(
        r#"UPDATE "AuditTrail" SET "occurredAt" = '-infinity' WHERE "entityId" = 'on-file';"#,
    );
    let first = read(&db, FEED, Some(&json!({"limit":2})), 200);
    assert_eq!(ids(&first), [id(4), id(3)]);
    let cursor = first["nextCursor"].as_str().unwrap();
    assert_eq!(
        read(&db, FEED, Some(&json!({"limit":2,"cursor":cursor})), 500),
        json!({"message":"Unable to fetch audit trail."})
    );
}

#[test]
fn invalid_calendar_filters_leave_the_timeline_unbounded() {
    let db = setup("");
    let unfiltered = read(&db, PATIENT, Some(&json!({"patientId":"p"})), 200);
    assert_eq!(ids(&unfiltered), [id(4), id(2), id(1)]);
    for before in ["999999/12/31", "2024-12-01T25:00:00"] {
        let request = json!({"patientId":"p","before":before});
        assert_eq!(read(&db, PATIENT, Some(&request), 200), unfiltered);
    }
}
