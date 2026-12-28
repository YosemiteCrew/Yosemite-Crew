#[path = "support/postgres.rs"]
mod fixture;
#[path = "support/projection.rs"]
mod projection;
#[path = "feedback/transport.rs"]
mod transport;

use fixture::Cluster;
use postgres::Client;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use yc_backend::feedback::{
    Outcome, Unavailable,
    persistence::{Session, Subject, serve},
};

const VISIT: &str = "practitioner-feedback";
const SAVE: &str = "appointment/visit/practitioner-feedback";
const BATCH: &str = "practitioner-feedback/batch";

fn setup(extra: &str) -> (Cluster, Client) {
    projection::start(&[include_str!("feedback/records.sql"), extra])
}

struct User(&'static str);

impl Session for User {
    fn current(&self) -> Outcome<Option<Subject>> {
        Ok(Some(Subject {
            provider: "cognito".into(),
            user: self.0.into(),
            generation: 1,
        }))
    }
}

fn run(
    client: &mut Client,
    session: &impl Session,
    method: &str,
    route: &str,
    body: Value,
    expected: u16,
) -> Value {
    let path = format!("/v1/organisation-rating/{route}");
    let result = serve(client, session, method, &path, &body);
    assert_eq!(result.status, expected, "{method} {route}");
    serde_json::to_value(result.body).unwrap()
}

fn get(db: &mut Client, who: &impl Session, id: &str, status: u16) -> Value {
    run(db, who, "POST", VISIT, json!({"appointmentId":id}), status)
}

fn rate(db: &mut Client, who: &impl Session, input: Value, status: u16) -> Value {
    run(db, who, "POST", "alias", input, status)
}

fn total(db: &mut Client) -> (i64, i64) {
    let row = db.query_one(
        r#"SELECT (SELECT count(*) FROM "OrganisationRating"), (SELECT count(*) FROM "AuditTrail")"#,&[]
    ).unwrap();
    (row.get(0), row.get(1))
}

#[test]
fn scoped_reads_follow_the_stored_patient_link() {
    let (_cluster, mut db) = setup("");
    let primary = User("mobile");
    let family = User("family");
    let expected = json!({"feedback":{"isRated":false,"rating":null,"review":null,"practitionerName":"Clinician"}});
    assert_eq!(get(&mut db, &primary, "visit", 200), expected);
    assert_eq!(get(&mut db, &family, "visit", 200), expected);
    for id in ["removed", "foreign", "invitation", "limited", "absent"] {
        assert_eq!(
            get(&mut db, &primary, id, 404),
            json!({"message":"Appointment not found"})
        );
    }
    get(&mut db, &primary, "unknown", 409);
    get(&mut db, &primary, "future", 409);
    get(&mut db, &User("unlinked"), "visit", 400);
    get(&mut db, &User("unknown"), "visit", 400);
    get(&mut db, &User("ambiguous"), "visit", 500);
    let list = run(&mut db, &primary, "POST", BATCH, json!({}), 200);
    let ids: Vec<_> = list["feedbackByAppointment"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(ids, ["next", "visit"]);
    assert_eq!(
        run(&mut db, &family, "POST", BATCH, json!({}), 200),
        json!({"feedbackByAppointment":{}})
    );
    db.execute(
        r#"UPDATE "ParentPatient" SET status='REVOKED' WHERE "parentId"='coparent'"#,
        &[],
    )
    .unwrap();
    get(&mut db, &family, "visit", 404);
}

#[test]
fn malformed_visit_fields_do_not_change_clinician_attribution() {
    let (_cluster, mut db) = setup(
        r#"INSERT INTO "Appointment"
           SELECT id, 'clinic', now(), 'COMPLETED', patient, '{"id":"practitioner","name":"Clinician"}'
           FROM (VALUES
             ('orphan', '{"id":"pet","parent":null}'::jsonb),
             ('missingParent', '{"id":"pet"}'),
             ('noKey', '{"id":"pet","parent":{}}')
           ) AS fixtures(id,patient)"#,
    );
    let user = User("mobile");
    for (id, status) in [("orphan", 500), ("missingParent", 500), ("noKey", 200)] {
        get(&mut db, &user, id, status);
    }
    for (id, name, status) in [
        (json!(91), json!("Clinician"), 500),
        (json!({}), json!("Clinician"), 500),
        (json!("practitioner"), json!(17), 500),
        (json!("undefined"), json!("Clinician"), 409),
        (json!("NULL"), json!("Clinician"), 409),
        (json!("null/child"), json!("Clinician"), 409),
        (Value::Null, json!("Clinician"), 409),
        (json!("practitioner"), Value::Null, 409),
        (json!("practitioner"), json!("  "), 409),
        (json!(" practitioner /inactive "), json!("Clinician"), 200),
    ] {
        let lead = json!({"id":id,"name":name});
        db.execute(
            r#"UPDATE "Appointment" SET lead=$1 WHERE id='visit'"#,
            &[&lead],
        )
        .unwrap();
        get(&mut db, &user, "visit", status);
        run(&mut db, &user, "PUT", SAVE, json!({"rating":4}), status);
    }
    assert_eq!(total(&mut db), (3, 1));
    let row = db
        .query_one(
            r#"SELECT "practitionerId" FROM "OrganisationRating" WHERE "appointmentId"='visit'"#,
            &[],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "practitioner");
    db.execute(
        r#"UPDATE "Appointment" SET lead='{"id":"practitioner","name":17}' WHERE id='future'"#,
        &[],
    )
    .unwrap();
    get(&mut db, &user, "future", 409);
    run(&mut db, &user, "POST", BATCH, json!({}), 500);
}

#[test]
fn submission_then_edit_keeps_the_original_clinician_and_private_review() {
    let (_cluster, mut db) = setup("");
    let primary = User("mobile");
    let family = User("family");
    let saved = json!({"message":"Feedback saved."});
    assert_eq!(
        run(
            &mut db,
            &primary,
            "PUT",
            SAVE,
            json!({"rating":4,"review":"  kind  "}),
            200
        ),
        saved
    );
    let view = json!({"isRated":true,"rating":4,"review":"kind","practitionerName":"Clinician"});
    assert_eq!(get(&mut db, &primary, "visit", 200)["feedback"], view);
    assert_eq!(
        run(&mut db, &primary, "POST", BATCH, json!({}), 200)["feedbackByAppointment"]["visit"],
        view
    );
    assert_eq!(
        get(&mut db, &family, "visit", 200)["feedback"]["isRated"],
        false
    );
    assert_eq!(
        run(&mut db, &family, "PUT", SAVE, json!({"rating":2}), 200),
        saved
    );
    db.execute(
        r#"UPDATE "Appointment" SET lead='{"id":"second","name":"Replacement"}' WHERE id='visit'"#,
        &[],
    )
    .unwrap();
    assert_eq!(
        run(
            &mut db,
            &primary,
            "PUT",
            SAVE,
            json!({"rating":5,"review":"  "}),
            200
        ),
        saved
    );
    let last = get(&mut db, &primary, "visit", 200);
    assert_eq!(
        last["feedback"],
        json!({"isRated":true,"rating":5,"review":null,"practitionerName":"Clinician"})
    );
    assert_eq!(get(&mut db, &family, "visit", 200)["feedback"]["rating"], 2);
    assert_eq!(total(&mut db), (4, 3));
    let audit = db.query(
        r#"SELECT e."eventType"::text, e."actorName", e.metadata, r.id, r."practitionerId"
           FROM "AuditTrail" e JOIN "OrganisationRating" r
             ON r."userId"=e."actorId" AND r."appointmentId"=e."entityId"
           WHERE e."actorId"='primary' AND e."patientId"='pet' AND e."organisationId"='clinic'
             AND e."entityType"='APPOINTMENT' AND e."actorType"='PARENT' AND r."organizationId" IS NULL
           ORDER BY e."eventType""#,&[]
    ).unwrap();
    assert_eq!(audit.len(), 2);
    for (row, kind) in audit.iter().zip(["SUBMITTED", "UPDATED"]) {
        assert_eq!(
            row.get::<_, String>(0),
            format!("PRACTITIONER_FEEDBACK_{kind}")
        );
        assert_eq!(row.get::<_, String>(1), "First Parent");
        assert_eq!(
            row.get::<_, Value>(2),
            json!({"feedbackId":row.get::<_,String>(3)})
        );
        assert_eq!(row.get::<_, String>(4), "practitioner");
    }
}

#[test]
fn practice_statistics_include_only_scores_for_the_requested_key() {
    let (_cluster, mut db) = setup("");
    let user = User("mobile");
    let read = |db: &mut Client| run(db, &user, "GET", "alias/is-rated", Value::Null, 200);
    let stats = |db: &mut Client| {
        let row = db
            .query_one(
                r#"SELECT "averageRating","ratingCount" FROM "Organization" WHERE id='clinic'"#,
                &[],
            )
            .unwrap();
        (row.get::<_, f64>(0), row.get::<_, i32>(1))
    };
    assert_eq!(
        read(&mut db),
        json!({"hasRated":{"isRated":false,"rating":null,"review":null}})
    );
    rate(
        &mut db,
        &user,
        json!({"rating":5.0,"review":"  exact  "}),
        200,
    );
    assert_eq!(stats(&mut db), (4.5, 2));
    rate(&mut db, &user, json!({"rating":3}), 200);
    assert_eq!(
        read(&mut db),
        json!({"hasRated":{"isRated":true,"rating":3,"review":"  exact  "}})
    );
    assert_eq!(stats(&mut db), (3.5, 2));
    rate(&mut db, &User("family"), json!({"rating":4}), 200);
    assert_eq!(stats(&mut db), (3.7, 3));
    for v in [json!(4.25), json!(2147483648u64), json!("5")] {
        rate(&mut db, &user, json!({"rating":v}), 500);
    }
    for id in ["ambiguous", "missing"] {
        run(&mut db, &user, "POST", id, json!({"rating":3}), 500);
    }
    assert_eq!(stats(&mut db), (3.7, 3));
    assert_eq!(total(&mut db), (4, 0));
}

// Simulate an overlapping edit just before the first review is saved.
struct DuringCommit<'a> {
    other: &'a RefCell<Client>,
    calls: Cell<u8>,
    sql: &'static str,
}

impl Session for DuringCommit<'_> {
    fn current(&self) -> Outcome<Option<Subject>> {
        let n = self.calls.get();
        self.calls.set(n + 1);
        if n == 1 {
            let error = self.other.borrow_mut().execute(self.sql, &[]).unwrap_err();
            assert_eq!(
                error.code(),
                Some(&postgres::error::SqlState::LOCK_NOT_AVAILABLE)
            );
        }
        User("mobile").current()
    }
}

