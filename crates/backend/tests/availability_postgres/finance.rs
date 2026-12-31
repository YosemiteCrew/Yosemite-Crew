use super::{Client, Cluster, ORIGINAL, Value, json, thread};
use std::sync::Barrier;

const PARENT: &str = "10000000-0000-4000-8000-000000000001";
const OTHER: &str = "10000000-0000-4000-8000-000000000002";
const DOC: &str = "10000000-0000-4000-8000-000000000003";
const TERMS: &str = include_str!(
    "../../../../packages/database/prisma/migrations/20260930120000_client_payment_terms/migration.sql"
);
const STATEMENTS: &str = include_str!(
    "../../../../packages/database/prisma/migrations/20260926170000_client_statements/migration.sql"
);

fn setup() -> (Cluster, Client) {
    let (cluster, mut db) = Cluster::start();
    for start in [
        "CREATE TYPE \"PaymentCollectionMethod\"",
        "CREATE TYPE \"InvoiceStatus\"",
        "CREATE TABLE \"Invoice\"",
    ] {
        let sql = &ORIGINAL[ORIGINAL.find(start).unwrap()..];
        db.batch_execute(&sql[..=sql.find(';').unwrap()]).unwrap();
    }
    db.batch_execute(TERMS.split_once("ALTER TABLE \"Invoice\"").unwrap().0)
        .unwrap();
    db.batch_execute(
        &TERMS[TERMS
            .find("ALTER TABLE \"ClientPaymentTerm\" ENABLE")
            .unwrap()..],
    )
    .unwrap();
    db.batch_execute(STATEMENTS).unwrap();
    db.batch_execute(r#"INSERT INTO "UserOrganization"
        (id,"practitionerReference","organizationReference","roleCode","extraPermissions","revokedPermissions","updatedAt")
        VALUES ('member','staff','Organization/a','OTHER',ARRAY['billing:view:any','billing:edit:any'],NULL,now()),
               ('second','cashier','a','OTHER',ARRAY['billing:view:any','billing:edit:any'],NULL,now()),
               ('read','reader','a','OTHER',ARRAY['billing:view:any'],ARRAY['billing:edit:any'],now()),
               ('foreign','staff','b','OTHER',ARRAY['billing:view:any','billing:edit:any'],NULL,now())"#).unwrap();
    db.execute(r#"INSERT INTO "Invoice" (id,"parentId","organisationId",items,subtotal,"totalAmount",currency,"updatedAt")
        VALUES ('invoice-a',$1,'a','[]',25,25,'USD',now()), ('invoice-b',$1,'b','[]',14,14,'EUR',now())"#,&[&PARENT]).unwrap();
    db.execute(r#"INSERT INTO "ClientStatement"
        (id,"organisationId","parentId","periodStart","periodEnd","generatedById","idempotencyKey",snapshot,"createdAt")
        VALUES ($1,'a',$2,'2026-01-01','2026-01-31','staff','one',$3,'2026-02-01 01:02:03.456')"#,
        &[&DOC,&PARENT,&json!({"version":1,"client":{"id":PARENT},"currencies":[{"currency":"usd","closingBalance":25}]})]).unwrap();
    (cluster, db)
}

fn path(org: &str, id: &str) -> String {
    format!("/v1/finance/organisation/{org}/clients/{id}")
}

fn payment_terms(org: &str) -> String {
    format!("{}/payment-terms", path(org, PARENT))
}

#[test]
fn lookup_returns_the_issued_snapshot_only_within_the_original_account() {
    let (cluster, mut db) = setup();
    let statement = |org: &str, id: &str| format!("{}/statements/{DOC}", path(org, id));
    let full = statement("a", PARENT);
    let response = cluster.request("reader", "GET", &full, Value::Null, 200);
    assert_eq!(
        response,
        json!({"data":{"id":DOC,"createdAt":"2026-02-01T01:02:03.456Z",
        "snapshot":{"version":1,"client":{"id":PARENT},"currencies":[{"currency":"usd","closingBalance":25}]}},"error":null})
    );
    db.batch_execute(r#"UPDATE "Invoice" SET "totalAmount"=85"#)
        .unwrap();
    cluster.request(
        "staff",
        "PUT",
        &payment_terms("a"),
        json!({"netDays":60}),
        200,
    );
    assert_eq!(
        cluster.request("staff", "GET", &full, Value::Null, 200),
        response
    );
    assert_eq!(
        cluster.request("staff", "HEAD", &full, Value::Null, 200),
        Value::Null
    );
    for url in [
        statement("a", OTHER),
        statement("b", PARENT),
        full.replace(DOC, OTHER),
    ] {
        assert_eq!(
            cluster.request("staff", "GET", &url, Value::Null, 404),
            json!({"message":"Statement not found."})
        );
    }
}

#[test]
fn payment_terms_default_then_replace_without_relabeling_the_actor() {
    let (cluster, mut db) = setup();
    let url = payment_terms("a");
    let empty = json!({"data":{"netDays":0,"updatedBy":null,"updatedAt":null},"error":null});
    assert_eq!(
        cluster.request("reader", "GET", &url, Value::Null, 200),
        empty
    );
    for (actor, value) in [("staff", 365), ("cashier", 0), ("staff", 30)] {
        let body = json!({"netDays":f64::from(value),"updatedBy":"outside","organisationId":"b","parentId":OTHER});
        let saved = cluster.request(actor, "PUT", &url, body, 200);
        assert!(saved["data"]["updatedAt"].as_str().unwrap().ends_with('Z'));
        assert_eq!(saved["data"]["netDays"], value);
        assert_eq!(saved["data"]["updatedBy"], actor);
        assert_eq!(
            cluster.request("reader", "GET", &url, Value::Null, 200),
            saved
        );
        assert_eq!(
            cluster.request("staff", "GET", &payment_terms("b"), Value::Null, 200),
            empty
        );
    }
    assert_eq!(
        db.query_one(r#"SELECT count(*) FROM "ClientPaymentTerm""#, &[])
            .unwrap()
            .get::<_, i64>(0),
        1
    );
}

#[test]
fn only_active_members_can_read_and_only_current_editors_can_write() {
    let (cluster, mut db) = setup();
    let url = payment_terms("a");
    let body = json!({"netDays":7});
    let error = cluster.request("reader", "PUT", &url, body.clone(), 403);
    assert_eq!(error["message"], "Forbidden – insufficient permissions");
    cluster.request("reader", "GET", &payment_terms("b"), Value::Null, 403);
    cluster.request("staff", "PUT", &url, body.clone(), 200);
    db.batch_execute(r#"UPDATE "UserOrganization" SET active=false WHERE id='member'"#)
        .unwrap();
    cluster.request("staff", "GET", &url, Value::Null, 403);
    cluster.request("staff", "PUT", &url, json!({"netDays":27}), 403);
    assert_eq!(
        cluster.request("reader", "GET", &url, Value::Null, 200)["data"]["netDays"],
        7
    );
}

#[test]
fn client_identifiers_and_payment_days_match_the_request_schema() {
    let (cluster, _db) = setup();
    let url = payment_terms("a");
    for id in [
        "invalid",
        "12345678-9abc-0abc-8def-0123456789ab",
        "12345678-9abc-9abc-8def-0123456789ab",
        "12345678-9abc-4abc-0def-0123456789ab",
        "10000000000040008000000000000001",
    ] {
        let error = cluster.request("staff", "GET", &url.replace(PARENT, id), Value::Null, 400);
        assert_eq!(error["message"], "Invalid client id.");
        for route in [
            format!("{}/statements/{id}", path("a", PARENT)),
            format!("{}/statements/{DOC}", path("a", id)),
        ] {
            let error = cluster.request("staff", "GET", &route, Value::Null, 400);
            assert_eq!(error["message"], "Invalid statement request.");
        }
    }
    for id in [
        "00000000-0000-0000-0000-000000000000",
        "ffffffff-ffff-ffff-ffff-ffffffffffff",
        "12345678-9abc-8abc-8def-0123456789ab",
    ] {
        assert_eq!(
            cluster.request("staff", "GET", &url.replace(PARENT, id), Value::Null, 404)["message"],
            "Client account not found."
        );
    }
    for value in [
        json!(-1),
        json!(366),
        json!(7.5),
        json!("7"),
        json!(false),
        Value::Null,
    ] {
        assert_eq!(
            cluster.request("staff", "PUT", &url, json!({"netDays":value}), 400)["message"],
            "Payment terms must be between 0 and 365 days."
        );
    }
    cluster.request(
        "staff",
        "PUT",
        &url.replace(PARENT, OTHER),
        json!({"netDays":2}),
        404,
    );
    cluster.request("staff", "GET", &payment_terms("%20"), Value::Null, 400);
    cluster.request("staff", "DELETE", &url, Value::Null, 404);
}

#[test]
fn client_and_statement_ids_accept_uppercase_hex_except_in_the_maximum_value() {
    let (cluster, _db) = setup();
    for (id, status) in [
        ("FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF", 400),
        ("ffffffff-ffff-ffff-ffff-fffffffffffF", 400),
        ("ffffffff-ffff-ffff-ffff-ffffffffffff", 404),
        ("12345678-9ABC-4ABC-BDEF-0123456789AB", 404),
    ] {
        let account = path("a", id);
        let terms = format!("{account}/payment-terms");
        cluster.request("staff", "GET", &terms, Value::Null, status);
        cluster.request("staff", "PUT", &terms, json!({"netDays":7}), status);
        for route in [
            format!("{account}/statements/{DOC}"),
            format!("{}/statements/{id}", path("a", PARENT)),
        ] {
            cluster.request("staff", "GET", &route, Value::Null, status);
        }
    }
}

#[test]
fn a_dropped_write_or_unavailable_table_cannot_look_like_default_terms() {
    let (cluster, mut db) = setup();
    let url = payment_terms("a");
    db.batch_execute(r#"CREATE FUNCTION skip_terms() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN RETURN NULL; END $$;
        CREATE TRIGGER skip BEFORE INSERT ON "ClientPaymentTerm" FOR EACH ROW EXECUTE FUNCTION skip_terms()"#).unwrap();
    let error = json!({"message":"Internal server error"});
    assert_eq!(
        cluster.request("staff", "PUT", &url, json!({"netDays":30}), 500),
        error
    );
    db.batch_execute(r#"ALTER TABLE "ClientPaymentTerm" RENAME TO unavailable; ALTER TABLE "ClientStatement" RENAME TO archived"#).unwrap();
    for route in [&url, &format!("{}/statements/{DOC}", path("a", PARENT))] {
        assert_eq!(
            cluster.request("staff", "GET", route, Value::Null, 500),
            error
        );
    }
    db.batch_execute(r#"ALTER TABLE "UserOrganization" RENAME TO prior"#)
        .unwrap();
    assert_eq!(
        cluster.request("staff", "GET", &url, Value::Null, 500)["message"],
        "Failed to resolve permissions"
    );
}

#[test]
fn parallel_term_changes_keep_each_value_with_its_own_editor() {
    let (cluster, mut db) = setup();
    let url = payment_terms("a");
    let barrier = Barrier::new(2);
    let run = |user: &str, value: i32| {
        barrier.wait();
        cluster.request(user, "PUT", &url, json!({"netDays":value}), 200)
    };
    let (first, second) = thread::scope(|s| {
        let one = s.spawn(|| run("staff", 7));
        let other = run("cashier", 14);
        (one.join().unwrap(), other)
    });
    let persisted = cluster.request("reader", "GET", &url, Value::Null, 200);
    assert_eq!(first["data"]["netDays"], 7);
    assert_eq!(first["data"]["updatedBy"], "staff");
    assert_eq!(second["data"]["netDays"], 14);
    assert_eq!(second["data"]["updatedBy"], "cashier");
    assert!(persisted == first || persisted == second);
    assert_eq!(
        db.query_one(r#"SELECT count(*) FROM "ClientPaymentTerm""#, &[])
            .unwrap()
            .get::<_, i64>(0),
        1
    );
}
