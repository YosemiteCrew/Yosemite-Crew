use super::{Barrier, Client, Cluster, Value, count, json, payment, snapshot, thread};

const ARRIVE: &str = "/fhir/v1/appointment/pms/a/one/checkin";
const TRIAGE: &str = include_str!(
    "../../../../../../packages/database/prisma/migrations/20260630250000_add_emergency_triage/migration.sql"
);
const ARRIVALS: &str = include_str!(
    "../../../../../../packages/database/prisma/migrations/20260630680000_add_patient_check_in/migration.sql"
);

fn setup() -> (Cluster, Client) {
    let (cluster, mut db) = super::setup();
    db.batch_execute(&TRIAGE[..=TRIAGE.find(';').unwrap()])
        .unwrap();
    db.batch_execute(ARRIVALS).unwrap();
    (cluster, db)
}
fn arrive(cluster: &Cluster) -> Value {
    cluster.request("staff", "PATCH", ARRIVE, Value::Null, 200)
}
fn counts(db: &mut Client) -> [i64; 3] {
    ["Case", "Encounter", "PatientCheckIn"]
        .map(|name| count(db, &format!(r#"SELECT count(*) FROM "{name}""#)))
}

#[test]
fn outpatient_check_in_shares_the_case_visit_and_waiting_list_times() {
    let (cluster, mut db) = setup();
    db.batch_execute(r#"UPDATE "Appointment" SET "appointmentType"='{"name":"Consultation"}',concern=' Follow-up ' WHERE id='one'"#).unwrap();
    let before = snapshot(&mut db);
    let response = arrive(&cluster);
    assert_eq!(response["message"], "Appointment checked in");
    let visit = &response["data"];
    assert_eq!(visit["status"], "CHECKED_IN");
    assert_eq!(visit["id"], "one");
    assert_eq!(payment(visit, "payment"), "PAID");
    assert_eq!(payment(visit, "booking-payment"), "PAID");
    assert_eq!(snapshot(&mut db)[1], before[1]);
    let row = db
        .query_one(
            r#"SELECT c.id,e.id
        FROM "Appointment" a JOIN "Case" c ON c.id=a."caseId"
        JOIN "Encounter" e ON e.id=a."encounterId" AND e."caseId"=c.id
        JOIN "PatientCheckIn" p ON p."appointmentId"=a.id
        WHERE a.id='one' AND c.title='Outpatient case' AND c.description=' Follow-up '
          AND c.status='active' AND c."appointmentKind"='OUTPATIENT'
          AND c."patientId"='pet' AND c."parentId"='parent' AND c."organisationId"='a'
          AND e."organisationId"='a' AND e."patientId"='pet' AND e."parentId"='parent'
          AND e.status='arrived' AND e."encounterClass"='AMB' AND e."appointmentKind"='OUTPATIENT'
          AND e."periodStart"=a."startTime" AND e."periodEnd"=a."endTime"
          AND e.title='Consultation' AND e.reason=c.description
          AND p."organisationId"='a' AND p."patientId"='pet' AND p."clientId"='parent'
          AND p."arrivedAt"=p."waitStartedAt" AND p.status='WAITING'
          AND p."triagePriority"='NON_URGENT'"#,
            &[],
        )
        .unwrap();
    for (column, label) in [(0, "case"), (1, "encounter")] {
        let expected = row.get::<_, String>(column);
        assert!(
            visit["extension"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["url"]
                    == format!(
                        "https://yosemitecrew.com/fhir/StructureDefinition/appointment-{label}-id"
                    )
                    && e["valueString"] == expected)
        );
    }
}

#[test]
fn an_inpatient_reuses_the_arrival_and_never_resets_a_closed_encounter() {
    let (cluster, mut db) = setup();
    db.batch_execute(r#"UPDATE "Appointment" SET "appointmentKind"='INPATIENT',concern='  Ward  ' WHERE id='one';
        INSERT INTO "PatientCheckIn" (id,"organisationId","patientId","clientId","appointmentId","arrivedAt","updatedAt",status)
        VALUES ('original','a','pet','parent','one',timestamp '2026-03-22 07:30',now(),'IN_CONSULTATION')"#).unwrap();
    arrive(&cluster);
    assert_eq!(
        count(
            &mut db,
            r#"SELECT count(*) FROM "Encounter" e JOIN "Case" c ON c.id=e."caseId"
        WHERE e."encounterClass"='IMP' AND e."appointmentKind"='INPATIENT' AND e.reason='  Ward  '
        AND c.description='Ward' AND c.title='Inpatient case'"#
        ),
        1
    );
    db.batch_execute(r#"UPDATE "Encounter" SET status='finished'"#)
        .unwrap();
    arrive(&cluster);
    assert_eq!(counts(&mut db), [1, 1, 1]);
    assert_eq!(
        count(
            &mut db,
            r#"SELECT count(*) FROM "Encounter" WHERE status='finished'"#
        ),
        1
    );
    assert_eq!(
        count(
            &mut db,
            r#"SELECT count(*) FROM "PatientCheckIn" WHERE id='original'
        AND status='IN_CONSULTATION' AND "arrivedAt"=timestamp '2026-03-22 07:30'"#
        ),
        1
    );
}

#[test]
fn a_linked_case_is_kept_even_when_the_client_is_missing() {
    let (cluster, mut db) = setup();
    db.batch_execute(
        r#"INSERT INTO "Case" (id,"organisationId","patientId",status,"updatedAt")
        VALUES ('existing','a','pet','active',now());
        UPDATE "Appointment" SET "caseId"='existing', patient='{"id":"pet","parent":{}}' WHERE id='one'"#,
    )
    .unwrap();
    arrive(&cluster);
    assert_eq!(counts(&mut db), [1, 1, 0]);
    assert_eq!(
        count(
            &mut db,
            r#"SELECT count(*) FROM "Encounter" WHERE "caseId"='existing' AND "parentId" IS NULL"#
        ),
        1
    );
}

#[test]
fn every_disallowed_transition_returns_the_original_conflict_without_side_effects() {
    let (cluster, mut db) = setup();
    for status in [
        "REQUESTED",
        "IN_PROGRESS",
        "CANCELLED",
        "COMPLETED",
        "NO_SHOW",
    ] {
        db.execute(
            r#"UPDATE "Appointment" SET status=$1::text::"AppointmentStatus" WHERE id='one'"#,
            &[&status],
        )
        .unwrap();
        let before = snapshot(&mut db);
        let reply = cluster.request("staff", "PATCH", ARRIVE, json!({"status":"UPCOMING"}), 409);
        assert_eq!(
            reply,
            json!({"message":format!("Appointment cannot transition from {status} to CHECKED_IN in checkInAppointment.")})
        );
        assert_eq!(snapshot(&mut db), before);
        assert_eq!(counts(&mut db), [0, 0, 0]);
    }
}

#[test]
fn only_staff_at_the_saved_practice_can_check_in_a_visit_with_consistent_links() {
    let (cluster, mut db) = setup();
    let before = snapshot(&mut db);
    for user in ["reader", "other"] {
        cluster.request(
            user,
            "PATCH",
            "/fhir/v1/appointment/pms/b/one/checkin",
            Value::Null,
            403,
        );
    }
    assert_eq!(before, snapshot(&mut db));
    db.batch_execute(r#"INSERT INTO "Case" (id,"organisationId","patientId",status,"updatedAt")
        VALUES ('visit','a','pet','active',now());
        INSERT INTO "Encounter" (id,"caseId","organisationId","patientId",status,"encounterClass","updatedAt")
        VALUES ('elsewhere','visit','b','pet','active','AMB',now());
        UPDATE "Appointment" SET "caseId"='visit',"encounterId"='elsewhere' WHERE id='one'"#).unwrap();
    let before = snapshot(&mut db);
    let reply = cluster.request("staff", "PATCH", ARRIVE, Value::Null, 409);
    assert_eq!(
        reply["message"],
        "Appointment encounter organisation mismatch."
    );
    assert_eq!(before, snapshot(&mut db));
    assert_eq!(counts(&mut db), [1, 1, 0]);
}

#[test]
fn a_failed_arrival_does_not_undo_the_visit_and_can_be_retried() {
    let (cluster, mut db) = setup();
    db.batch_execute(r#"ALTER TABLE "PatientCheckIn" ADD CONSTRAINT stop_arrival CHECK (false)"#)
        .unwrap();
    assert_eq!(arrive(&cluster)["data"]["status"], "CHECKED_IN");
    assert_eq!(counts(&mut db), [1, 1, 0]);
    db.batch_execute(r#"ALTER TABLE "PatientCheckIn" DROP CONSTRAINT stop_arrival"#)
        .unwrap();
    arrive(&cluster);
    assert_eq!(counts(&mut db), [1, 1, 1]);
}

#[test]
fn failed_visit_persistence_discards_the_case_encounter_and_arrival() {
    let (cluster, mut db) = setup();
    db.batch_execute(
        r#"CREATE FUNCTION skip_update() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN RETURN NULL; END $$;
        CREATE TRIGGER skip BEFORE UPDATE ON "Appointment"
        FOR EACH ROW WHEN (OLD.id='one') EXECUTE FUNCTION skip_update()"#,
    )
    .unwrap();
    let before = snapshot(&mut db);
    cluster.request("staff", "PATCH", ARRIVE, Value::Null, 500);
    assert_eq!(before, snapshot(&mut db));
    assert_eq!(counts(&mut db), [0, 0, 0]);
}

#[test]
fn two_check_ins_create_one_encounter_and_one_arrival() {
    let (cluster, mut db) = setup();
    db.batch_execute(r#"UPDATE "UserOrganization" SET "effectivePermissions"=ARRAY['appointments:edit:any'] WHERE id='u1'"#).unwrap();
    let gate = Barrier::new(2);
    let run = || {
        gate.wait();
        arrive(&cluster)
    };
    thread::scope(|s| {
        let first = s.spawn(run);
        let second = run();
        assert_eq!(
            first.join().unwrap()["data"]["extension"],
            second["data"]["extension"]
        );
    });
    assert_eq!(counts(&mut db), [1, 1, 1]);
}

#[test]
fn a_visit_advanced_at_commit_is_not_added_to_the_waiting_list() {
    let (cluster, mut db) = setup();
    db.batch_execute(
        r#"CREATE FUNCTION advance_visit() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
            UPDATE "Appointment" SET status='IN_PROGRESS' WHERE id=NEW.id;
            RETURN NULL;
        END $$;
        CREATE CONSTRAINT TRIGGER advance AFTER UPDATE ON "Appointment"
        DEFERRABLE INITIALLY DEFERRED FOR EACH ROW
        WHEN (NEW.status='CHECKED_IN') EXECUTE FUNCTION advance_visit()"#,
    )
    .unwrap();
    assert_eq!(arrive(&cluster)["data"]["status"], "CHECKED_IN");
    assert_eq!(
        count(
            &mut db,
            r#"SELECT count(*) FROM "Appointment" WHERE id='one' AND status='IN_PROGRESS'"#
        ),
        1
    );
    assert_eq!(counts(&mut db), [1, 1, 0]);
}

#[test]
fn a_missing_parent_object_rolls_back_when_the_response_cannot_be_built() {
    let (cluster, mut db) = setup();
    db.batch_execute(
        r#"INSERT INTO "Case" (id,"organisationId","patientId",status,"updatedAt")
        VALUES ('existing','a','pet','active',now());
        UPDATE "Appointment" SET "caseId"='existing', patient='{"id":"pet"}' WHERE id='one'"#,
    )
    .unwrap();
    let before = snapshot(&mut db);
    let reply = cluster.request("staff", "PATCH", ARRIVE, Value::Null, 500);
    assert_eq!(reply["message"], "Failed to read updated appointments");
    assert_eq!(snapshot(&mut db), before);
    assert_eq!(counts(&mut db), [1, 0, 0]);
}

#[test]
fn a_cross_practice_case_or_skipped_insert_cannot_create_a_partial_visit() {
    let (cluster, mut db) = setup();
    db.batch_execute(r#"INSERT INTO "Case" (id,"organisationId","patientId",status,"updatedAt") VALUES ('foreign','b','pet','active',now()); UPDATE "Appointment" SET "caseId"='foreign' WHERE id='one'"#)
        .unwrap();
    let error = cluster.request("staff", "PATCH", ARRIVE, Value::Null, 409);
    assert_eq!(error["message"], "Appointment case organisation mismatch.");
    db.batch_execute(
        r#"UPDATE "Appointment" SET "caseId"=NULL WHERE id='one'; DELETE FROM "Case" WHERE id='foreign';
        CREATE FUNCTION skip_link() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN RETURN NULL; END $$"#,
    )
    .unwrap();
    let before = snapshot(&mut db);
    for table in ["Case", "Encounter"] {
        db.batch_execute(&format!(
            r#"CREATE TRIGGER skip BEFORE INSERT ON "{table}"
            FOR EACH ROW EXECUTE FUNCTION skip_link()"#
        ))
        .unwrap();
        cluster.request("staff", "PATCH", ARRIVE, Value::Null, 500);
        assert_eq!(snapshot(&mut db), before);
        assert_eq!(counts(&mut db), [0, 0, 0]);
        db.batch_execute(&format!(r#"DROP TRIGGER skip ON "{table}""#))
            .unwrap();
    }
}

#[test]
fn the_connection_rejects_incompatible_schedule_rows_and_recovers_after_rollback() {
    use super::super::super::{MONDAY, NOW, override_day, save, schedule, send};
    let (_cluster, mut db) = Cluster::start();
    save(&mut db, "a/base");
    send(
        &mut db,
        "first",
        "POST",
        "a/weekly",
        override_day("MONDAY"),
        201,
    );
    send(
        &mut db,
        "first",
        "POST",
        "a/occupancy",
        json!({"startTime":MONDAY,"endTime":NOW,"sourceType":"SURGERY"}),
        201,
    );
    db.batch_execute(
        r#"INSERT INTO "CalendarBlock"
        (id, "organisationId", "targetType", "targetId", "startAt", "endAt", reason, "updatedAt")
        VALUES ('1','a','STAFF','first','2026-01-05 11:00','2026-01-05 12:00','leave',now())"#,
    )
    .unwrap();
    // Shadow only this connection's reads. After each rollback, verify the real data is intact.
    for (table, path, input, bad) in [
        (
            "BaseAvailability",
            "a/base/all",
            Value::Null,
            &["id", "userId", "createdAt", "updatedAt"][..],
        ),
        (
            "WeeklyAvailabilityOverride",
            "a/weekly",
            json!({"weekStartDate":MONDAY}),
            &["id", "overrides", "createdAt"][..],
        ),
        (
            "Occupancy",
            "a/occupancy",
            json!({"startDate":MONDAY,"endDate":"2026-01-06"}),
            &[
                "id",
                "startTime",
                "endTime",
                "sourceType",
                "referenceId",
                "createdAt",
                "updatedAt",
            ][..],
        ),
        (
            "CalendarBlock",
            "a/final",
            json!({"referenceDate":MONDAY}),
            &["startAt", "endAt"][..],
        ),
    ] {
        let before = send(&mut db, "first", "GET", path, input.clone(), 200);
        for col in bad.iter().copied().chain(["missing"]) {
            let damage = match col {
                "userId" => format!(r#"UPDATE "{table}" SET "{col}"=NULL"#),
                "missing" => format!(r#"ALTER TABLE "{table}" DROP COLUMN "organisationId""#),
                "startTime" | "startAt" => format!(r#"UPDATE "{table}" SET "{col}"='-infinity'"#),
                "endTime" | "endAt" => format!(r#"UPDATE "{table}" SET "{col}"='infinity'"#),
                _ => format!(r#"ALTER TABLE "{table}" ALTER COLUMN "{col}" TYPE integer USING 1"#),
            };
            db.batch_execute(&format!(
                r#"CREATE TEMP TABLE "{table}" AS TABLE public."{table}"; {damage}"#
            ))
            .unwrap();
            let error = send(&mut db, "first", "GET", path, input.clone(), 500);
            assert_eq!(
                error["message"],
                if col == "missing" {
                    "Unable to load or save availability"
                } else {
                    "Invalid availability record"
                }
            );
            if table == "BaseAvailability" && col == "missing" {
                send(
                    &mut db,
                    "first",
                    "POST",
                    "a/base",
                    json!({"availabilities":[schedule("MONDAY")]}),
                    500,
                );
            }
            db.batch_execute(&format!(r#"DROP TABLE pg_temp."{table}""#))
                .unwrap();
            assert_eq!(
                send(&mut db, "first", "GET", path, input.clone(), 200),
                before
            );
        }
    }
}