#[test]
fn competing_edits_cannot_replace_the_parent_or_published_statistics() {
    let (cluster, mut db) = setup("");
    let mut other = cluster.session(false);
    other.batch_execute("SET lock_timeout='200ms'").unwrap();
    let other = RefCell::new(other);
    let holder = |sql| DuringCommit {
        other: &other,
        calls: Cell::new(0),
        sql,
    };
    let appointment = holder(
        r#"UPDATE "ParentPatient" SET status='REVOKED' WHERE "parentId"='primary' AND "patientId"='pet'"#,
    );
    run(&mut db, &appointment, "PUT", SAVE, json!({"rating":2}), 200);
    assert_eq!(appointment.calls.get(), 2);
    let practice = holder(r#"UPDATE "Organization" SET "ratingCount"=100 WHERE id='clinic'"#);
    rate(&mut db, &practice, json!({"rating":2}), 200);
    assert_eq!(practice.calls.get(), 2);
    assert_eq!(total(&mut db), (4, 1));
}

struct Changed(Cell<u8>);
impl Session for Changed {
    fn current(&self) -> Outcome<Option<Subject>> {
        let n = self.0.get();
        self.0.set(n.saturating_add(1));
        match n {
            0 => Ok(None),
            3 => Err(Unavailable),
            _ => Ok(Some(Subject {
                provider: "cognito".into(),
                user: "mobile".into(),
                generation: u64::from(n),
            })),
        }
    }
}

#[test]
fn replaced_sessions_roll_back_both_kinds_of_rating() {
    let (_cluster, mut db) = setup("");
    get(&mut db, &Changed(Cell::new(0)), "visit", 401);
    get(&mut db, &Changed(Cell::new(3)), "visit", 500);
    run(
        &mut db,
        &Changed(Cell::new(1)),
        "PUT",
        SAVE,
        json!({"rating":1}),
        401,
    );
    rate(&mut db, &Changed(Cell::new(1)), json!({"rating":2}), 401);
    rate(&mut db, &Changed(Cell::new(2)), json!({"rating":3}), 500);
    assert_eq!(total(&mut db), (2, 0));
    let before = db
        .query_one(
            r#"SELECT "ratingCount" FROM "Organization" WHERE id='clinic'"#,
            &[],
        )
        .unwrap();
    assert_eq!(before.get::<_, i32>(0), 0);
    assert_eq!(
        get(&mut db, &User("mobile"), "visit", 200)["feedback"]["isRated"],
        false
    );
}

#[test]
fn failed_writes_leave_the_review_history_and_average_intact() {
    let (_cluster, mut db) = setup(
        r#"
        ALTER TABLE "OrganisationRating" ADD CHECK (rating <> 2);
        ALTER TABLE "Organization" ADD CHECK ("ratingCount" <> 2);
        ALTER TABLE "AuditTrail" ADD CHECK ("eventType" <> 'PRACTITIONER_FEEDBACK_UPDATED');
        "#,
    );
    let user = User("mobile");
    let save =
        |db: &mut Client, rating, code| run(db, &user, "PUT", SAVE, json!({"rating":rating}), code);
    let failed = json!({"message":"Unable to save feedback."});
    assert_eq!(save(&mut db, 2, 500), failed);
    assert_eq!(total(&mut db), (2, 0));
    save(&mut db, 3, 200);
    for rating in [2, 4] {
        assert_eq!(save(&mut db, rating, 500), failed);
        assert_eq!(get(&mut db, &user, "visit", 200)["feedback"]["rating"], 3);
    }
    for rating in [2, 5] {
        assert_eq!(
            rate(&mut db, &user, json!({"rating":rating}), 500),
            json!({"message":"Unable to rate."})
        );
        let status = run(&mut db, &user, "GET", "alias/is-rated", Value::Null, 200);
        assert_eq!(status["hasRated"]["isRated"], false);
        let stats = db
            .query_one(
                r#"SELECT "averageRating", "ratingCount" FROM "Organization" WHERE id='clinic'"#,
                &[],
            )
            .unwrap();
        assert_eq!((stats.get::<_, f64>(0), stats.get::<_, i32>(1)), (0., 0));
    }
    assert_eq!(total(&mut db), (3, 1));
}

#[test]
fn deferred_commit_failure_is_not_reported_as_a_saved_review() {
    let (_cluster, mut db) = setup(
        r#"
        CREATE FUNCTION decline_review() RETURNS trigger LANGUAGE plpgsql AS
        $$ BEGIN RAISE EXCEPTION 'review unavailable'; END $$;
        CREATE CONSTRAINT TRIGGER pending_review AFTER INSERT ON "AuditTrail"
            DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION decline_review();
        "#,
    );
    let user = User("mobile");
    assert_eq!(
        run(&mut db, &user, "PUT", SAVE, json!({"rating":4}), 500),
        json!({"message":"Unable to save feedback."})
    );
    assert_eq!(total(&mut db), (2, 0));
    assert_eq!(
        get(&mut db, &user, "visit", 200)["feedback"]["isRated"],
        false
    );
}

#[test]
fn malformed_stored_scores_fail_the_whole_visit_list() {
    let (_cluster, mut db) = setup(
        r#"INSERT INTO "OrganisationRating"(id,"userId","appointmentId",rating,"updatedAt")
           VALUES ('bad','primary','visit',-1,now()), ('good','primary','next',4,now())"#,
    );
    let user = User("mobile");
    let failed = json!({"message":"Unable to load feedback."});
    assert_eq!(get(&mut db, &user, "visit", 500), failed);
    assert_eq!(run(&mut db, &user, "POST", BATCH, json!({}), 500), failed);
    assert_eq!(get(&mut db, &user, "next", 200)["feedback"]["rating"], 4);
    assert_eq!(total(&mut db), (4, 0));
}

#[test]
fn an_incomplete_rating_schema_never_looks_like_an_empty_review() {
    let (_cluster, mut db) = setup(
        r#"ALTER TABLE "OrganisationRating" RENAME COLUMN "appointmentId" TO "legacyAppointmentId""#,
    );
    let user = User("mobile");
    assert_eq!(
        get(&mut db, &user, "visit", 500),
        json!({"message":"Unable to load feedback."})
    );
    assert_eq!(
        run(&mut db, &user, "GET", "alias/is-rated", Value::Null, 500),
        json!({"message":"Unable to check rating status."})
    );
    assert_eq!(
        run(&mut db, &user, "PUT", SAVE, json!({"rating":2}), 500),
        json!({"message":"Unable to save feedback."})
    );
    assert_eq!(total(&mut db), (2, 0));
}

#[test]
fn incompatible_saved_scores_cannot_be_mistaken_for_missing_feedback() {
    let (_cluster, mut db) = setup(
        r#"INSERT INTO "OrganisationRating"(id,"userId","appointmentId",rating,review,"updatedAt")
             VALUES ('existing','primary','visit',4,'original',now());
           ALTER TABLE "OrganisationRating" ALTER COLUMN rating TYPE bigint;
           ALTER TABLE "OrganisationRating" ALTER COLUMN id TYPE uuid USING gen_random_uuid();"#,
    );
    let user = User("mobile");
    let failed = json!({"message":"Unable to load feedback."});
    assert_eq!(get(&mut db, &user, "visit", 500), failed);
    assert_eq!(run(&mut db, &user, "POST", BATCH, json!({}), 500), failed);
    assert_eq!(
        run(
            &mut db,
            &user,
            "GET",
            "unrelated/is-rated",
            Value::Null,
            500
        ),
        json!({"message":"Unable to check rating status."})
    );
    assert_eq!(
        run(&mut db, &user, "PUT", SAVE, json!({"rating":5}), 500),
        json!({"message":"Unable to save feedback."})
    );
    let previous = db
        .query_one(
            r#"SELECT rating, review FROM "OrganisationRating" WHERE "appointmentId"='visit'"#,
            &[],
        )
        .unwrap();
    assert_eq!(previous.get::<_, i64>(0), 4);
    assert_eq!(previous.get::<_, String>(1), "original");
    assert_eq!(total(&mut db), (3, 0));
}

#[test]
fn failing_to_read_the_current_parent_or_visit_is_not_a_missing_link() {
    for schema in [
        r#"ALTER TABLE "AuthUser" ALTER COLUMN "parentId" TYPE uuid USING gen_random_uuid()"#,
        r#"ALTER TABLE "Appointment" RENAME COLUMN lead TO "previousLead""#,
    ] {
        let (_cluster, mut db) = setup(schema);
        let user = User("mobile");
        assert_eq!(
            get(&mut db, &user, "visit", 500),
            json!({"message":"Unable to load feedback."})
        );
        assert_eq!(
            run(&mut db, &user, "PUT", SAVE, json!({"rating":5}), 500),
            json!({"message":"Unable to save feedback."})
        );
        assert_eq!(total(&mut db), (2, 0));
    }
}

#[test]
fn an_invalid_practice_reference_cannot_leave_unaudited_feedback() {
    let (_cluster, mut db) =
        setup(r#"UPDATE "Appointment" SET "organisationId"='invalid.reference' WHERE id='visit'"#);
    let user = User("mobile");
    assert_eq!(
        run(&mut db, &user, "PUT", SAVE, json!({"rating":3}), 500),
        json!({"message":"Unable to save feedback."})
    );
    assert_eq!(total(&mut db), (2, 0));
}

#[test]
fn missing_history_and_rejected_updates_abort_the_transaction() {
    let (_cluster, mut db) = setup(
        r#"
        CREATE FUNCTION decline() RETURNS trigger LANGUAGE plpgsql AS
        $$ BEGIN RETURN NULL; END $$;
        CREATE TRIGGER skip_audit BEFORE INSERT ON "AuditTrail"
          FOR EACH ROW EXECUTE FUNCTION decline();
        CREATE TRIGGER skip_stats BEFORE UPDATE ON "Organization"
          FOR EACH ROW EXECUTE FUNCTION decline();
        CREATE TRIGGER skip_save BEFORE INSERT ON "OrganisationRating"
          FOR EACH ROW WHEN (NEW.rating=3) EXECUTE FUNCTION decline();
    "#,
    );
    let user = User("mobile");
    assert_eq!(
        run(&mut db, &user, "PUT", SAVE, json!({"rating":1}), 500),
        json!({"message":"Unable to save feedback."})
    );
    assert_eq!(
        run(&mut db, &user, "PUT", SAVE, json!({"rating":3}), 409),
        json!({"message":"Appointment feedback changed."})
    );
    rate(&mut db, &user, json!({"rating":1}), 500);
    rate(&mut db, &user, json!({"rating":3}), 500);
    assert_eq!(total(&mut db), (2, 0));
}
