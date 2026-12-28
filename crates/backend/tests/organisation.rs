#[path = "support/postgres.rs"]
mod fixture;
#[path = "support/projection.rs"]
mod projection;
#[path = "organisation/requests.rs"]
mod requests;
use fixture::Cluster;
use postgres::Client;
use serde_json::{Value as V, json};
use yc_backend::rooms::{
    Failure, Operation, Practice, Records, Request, Storage, handle, organisation::Locations,
};
use yc_shared::rooms::{Kind::Room, to_location};
fn setup() -> (Cluster, Client) {
    let (cluster, mut app) = projection::start(&[
        include_str!("rooms/units.sql"),
        include_str!("rooms/organisation.sql"),
    ]);
    app.batch_execute(r#"SET lock_timeout='3s';
 INSERT INTO "OrganisationRoom"(id,"organisationId",type,name,code,"updatedAt") VALUES ('r','a','ICU','Ward','ward',now()),('s','a','BOARDING','Beds','beds',now()),('z','a','DENTAL','Clinic','clinic',now()),('b','other','ICU','Foreign','ward',now());
 INSERT INTO "RoomUnitGroup"(id,"organisationId","roomId",name,"unitCount","updatedAt") VALUES
 ('g','a','r','Group',2,now()),('h','a','s','Other',3,now()),('f','other','b','Foreign',1,now());
 INSERT INTO "RoomUnit"(id,"organisationId","roomId","unitGroupId",code,"displayName","updatedAt") VALUES
 ('u','a','r','g','C','Zulu',now()),('v','a','r',NULL,'D','Alpha',now()),('w','other','b','f','F','Foreign',now());
 INSERT INTO "Encounter" VALUES ('e'),('d');
 INSERT INTO "Admission" ("encounterId","organisationId","patientId","unitId","admittedAt","updatedAt","dischargedAt") VALUES
 ('e','a','p','u',now(),now(),NULL),('d','a','p','v',now(),now(),now());
 INSERT INTO "RoomUnitAssignment"(id,"encounterId","admissionId","unitId","assignedAt","updatedAt") VALUES ('x','e','e','u',now(),now());"#).unwrap();
    app.batch_execute(r#"INSERT INTO "Speciality" VALUES ('sp','a','Medicine'),('bad','other','Other');
INSERT INTO "User" VALUES ('staff','Alex','Smith','1'),('off',NULL,NULL,'2'),('blank',NULL,NULL,'3');
INSERT INTO "UserOrganization" VALUES ('Practitioner/staff','Organization/a',true,'1','vet'),('User/blank','a',true,'2','vet'),('off','a',false,'3','vet'),('off','other',true,'4','vet');
UPDATE "RoomUnit" SET "speciesConstraints"='[" Dog ","dog",null,"Cat"]' WHERE id='u';
UPDATE "OrganisationRoom" SET "isActive"=false,"occupancyStatus"='OCCUPIED' WHERE id='z';"#).unwrap();
    (cluster, app)
}
fn call(db: &mut Client, route: usize, id: &str, v: V, q: V) -> (u16, V) {
    handle(
        &mut Locations(db),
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
            query: &q,
            body: &to_location(Room, &v),
        },
    )
}
fn one(db: &mut Client, op: Operation) -> V {
    match Locations(db).execute("a", Room, op) {
        Ok(Records::One(v)) => v,
        Err(Failure::Service(n, s)) => panic!("{n} {s}"),
        _ => panic!("expected room"),
    }
}
fn dates(r: &mut V) {
    for k in ["createdAt", "updatedAt"] {
        let s = r.as_object_mut().unwrap().remove(k).unwrap();
        let t = s.as_str().unwrap();
        assert!(t.len() == 24 && t.ends_with('Z') && t.contains('T'));
    }
}
#[test]
fn prisma_rooms() {
    let (_c, mut db) = setup();
    let cases: V = serde_json::from_str(include_str!("rooms/organisation.json")).unwrap();
    for x in cases.as_array().unwrap() {
        let route = x[0].as_u64().unwrap() as usize;
        let id = x[1].as_str().unwrap();
        let (status, mut body) = call(&mut db, route, id, x[2].clone(), x[3].clone());
        assert_eq!(status, x[4].as_u64().unwrap() as u16, "{route} {body}");
        if status < 300 {
            let mut row = match route {
                2 | 4 => {
                    let Ok(Records::Many(mut all)) = Locations(&mut db).execute(
                        "a",
                        Room,
                        Operation::Rooms {
                            vacant_only: Some(x[3]["vacantOnly"] == "true"),
                        },
                    ) else {
                        panic!()
                    };
                    for r in &mut all {
                        dates(r)
                    }
                    V::Array(all)
                }
                3 => {
                    let mut r = one(&mut db, Operation::Get(id));
                    dates(&mut r);
                    r
                }
                6 => {
                    assert!(
                        db.query(r#"SELECT FROM "OrganisationRoom" WHERE id=$1"#, &[&id])
                            .unwrap()
                            .is_empty()
                    );
                    V::Null
                }
                _ => {
                    let mut r:V=db.query_one(r#"SELECT to_jsonb(r) FROM "OrganisationRoom" r WHERE id=$1 AND "createdAt" IS NOT NULL AND "updatedAt" IS NOT NULL"#,&[&body["id"].as_str().unwrap()]).unwrap().get(0);
                    r.as_object_mut().unwrap().remove("createdAt");
                    r.as_object_mut().unwrap().remove("updatedAt");
                    r
                }
            };
            if route == 0 {
                assert_eq!(row["id"].as_str().unwrap().len(), 36);
                assert_eq!(row["id"], body["identifier"][0]["value"]);
                row["id"] = json!("generated");
                body["id"] = json!("generated");
                body["identifier"][0]["value"] = json!("generated");
            }
            assert_eq!(row, x[6], "{route}");
        }
        assert_eq!(body, x[5], "{route}");
    }
    assert!(
        db.query(r#"SELECT FROM "OrganisationRoom" WHERE code='ward-3'"#, &[])
            .unwrap()
            .is_empty()
    );
    assert!(
        db.query(r#"SELECT FROM "RoomUnitAssignment""#, &[])
            .unwrap()
            .is_empty()
    );
    assert!(
        db.query(r#"SELECT FROM "Admission" WHERE "unitId" IS NOT NULL"#, &[])
            .unwrap()
            .is_empty()
    );
}
#[test]
fn invalid_and_partial() {
    let (_c, mut db) = setup();
    let base = json!({"name":"🔥","type":"exam","occupancyStatus":"occupied","assignedStaffs":[{"id":"blank","name":"Test"},{"id":"blank","name":"dup"}]});
    for (field, value, message) in [
        ("name", json!(" "), "name is required."),
        ("type", json!(3), "Room type is required."),
        ("type", json!("invalid"), "Room type must be one of:"),
        ("code", json!(2), "Invalid string value."),
        ("code", json!("$"), "Invalid character in code."),
        (
            "availabilityMode",
            json!(1),
            "Availability mode must be a string.",
        ),
        (
            "availabilityMode",
            json!("bad"),
            "Invalid availability mode.",
        ),
        (
            "availabilityDays",
            json!(1),
            "availabilityDays must be an array.",
        ),
        (
            "capabilities",
            json!([1]),
            "capabilities at index 0 must be a string.",
        ),
        (
            "capabilities",
            json!([""]),
            "capabilities at index 0 cannot be empty.",
        ),
        (
            "occupancyStatus",
            json!(false),
            "Occupancy status is required.",
        ),
        (
            "occupancyStatus",
            json!("busy"),
            "Occupancy status must be one of:",
        ),
        (
            "assignedStaffs",
            json!(true),
            "assignedStaffs must be an array.",
        ),
        (
            "assignedStaffs",
            json!([null]),
            "assignedStaffs at index 0 must be an object.",
        ),
        (
            "assignedStaffs",
            json!([{}]),
            "assignedStaffs at index 0 must have an id.",
        ),
        (
            "assignedStaffs",
            json!([{"id":"x"}]),
            "assignedStaffs at index 0 must have a name.",
        ),
        (
            "assignedStaffs",
            json!([{"id":"x","name":"x"}]),
            "Invalid staff reference(s): x",
        ),
        (
            "assignedSpecialiteis",
            json!([{"id":"bad","name":"x"}]),
            "Speciality must belong to the organisation: bad",
        ),
    ] {
        let mut v = base.clone();
        v[field] = value;
        assert!(
            matches!(Locations(&mut db).execute("a",Room,Operation::Create(v)),Err(Failure::Service(400,s)) if s.starts_with(message)),
            "{field}"
        );
    }
    let r = one(&mut db, Operation::Create(base));
    assert_eq!(r["code"], "room");
    assert_eq!(r["type"], "EXAM_ROOM");
    assert_eq!(r["assignedStaffs"][0]["name"], "blank");
    let id = r["id"].as_str().unwrap();
    let v = one(
        &mut db,
        Operation::Update(
            id,
            json!({"description":null,"type":"waiting - area","assignedStaffs":[]}),
        ),
    );
    assert_eq!(v["type"], "WAITING");
    assert_eq!(v["assignedStaffs"], json!([]));
    assert_eq!(v["occupancyStatus"], "OCCUPIED");
    assert!(matches!(
        Locations(&mut db).execute("a", Room, Operation::Get("b")),
        Err(Failure::Service(404, _))
    ));
    assert!(matches!(
        Locations(&mut db).execute(" a", Room, Operation::Get("r")),
        Err(Failure::Service(403, _))
    ));
    db.batch_execute(r#"INSERT INTO "OrganisationRoom"(id,name,type,code,"organisationId","updatedAt") SELECT n::text,'A','ICU',CASE WHEN n=1 THEN 'a' ELSE 'a-'||n END,'a',now() FROM generate_series(1,1000)n"#).unwrap();
    assert_eq!(
        call(&mut db, 0, "", json!({"name":"A","type":"ICU"}), V::Null).0,
        409
    );
}
#[test]
fn scoped_rollback() {
    let (_c, mut db) = setup();
    for route in [1, 3, 5, 6] {
        assert_eq!(
            call(
                &mut db,
                route,
                "b",
                json!({"name":"no","type":"ICU"}),
                V::Null
            )
            .0,
            403
        )
    }
    let mut v = json!({"name":"changed","type":"ICU","assignedSpecialiteis":[{"id":"sp","name":"x"}],"assignedStaffs":[{"id":"staff","name":"x"}]});
    assert_eq!(call(&mut db, 1, "r", v.clone(), V::Null).0, 200);
    db.batch_execute(r#"UPDATE "UserOrganization" SET active=false WHERE "practitionerReference"='Practitioner/staff'"#).unwrap();
    assert_eq!(
        one(&mut db, Operation::Get("r"))["assignedStaffs"][0]["name"],
        "staff"
    );
    assert!(matches!(
        Locations(&mut db).execute("a", Room, Operation::Update("r", json!({}))),
        Err(Failure::Service(400, _))
    ));
    db.batch_execute(r#"UPDATE "UserOrganization" SET active=true WHERE "practitionerReference"='Practitioner/staff'"#).unwrap();
    let before = one(&mut db, Operation::Get("r"));
    v["name"] = json!("wrong");
    v["assignedStaffs"][0]["id"] = json!("off");
    assert_eq!(call(&mut db, 1, "r", v, V::Null).0, 400);
    assert_eq!(one(&mut db, Operation::Get("r")), before);
    db.batch_execute(r#"UPDATE "Admission" SET "organisationId"='other' WHERE "encounterId"='e'"#)
        .unwrap();
    assert_eq!(call(&mut db, 6, "r", V::Null, V::Null).0, 403);
    db.batch_execute(r#"UPDATE "RoomUnit" SET "organisationId"='other' WHERE id='v'"#)
        .unwrap();
    assert_eq!(call(&mut db, 6, "r", V::Null, V::Null).0, 403);
    assert_eq!(
        one(&mut db, Operation::Get("r"))["units"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}
#[test]
fn simultaneous_operations() {
    let (c, mut db) = setup();
    let mut other = c.session(false);
    other.batch_execute("SET lock_timeout='3s'").unwrap();
    for route in [0, 5] {
        let barrier = std::sync::Barrier::new(2);
        let send = |db: &mut Client| {
            barrier.wait();
            call(db, route, "r", json!({"type":"ICU","name":"Ward"}), V::Null)
        };
        let (x, y) = std::thread::scope(|s| {
            let worker = s.spawn(|| send(&mut other));
            let x = send(&mut db);
            (x, worker.join().unwrap())
        });
        assert_eq!((x.0, y.0), if route == 0 { (201, 201) } else { (200, 200) });
        assert_ne!(x.1, y.1);
    }
    assert_eq!(one(&mut db, Operation::Get("r"))["availableNow"], true);
    assert_eq!(
        db.query(
            r#"SELECT FROM "OrganisationRoom" WHERE code IN ('ward-2','ward-3')"#,
            &[]
        )
        .unwrap()
        .len(),
        2
    );
}
#[test]
fn occupancy() {
    let (_c, mut db) = setup();
    db.batch_execute(r#"UPDATE "RoomUnitGroup" SET "unitCount"=1 WHERE id='g'; UPDATE "RoomUnit" SET "isActive"=false WHERE id='u'"#).unwrap();
    let r = one(&mut db, Operation::Get("r"));
    assert_eq!(r["occupancyDisplay"], "Occupied");
    assert_eq!(r["unitGroups"][0]["occupiedCount"], 0);
    let list = call(&mut db, 4, "", V::Null, json!({"vacantOnly":"true"}));
    assert_eq!(list.1.as_array().unwrap().len(), 2);
    assert_eq!(call(&mut db, 9, "", V::Null, V::Null).0, 200);
}

#[test]
fn conflicting_mapping_rolls_back_the_whole_request() {
    let (_cluster, mut db) = setup();
    // A pre-existing inconsistent link occupies the unique key. It must never be
    // deleted to make the new assignment succeed, even when the staff is valid.
    db.batch_execute(
        r#"INSERT INTO "OrganisationRoomStaff"
        (id,"organisationId","roomId","staffUserId","updatedAt")
        VALUES ('stale','other','r','staff',now())"#,
    )
    .unwrap();
    let before = one(&mut db, Operation::Get("r"));
    let payload = json!({"name":"Updated","type":"ICU","assignedSpecialiteis":[{"id":"sp","name":"ignored"}],
        "assignedStaffs":[{"id":"staff","name":"ignored"}]});
    let result = call(&mut db, 1, "r", payload, V::Null);
    assert_eq!(
        result,
        (
            500,
            json!({"message":"Unable to update organisation room."})
        )
    );
    assert_eq!(one(&mut db, Operation::Get("r")), before);
    assert_eq!(
        db.query_one(
            r#"SELECT "organisationId" FROM "OrganisationRoomStaff" WHERE id='stale'"#,
            &[]
        )
        .unwrap()
        .get::<_, String>(0),
        "other"
    );
    assert!(matches!(
        Locations(&mut db).execute("a", Room, Operation::Update("r", json!(false))),
        Err(Failure::Service(400, _))
    ));
    assert!(matches!(
        Locations(&mut db).execute(
            "a",
            Room,
            Operation::Units {
                room: None,
                group: None,
                active: None
            }
        ),
        Err(Failure::Unexpected)
    ));
}

#[test]
fn room_type_round_trip() {
    let (_c, mut db) = setup();
    for token in [
        "EXAM_ROOM",
        "TREATMENT",
        "SURGERY",
        "DENTAL",
        "IMAGING",
        "WAITING",
        "GROOMING",
        "ICU",
        "INPATIENT",
        "ISOLATION",
        "BOARDING",
        "RECEPTION",
        "CONSULTATION",
        "WAITINGAREA",
        "EXAMROOM",
    ] {
        let room = one(
            &mut db,
            Operation::Create(
                json!({"name":"Type","code":token,"type":token.to_lowercase(),"availabilityMode":"working_hours"}),
            ),
        );
        let expected = match token {
            "WAITINGAREA" => "WAITING",
            "EXAMROOM" => "EXAM_ROOM",
            other => other,
        };
        assert_eq!(room["type"], expected);
        assert_eq!(room["availabilityMode"], "WORKING_HOURS");
        let id = room["id"].as_str().unwrap();
        let (status, body) = call(&mut db, 3, id, V::Null, V::Null);
        assert_eq!(status, 200);
        assert_eq!(body, to_location(Room, &room));
        assert_eq!(one(&mut db, Operation::Get(id))["code"], token);
    }
}
#[test]
fn boundary_errors_leave_state_intact() {
    let (_c, mut db) = setup();
    let before = one(&mut db, Operation::Get("r"));
    let mut store = Locations(&mut db);
    for key in [
        "description",
        "availabilityStartTime",
        "availabilityEndTime",
        "assignedSpecialiteis",
    ] {
        let mut patch = json!({});
        patch[key] = json!(false);
        assert!(
            matches!(
                store.execute("a", Room, Operation::Update("r", patch)),
                Err(Failure::Service(400, _))
            ),
            "{key}"
        );
    }
    for key in ["", "$invalid"] {
        assert!(matches!(
            store.execute(key, Room, Operation::Get("r")),
            Err(Failure::Service(400, _))
        ));
        assert!(matches!(
            store.execute("a", Room, Operation::Get(key)),
            Err(Failure::Service(400, _))
        ));
        assert!(matches!(
            store.execute("a", Room, Operation::Toggle(key)),
            Err(Failure::Service(400, _))
        ));
    }
    for op in [
        Operation::Toggle("b"),
        Operation::Update("b", json!({})),
        Operation::Delete("b"),
    ] {
        assert!(matches!(
            store.execute("a", Room, op),
            Err(Failure::Service(404, _))
        ));
    }
    assert_eq!(one(&mut db, Operation::Get("r")), before);
}
