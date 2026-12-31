#[path = "decision/arrival.rs"]
mod arrival;

use super::{
    Barrier, Client, Cluster, ORIGINAL, ROOT, Value, json, payment, snapshot, thread, with_vet,
};

const ACCEPT: &str = "/fhir/v1/appointment/pms/a/three/accept";
const REJECT: &str = "/fhir/v1/appointment/pms/a/three/reject";
const CATALOG: &str = include_str!(
    "../../../../../packages/database/prisma/migrations/20260609102059_catalog_module/migration.sql"
);
const CASES: &str = include_str!(
    "../../../../../packages/database/prisma/migrations/20260611113000_case_encounter_backbone/migration.sql"
);
const RENAME: &str = include_str!(
    "../../../../../packages/database/prisma/migrations/20260615110000_patient_rename/migration.sql"
);

fn setup() -> (Cluster, Client) {
    let (cluster, mut db) = super::setup();
    let mut execute = |sql: &str, prefix: &str| {
        let start = &sql[sql.find(prefix).unwrap()..];
        db.batch_execute(&start[..=start.find(';').unwrap()])
            .unwrap();
    };
    for name in [
        "OrganisationType",
        "CompanionOrganisationRole",
        "CompanionOrganisationStatus",
        "ParentCompanionRole",
        "ParentCompanionStatus",
    ] {
        execute(ORIGINAL, &format!("CREATE TYPE \"{name}\""));
    }
    for name in ["CompanionOrganisation", "ParentCompanion"] {
        execute(ORIGINAL, &format!("CREATE TABLE \"{name}\""));
    }
    execute(CATALOG, "CREATE TYPE \"AppointmentKind\"");
    execute(CATALOG, "ALTER TABLE \"Appointment\" ADD COLUMN");
    db.batch_execute(CASES).unwrap();
    for sql in RENAME.lines().filter(|s| {
        s.starts_with("ALTER TABLE")
            && (s.contains(" RENAME TO \"PatientOrganisation\"")
                || s.contains(" RENAME TO \"ParentPatient\"")
                || ["PatientOrganisation", "ParentPatient", "Case", "Encounter"]
                    .iter()
                    .any(|name| {
                        s.starts_with(&format!(
                            "ALTER TABLE \"{name}\" RENAME COLUMN \"companionId\""
                        ))
                    }))
    }) {
        db.batch_execute(sql).unwrap();
    }
    (cluster, db)
}

fn booking() -> Value {
    let mut input = with_vet("vet3");
    input["participant"].as_array_mut().unwrap().extend([
        json!({"actor":{"reference":"Patient/pet","display":"Pet"}}),
        json!({"actor":{"reference":"RelatedPerson/parent","display":"Owner"}}),
    ]);
    input["description"] = json!(" Follow-up ");
    input["minutesDuration"] = json!(30);
    input
}

fn inpatient() -> Value {
    let mut input = booking();
    input["extension"] = json!([{"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-kind","valueString":"INPATIENT"}]);
    input
}

fn count(db: &mut Client, sql: &str) -> i64 {
    db.query_one(sql, &[]).unwrap().get(0)
}

#[test]
fn accepts_one_request_and_returns_the_persisted_visit_with_payment_details() {
    let (cluster, mut db) = setup();
    let reply = cluster.request("staff", "PATCH", ACCEPT, booking(), 200);
    assert_eq!(reply["message"], "Appointment accepted");
    let visit = &reply["data"];
    assert_eq!(visit["id"], "three");
    assert_eq!(visit["status"], "UPCOMING");
    assert_eq!(visit["start"], "2026-03-22T09:00:00.123Z");
    assert_eq!(payment(visit, "payment"), "UNPAID");
    assert_eq!(payment(visit, "booking-payment"), "PAID");
    cluster.request("staff", "PATCH", ACCEPT, booking(), 200);
    assert_eq!(
        count(
            &mut db,
            r#"SELECT count(*) FROM "Occupancy" o JOIN "Appointment" a ON a.id=o."referenceId"
        WHERE a.id='three' AND a."organisationId"='a' AND o."userId"='vet3' AND a.lead->>'id'=o."userId"
          AND o."startTime"=a."startTime" AND o."endTime"=a."endTime" AND a.room->>'id'='room'
          AND a."timeSlot"='09:00' AND a."durationMinutes"=30 AND a."caseId" IS NULL"#
        ),
        1
    );
}

