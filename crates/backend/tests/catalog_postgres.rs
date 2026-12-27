#[path = "support/postgres.rs"]
mod test_db;
#[path = "catalog_postgres/web.rs"]
mod web;

use postgres::{Client, IsolationLevel, Transaction};
use serde_json::{Value as V, json};
use test_db::Cluster;
use yc_backend::catalog::persistence::{Error, Store};

fn migrated() -> Cluster {
    let cluster = Cluster::start();
    let mut app = cluster.connect();
    let catalog = include_str!(
        "../../../packages/database/prisma/migrations/20260609102059_catalog_module/migration.sql"
    );
    app.batch_execute(r#"CREATE TYPE "InventoryItemStatus" AS ENUM ('ACTIVE','HIDDEN','DELETED');
 CREATE TABLE "InventoryItem" ("id" TEXT PRIMARY KEY, "organisationId" TEXT NOT NULL, "name" TEXT NOT NULL, "sku" TEXT, "sellingPrice" DOUBLE PRECISION, "currency" TEXT, "status" "InventoryItemStatus" NOT NULL DEFAULT 'ACTIVE');
 CREATE TABLE "Speciality" ("id" TEXT PRIMARY KEY,"organisationId" TEXT NOT NULL);"#).unwrap();
    // Unmodified catalog DDL, excluding other application tables.
    for (first, last) in [(20, 20), (23, 23), (54, 54), (102, 207), (222, 237)] {
        app.batch_execute(
            &catalog
                .lines()
                .take(last)
                .skip(first - 1)
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .unwrap()
    }
    app.batch_execute(include_str!("../../../packages/database/prisma/migrations/20260630170000_support_inventory_package_children/migration.sql")).unwrap();
    app.batch_execute(include_str!("../../../packages/database/prisma/migrations/20260818090000_enable_row_level_security/migration.sql")).unwrap();
    assert!(app.query_one("SELECT NOT rolsuper AND NOT rolbypassrls AND current_setting('listen_addresses')='' FROM pg_roles WHERE rolname=current_user",&[]).unwrap().get::<_,bool>(0));
    cluster
}

fn serial(c: &mut Client) -> Transaction<'_> {
    c.build_transaction()
        .isolation_level(IsolationLevel::Serializable)
        .start()
        .unwrap()
}
fn store<'a, 'b>(t: &'a mut Transaction<'b>) -> Store<'a, 'b> {
    Store::new(t, "a").unwrap()
}
fn service() -> V {
    json!({"kind":"CONSULTATION","name":" Exam ","description":" Test ","price":{"unitPrice":20,"currency":"USD","defaultDiscountPercent":10,"maxDiscountPercent":25},"bookable":{"durationMinutes":20}})
}
fn item(id: &str) -> V {
    json!({"childProductItemId":id,"quantity":2,"pricingMode":"INHERITED_PRICE"})
}
fn bundle(id: &str) -> V {
    json!({"name":"Bundle","kind":"PACKAGE","packageItems":[item(id)]})
}
fn id(v: &V) -> &str {
    v["id"].as_str().unwrap()
}
#[test]
fn lifecycle() {
    let db = migrated();
    let mut c = db.session(false);
    let mut t = serial(&mut c);
    let mut s = store(&mut t);
    let v = s.create_product(&service()).unwrap();
    assert_eq!(v["code"], "CS-0001");
    assert_eq!(v["name"], "Exam");
    assert_eq!(
        v["bookable"],
        json!({"durationMinutes":20,"supportsOutpatient":true,"supportsInpatient":false})
    );
    let p = s.create_product(&bundle(id(&v))).unwrap();
    assert_eq!(p["package"]["finalAmount"], 36.0);
    assert_eq!(s.get_product_by_id(id(&p)).unwrap(), p);
    let v2=s.update_product(id(&v),&json!({"expectedVersion":1,"name":null,"description":null,"price":{"unitPrice":13},"bookable":{"durationMinutes":15,"supportsInpatient":true}})).unwrap();
    assert_eq!(v2["version"], 2);
    assert_eq!(v2["name"], "Exam");
    assert_eq!(v2["defaultPrice"]["currency"], V::Null);
    assert_eq!(v2["description"], V::Null);
    assert_eq!(v2["bookable"]["durationMinutes"], 15);
    let v3 = s
        .update_product(
            id(&v),
            &json!({"price":null,"bookable":null,"kind":"LAB_TEST"}),
        )
        .unwrap();
    assert_eq!(v3["code"], "LB-0001");
    assert_eq!(v3["defaultPrice"], V::Null);
    assert_eq!(v3["bookable"], V::Null);
    t.commit().unwrap();
    let mut t = serial(&mut c);
    assert_eq!(store(&mut t).get_product_by_id(id(&v)).unwrap(), v3);
}
fn code(error: Error, expected: &str) {
    assert_eq!(error.status, 409);
    assert_eq!(error.code, Some(expected));
    assert!(!error.retryable());
}
#[test]
fn practice_and_inventory() {
    let db = migrated();
    let mut c = db.session(false);
    let mut t = serial(&mut c);
    t.batch_execute(r#"INSERT INTO "Speciality" VALUES ('spec','a'),('other','b');
 INSERT INTO "InventoryItem" VALUES ('inv','a','Bandage','BN',4,'USD','ACTIVE'),('foreign','b','Other',NULL,NULL,NULL,'ACTIVE'),('gone','a','Hidden',NULL,NULL,NULL,'HIDDEN');"#).unwrap();
    let foreign = Store::new(&mut t, "b")
        .unwrap()
        .create_product(&service())
        .unwrap();
    let mut s = store(&mut t);
    assert_eq!(s.get_product_by_id(id(&foreign)).unwrap_err().status, 404);
    assert_eq!(
        s.update_product(id(&foreign), &json!({}))
            .unwrap_err()
            .status,
        404
    );
    for child in ["gone", "foreign", id(&foreign)] {
        code(
            s.create_product(&bundle(child)).unwrap_err(),
            "PACKAGE_CHILD_UNAVAILABLE",
        )
    }
    let mut input = service();
    input["specialityId"] = json!("other");
    assert_eq!(
        s.create_product(&input).unwrap_err().code,
        Some("NOT_FOUND")
    );
    input["specialityId"] = json!(" spec ");
    let v = s.create_product(&input).unwrap();
    assert_eq!(v["specialityId"], "spec");
    assert_eq!(v["code"], "CS-0001");
    let mut p = bundle("inv");
    p["package"] = json!({"leadCount":2,"supportCount":3,"additionalDiscountPercent":10});
    p["packageItems"] = json!([
 {"childProductItemId":"inv","quantity":2,"pricingMode":"INHERITED_PRICE","sortOrder":3,"isOptional":true},
 {"childProductItemId":id(&v),"quantity":1,"pricingMode":"OVERRIDE_PRICE","overridePrice":10,"discountPercent":20,"sortOrder":0},
 {"childProductItemId":id(&v),"quantity":1,"pricingMode":"INCLUDED"}]);
    let b = s.create_product(&p).unwrap();
    let lines = &b["packageItems"];
    assert_eq!(lines[0]["finalAmount"], 8.);
    assert_eq!(lines[1]["finalAmount"], 0.);
    assert_eq!(lines[1]["sortOrder"], 2);
    assert_eq!(lines[2]["childProductKind"], "INVENTORY_ITEM");
    assert_eq!(lines[2]["childProductCode"], "BN");
    assert_eq!(lines[2]["isOptional"], true);
    assert_eq!(b["package"]["finalAmount"], 14.4);
    let preserved = s
        .update_product(id(&b), &json!({"name":"changed"}))
        .unwrap();
    assert_eq!(preserved["package"], b["package"]);
    assert_eq!(preserved["packageItems"], *lines);
    let cleared = s.update_product(id(&b), &json!({"package":null})).unwrap();
    assert_eq!(cleared["package"]["leadCount"], 1);
    assert_eq!(cleared["package"]["supportCount"], 0);
    assert_eq!(cleared["package"]["finalAmount"], 16.);
    let replaced = s
        .update_product(
            id(&b),
            &json!({"packageItems":[item("inv")],"package":{"supportCount":1}}),
        )
        .unwrap();
    assert_eq!(replaced["package"]["breakdownItemCount"], 1);
    assert_eq!(replaced["package"]["supportCount"], 1);
    assert_eq!(replaced["packageItems"][0]["finalAmount"], 8.);
    let converted = s
        .update_product(id(&b), &json!({"kind":"PROCEDURE","packageItems":[]}))
        .unwrap();
    assert_eq!(converted["code"], "PR-0001");
    assert_eq!(converted["package"], V::Null);
    assert_eq!(converted["packageItems"], json!([]));
    t.execute(
        r#"INSERT INTO "InventoryItem" (id,"organisationId",name) VALUES ($1,'a','collision')"#,
        &[&id(&v)],
    )
    .unwrap();
    code(
        store(&mut t).create_product(&bundle(id(&v))).unwrap_err(),
        "PACKAGE_CHILD_UNAVAILABLE",
    );
}
#[test]
fn rejects_invalid_mutations() {
    let db = migrated();
    let mut c = db.session(false);
    let mut t = serial(&mut c);
    let mut s = store(&mut t);
    let v = s.create_product(&service()).unwrap();
    let mut duplicate = service();
    duplicate["code"] = json!(" CS-0001 ");
    code(
        s.create_product(&duplicate).unwrap_err(),
        "DUPLICATE_CATALOG_CODE",
    );
    let incompatible =
        json!({"price":{"unitPrice":1,"defaultDiscountPercent":10,"maxDiscountPercent":5}});
    assert_eq!(
        s.update_product(id(&v), &incompatible).unwrap_err().message,
        "defaultDiscountPercent cannot exceed maxDiscountPercent."
    );
    for patch in [
        json!({"name":"$"}),
        json!({"name":""}),
        json!({"kind":"OTHER"}),
        json!({"organisationId":"b"}),
        json!({"code":false}),
        json!({"packageItems":{}}),
        json!({"price":{"unitPrice":-1}}),
        json!({"price":{"unitPrice":0,"defaultDiscountPercent":-1}}),
        json!({"price":{"unitPrice":0,"maxDiscountPercent":101}}),
        json!({"bookable":{"durationMinutes":0}}),
        json!({"bookable":{"durationMinutes":2,"supportsOutpatient":false}}),
        json!({"isActive":0}),
        json!({"package":{"leadCount":-1}}),
        json!({"package":{"supportCount":-1}}),
        json!({"package":{"additionalDiscountPercent":101}}),
        json!({"kind":"PACKAGE"}),
        json!({"kind":"PACKAGE","packageItems":[]}),
        json!({"packageItems":[item(id(&v))]}),
    ] {
        assert_eq!(
            s.update_product(id(&v), &patch).unwrap_err().status,
            400,
            "{patch}"
        );
    }
    let mut b = bundle(id(&v));
    for (key, value) in [
        ("quantity", json!(0)),
        ("childProductItemId", json!("$")),
        ("pricingMode", json!("OVERRIDE_PRICE")),
        ("pricingMode", json!("bad")),
        ("discountPercent", json!(101)),
        ("isOptional", json!(1)),
        ("sortOrder", json!(-1)),
        ("overridePrice", json!(false)),
    ] {
        let mut invalid = b.clone();
        invalid["packageItems"][0][key] = value;
        assert_eq!(s.create_product(&invalid).unwrap_err().status, 400);
    }
    b["packageItems"][0]["discountPercent"] = json!(26);
    code(
        s.create_product(&b).unwrap_err(),
        "PACKAGE_ITEM_DISCOUNT_TOO_HIGH",
    );
    assert_eq!(s.get_product_by_id(id(&v)).unwrap(), v);
    let b = s.create_product(&bundle(id(&v))).unwrap();
    assert_eq!(
        s.update_product(id(&b), &json!({"packageItems":null}))
            .unwrap_err()
            .status,
        400
    );
    code(
        s.update_product(id(&b), &bundle(id(&b))).unwrap_err(),
        "PACKAGE_HAS_CYCLE",
    );
}
#[test]
fn rollback_and_isolation() {
    let db = migrated();
    let mut c = db.session(false);
    let mut weak = c.transaction().unwrap();
    assert!(Store::new(&mut weak, "a").is_err());
    weak.rollback().unwrap();
    let mut t = serial(&mut c);
    let v = store(&mut t).create_product(&service()).unwrap();
    let b = store(&mut t).create_product(&bundle(id(&v))).unwrap();
    t.batch_execute(
        r#"ALTER TABLE "ProductPackageItem" ADD CONSTRAINT synthetic_failure CHECK(quantity<>9)"#,
    )
    .unwrap();
    let mut replacement = bundle(id(&v));
    replacement["packageItems"][0]["quantity"] = json!(9);
    replacement["price"] = json!({"unitPrice":11});
    replacement["bookable"] = json!({"durationMinutes":20});
    let failure = store(&mut t)
        .update_product(id(&b), &replacement)
        .unwrap_err();
    assert_eq!(failure.sqlstate.unwrap().code(), "23514");
    assert_eq!(store(&mut t).get_product_by_id(id(&b)).unwrap(), b);
    t.commit().unwrap();
    let mut t = serial(&mut c);
    let late = store(&mut t)
        .update_product(id(&b), &json!({"name":"rollback"}))
        .unwrap();
    assert_eq!(late["version"], 2);
    t.rollback().unwrap();
    let mut t = serial(&mut c);
    assert_eq!(store(&mut t).get_product_by_id(id(&b)).unwrap(), b);
    t.execute(
        r#"UPDATE "ProductItem" SET "organisationId"='b' WHERE id=$1"#,
        &[&id(&v)],
    )
    .unwrap();
    code(
        store(&mut t).get_product_by_id(id(&b)).unwrap_err(),
        "PACKAGE_CHILD_UNAVAILABLE",
    );
}
fn conflict(e: Error) {
    assert!(e.retryable(), "{e:?}");
    assert_eq!(e.sqlstate.unwrap().code(), "40001")
}
fn commit_one(a: Transaction<'_>, b: Transaction<'_>) {
    a.commit().unwrap();
    conflict(Error::from(b.commit().unwrap_err()));
}
#[test]
fn competing_versions_and_codes() {
    let db = migrated();
    let (mut c, mut d) = (db.session(false), db.session(false));
    let (mut a, mut b) = (serial(&mut c), serial(&mut d));
    let first = store(&mut a).create_product(&service()).unwrap();
    let second = store(&mut b).create_product(&service()).unwrap();
    assert_eq!(first["code"], second["code"]);
    commit_one(a, b);
    let mut t = serial(&mut d);
    let v = store(&mut t).create_product(&service()).unwrap();
    assert_eq!(v["code"], "CS-0002");
    t.commit().unwrap();
    let (mut a, mut b) = (serial(&mut c), serial(&mut d));
    let patch = json!({"expectedVersion":1,"name":"edit"});
    store(&mut b).get_product_by_id(id(&first)).unwrap();
    store(&mut a).update_product(id(&first), &patch).unwrap();
    a.commit().unwrap();
    conflict(
        store(&mut b)
            .update_product(id(&first), &patch)
            .unwrap_err(),
    );
    b.rollback().unwrap();
    let mut t = serial(&mut d);
    let mut s = store(&mut t);
    let stale = s.update_product(id(&first), &patch).unwrap_err();
    assert_eq!(
        stale.details.as_deref(),
        Some(&json!({"expectedVersion":1,"currentVersion":2}))
    );
    code(stale, "VERSION_CONFLICT");
    let changed = s.update_product(id(&v), &json!({"code":null})).unwrap();
    assert_eq!(changed["code"], "CS-0003");
}
#[test]
fn competing_edges() {
    let db = migrated();
    let (mut c, mut d) = (db.session(false), db.session(false));
    for cycle in [true, false] {
        let mut t = serial(&mut c);
        let mut s = store(&mut t);
        let leaf = s.create_product(&service()).unwrap();
        let left = s.create_product(&bundle(id(&leaf))).unwrap();
        let right = s.create_product(&bundle(id(&leaf))).unwrap();
        let bottom = s.create_product(&bundle(id(&leaf))).unwrap();
        let top = s.create_product(&bundle(id(&left))).unwrap();
        t.commit().unwrap();
        let (mut a, mut b) = (serial(&mut c), serial(&mut d));
        let target = if cycle { &left } else { &bottom };
        store(&mut a)
            .update_product(id(&left), &bundle(id(&right)))
            .unwrap();
        store(&mut b)
            .update_product(id(&right), &bundle(id(target)))
            .unwrap();
        commit_one(a, b);
        let mut t = serial(&mut d);
        let mut s = store(&mut t);
        let e = s
            .update_product(id(&right), &bundle(id(target)))
            .unwrap_err();
        if cycle {
            assert_eq!(e.message, "Package composition would create a cycle.")
        } else {
            assert_eq!(e.details.as_deref(), Some(&json!({"maxDepth":3})))
        }
        code(e, "PACKAGE_HAS_CYCLE");
        assert_eq!(s.get_product_by_id(id(&right)).unwrap(), right);
        code(
            s.create_product(&bundle(id(&top))).unwrap_err(),
            "PACKAGE_HAS_CYCLE",
        );
        t.commit().unwrap();
    }
}
#[test]
fn code_and_default_selection() {
    let db = migrated();
    let mut c = db.session(false);
    let mut t = serial(&mut c);
    let mut s = store(&mut t);
    for (kind, prefix) in [
        ("MEDICATION", "MD"),
        ("INVENTORY_ITEM", "IV"),
        ("DIAGNOSTIC", "DX"),
    ] {
        let v = s
            .create_product(&json!({"name":"Child","kind":kind,"isActive":false}))
            .unwrap();
        assert_eq!(v["code"], format!("{prefix}-0001"));
        code(
            s.create_product(&bundle(id(&v))).unwrap_err(),
            "PACKAGE_CHILD_UNAVAILABLE",
        );
    }
    for explicit in ["CS-0009", "CS-12-extra", "CS-1.5", "CS-777x"] {
        s.create_product(&json!({"name":"Custom","kind":"PROCEDURE","code":explicit}))
            .unwrap();
    }
    let v = s.create_product(&service()).unwrap();
    assert_eq!(v["code"], "CS-0010");
    t.execute(r#"INSERT INTO "ProductPrice"(id,"productItemId","unitPrice","isDefault","updatedAt") VALUES ('historical',$1,9,false,now())"#,&[&id(&v)]).unwrap();
    let mut s = store(&mut t);
    assert_eq!(
        s.get_product_by_id(id(&v)).unwrap()["defaultPrice"]["unitPrice"],
        20
    );
    let old = s.update_product(id(&v), &json!({"price":null})).unwrap();
    assert_eq!(old["defaultPrice"]["unitPrice"], 9);
    assert_eq!(old["defaultPrice"]["isDefault"], false);
    let new = s
        .update_product(id(&v), &json!({"price":{"unitPrice":12}}))
        .unwrap();
    assert_eq!(new["defaultPrice"]["unitPrice"], 12);
}
#[test]
fn storage_failures_are_atomic() {
    let db = migrated();
    let mut c = db.session(false);
    let mut t = serial(&mut c);
    assert!(Store::new(&mut t, "  ").is_err());
    let mut s = store(&mut t);
    assert_eq!(s.get_product_by_id("").unwrap_err().status, 400);
    assert_eq!(s.update_product("$", &json!({})).unwrap_err().status, 400);
    for key in ["specialityId", "description", "legacyServiceId", "code"] {
        let mut bad = service();
        bad[key] = json!(false);
        assert_eq!(s.create_product(&bad).unwrap_err().status, 400)
    }
    let mut input = service();
    input["legacyServiceId"] = json!("legacy");
    let v = s.create_product(&input).unwrap();
    let e = s.create_product(&input).unwrap_err();
    assert!(!e.retryable());
    assert_eq!(e.sqlstate.unwrap().code(), "23505");
    assert_eq!(e.message, "Catalog storage failure.");
    t.batch_execute(
        r#"ALTER TABLE "ProductPrice" ADD CONSTRAINT cap CHECK ("unitPrice"<100);
 ALTER TABLE "ProductBookable" ADD CONSTRAINT slots CHECK ("durationMinutes"<60);
 ALTER TABLE "ProductPackage" ADD CONSTRAINT staff CHECK ("leadCount"<5);"#,
    )
    .unwrap();
    let mut s = store(&mut t);
    for update in [
        json!({"price":{"unitPrice":100}}),
        json!({"price":null,"bookable":{"durationMinutes":90}}),
    ] {
        assert_eq!(
            s.update_product(id(&v), &update)
                .unwrap_err()
                .sqlstate
                .unwrap()
                .code(),
            "23514"
        );
        assert_eq!(s.get_product_by_id(id(&v)).unwrap(), v)
    }
    let mut pkg = bundle(id(&v));
    pkg["package"] = json!({"leadCount":8});
    assert_eq!(
        s.create_product(&pkg).unwrap_err().sqlstate.unwrap().code(),
        "23514"
    );
    let mut overflow = bundle(id(&v));
    overflow["packageItems"][0]["pricingMode"] = json!("OVERRIDE_PRICE");
    overflow["packageItems"][0]["overridePrice"] = json!(1e308);
    assert_eq!(
        s.create_product(&overflow).unwrap_err().message,
        "Invalid package amounts."
    );
    assert_eq!(
        s.create_product(&bundle(id(&v))).unwrap()["code"],
        "PK-0001"
    );
    t.batch_execute(r#"UPDATE "ProductPrice" SET "maxDiscountPercent"='NaN'"#)
        .unwrap();
    let bad_graph = store(&mut t).create_product(&bundle(id(&v))).unwrap_err();
    assert_eq!(bad_graph.message, "Invalid catalog graph.");
    // An unavailable graph must never be treated as an empty practice.
    t.batch_execute(r#"ALTER TABLE "InventoryItem" RENAME TO unavailable"#)
        .unwrap();
    let unavailable = store(&mut t).create_product(&bundle(id(&v))).unwrap_err();
    assert!(!unavailable.retryable());
    assert_eq!(unavailable.sqlstate.unwrap().code(), "42P01");
    t.batch_execute(r#"ALTER TABLE unavailable RENAME TO "InventoryItem""#)
        .unwrap();
    assert_eq!(
        store(&mut t).get_product_by_id(id(&v)).unwrap()["version"],
        1
    );
    t.rollback().unwrap();
}
