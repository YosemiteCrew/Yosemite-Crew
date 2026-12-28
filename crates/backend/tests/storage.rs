#[path = "speciality/directory.rs"]
mod directory;
#[path = "support/postgres.rs"]
mod fixture;
#[path = "support/projection.rs"]
mod projection;
use fixture::Cluster;
use postgres::Client;
use serde_json::{Value as V, json};
fn setup() -> (Cluster, Client) {
    let (cluster, mut app) = projection::start(&[include_str!("speciality/storage.sql")]);
    app.batch_execute("SET lock_timeout='3s'").unwrap();
    (cluster, app)
}
use yc_backend::speciality::{storage::Storage, *};
const ACTOR: Actor = Actor {
    user: "user",
    organisation: "a",
    active: true,
    permissions: &["specialities:view:any", "specialities:edit:any"],
};
struct Effects(Vec<V>);
impl Notifications for &mut Effects {
    fn head_assigned(&mut self, i: HeadAssigned) -> Result<()> {
        assert_eq!(i.organisation, "a");
        self.0.push(json!(["assigned", i.user]));
        Ok(())
    }
}
impl Services for &mut Effects {
    fn active_services(&mut self, org: &str, key: &str) -> Result<Vec<Related>> {
        self.0.push(json!(["active", key]));
        Ok(vec![Related {
            organisation: org.into(),
            speciality: key.into(),
            active: true,
            resource: json!({"resourceType":"HealthcareService","id":"svc"}),
        }])
    }
    fn archive_services(&mut self, _: &str, key: &str) -> Result<()> {
        self.0.push(json!(["archiveServices", key]));
        Ok(())
    }
}
impl Directory for &mut Effects {
    fn summary(&mut self, _: &str, _: &str) -> Result<Summary> {
        Err(Error::Unexpected)
    }
    fn list(&mut self, _: &str, _: Filter) -> Result<Vec<Summary>> {
        Err(Error::Unexpected)
    }
}
impl Catalog for &mut Effects {
    fn save(&mut self, _: &str, _: Option<&str>, _: Fields, _: bool) -> Result<Saved> {
        Err(Error::Unexpected)
    }
    fn delete(&mut self, _: &str, _: &str) -> Result<()> {
        Err(Error::Unexpected)
    }
}
fn oracle() -> V {
    serde_json::from_str(include_str!("speciality/storage.json")).unwrap()
}
fn count(db: &mut Client) -> i64 {
    db.query_one(r#"SELECT count(*) FROM "OrganisationRoomSpeciality""#, &[])
        .unwrap()
        .get(0)
}
fn link(db: &mut Client, org: &str, room: &str, id: &str) {
    db.execute(r#"INSERT INTO "OrganisationRoomSpeciality" VALUES (gen_random_uuid()::text,$1,$2,$3,now(),now())"#,&[&org,&room,&id]).unwrap();
}
#[test]
fn prisma_bulk() {
    let (cluster, mut db) = setup();
    let mut inspect = cluster.session(false);
    let mut effects = Effects(vec![]);
    let mut s = Storage::new(&mut db, "a", &mut effects);
    let v = oracle();
    for t in v[0].as_array().unwrap() {
        let (status, body) = handle(
            &mut s,
            Some(&ACTOR),
            1,
            Request {
                id: "",
                organisation: "a",
                query: &V::Null,
                body: &t[0],
                base_url: BASE,
            },
        );
        assert_eq!(json!(status), t[1]);
        assert_eq!(body, t[2]);
        let mut row:V=inspect.query_one(r#"SELECT to_jsonb(s)||jsonb_build_object('createdAt',to_char("createdAt",'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),'updatedAt',to_char("updatedAt",'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"')) FROM "Speciality" s"#,&[]).unwrap().get(0);
        assert_eq!(row["id"].as_str().unwrap().len(), 36);
        row["id"] = json!("generated");
        assert_eq!(row, t[3]);
    }
    let id = s.rows("a").unwrap().remove(0).id;
    link(&mut inspect, "a", "r", &id);
    assert!(s.find("a", Lookup::Fhir(&id)).unwrap().is_none());
    assert_eq!(get(&mut s, &ACTOR, &id).unwrap().unwrap(), v[1][0]);
    assert_eq!(
        update(&mut s, &ACTOR, "f", &v[0][0][0][0])
            .unwrap()
            .unwrap(),
        v[1][1]
    );
    assert_eq!(json!(with_services(&mut s, &ACTOR).unwrap()), v[1][2]);
    archive_all(&mut s, &ACTOR).unwrap();
    assert!(
        !inspect
            .query_one(r#"SELECT "isActive" FROM "Speciality""#, &[])
            .unwrap()
            .get::<_, bool>(0)
    );
    assert_eq!(s.rows("a").unwrap().len(), 1);
    delete_speciality(&mut s, &ACTOR, "f").unwrap();
    assert!(s.rows("a").unwrap().is_empty());
    assert_eq!(count(&mut inspect), 0);
    assert_eq!(json!(effects.0), v[2]);
}
fn data() -> Data {
    Data {
        fhir_id: Some("key".into()),
        department: None,
        services: None,
        created: None,
        updated: None,
        fields: Fields {
            name: "Clinic".into(),
            head_user_id: None,
            head_name: None,
            head_profile_pic_url: None,
            team_member_ids: None,
        },
    }
}
#[test]
fn active_members() {
    let (_cluster, mut db) = setup();
    let mut local = Effects(vec![]);
    let mut s = Storage::new(&mut db, "a", &mut local);
    for user in ["off", "away", "missing"] {
        let mut d = data();
        d.fields.head_user_id = Some(user.into());
        assert!(matches!(s.write("a", None, d), Err(Error::Message(403, _))));
        let mut d = data();
        d.fields.team_member_ids = Some(vec!["h".into(), user.into()]);
        assert!(s.write("a", None, d).is_err());
    }
    assert!(s.rows("a").unwrap().is_empty());
    let mut d = data();
    d.fhir_id = None;
    let r = s.write("a", None, d).unwrap().row;
    assert_eq!(r.data.created, r.data.updated);
    assert!(r.data.created.unwrap().ends_with('Z'));
    assert_eq!(r.data.services, Some(vec![]));
    assert!(r.data.fields.head_user_id.is_none());
    assert!(get(&mut s, &ACTOR, &r.id).unwrap().is_some());
}
#[test]
fn practice_and_links() {
    let (c, mut db) = setup();
    let mut other = c.session(false);
    let mut host_b = Effects(vec![]);
    let mut b = Storage::new(&mut other, "b", &mut host_b);
    let foreign = b.write("b", None, data()).unwrap().row;
    let mut local = Effects(vec![]);
    let mut s = Storage::new(&mut db, "a", &mut local);
    assert!(s.find("a", Lookup::Either("key")).unwrap().is_none());
    assert!(s.find("b", Lookup::Either("key")).is_err());
    assert!(s.rows("").is_err());
    assert!(s.write("b", None, data()).is_err());
    assert!(s.archive("b").is_err());
    assert!(s.remove("a", &foreign).is_err());
    assert!(s.unlink_rooms("a", &foreign.id).is_err());
    let id = s.write("a", None, data()).unwrap().row.id;
    assert_eq!(s.rows("a").unwrap().len(), 1);
    for (org, room) in [("a", "b"), ("b", "r")] {
        link(&mut other, org, room, &id);
        let r = s.find("a", Lookup::Fhir("key")).unwrap().unwrap();
        assert!(matches!(s.remove("a", &r), Err(Error::Message(403, _))));
        assert_eq!(count(&mut other), 1);
        assert!(s.unlink_rooms("a", &id).is_err());
        other
            .batch_execute(r#"DELETE FROM "OrganisationRoomSpeciality""#)
            .unwrap();
    }
    link(&mut other, "a", "r", &id);
    s.unlink_rooms("a", &id).unwrap();
    assert_eq!(count(&mut other), 0);
    s.archive("a").unwrap();
    assert!(
        other
            .query_one(
                r#"SELECT "isActive" FROM "Speciality" WHERE "organisationId"='b'"#,
                &[]
            )
            .unwrap()
            .get::<_, bool>(0)
    );
    other.execute(r#"INSERT INTO "Speciality"(id,"fhirId","organisationId",name,"updatedAt") VALUES ('duplicate','key','a','x',now())"#,&[]).unwrap();
    assert!(s.find("a", Lookup::Either("key")).is_err());
}
#[test]
fn stale_and_rollback() {
    let (c, mut db) = setup();
    let mut other = c.session(false);
    let mut local = Effects(vec![]);
    let mut s = Storage::new(&mut db, "a", &mut local);
    s.write("a", None, data()).unwrap();
    let read =
        |s: &mut Storage<'_, &mut Effects>| s.find("a", Lookup::Fhir("key")).unwrap().unwrap();
    let old = read(&mut s);
    other
        .batch_execute(r#"UPDATE "Speciality" SET "isActive"=false"#)
        .unwrap();
    assert!(matches!(
        s.write("a", Some(&old), data()),
        Err(Error::Message(409, _))
    ));
    let mut forged = read(&mut s);
    forged.data.fields.name = "fake".into();
    assert!(s.remove("a", &forged).is_err());
    let mut changed = data();
    changed.fields.name = "New".into();
    let mut guard = other.transaction().unwrap();
    guard
        .query_one(r#"SELECT id FROM "Speciality" FOR UPDATE"#, &[])
        .unwrap();
    let old = read(&mut s);
    assert!(matches!(
        s.write("a", Some(&old), changed),
        Err(Error::Unexpected)
    ));
    guard.rollback().unwrap();
    assert_eq!(read(&mut s).data.fields.name, "Clinic");
    let old = read(&mut s);
    s.write("a", Some(&old), data()).unwrap();
    assert!(
        !other
            .query_one(r#"SELECT "isActive" FROM "Speciality""#, &[])
            .unwrap()
            .get::<_, bool>(0)
    );
}
#[test]
fn concurrent_create() {
    let (c, mut a) = setup();
    let mut b = c.session(false);
    b.batch_execute("SET lock_timeout='3s'").unwrap();
    let gate = std::sync::Barrier::new(2);
    let insert = |db: &mut Client| {
        let mut local = Effects(vec![]);
        let mut s = Storage::new(db, "a", &mut local);
        assert!(s.find("a", Lookup::Fhir("key")).unwrap().is_none());
        gate.wait();
        s.write("a", None, data())
    };
    std::thread::scope(|scope| {
        let left = scope.spawn(|| insert(&mut a));
        let right = insert(&mut b);
        assert!(matches!(
            (left.join().unwrap(), right),
            (Ok(_), Err(Error::Message(409, _))) | (Err(Error::Message(409, _)), Ok(_))
        ));
    });
    assert_eq!(
        Storage::new(&mut a, "a", &mut Effects(vec![]))
            .rows("a")
            .unwrap()
            .len(),
        1
    );
}
#[test]
fn catalog_denials() {
    let (_c, mut db) = setup();
    let mut h = Effects(vec![]);
    let mut s = Storage::new(&mut db, "a", &mut h);
    for route in [0, 2, 3, 5] {
        let (status, _) = handle(
            &mut s,
            Some(&ACTOR),
            route,
            Request {
                id: "f",
                organisation: "a",
                query: &V::Null,
                body: &oracle()[0][0][0][0],
                base_url: BASE,
            },
        );
        assert_eq!(status, 500);
    }
    assert!(s.rows("a").unwrap().is_empty());
}

#[test]
fn foreign_effects() {
    let (_c, mut db) = setup();
    let mut h = Effects(vec![]);
    let mut s = Storage::new(&mut db, "a", &mut h);
    let denied = |e| matches!(e, Some(Error::Message(403, _)));
    assert!(denied(s.active_services("b", "x").err()));
    assert!(denied(s.archive_services("b", "x").err()));
    assert!(denied(
        s.list(
            "b",
            Filter {
                search: None,
                status: None,
                page: None,
                page_size: None
            }
        )
        .err()
    ));
    assert!(denied(s.summary("b", "x").err()));
    assert!(denied(s.delete("b", "x").err()));
    assert!(denied(s.save("b", None, data().fields, true).err()));
    assert!(denied(s.unlink_rooms("b", "x").err()));
    assert!(h.0.is_empty());
}

#[test]
fn database_errors_are_atomic() {
    let (c, mut db) = setup();
    let mut other = c.session(false);
    db.batch_execute("SET lock_timeout='60ms'").unwrap();
    let mut local = Effects(vec![]);
    let mut s = Storage::new(&mut db, "a", &mut local);
    let row = s.write("a", None, data()).unwrap().row;
    assert!(matches!(s.remove("a", &row), Err(Error::Message(409, _))));
    assert!(s.remove("b", &row).is_err());
    let read =
        |s: &mut Storage<'_, &mut Effects>| s.find("a", Lookup::Either("key")).unwrap().unwrap();
    let old = read(&mut s);
    let mut guard = other.transaction().unwrap();
    guard
        .query_one(
            "SELECT pg_advisory_xact_lock(hashtextextended('a',39142))",
            &[],
        )
        .unwrap();
    assert!(matches!(s.write("a", None, data()), Err(Error::Unexpected)));
    assert!(s.archive("a").is_err());
    assert!(s.remove("a", &old).is_err());
    assert!(s.unlink_rooms("a", &old.id).is_err());
    guard.rollback().unwrap();
    let mut guard = other.transaction().unwrap();
    guard
        .batch_execute(r#"LOCK TABLE "Speciality" IN ACCESS EXCLUSIVE MODE"#)
        .unwrap();
    assert!(s.find("a", Lookup::Either("key")).is_err());
    assert!(s.rows("a").is_err());
    assert!(s.write("a", None, data()).is_err());
    assert!(s.unlink_rooms("a", &old.id).is_err());
    guard.rollback().unwrap();
    let mut guard = other.transaction().unwrap();
    guard
        .batch_execute(r#"LOCK TABLE "UserOrganization" IN ACCESS EXCLUSIVE MODE"#)
        .unwrap();
    let mut d = data();
    d.fhir_id = None;
    d.fields.head_user_id = Some("h".into());
    assert!(matches!(s.write("a", None, d), Err(Error::Unexpected)));
    guard.rollback().unwrap();
    link(&mut other, "a", "r", &row.id);
    let mut guard = other.transaction().unwrap();
    guard
        .batch_execute(r#"LOCK TABLE "OrganisationRoomSpeciality" IN ACCESS EXCLUSIVE MODE"#)
        .unwrap();
    assert!(s.unlink_rooms("a", &row.id).is_err());
    guard.rollback().unwrap();
    let mut guard = other.transaction().unwrap();
    guard
        .batch_execute(r#"LOCK TABLE "Speciality","OrganisationRoomSpeciality" IN SHARE MODE"#)
        .unwrap();
    let old = read(&mut s);
    assert!(s.remove("a", &old).is_err());
    assert!(s.unlink_rooms("a", &row.id).is_err());
    assert!(s.archive("a").is_err());
    let old = read(&mut s);
    assert!(s.write("a", Some(&old), data()).is_err());
    guard.rollback().unwrap();
    assert_eq!(count(&mut other), 1);
    assert!(
        other
            .query_one(r#"SELECT "isActive" FROM "Speciality""#, &[])
            .unwrap()
            .get::<_, bool>(0)
    );
    let old = read(&mut s);
    s.remove("a", &old).unwrap();
    let mut guard = other.transaction().unwrap();
    guard
        .batch_execute(r#"LOCK TABLE "OrganisationRoomSpeciality" IN ACCESS EXCLUSIVE MODE"#)
        .unwrap();
    assert!(s.unlink_rooms("a", &row.id).is_err());
    guard.rollback().unwrap();
    // A new row reused the deleted primary key. Its new links must survive a retry.
    other.execute(r#"INSERT INTO "Speciality"(id,"organisationId",name,"updatedAt") VALUES ($1,'a','replacement',now())"#,&[&row.id]).unwrap();
    link(&mut other, "a", "r", &row.id);
    assert!(matches!(
        s.unlink_rooms("a", &row.id),
        Err(Error::Message(409, _))
    ));
    assert_eq!(count(&mut other), 1);
}

#[test]
fn malformed_arrays_rollback() {
    let (c, mut db) = setup();
    let mut other = c.session(false);
    let mut local = Effects(vec![]);
    let mut s = Storage::new(&mut db, "a", &mut local);
    let mut d = data();
    d.fields.team_member_ids = Some(vec!["x".into()]);
    s.write("a", None, d).unwrap();
    other
        .batch_execute(r#"UPDATE "Speciality" SET "memberUserIds"=ARRAY[NULL]::text[]"#)
        .unwrap();
    assert!(matches!(
        s.find("a", Lookup::Fhir("key")),
        Err(Error::Unexpected)
    ));
    other
        .batch_execute(
            r#"UPDATE "Speciality" SET "memberUserIds"=NULL, services=ARRAY[NULL]::text[]"#,
        )
        .unwrap();
    assert!(matches!(s.rows("a"), Err(Error::Unexpected)));
}

#[test]
fn returning_and_commit_failures() {
    let (c, mut db) = setup();
    let mut observer = c.session(false);
    let mut effects = Effects(vec![]);
    for mode in ["misrouted", "malformed", "deferred"] {
        db.execute(
            "SELECT set_config('fixture.write_fault',$1,false)",
            &[&mode],
        )
        .unwrap();
        let mut s = Storage::new(&mut db, "a", &mut effects);
        let result = create_one(&mut s, &ACTOR, &oracle()[0][0][0][0]);
        if mode == "misrouted" {
            assert!(matches!(result, Err(Error::Message(403, _))))
        } else {
            assert!(matches!(result, Err(Error::Unexpected)))
        }
        assert_eq!(
            observer
                .query_one(r#"SELECT count(*) FROM "Speciality""#, &[])
                .unwrap()
                .get::<_, i64>(0),
            0
        );
        assert!(effects.0.is_empty());
    }
    let row = Storage::new(&mut observer, "a", &mut Effects(vec![]))
        .write("a", None, data())
        .unwrap()
        .row;
    link(&mut observer, "a", "r", &row.id);
    let mut local = Effects(vec![]);
    let mut s = Storage::new(&mut db, "a", &mut local);
    let old = s.find("a", Lookup::Either("key")).unwrap().unwrap();
    assert!(matches!(s.remove("a", &old), Err(Error::Unexpected)));
    assert_eq!(count(&mut observer), 1);
    assert_eq!(s.rows("a").unwrap().len(), 1);
}