#[test]
fn rejects_one_request_without_touching_other_visits_and_refuses_terminal_transitions() {
    let (cluster, mut db) = setup();
    let before = snapshot(&mut db);
    let response = cluster.request("staff", "PATCH", REJECT, json!({}), 200);
    assert_eq!(response["message"], "Appointment rejected");
    assert_eq!(response["data"]["status"], "CANCELLED");
    assert_eq!(response["data"]["id"], "three");
    cluster.request("staff", "PATCH", REJECT, json!({}), 200);
    let error = cluster.request("staff", "PATCH", ACCEPT, booking(), 409);
    assert_eq!(
        error["message"],
        "Appointment cannot transition from CANCELLED to UPCOMING in approveRequestedFromPms."
    );
    assert_eq!(
        count(
            &mut db,
            r#"SELECT count(*) FROM "Appointment" WHERE status='CANCELLED'"#
        ),
        1
    );
    assert_eq!(snapshot(&mut db)[1], before[1]);
    for action in ["reject", "accept"] {
        cluster.request(
            "staff",
            "PATCH",
            &format!("{ROOT}/done/{action}"),
            booking(),
            409,
        );
    }
}

#[test]
fn decisions_require_active_staff_ownership_a_lead_and_valid_times() {
    let (cluster, mut db) = setup();
    let before = snapshot(&mut db);
    cluster.request("reader", "PATCH", REJECT, json!({}), 403);
    cluster.request(
        "other",
        "PATCH",
        "/fhir/v1/appointment/pms/b/three/accept",
        booking(),
        403,
    );
    cluster.request("staff", "PATCH", ACCEPT, with_vet("outside"), 403);
    let response = cluster.request("staff", "PATCH", ACCEPT, super::body(), 400);
    assert_eq!(
        response["message"],
        "Lead vet is required to approve an appointment."
    );
    let mut invalid = booking();
    invalid["end"] = invalid["start"].clone();
    cluster.request("staff", "PATCH", ACCEPT, invalid, 400);
    let mut wrong = booking();
    wrong["participant"][0]["actor"]["reference"] = json!("Organization/b");
    cluster.request("staff", "PATCH", ACCEPT, wrong, 403);
    assert_eq!(snapshot(&mut db), before);
}

