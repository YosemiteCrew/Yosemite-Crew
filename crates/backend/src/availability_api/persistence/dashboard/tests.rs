use super::{appointment, item, movement};
use postgres::{Client, Row};

#[path = "../../../../tests/support/postgres.rs"]
mod fixture;

fn select(db: &mut Client, columns: &str) -> Row {
    db.query_one(columns, &[]).unwrap()
}

#[test]
fn visits_require_a_practice_time_status_and_readable_lead() {
    let cluster = fixture::Cluster::start();
    let mut db = cluster.connect();
    for sql in [
        r#"SELECT NULL::text AS "organisationId", timestamp '2024-01-01' AS "startTime", 'COMPLETED'::text AS status, NULL::jsonb AS lead"#,
        r#"SELECT 'a'::text AS "organisationId", 'yesterday'::text AS "startTime", 'COMPLETED'::text AS status, NULL::jsonb AS lead"#,
        r#"SELECT 'a'::text AS "organisationId", timestamp '2024-01-01' AS "startTime", NULL::text AS status, NULL::jsonb AS lead"#,
        r#"SELECT 'a'::text AS "organisationId", timestamp '2024-01-01' AS "startTime", 'COMPLETED'::text AS status, 'staff'::text AS lead"#,
    ] {
        assert!(appointment(&select(&mut db, sql)).is_err());
    }
}

#[test]
fn inventory_does_not_replace_malformed_identifiers_names_or_quantities_with_defaults() {
    let cluster = fixture::Cluster::start();
    let mut db = cluster.connect();
    for sql in [
        r#"SELECT 0 AS "organisationId", 'b'::text AS id, 'box'::text AS name, 2 AS "onHand""#,
        r#"SELECT 'a'::text AS "organisationId", NULL::text AS id, 'box'::text AS name, 2 AS "onHand""#,
        r#"SELECT 'a'::text AS "organisationId", 'b'::text AS id, 42 AS name, 2 AS "onHand""#,
        r#"SELECT 'a'::text AS "organisationId", 'b'::text AS id, 'box'::text AS name, 'several'::text AS "onHand""#,
    ] {
        assert!(item(&select(&mut db, sql)).is_err());
    }
}

#[test]
fn consumption_requires_a_readable_item_quantity_and_timestamp() {
    let cluster = fixture::Cluster::start();
    let mut db = cluster.connect();
    for sql in [
        r#"SELECT 0 AS "itemId", -1 AS change, timestamp '2024-01-01' AS "createdAt""#,
        r#"SELECT 'b'::text AS "itemId", 1.5::numeric AS change, timestamp '2024-01-01' AS "createdAt""#,
        r#"SELECT 'b'::text AS "itemId", -1 AS change, NULL::timestamp AS "createdAt""#,
    ] {
        assert!(movement(&select(&mut db, sql)).is_err());
    }
}
