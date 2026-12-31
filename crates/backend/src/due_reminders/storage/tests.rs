use super::{Read, pair, reminder};
use crate::fixture::Cluster;

#[test]
fn losing_the_connection_during_sign_out_must_report_the_failed_close() {
    let cluster = Cluster::start();
    let mut db = cluster.connect();
    let read = Read {
        tx: db.build_transaction().read_only(true).start().unwrap(),
        user: "owner",
        provider: "test",
        binding: None,
        links: Vec::new(),
    };
    let page = super::Response {
        status: 200,
        body: r#"{"reminders":[]}"#.to_owned(),
    };
    drop(cluster);
    assert!(read.finish(page, &|| false).is_err());
}

#[test]
fn a_disconnected_store_cannot_start_a_page_read() {
    let cluster = Cluster::start();
    let mut db = cluster.connect();
    drop(cluster);
    let result = super::serve(
        &mut db,
        "owner",
        "test",
        &serde_json::Value::Null,
        || panic!("no page was loaded"),
        &|| panic!("no page can be released"),
    );
    assert_eq!(result.status, 500);
    assert_eq!(
        result.body,
        r#"{"message":"Failed to list care reminders."}"#
    );
}

const ROW: &str = r#"SELECT
    NULLIF('id'::text, $1) AS id, NULLIF('patient'::text, $1) AS "patientId",
    NULLIF('practice'::text, $1) AS "organisationId", NULLIF('visit'::text, $1) AS "reminderType",
    NULL::text AS "customMessage", NULL::timestamp AS "sentAt",
    CASE WHEN $1 <> 'date' THEN timestamp '2024-01-02' END AS "dueDate",
    CASE WHEN $1 = 'closed' THEN 'CANCELLED' ELSE NULLIF('PENDING'::text, $1) END AS status"#;

#[test]
fn incomplete_or_closed_reminders_cannot_be_returned_as_due() {
    let cluster = Cluster::start();
    let mut db = cluster.connect();
    let item = reminder(db.query_one(ROW, &[&"valid"]).unwrap()).unwrap();
    assert_eq!(item.due_ms, 1_704_153_600_000);
    assert_eq!((item.sent_ms, item.custom_message), (None, None));
    for field in [
        "id", "patient", "practice", "visit", "date", "closed", "PENDING",
    ] {
        let row = db.query_one(ROW, &[&field]).unwrap();
        assert!(reminder(row).is_err(), "{field}");
    }
    for field in ["NULL::timestamp", "NULL::text"] {
        let sql = ROW.replace(field, "123::integer");
        let row = db.query_one(&sql, &[&"valid"]).unwrap();
        assert!(reminder(row).is_err(), "{field}");
    }
}

#[test]
fn both_columns_of_a_companion_link_or_name_are_required() {
    let cluster = Cluster::start();
    let mut db = cluster.connect();
    let select = "SELECT NULLIF('patient'::text, $1), NULLIF('name'::text, $1)";
    let mut load = |field: &str| pair(db.query_one(select, &[&field]).unwrap());
    assert_eq!(load("valid").unwrap(), ("patient".into(), "name".into()));
    assert!(load("patient").is_err());
    assert!(load("name").is_err());
}

#[test]
fn a_read_without_a_bound_owner_can_never_release_a_page() {
    let cluster = Cluster::start();
    let mut db = cluster.connect();
    let mut read = Read {
        tx: db.build_transaction().read_only(true).start().unwrap(),
        user: "owner",
        provider: "test",
        binding: None,
        links: Vec::new(),
    };
    assert!(!read.still_permitted().unwrap());
}