#[test]
fn a_new_patient_and_parent_need_both_active_links() {
    let (cluster, mut db) = setup();
    let mut input = booking();
    input["participant"][2]["actor"]["reference"] = json!("Patient/new");
    input["participant"][3]["actor"]["reference"] = json!("RelatedPerson/other");
    let before = snapshot(&mut db);
    db.batch_execute(
        r#"INSERT INTO "PatientOrganisation"
        (id,"patientId","organisationId","organisationType",status,"updatedAt")
        VALUES ('link','new','a','HOSPITAL','REVOKED',now());
        INSERT INTO "ParentPatient" (id,"parentId","patientId",role,status,permissions,"updatedAt")
        VALUES ('parent-link','other','new','PRIMARY','ACTIVE','{}',now())"#,
    )
    .unwrap();
    let error = cluster.request("staff", "PATCH", ACCEPT, input.clone(), 404);
    assert_eq!(error["message"], "Companion not found");
    db.batch_execute(r#"UPDATE "PatientOrganisation" SET status='ACTIVE'; UPDATE "ParentPatient" SET status='REVOKED'"#).unwrap();
    cluster.request("staff", "PATCH", ACCEPT, input.clone(), 404);
    assert_eq!(snapshot(&mut db), before);
    db.batch_execute(r#"UPDATE "ParentPatient" SET status='ACTIVE'"#)
        .unwrap();
    cluster.request("staff", "PATCH", ACCEPT, input, 200);
    assert_eq!(
        count(
            &mut db,
            r#"SELECT count(*) FROM "Appointment" WHERE id='three' AND patient->>'id'='new' AND patient->'parent'->>'id'='other'"#
        ),
        1
    );
}

#[test]
fn an_inpatient_case_is_created_once_and_reused_on_repeat_approval() {
    let (cluster, mut db) = setup();
    for _ in 0..2 {
        cluster.request("staff", "PATCH", ACCEPT, inpatient(), 200);
    }
    assert_eq!(count(&mut db, r#"SELECT count(*) FROM "Case""#), 1);
    assert_eq!(
        count(
            &mut db,
            r#"SELECT count(*) FROM "Appointment" a JOIN "Case" c ON a."caseId"=c.id
        WHERE a.id='three' AND c."patientId"='pet' AND c."parentId"='parent' AND c."organisationId"='a'
          AND c.status='active' AND c."appointmentKind"='INPATIENT' AND c.description='Follow-up'"#
        ),
        1
    );
}

#[test]
fn case_and_encounter_must_match_each_other_the_patient_and_the_practice() {
    let (cluster, mut db) = setup();
    db.batch_execute(r#"INSERT INTO "Case" (id,"organisationId","patientId",status,"updatedAt")
        VALUES ('valid','a','pet','active',now()), ('unrelated','a','pet','active',now()),
            ('practice','b','pet','active',now()),('patient','a','else','active',now());
        INSERT INTO "Encounter" (id,"caseId","organisationId","patientId",status,"encounterClass","updatedAt")
        VALUES ('match','valid','a','pet','active','AMB',now()),
            ('different','unrelated','a','pet','active','AMB',now()),
            ('wrong-org','valid','b','pet','active','AMB',now()),
            ('wrong-pet','valid','a','else','active','AMB',now())"#).unwrap();
    let before = snapshot(&mut db);
    for (case, encounter, status, expected) in [
        ("missing", "match", 404, "Case not found."),
        (
            "practice",
            "match",
            409,
            "Appointment case organisation mismatch.",
        ),
        (
            "patient",
            "match",
            409,
            "Appointment case companion mismatch.",
        ),
        ("valid", "missing", 404, "Encounter not found."),
        (
            "valid",
            "different",
            409,
            "Appointment encounter must belong to the selected case.",
        ),
        (
            "valid",
            "wrong-org",
            409,
            "Appointment encounter organisation mismatch.",
        ),
        (
            "valid",
            "wrong-pet",
            409,
            "Appointment encounter companion mismatch.",
        ),
        ("valid", "match", 200, "Appointment accepted"),
    ] {
        let mut input = booking();
        input["extension"] = json!([
            {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-case-id","valueString":case},
            {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-encounter-id","valueString":encounter},
        ]);
        let response = cluster.request("staff", "PATCH", ACCEPT, input, status);
        assert_eq!(response["message"], expected);
        if status != 200 {
            assert_eq!(snapshot(&mut db), before);
        }
    }
    assert_eq!(
        count(
            &mut db,
            r#"SELECT count(*) FROM "Appointment" WHERE id='three' AND "caseId"='valid' AND "encounterId"='match'"#
        ),
        1
    );
}

#[test]
fn the_final_slot_check_preserves_milliseconds_and_rolls_back_a_new_case() {
    let (cluster, mut db) = setup();
    db.batch_execute(r#"INSERT INTO "Occupancy" (id,"userId","organisationId","startTime","endTime","sourceType","updatedAt")
        VALUES ('occupied','vet3','a','2026-03-22 08:40','2026-03-22 09:00:00.124','SURGERY',now())"#).unwrap();
    let before = snapshot(&mut db);
    cluster.request("staff", "PATCH", ACCEPT, inpatient(), 409);
    assert_eq!(snapshot(&mut db), before);
    assert_eq!(count(&mut db, r#"SELECT count(*) FROM "Case""#), 0);
    db.batch_execute(
        r#"UPDATE "Occupancy" SET "endTime"='2026-03-22 09:00:00.123' WHERE id='occupied'"#,
    )
    .unwrap();
    cluster.request("staff", "PATCH", ACCEPT, inpatient(), 200);
}

#[test]
fn a_retained_room_and_the_selected_lead_are_rechecked_before_accepting() {
    let (cluster, mut db) = setup();
    db.batch_execute(r#"INSERT INTO "CalendarBlock" (id,"organisationId","targetType","targetId","startAt","endAt",reason,"updatedAt")
        VALUES ('block','a','ROOM','room','2026-03-22 09:00','2026-03-22 09:01','closed',now())"#).unwrap();
    let before = snapshot(&mut db);
    let response = cluster.request("staff", "PATCH", ACCEPT, booking(), 409);
    assert_eq!(
        response["message"],
        "The selected room is blocked for this time."
    );
    db.batch_execute(r#"UPDATE "CalendarBlock" SET "targetType"='STAFF', "targetId"='vet3'"#)
        .unwrap();
    let response = cluster.request("staff", "PATCH", ACCEPT, booking(), 409);
    assert_eq!(
        response["message"],
        "The selected vet is blocked for this time."
    );
    assert_eq!(snapshot(&mut db), before);
}

#[test]
fn a_dropped_appointment_update_cannot_leave_a_case_or_a_reservation() {
    let (cluster, mut db) = setup();
    db.batch_execute(
        r#"CREATE FUNCTION skip_update() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN RETURN NULL; END $$;
        CREATE TRIGGER skip BEFORE UPDATE ON "Appointment"
        FOR EACH ROW WHEN (OLD.id='three') EXECUTE FUNCTION skip_update()"#,
    )
    .unwrap();
    let before = snapshot(&mut db);
    cluster.request("staff", "PATCH", ACCEPT, inpatient(), 500);
    assert_eq!(count(&mut db, r#"SELECT count(*) FROM "Case""#), 0);
    assert_eq!(snapshot(&mut db), before);
}

fn requested_visits() -> (Cluster, Client) {
    let (cluster, mut db) = setup();
    db.batch_execute(r#"UPDATE "Appointment" SET status='REQUESTED' WHERE id='two';
        DELETE FROM "Occupancy" WHERE "referenceId"='two';
        UPDATE "UserOrganization" SET "effectivePermissions"=ARRAY['appointments:edit:any'] WHERE id='u1'"#).unwrap();
    (cluster, db)
}

fn assert_pending_reservation(second_path: &str, body: Value) {
    use std::time::{Duration, Instant};

    let (cluster, mut db) = requested_visits();
    db.batch_execute(
        r#"UPDATE "Appointment" SET "recurrenceSeriesId"='separate' WHERE id='one';
        CREATE SEQUENCE reservation_attempts;
        CREATE FUNCTION hold_reservation() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
            PERFORM nextval('reservation_attempts');
            PERFORM pg_advisory_xact_lock(42, 1);
            RETURN NEW;
        END $$;
        CREATE TRIGGER hold BEFORE INSERT ON "Occupancy"
        FOR EACH ROW WHEN (NEW."userId"='vet3') EXECUTE FUNCTION hold_reservation()"#,
    )
    .unwrap();
    let mut replies = thread::scope(|s| {
        let mut gate = db.transaction().unwrap();
        gate.query_one("SELECT pg_advisory_xact_lock(42, 1)", &[])
            .unwrap();
        let first = s.spawn(|| cluster.response("staff", "PATCH", ACCEPT, booking()));
        let second = s.spawn(|| cluster.response("staff", "PATCH", second_path, body));
        // Both requests must be waiting, but only one may have reached the insert.
        let started = Instant::now();
        while gate
            .query_one(
                "SELECT count(DISTINCT pid) FROM pg_locks WHERE locktype='advisory' AND NOT granted",
                &[],
            )
            .unwrap()
            .get::<_, i64>(0)
            != 2
        {
            assert!(started.elapsed() < Duration::from_secs(10));
            assert!(!first.is_finished() && !second.is_finished());
            thread::sleep(Duration::from_millis(10));
        }
        let attempts: i64 = gate
            .query_one("SELECT last_value FROM reservation_attempts", &[])
            .unwrap()
            .get(0);
        gate.commit().unwrap();
        assert_eq!(attempts, 1);
        [first.join().unwrap(), second.join().unwrap()]
    });
    replies.sort_by_key(|r| r.0);
    assert_eq!([replies[0].0, replies[1].0], [200, 409]);
    assert_eq!(
        replies[1].1["message"],
        "Selected vet is not available for this slot."
    );
    assert_eq!(
        count(
            &mut db,
            r#"SELECT count(*) FROM "Occupancy" o JOIN "Appointment" a ON a.id=o."referenceId"
               WHERE o."userId"='vet3' AND a.status='UPCOMING' AND a.lead->>'id'=o."userId"
                 AND a."startTime"=o."startTime" AND a."endTime"=o."endTime""#
        ),
        1
    );
}

#[test]
fn pending_acceptance_keeps_the_other_request_out_of_the_slot() {
    assert_pending_reservation(&format!("{ROOT}/two/accept"), booking());
}

#[test]
fn moving_a_series_and_accepting_a_request_share_the_same_slot() {
    assert_pending_reservation(super::MOVE, with_vet("vet3"));
}

#[test]
fn competing_requests_cannot_both_book_the_same_practitioner() {
    let (cluster, mut db) = requested_visits();
    let barrier = Barrier::new(2);
    let run = |id: &str| {
        barrier.wait();
        cluster
            .response("staff", "PATCH", &format!("{ROOT}/{id}/accept"), booking())
            .0
    };
    let mut results = thread::scope(|s| {
        let first = s.spawn(|| run("three"));
        let second = run("two");
        [first.join().unwrap(), second]
    });
    results.sort_unstable();
    assert_eq!(results, [200, 409]);
    assert_eq!(
        count(
            &mut db,
            r#"SELECT count(*) FROM "Occupancy" WHERE "userId"='vet3'"#
        ),
        1
    );
    assert_eq!(
        count(
            &mut db,
            r#"SELECT count(*) FROM "Appointment" WHERE id IN ('two','three') AND status='REQUESTED'"#
        ),
        1
    );
}

#[test]
fn invalid_instants_are_rejected_and_offsets_keep_the_same_slot() {
    let (cluster, mut db) = setup();
    let before = snapshot(&mut db);
    for key in ["start", "end"] {
        let mut input = booking();
        input[key] = json!("bad");
        let error = cluster.request("staff", "PATCH", ACCEPT, input, 400);
        assert_eq!(
            error["message"],
            "Valid startTime and endTime are required."
        );
        assert_eq!(snapshot(&mut db), before);
    }
    let mut input = booking();
    input["start"] = json!("2026-03-22T14:30:00.123+05:30");
    input["end"] = json!("2026-03-22T15:00:00.123+05:30");
    let reply = cluster.request("staff", "PATCH", ACCEPT, input, 200);
    assert_eq!(reply["data"]["start"], "2026-03-22T09:00:00.123Z");
    assert_eq!(
        count(
            &mut db,
            r#"SELECT count(*) FROM "Appointment" WHERE id='three' AND "timeSlot"='09:00' AND "appointmentDate"="startTime""#
        ),
        1
    );
}

#[test]
fn unavailable_booking_records_roll_back_the_entire_decision() {
    let (cluster, mut db) = setup();
    let before = snapshot(&mut db);
    let mut changed = booking();
    changed["participant"][2]["actor"]["reference"] = json!("Patient/new");
    let mut linked = booking();
    linked["extension"] = json!([{"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-case-id","valueString":"valid"}]);
    let mut encounter = booking();
    encounter["extension"] = json!([{"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-encounter-id","valueString":"match"}]);
    for (table, input) in [
        ("PatientOrganisation", changed),
        ("Case", linked.clone()),
        ("Case", inpatient()),
        ("Encounter", encounter),
        ("Occupancy", inpatient()),
    ] {
        db.batch_execute(&format!(r#"ALTER TABLE "{table}" RENAME TO unavailable"#))
            .unwrap();
        cluster.request("staff", "PATCH", ACCEPT, input, 500);
        db.batch_execute(&format!(r#"ALTER TABLE unavailable RENAME TO "{table}""#))
            .unwrap();
        assert_eq!(snapshot(&mut db), before);
        assert_eq!(count(&mut db, r#"SELECT count(*) FROM "Case""#), 0);
    }
    db.batch_execute(
        r#"CREATE FUNCTION skip_rejection() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN RETURN NULL; END $$;
        CREATE TRIGGER skip BEFORE UPDATE ON "Appointment"
        FOR EACH ROW WHEN (NEW.status='CANCELLED') EXECUTE FUNCTION skip_rejection()"#,
    )
    .unwrap();
    cluster.request("staff", "PATCH", REJECT, json!({}), 500);
    assert_eq!(snapshot(&mut db), before);
    // A partial migration may leave an existing case without a patient.
    db.batch_execute(
        r#"ALTER TABLE "Case" ALTER COLUMN "patientId" DROP NOT NULL;
        INSERT INTO "Case" (id,"organisationId","patientId",status,"updatedAt")
        VALUES ('valid','a',NULL,'active',now())"#,
    )
    .unwrap();
    let error = cluster.request("staff", "PATCH", ACCEPT, linked, 500);
    assert_eq!(error["message"], "Invalid availability record");
    assert_eq!(snapshot(&mut db), before);
}
