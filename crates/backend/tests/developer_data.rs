//! Ordered responses captured with the original controller and Prisma 6.19.3.
//! Identical appointment objects are stored once, keyed by their synthetic UUID.
#[path = "support/postgres.rs"]
mod test_db;
use postgres::Client;
use serde_json::{Value, json};
use test_db::Cluster;
use yc_backend::developer_data::*;

fn fixture() -> (Cluster, Client) {
    let server = Cluster::start();
    let mut db = server.connect();
    db.batch_execute(include_str!("../../../packages/database/prisma/migrations/20260403050659_yc_term_migration/migration.sql")).unwrap();
    db.batch_execute(include_str!("developer_data/seed.sql"))
        .unwrap();
    (server, db)
}

fn compare(method: &str, phase: u64) {
    let (_server, mut db) = fixture();
    let oracle: Value = serde_json::from_str(include_str!("developer_data/prisma.json")).unwrap();
    if phase == 1 {
        assert_eq!(
            db.execute(r#"DELETE FROM "Appointment" WHERE id=$1"#, &[&FIRST])
                .unwrap(),
            1
        );
    }
    let mut tx = db.build_transaction().read_only(true).start().unwrap();
    let mut count = 0;
    for c in oracle["cases"].as_array().unwrap() {
        if c["method"] != method || c["phase"] != phase {
            continue;
        }
        let scope = c["scope"].as_str().unwrap();
        let response = match method {
            "listOrganizations" => organizations(&mut tx, scope),
            "getAppointment" => appointment(&mut tx, scope, c["key"].as_str().unwrap()),
            "listAppointments" => appointments(&mut tx, scope, &c["query"]),
            _ => unreachable!(),
        };
        let (status, body) = match response {
            Ok(data) => (200, data),
            Err(e) => (e.status(), e.body()),
        };
        assert_eq!(c["status"], status, "{c}");
        let mut expected = c["body"].clone();
        if status == 200 && method != "listOrganizations" {
            let resolve = |v: &Value| oracle["rows"][v.as_str().unwrap()].clone();
            expected["data"] = match &expected["data"] {
                Value::Array(ids) => Value::Array(ids.iter().map(resolve).collect()),
                id => resolve(id),
            };
        }
        assert_eq!(body, expected, "{c}");
        count += 1;
    }
    assert_eq!(
        count,
        match (method, phase) {
            ("listOrganizations", _) => 4,
            ("getAppointment", _) => 6,
            (_, 1) => 2,
            _ => 37,
        }
    );
    tx.rollback().unwrap();
}

const FIRST: &str = "00000000-0000-4000-a000-000000000001";
#[test]
fn active_membership_projection() {
    compare("listOrganizations", 0)
}
#[test]
fn detail_checks_practice() {
    compare("getAppointment", 0)
}
#[test]
fn pages_and_validation_match_prisma() {
    compare("listAppointments", 0)
}
#[test]
fn deleted_boundary_keeps_next_tie() {
    compare("listAppointments", 1)
}

#[test]
fn lookup_is_separate_from_access() {
    let (_server, mut db) = fixture();
    let mut tx = db.build_transaction().read_only(true).start().unwrap();
    assert_eq!(
        appointment_organization(&mut tx, FIRST).unwrap().as_deref(),
        Some("a")
    );
    assert_eq!(appointment_organization(&mut tx, "missing").unwrap(), None);
    assert_eq!(appointment(&mut tx, "b", FIRST).unwrap_err().status(), 404);
}

#[test]
fn bounded_pages_walk_all_rows() {
    let (_server, mut db) = fixture();
    db.batch_execute(r#"INSERT INTO "Appointment" (id,"organisationId",patient,"appointmentDate","startTime","endTime","timeSlot","durationMinutes","updatedAt")
    SELECT md5(n::text)::uuid::text,'many','{}','2025-01-01','2025-01-01','2025-01-01','x',0,now() FROM generate_series(1,101) AS n"#).unwrap();
    let mut tx = db.build_transaction().read_only(true).start().unwrap();
    let first = appointments(&mut tx, "many", &json!({"limit":"101"})).unwrap();
    let rows = first["data"].as_array().unwrap();
    assert_eq!(rows.len(), 100);
    let last = appointments(
        &mut tx,
        "many",
        &json!({"cursor":first["pagination"]["nextCursor"]}),
    )
    .unwrap();
    assert_eq!(last["data"].as_array().unwrap().len(), 1);
    assert!(last["pagination"]["nextCursor"].is_null());
    assert!(rows[99]["id"].as_str() < last["data"][0]["id"].as_str());
}

#[test]
fn failed_store_is_never_a_missing_row() {
    let server = Cluster::start();
    let mut db = server.connect();
    for n in 0..5 {
        let mut tx = db.build_transaction().read_only(true).start().unwrap();
        let e = match n {
            0 => organizations(&mut tx, "owner").unwrap_err(),
            1 => appointment_organization(&mut tx, FIRST).unwrap_err(),
            2 => appointment(&mut tx, "a", FIRST).unwrap_err(),
            3 => appointments(&mut tx, "a", &json!({"cursor":FIRST})).unwrap_err(),
            _ => appointments(&mut tx, "a", &json!({})).unwrap_err(),
        };
        assert_eq!(e.status(), 500);
        assert_eq!(
            e.body(),
            json!({"message":"Internal server error","code":"internal_error"})
        );
        tx.rollback().unwrap();
    }
}

#[test]
fn incompatible_fields_fail_closed() {
    let (_server, mut db) = fixture();
    // Roll back each independent schema fault on the disposable projection.
    for (table, fields) in [
        ("Organization", &["name"][..]),
        (
            "UserOrganization",
            &["roleCode", "roleDisplay", "organizationReference"],
        ),
        (
            "Appointment",
            &[
                "durationMinutes",
                "isEmergency",
                "lead",
                "concern",
                "startTime",
                "appointmentDate",
                "organisationId",
            ],
        ),
    ] {
        for field in fields {
            let mut tx = db.transaction().unwrap();
            tx.batch_execute(&format!(
                r#"ALTER TABLE "{table}" ALTER COLUMN "{field}" DROP DEFAULT,
                ALTER COLUMN "{field}" TYPE bigint USING 1::bigint"#
            ))
            .unwrap();
            let actual = match *field {
                "organisationId" => appointment_organization(&mut tx, FIRST).map(|_| Value::Null),
                "appointmentDate" => appointments(&mut tx, "a", &json!({"cursor":FIRST})),
                "concern" => appointments(&mut tx, "a", &json!({})),
                _ if table == "Appointment" => appointment(&mut tx, "a", FIRST),
                _ => organizations(&mut tx, "owner"),
            };
            assert_eq!(
                actual.err().map(|e| e.status()),
                Some(500),
                "{table}.{field}"
            );
            tx.rollback().unwrap();
        }
    }
}

#[test]
fn unusable_cursor_bytes_are_not_a_first_page() {
    let server = Cluster::start();
    let mut db = server.connect();
    let mut tx = db.build_transaction().read_only(true).start().unwrap();
    for raw in ["+/_-A", "a", "/w==", "_w", "////", "----"] {
        let response = appointments(&mut tx, "a", &json!({"cursor":raw}));
        assert_eq!(response.err().map(|e| e.status()), Some(400), "{raw}");
    }
}
