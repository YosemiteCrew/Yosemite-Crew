#[path = "support/postgres.rs"]
mod fixture;
use fixture::Cluster;
use postgres::{Client, Config, NoTls};
use serde_json::{Value as V, json};
use yc_backend::rooms::{Failure, Operation, Practice, Request, Storage, handle, units::Units};
use yc_shared::rooms::{
    Kind::{Group, Room, Unit},
    to_location,
};

fn setup() -> (Cluster, Client) {
    let cluster = Cluster::start();
    let mut app = cluster.connect();
    // Bootstrap a separate DDL role only on this freshly initialized private cluster.
    let user = std::process::Command::new("/usr/bin/id")
        .arg("-un")
        .output()
        .unwrap();
    let mut schema = Config::new()
        .host_path(&cluster.root)
        .user(String::from_utf8(user.stdout).unwrap().trim())
        .dbname("postgres")
        .connect(NoTls)
        .unwrap();
    schema
        .batch_execute(
            "CREATE ROLE fixture_schema NOLOGIN NOSUPERUSER NOBYPASSRLS;
 GRANT CREATE ON SCHEMA public TO fixture_schema; SET SESSION AUTHORIZATION fixture_schema",
        )
        .unwrap();
    schema
        .batch_execute(include_str!("rooms/units.sql"))
        .unwrap();
    drop(schema);
    assert!(
        app.query_one(
            r#"SELECT current_user='test_app' AND NOT EXISTS(
 SELECT FROM pg_tables WHERE schemaname='public' AND tableowner=current_user)"#,
            &[]
        )
        .unwrap()
        .get::<_, bool>(0)
    );
    app.batch_execute(r#"SET lock_timeout='3s';
 INSERT INTO "OrganisationRoom" VALUES ('r','a','ICU'),('s','a','BOARDING'),('z','a','DENTAL'),('b','other','ICU');
 INSERT INTO "RoomUnitGroup"(id,"organisationId","roomId",name,"unitCount","updatedAt") VALUES
 ('g','a','r','Group',2,now()),('h','a','s','Other',3,now()),('f','other','b','Foreign',1,now());
 INSERT INTO "RoomUnit"(id,"organisationId","roomId","unitGroupId",code,"displayName","updatedAt") VALUES
 ('u','a','r','g','C','Zulu',now()),('v','a','r',NULL,'D','Alpha',now()),('w','other','b','f','F','Foreign',now());
 INSERT INTO "Encounter" VALUES ('e'),('d');
 INSERT INTO "Admission" ("encounterId","organisationId","patientId","unitId","admittedAt","updatedAt","dischargedAt") VALUES
 ('e','a','p','u',now(),now(),NULL),('d','a','p','v',now(),now(),now());
 INSERT INTO "RoomUnitAssignment"(id,"encounterId","admissionId","unitId","assignedAt","updatedAt") VALUES ('x','e','e','u',now(),now());"#).unwrap();
    (cluster, app)
}
fn request<C: postgres::GenericClient>(
    db: &mut C,
    route: usize,
    id: &str,
    attrs: &V,
    query: &V,
) -> (u16, V) {
    let body = to_location(if route < 11 { Unit } else { Group }, attrs);
    handle(
        &mut Units(db),
        Some(&Practice {
            organisation: "a",
            active: true,
            view: true,
            edit: true,
        }),
        route,
        Request {
            id,
            organisation: "a",
            body: &body,
            query,
        },
    )
}
#[test]
fn membership_and_cleanup() {
    let (_cluster, mut db) = setup();
    let unit = json!({"code":"C","displayName":"Zulu","roomId":"r","organisationId":"a"});
    for (route, id) in [(8, "w"), (10, "w"), (12, "f"), (14, "f")] {
        assert_eq!(request(&mut db, route, id, &unit, &V::Null).0, 403)
    }
    let mut foreign = unit.clone();
    foreign["unitGroupId"] = json!("f");
    assert_eq!(request(&mut db, 8, "u", &foreign, &V::Null).0, 403);
    let mut moved = unit.clone();
    moved["roomId"] = json!("s");
    assert_eq!(
        request(&mut db, 8, "u", &moved, &V::Null),
        (409, json!({"message":"Room unit group room mismatch."}))
    );
    db.batch_execute(r#"UPDATE "OrganisationRoom" SET type='DENTAL' WHERE id='r'"#)
        .unwrap();
    for (route, id, mut attrs) in [
        (8, "u", unit),
        (
            12,
            "g",
            json!({"organisationId":"a","roomId":"r","name":"Group","unitCount":2}),
        ),
    ] {
        assert_eq!(request(&mut db, route, id, &attrs, &V::Null).0, 409);
        attrs["isActive"] = json!(false);
        assert_eq!(request(&mut db, route, id, &attrs, &V::Null).0, 200);
        attrs["roomId"] = json!("z");
        assert_eq!(request(&mut db, route, id, &attrs, &V::Null).0, 409);
    }
    db.batch_execute(r#"UPDATE "Admission" SET "organisationId"='other' WHERE "encounterId"='e'"#)
        .unwrap();
    assert_eq!(request(&mut db, 10, "u", &V::Null, &V::Null).0, 403);
    db.batch_execute(r#"UPDATE "Admission" SET "organisationId"='a';"#)
        .unwrap();
    assert_eq!(request(&mut db, 14, "g", &V::Null, &V::Null).0, 200);
    assert!(
        db.query_one(
            r#"SELECT "unitGroupId" IS NULL FROM "RoomUnit" WHERE id='u'"#,
            &[]
        )
        .unwrap()
        .get::<_, bool>(0)
    );
    assert_eq!(request(&mut db, 10, "u", &V::Null, &V::Null).0, 200);
    assert!(db.query_one(r#"SELECT "unitId" IS NULL AND NOT EXISTS(SELECT FROM "RoomUnitAssignment") FROM "Admission" WHERE "encounterId"='e'"#,&[]).unwrap().get::<_,bool>(0));
}
#[test]
fn concurrent_code_and_rollback() {
    let (cluster, mut db) = setup();
    let mut peer = cluster.session(false);
    peer.batch_execute("SET lock_timeout='3s'").unwrap();
    let data = json!({"roomId":"s","code":"X","displayName":"X"});
    let mut tx = db.transaction().unwrap();
    assert_eq!(request(&mut tx, 7, "", &data, &V::Null).0, 201);
    tx.rollback().unwrap();
    let barrier = std::sync::Barrier::new(2);
    let run = |c: &mut Client| {
        barrier.wait();
        request(c, 7, "", &data, &V::Null).0
    };
    let mut results = std::thread::scope(|scope| {
        let other = scope.spawn(|| run(&mut peer));
        [run(&mut db), other.join().unwrap()]
    });
    results.sort();
    assert_eq!(results, [201, 500]);
    assert_eq!(
        db.query_one(r#"SELECT count(*) FROM "RoomUnit" WHERE code='X'"#, &[])
            .unwrap()
            .get::<_, i64>(0),
        1
    );
}
#[test]
fn partial_and_invalid_service_calls() {
    let (_cluster, mut db) = setup();
    let mut s = Units(&mut db);
    assert!(matches!(
        s.execute(" a ", Unit, Operation::Delete("u")),
        Err(Failure::Service(403, _))
    ));
    assert!(matches!(
        s.execute("a", Unit, Operation::Update("w", json!({}))),
        Err(Failure::Service(404, _))
    ));
    assert!(matches!(
        s.execute(
            "a",
            Unit,
            Operation::Create(json!({"roomId":"r","code":" "}))
        ),
        Err(Failure::Service(400, _))
    ));
    assert!(
        s.execute(
            "a",
            Group,
            Operation::Create(json!({"roomId":"r","name":"x","unitCount":1}))
        )
        .is_ok()
    );
    assert!(
        s.execute(
            "a",
            Unit,
            Operation::Update("v", json!({"speciesConstraints":["Dog",null," "]}))
        )
        .is_ok()
    );
    assert!(matches!(
        s.execute("a", Room, Operation::Delete("r")),
        Err(Failure::Unexpected)
    ));
    assert!(matches!(
        s.execute("a", Unit, Operation::Get("u")),
        Err(Failure::Unexpected)
    ));
    for (id, body, status) in [
        ("missing", json!({}), 404),
        ("g", json!({"name":"$"}), 400),
        ("g", json!({"size":2}), 400),
        ("g", json!({"unitCount":0}), 400),
        ("g", json!({"capabilities":"bad"}), 400),
        ("g", json!({"capabilities":[4]}), 400),
        ("g", json!({"speciesConstraints":[" "]}), 400),
        ("g", json!({"roomId":"missing"}), 404),
    ] {
        assert!(
            matches!(s.execute("a",Group,Operation::Update(id,body)),Err(Failure::Service(n,_)) if n==status)
        )
    }
    for body in [
        json!({"unitCount":2147483648_i64}),
        json!({"isActive":"yes"}),
    ] {
        assert!(matches!(
            s.execute("a", Group, Operation::Update("g", body)),
            Err(Failure::Unexpected)
        ))
    }
    assert!(matches!(
        s.execute(
            "a",
            Unit,
            Operation::Update("u", json!({"unitGroupId":"missing"}))
        ),
        Err(Failure::Service(404, _))
    ));
    assert!(
        s.execute("a", Unit, Operation::Update("u", json!({"size":" XL "})))
            .is_ok()
    );
    assert!(
        s.execute("a", Group, Operation::Update("g", json!({"unitCount":1.5})))
            .is_ok()
    );
    assert!(db.query_one(r#"SELECT u.size='XL' AND g."unitCount"=2 AND u."speciesConstraints" IS NULL AND g."speciesConstraints" IS NULL FROM "RoomUnit" u JOIN "RoomUnitGroup" g ON u."unitGroupId"=g.id WHERE u.id='u'"#,&[]).unwrap().get::<_,bool>(0));
}
// Ordered synthetic recordings from the original controllers and services via Prisma 6.19.3.
#[test]
fn legacy_service_records() {
    let (_cluster, mut db) = setup();
    let cases: Vec<(usize, String, V, V, u16, V, V)> =
        serde_json::from_str(include_str!("rooms/prisma.json")).unwrap();
    assert_eq!(cases.len(), 22);
    for (route, id, input, query, status, expected, persisted) in cases {
        let (actual, mut body) = request(&mut db, route, &id, &input, &query);
        // The legacy converter emits Location/undefined. The existing Rust controller
        // rejects unresolved parent IDs before service validation.
        if route == 7 && input == json!({}) {
            assert_eq!((actual, body), (403, json!({"message":"Forbidden"})));
            assert_eq!(
                (status, expected),
                (400, json!({"message":"code is required."}))
            );
            continue;
        }
        assert_eq!(actual, status, "{route} {input} {body}");
        if !persisted.is_null() {
            let table = if route < 11 {
                "RoomUnit"
            } else {
                "RoomUnitGroup"
            };
            let sql = format!(
                r#"SELECT to_jsonb(t)-'createdAt'-'updatedAt', "createdAt" IS NOT NULL AND "updatedAt" IS NOT NULL, id::text FROM "{table}" t WHERE id=$1"#
            );
            let row = db
                .query_one(&sql, &[&body["id"].as_str().unwrap()])
                .unwrap();
            let mut value: V = row.get(0);
            assert!(row.get::<_, bool>(1));
            if status == 201 {
                let key = row.get::<_, String>(2);
                assert_eq!(key.len(), 36);
                assert!(
                    db.query_one("SELECT $1::text::uuid::text=$1", &[&key])
                        .unwrap()
                        .get::<_, bool>(0)
                );
                assert_eq!(body["identifier"][0]["value"], key);
                body["identifier"][0]["value"] = json!("generated");
                body["id"] = json!("generated");
                value["id"] = json!("generated");
            }
            assert_eq!(value, persisted);
        }
        assert_eq!(body, expected, "{route} {input}");
    }
}
