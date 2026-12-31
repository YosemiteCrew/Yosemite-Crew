use super::{Client, Cluster, ORIGINAL, Value, json, thread};
use std::sync::Barrier;

#[path = "series/decision.rs"]
mod decision;

const ROOT: &str = "/fhir/v1/appointment/pms/a";
const MOVE: &str = "/fhir/v1/appointment/pms/a/one?scope=following";
const CANCEL: &str = "/fhir/v1/appointment/pms/a/one/cancel";
const PREVIEW: &str = "/fhir/v1/appointment/pms/a/one/series/reschedule-preview";

fn setup() -> (Cluster, Client) {
    setup_in(Cluster::start())
}

fn setup_in((cluster, mut db): (Cluster, Client)) -> (Cluster, Client) {
    for start in [
        "CREATE TYPE \"AppointmentStatus\"",
        "CREATE TABLE \"Appointment\"",
        "CREATE TYPE \"PaymentCollectionMethod\"",
        "CREATE TYPE \"InvoiceStatus\"",
        "CREATE TABLE \"Invoice\"",
    ] {
        let sql = &ORIGINAL[ORIGINAL.find(start).unwrap()..];
        db.batch_execute(&sql[..=sql.find(';').unwrap()]).unwrap();
    }
    db.batch_execute(r#"ALTER TABLE "Appointment" RENAME COLUMN companion TO patient"#)
        .unwrap();
    db.batch_execute(include_str!("../../../../packages/database/prisma/migrations/20260930090000_appointment_series/migration.sql")).unwrap();
    db.batch_execute(include_str!("../../../../packages/database/prisma/migrations/20260618240000_add_invoice_payments/migration.sql")).unwrap();
    db.batch_execute(include_str!("../../../../packages/database/prisma/migrations/20260618250000_add_invoice_visit_billing_fields/migration.sql")).unwrap();
    db.batch_execute(r#"
        INSERT INTO "UserOrganization"
        (id,"practitionerReference","organizationReference","roleCode","extraPermissions","updatedAt")
        VALUES ('u1','staff','Organization/a','OTHER',ARRAY['appointments:edit:any'],now()),
               ('u2','reader','a','OTHER',ARRAY['appointments:view:any'],now()),
               ('u3','vet3','a','OTHER',NULL,now()),
               ('u4','other','b','OTHER',ARRAY['appointments:edit:any'],now());

        INSERT INTO "Appointment"
        (id,patient,lead,room,"organisationId","appointmentDate","startTime","endTime","timeSlot",
         "durationMinutes",status,"recurrenceSeriesId","recurrenceSeriesIndex","recurrenceSeriesTotal",
         "recurrenceTimeZone","updatedAt")
        SELECT id,'{"id":"pet","parent":{"id":"parent"}}',jsonb_build_object('id',vet),
               '{"id":"room"}',org,t,t,t+interval '30 min','09:00',30,state::"AppointmentStatus",
               'group',pos,5,'Europe/Madrid',now()
        FROM (VALUES
          ('prior',1,'a','vet1','UPCOMING', timestamp '2026-03-15 08:00'),
          ('one',2,'a','vet1','UPCOMING',timestamp '2026-03-22 08:00'),
          ('two',3,'a','vet2','UPCOMING',timestamp '2026-03-29 07:00'),
          ('three',4,'a','vet2','REQUESTED',timestamp '2026-04-05 07:00'),
          ('done',5,'a','vet2','COMPLETED',timestamp '2026-04-12 07:00'),
          ('elsewhere',2,'b','vet1','UPCOMING',timestamp '2026-03-22 08:00')
        ) AS visits(id,pos,org,vet,state,t);

        INSERT INTO "Occupancy"
        (id,"userId","organisationId","startTime","endTime","referenceId","updatedAt")
        SELECT id,lead->>'id',"organisationId","startTime","endTime",id,now()
        FROM "Appointment" WHERE status='UPCOMING';

        INSERT INTO "Invoice" (id,"appointmentId","organisationId",items,subtotal,"totalAmount",currency,status,"depositCollectedAmount","updatedAt")
        VALUES ('i1','one','a','[]',1,1,'EUR','PAID',0,now()),
               ('i2','two','a','[]',1,1,'EUR','PENDING',1,now()),
               ('i3','three','a','[]',1,1,'EUR','PAID',0,now()),
               ('i4','three','a','[]',1,1,'EUR','REFUNDED',0,now());
        INSERT INTO "PaymentAttempt" (id,"invoiceId",provider,currency,status)
        VALUES ('attempt','i1','MANUAL','EUR','SUCCEEDED');
        INSERT INTO "Payment" (id,"invoiceId",provider,amount,currency,status)
        VALUES ('payment','i3','MANUAL',1,'EUR','SUCCEEDED');
    "#).unwrap();
    (cluster, db)
}

fn body() -> Value {
    json!({"resourceType":"Appointment","start":"2026-03-22T09:00:00.123Z","end":"2026-03-22T09:30:00.123Z",
        "participant":[{"actor":{"reference":"Organization/a"}}]})
}

fn with_vet(id: &str) -> Value {
    let mut input = body();
    input["participant"].as_array_mut().unwrap().push(json!({
        "type":[{"coding":[{"code":"PPRF"}]}],
        "actor":{"reference":format!("Practitioner/{id}"),"display":"Practitioner"}
    }));
    input
}

fn preview(cluster: &Cluster, input: Value) -> Value {
    cluster.request("staff", "POST", PREVIEW, input, 200)["data"].take()
}

fn snapshot(db: &mut Client) -> Value {
    db.query_one(
        r#"SELECT jsonb_build_array(
        (SELECT jsonb_agg(a ORDER BY a.id) FROM "Appointment" a),
        (SELECT jsonb_agg(o ORDER BY o.id) FROM "Occupancy" o))"#,
        &[],
    )
    .unwrap()
    .get(0)
}

fn payment(visit: &Value, name: &str) -> Value {
    let url =
        format!("https://yosemitecrew.com/fhir/StructureDefinition/appointment-{name}-status");
    visit["extension"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["url"] == url)
        .unwrap()["valueString"]
        .clone()
}

#[test]
fn preview_preserves_each_lead_and_local_hour_without_moving_any_visit() {
    let (cluster, mut db) = setup();
    db.batch_execute(
        r#"INSERT INTO "Occupancy"
        (id,"userId","organisationId","startTime","endTime","sourceType","updatedAt")
        VALUES ('first','vet1','a','2026-03-29 08:00','2026-03-29 08:45','SURGERY',now()),
               ('second','vet2','a','2026-04-05 08:00','2026-04-05 08:00:00.124','BLOCKED',now())"#,
    )
    .unwrap();
    let before = snapshot(&mut db);
    let list = preview(&cluster, body());
    assert_eq!(
        list,
        json!([
            {"appointmentId":"one","recurrenceSeriesIndex":2,"startTime":"2026-03-22T09:00:00.123Z","endTime":"2026-03-22T09:30:00.123Z","hasConflict":false},
            {"appointmentId":"two","recurrenceSeriesIndex":3,"startTime":"2026-03-29T08:00:00.123Z","endTime":"2026-03-29T08:30:00.123Z","hasConflict":false},
            {"appointmentId":"three","recurrenceSeriesIndex":4,"startTime":"2026-04-05T08:00:00.123Z","endTime":"2026-04-05T08:30:00.123Z","hasConflict":true}
        ])
    );
    assert_eq!(snapshot(&mut db), before);
}

#[test]
fn moving_following_visits_returns_fhir_and_reserves_only_confirmed_times() {
    let (cluster, mut db) = setup();
    let reply = cluster.request("staff", "PATCH", MOVE, with_vet("vet3"), 200);
    assert_eq!(reply["message"], "Appointment updated");
    let list = reply["data"].as_array().unwrap();
    assert_eq!(list.len(), 3);
    for (visit, (id, paid)) in
        list.iter()
            .zip([("one", "PAID"), ("two", "UNPAID"), ("three", "UNPAID")])
    {
        assert_eq!(visit["resourceType"], "Appointment");
        assert_eq!(visit["id"], id);
        assert!(
            visit["participant"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["actor"]["reference"] == "Practitioner/vet3")
        );
        assert_eq!(payment(visit, "payment"), paid);
        assert_eq!(payment(visit, "booking-payment"), "PAID");
    }
    assert_eq!(list[1]["start"], "2026-03-29T08:00:00.123Z");
    assert_eq!(list[2]["status"], "REQUESTED");
    let rows = db
        .query(
            r#"SELECT "referenceId","userId" FROM "Occupancy" ORDER BY "referenceId""#,
            &[],
        )
        .unwrap();
    let reserved: Vec<(&str, &str)> = rows.iter().map(|r| (r.get(0), r.get(1))).collect();
    assert_eq!(
        reserved,
        [
            ("elsewhere", "vet1"),
            ("one", "vet3"),
            ("prior", "vet1"),
            ("two", "vet3")
        ]
    );
    let row = db.query_one(r#"SELECT "timeSlot","durationMinutes","startTime"="appointmentDate" FROM "Appointment" WHERE id='two'"#,&[]).unwrap();
    assert_eq!(row.get::<_, &str>(0), "10:00");
    assert_eq!(row.get::<_, i32>(1), 30);
    assert!(row.get::<_, bool>(2));
}

#[test]
fn cancellation_keeps_finished_visits_other_practices_and_unrelated_occupancies() {
    let (cluster, mut db) = setup();
    db.batch_execute(r#"INSERT INTO "Occupancy"
        (id,"userId","organisationId","startTime","endTime","sourceType","referenceId","updatedAt")
        VALUES ('extra','vet1','a','2026-03-22 12:00','2026-03-22 13:00','SURGERY','one',now()),
               ('outside','vet1','b','2026-03-22 12:00','2026-03-22 13:00','APPOINTMENT','one',now())"#).unwrap();
    let result = cluster.request("staff", "PATCH", CANCEL, json!({"scope":"following"}), 200);
    assert_eq!(result["message"], "Appointment cancelled");
    assert_eq!(result["data"].as_array().unwrap().len(), 3);
    assert!(
        result["data"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["status"] == "CANCELLED")
    );
    let state = snapshot(&mut db);
    assert_eq!(state[0][0]["status"], "COMPLETED");
    let kept: Vec<_> = state[1]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| &v["id"])
        .collect();
    assert_eq!(kept, ["elsewhere", "extra", "outside", "prior"]);
    cluster.request("staff", "PATCH", CANCEL, json!({"scope":"following"}), 409);
    cluster.request("staff", "PATCH", MOVE, body(), 409);
    assert_eq!(state, snapshot(&mut db));
}

#[test]
fn cancel_without_a_body_releases_only_the_selected_reservation() {
    let (cluster, mut db) = setup();
    db.batch_execute(r#"INSERT INTO "Occupancy"
        (id,"userId","organisationId","startTime","endTime","sourceType","referenceId","updatedAt")
        VALUES ('external','vet1','b','2026-03-22 12:00','2026-03-22 13:00','APPOINTMENT','one',now()),
               ('surgery','vet1','a','2026-03-22 12:00','2026-03-22 13:00','SURGERY','one',now())"#).unwrap();
    let before = snapshot(&mut db);
    let response = cluster.request("staff", "PATCH", CANCEL, Value::Null, 200);
    assert_eq!(response["message"], "Appointment cancelled");
    let visit = &response["data"];
    assert_eq!(visit["resourceType"], "Appointment");
    assert_eq!(visit["id"], "one");
    assert_eq!(visit["status"], "CANCELLED");
    assert_eq!(payment(visit, "payment"), "PAID");
    assert_eq!(payment(visit, "booking-payment"), "PAID");
    let after = snapshot(&mut db);
    for (old, new) in before[0]
        .as_array()
        .unwrap()
        .iter()
        .zip(after[0].as_array().unwrap())
    {
        if old["id"] == "one" {
            assert_eq!(new["status"], "CANCELLED");
        } else {
            assert_eq!(old, new);
        }
    }
    let mut kept = before[1].clone();
    kept.as_array_mut().unwrap().retain(|v| v["id"] != "one");
    assert_eq!(after[1], kept);
}

#[test]
fn this_visit_can_be_cancelled_and_replayed_without_a_series() {
    let (cluster, mut db) = setup();
    db.batch_execute(
        r#"UPDATE "Appointment" SET "recurrenceSeriesId"=NULL,
      "recurrenceSeriesIndex"=NULL, "recurrenceSeriesTotal"=NULL, "recurrenceTimeZone"=NULL
      WHERE id='one'"#,
    )
    .unwrap();
    for input in [
        json!({"scope":"this","reason":"Schedule changed"}),
        json!({}),
    ] {
        let response = cluster.request("staff", "PATCH", CANCEL, input, 200);
        assert_eq!(response["message"], "Appointment cancelled");
        assert_eq!(response["data"]["id"], "one");
        assert_eq!(response["data"]["status"], "CANCELLED");
        assert_eq!(snapshot(&mut db)[1].as_array().unwrap().len(), 3);
    }
}

#[test]
fn single_cancellation_validates_scope_and_reason_after_checking_the_visit_owner() {
    let (cluster, mut db) = setup();
    let before = snapshot(&mut db);
    let invalid = json!({"scope":"all"});
    cluster.request(
        "other",
        "PATCH",
        "/fhir/v1/appointment/pms/b/one/cancel",
        invalid.clone(),
        403,
    );
    cluster.request("reader", "PATCH", CANCEL, invalid.clone(), 403);
    cluster.request(
        "staff",
        "PATCH",
        &format!("{ROOT}/missing/cancel"),
        invalid.clone(),
        404,
    );
    for input in [
        invalid,
        json!({"scope":null}),
        json!({"scope":0}),
        json!({"scope":["this"]}),
        json!({"reason":null}),
        json!({"reason":false,"scope":"this"}),
        json!([]),
    ] {
        let response = cluster.request("staff", "PATCH", CANCEL, input, 400);
        assert_eq!(response["message"], "The cancellation scope is invalid.");
    }
    assert_eq!(snapshot(&mut db), before);
}

#[test]
fn single_cancellation_retains_terminal_visits_and_reports_the_exact_transition() {
    let (cluster, mut db) = setup();
    for state in ["COMPLETED", "NO_SHOW"] {
        db.execute(
            r#"UPDATE "Appointment" SET status=$1::text::"AppointmentStatus" WHERE id='one'"#,
            &[&state],
        )
        .unwrap();
        let before = snapshot(&mut db);
        let response = cluster.request("staff", "PATCH", CANCEL, json!({"scope":"this"}), 409);
        assert_eq!(
            response["message"],
            format!(
                "Appointment cannot transition from {state} to CANCELLED in cancelAppointment."
            )
        );
        assert_eq!(snapshot(&mut db), before);
    }
}

#[test]
fn staff_can_cancel_requested_or_started_visits_without_rejecting_them() {
    let (cluster, mut db) = setup();
    for state in ["REQUESTED", "CHECKED_IN", "IN_PROGRESS"] {
        db.execute(
            r#"UPDATE "Appointment" SET status=$1::text::"AppointmentStatus" WHERE id='three'"#,
            &[&state],
        )
        .unwrap();
        let result = cluster.request(
            "staff",
            "PATCH",
            &format!("{ROOT}/three/cancel"),
            json!({"reason":"","extra":true}),
            200,
        );
        assert_eq!(result["message"], "Appointment cancelled");
        assert_eq!(result["data"]["id"], "three");
        assert_eq!(result["data"]["status"], "CANCELLED");
        assert_eq!(result["data"]["start"], "2026-04-05T07:00:00.000Z");
    }
}

#[test]
fn a_dropped_single_cancellation_restores_the_original_reservation() {
    let (cluster, mut db) = setup();
    db.batch_execute(
        r#"CREATE FUNCTION skip_cancel() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN RETURN NULL; END $$;
        CREATE TRIGGER skip_cancel BEFORE UPDATE ON "Appointment"
        FOR EACH ROW EXECUTE FUNCTION skip_cancel()"#,
    )
    .unwrap();
    let before = snapshot(&mut db);
    cluster.request("staff", "PATCH", CANCEL, json!({"scope":"this"}), 500);
    assert_eq!(snapshot(&mut db), before);
}

#[test]
fn preview_and_save_use_the_owner_of_the_visit_and_check_every_practitioner() {
    let (cluster, mut db) = setup();
    let before = snapshot(&mut db);
    cluster.request(
        "other",
        "PATCH",
        "/fhir/v1/appointment/pms/b/one?scope=following",
        body(),
        403,
    );
    cluster.request("reader", "PATCH", CANCEL, json!({"scope":"following"}), 403);
    cluster.request("staff", "PATCH", MOVE, with_vet("outside"), 403);
    let mut cross = body();
    cross["participant"][0]["actor"]["reference"] = json!("Organization/b");
    cluster.request("staff", "POST", PREVIEW, cross.clone(), 403);
    cluster.request("staff", "PATCH", MOVE, cross, 403);
    cluster.request(
        "staff",
        "PATCH",
        &format!("{ROOT}/missing?scope=following"),
        body(),
        404,
    );
    cluster.request(
        "staff",
        "PATCH",
        CANCEL,
        json!({"scope":"following","reason":false}),
        400,
    );
    cluster.request("staff", "GET", PREVIEW, Value::Null, 404);
    assert_eq!(snapshot(&mut db), before);
}

#[test]
fn malformed_or_inactive_series_never_partially_update() {
    let (cluster, mut db) = setup();
    let before = snapshot(&mut db);
    for end in [
        "bad",
        "2026-03-22T09:00:00.123Z",
        "2026-03-22T09:30:00.124Z",
    ] {
        let mut input = body();
        input["end"] = json!(end);
        cluster.request("staff", "PATCH", MOVE, input, 400);
    }
    for input in [json!({"participant":42}), json!({"resourceType":"Patient"})] {
        cluster.request("staff", "POST", PREVIEW, input, 400);
    }
    assert_eq!(snapshot(&mut db), before);
    db.batch_execute(r#"UPDATE "Appointment" SET "recurrenceTimeZone"='Not/AZone' WHERE id='one'"#)
        .unwrap();
    cluster.request("staff", "PATCH", MOVE, body(), 409);
    db.batch_execute(
        r#"UPDATE "Appointment" SET "recurrenceSeriesId"=NULL,
      "recurrenceSeriesIndex"=NULL, "recurrenceSeriesTotal"=NULL WHERE id='one'"#,
    )
    .unwrap();
    cluster.request("staff", "PATCH", MOVE, body(), 400);
    cluster.request("staff", "PATCH", CANCEL, json!({"scope":"following"}), 400);
}

#[test]
fn late_block_or_one_millisecond_collision_rolls_back_earlier_changes() {
    let (cluster, mut db) = setup();
    db.batch_execute(
        r#"INSERT INTO "CalendarBlock"
        (id,"organisationId","targetType","targetId","startAt","endAt",reason,"updatedAt")
        VALUES ('block','a','STAFF','vet2','2026-03-29 08:00','2026-03-29 08:30','closed',now())"#,
    )
    .unwrap();
    let before = snapshot(&mut db);
    assert_eq!(preview(&cluster, body())[1]["hasConflict"], true);
    let denied = cluster.request("staff", "PATCH", MOVE, body(), 409);
    assert_eq!(
        denied["message"],
        "The selected vet is blocked for this time."
    );
    assert_eq!(snapshot(&mut db), before);
    db.batch_execute(r#"UPDATE "CalendarBlock" SET "targetId"='room',"targetType"='ROOM'"#)
        .unwrap();
    assert_eq!(preview(&cluster, body())[1]["hasConflict"], false);
    let denied = cluster.request("staff", "PATCH", MOVE, body(), 409);
    assert_eq!(
        denied["message"],
        "The selected room is blocked for this time."
    );
    assert_eq!(snapshot(&mut db), before);
    db.batch_execute(r#"DELETE FROM "CalendarBlock";
        INSERT INTO "Occupancy" (id,"userId","organisationId","startTime","endTime","sourceType","updatedAt")
        VALUES ('adjacent','vet2','a','2026-03-29 07:55','2026-03-29 08:00:00.124','SURGERY',now())"#).unwrap();
    let before = snapshot(&mut db);
    let denied = cluster.request("staff", "PATCH", MOVE, body(), 409);
    assert_eq!(
        denied["message"],
        "Selected vet is not available for this slot."
    );
    assert_eq!(snapshot(&mut db), before);
    db.batch_execute(
        r#"UPDATE "Occupancy" SET "endTime"='2026-03-29 08:00:00.123' WHERE id='adjacent'"#,
    )
    .unwrap();
    cluster.request("staff", "PATCH", MOVE, body(), 200);
}

#[test]
fn a_new_block_does_not_evict_an_unchanged_visit_or_hide_another_leads_conflict() {
    let (cluster, mut db) = setup();
    db.batch_execute(
        r#"INSERT INTO "CalendarBlock"
        (id,"organisationId","targetType","targetId","startAt","endAt",reason,"updatedAt")
        VALUES ('room','a','ROOM','room','2026-03-22 08:00','2026-03-22 09:00','closed',now()),
               ('vet','a','STAFF','vet1','2026-03-22 08:00','2026-03-22 08:30','closed',now()),
               ('other','a','STAFF','vet3','2026-03-22 08:00','2026-03-22 08:30','closed',now())"#,
    )
    .unwrap();
    let mut input = body();
    input["start"] = json!("2026-03-22T08:00:00Z");
    input["end"] = json!("2026-03-22T08:30:00Z");
    assert_eq!(preview(&cluster, input.clone())[0]["hasConflict"], false);
    cluster.request("staff", "PATCH", MOVE, input.clone(), 200);
    input["participant"] = with_vet("vet3")["participant"].take();
    assert_eq!(preview(&cluster, input.clone())[0]["hasConflict"], true);
    cluster.request("staff", "PATCH", MOVE, input, 409);
}

#[test]
fn calendar_day_offsets_gaps_and_repeated_hours_keep_the_original_offset_choice() {
    let (cluster, mut db) = setup();
    let mut input = body();
    input["start"] = json!("2026-03-23T09:15:00Z");
    input["end"] = json!("2026-03-23T09:45:00Z");
    assert_eq!(
        preview(&cluster, input.clone())[1]["startTime"],
        "2026-03-30T08:15:00.000Z"
    );
    input["start"] = json!("2026-03-22T01:30:00.123Z");
    input["end"] = json!("2026-03-22T02:00:00.123Z");
    assert_eq!(
        preview(&cluster, input.clone())[1]["startTime"],
        "2026-03-29T01:30:00.123Z"
    );
    db.batch_execute(r#"UPDATE "Appointment" SET "startTime"='2026-10-25 08:00' WHERE id='two'"#)
        .unwrap();
    assert_eq!(
        preview(&cluster, input.clone())[1]["startTime"],
        "2026-10-25T01:30:00.123Z"
    );
    db.batch_execute(r#"UPDATE "Appointment" SET "startTime"='2026-10-24 22:30' WHERE id='two'"#)
        .unwrap();
    assert_eq!(
        preview(&cluster, input)[1]["startTime"],
        "2026-10-25T00:30:00.123Z"
    );
}

#[test]
fn competing_series_cannot_both_claim_the_same_slot() {
    assert_competing_moves(setup());
}

#[test]
fn a_slow_commit_still_reports_the_other_series_as_a_conflict() {
    let server = super::test_db::Cluster::with_commit_delay(std::time::Duration::from_millis(60));
    assert_competing_moves(setup_in(Cluster::using(server)));
}

fn assert_competing_moves((cluster, mut db): (Cluster, Client)) {
    db.batch_execute(
        r#"UPDATE "Appointment" SET "recurrenceSeriesId"='other',
        "startTime"='2026-03-22 12:00', "endTime"='2026-03-22 12:30' WHERE id='two'"#,
    )
    .unwrap();
    for path in [PREVIEW, &format!("{ROOT}/two/series/reschedule-preview")] {
        let check = cluster.request("staff", "POST", path, with_vet("vet3"), 200);
        assert_eq!(check["data"][0]["hasConflict"], false);
    }
    let barrier = Barrier::new(2);
    let run = |id: &str| {
        barrier.wait();
        let (status, body) = cluster.response(
            "staff",
            "PATCH",
            &format!("{ROOT}/{id}?scope=following"),
            with_vet("vet3"),
        );
        if status == 409 {
            assert_eq!(
                body["message"],
                "Selected vet is not available for this slot."
            );
        }
        status
    };
    let mut results = thread::scope(|s| {
        let first = s.spawn(|| run("one"));
        let second = run("two");
        [first.join().unwrap(), second]
    });
    results.sort_unstable();
    assert_eq!(results, [200, 409]);
    let count: i64 = db
        .query_one(
            r#"SELECT count(*) FROM "Occupancy" WHERE "userId"='vet3'"#,
            &[],
        )
        .unwrap()
        .get(0);
    assert_eq!(count, 1);
    let retained: i64 = db
        .query_one(
            r#"SELECT count(*) FROM "Occupancy"
               WHERE (id='one' AND "userId"='vet1') OR (id='two' AND "userId"='vet2')"#,
            &[],
        )
        .unwrap()
        .get(0);
    assert_eq!(retained, 1);
}

#[test]
fn failed_response_conversion_and_missing_writes_restore_the_original_series() {
    let (cluster, mut db) = setup();
    db.batch_execute(r#"UPDATE "Appointment" SET patient='{}' WHERE id='two'"#)
        .unwrap();
    let before = snapshot(&mut db);
    cluster.request("staff", "PATCH", MOVE, body(), 500);
    assert_eq!(snapshot(&mut db), before);
    db.batch_execute(
        r#"UPDATE "Appointment" SET patient='{"id":"pet","parent":{"id":"parent"}}' WHERE id='two';
        CREATE FUNCTION skip_update() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN RETURN NULL; END $$;
        CREATE TRIGGER skip BEFORE UPDATE ON "Appointment"
        FOR EACH ROW WHEN (OLD.id='two') EXECUTE FUNCTION skip_update()"#,
    )
    .unwrap();
    let before = snapshot(&mut db);
    cluster.request("staff", "PATCH", MOVE, body(), 500);
    cluster.request("staff", "PATCH", CANCEL, json!({"scope":"following"}), 500);
    assert_eq!(snapshot(&mut db), before);
}

#[test]
fn unsupported_calendar_bounds_never_release_a_reservation() {
    let (cluster, mut db) = setup();
    let attempt = |db: &mut Client, start: &str, end: &str| {
        let before = snapshot(db);
        let mut input = body();
        input["start"] = json!(start);
        input["end"] = json!(end);
        cluster.request("staff", "PATCH", MOVE, input, 400);
        assert_eq!(snapshot(db), before);
    };
    for (start, end) in [
        ("bad", "2026-03-22"),
        ("+270000-01-01", "+270000-01-02"),
        ("2026-03-22", "7000-01-01"),
        ("+010000-01-01", "+010000-01-02"),
        ("9999-12-29", "9999-12-30"),
        ("9999-12-31T23:00:00Z", "9999-12-31T23:15:00Z"),
    ] {
        attempt(&mut db, start, end);
    }
    db.batch_execute(r#"UPDATE "Appointment" SET "startTime"='9999-12-30 12:00' WHERE id='two'"#)
        .unwrap();
    attempt(&mut db, "2026-03-23", "2026-03-24");
    for id in ["two", "one"] {
        db.execute(
            r#"UPDATE "Appointment" SET "startTime"='10000-01-01' WHERE id=$1"#,
            &[&id],
        )
        .unwrap();
        attempt(&mut db, "2026-03-22", "2026-03-23");
    }
}

#[test]
fn preview_and_save_reject_an_out_of_range_end_before_changing_a_series() {
    let (cluster, mut db) = setup();
    db.batch_execute(r#"UPDATE "Appointment" SET "endTime"='10000-01-01' WHERE id='two'"#)
        .unwrap();
    let before = snapshot(&mut db);
    for (method, path) in [("POST", PREVIEW), ("PATCH", MOVE)] {
        assert_eq!(
            cluster.request("staff", method, path, body(), 400),
            json!({"message":"Valid startTime and endTime are required."})
        );
        assert_eq!(snapshot(&mut db), before);
    }
}

#[test]
fn template_defaults_and_payment_history_are_scoped_to_the_returned_visit() {
    let (cluster, mut db) = setup();
    db.batch_execute(r#"UPDATE "Appointment" SET "appointmentType"='{"templateDefaults":[null,{"templateKind":"FORM","source":"LIBRARY_DEFAULT"}]}' WHERE id='one';
        UPDATE "Invoice" SET "organisationId"='b' WHERE id='i1'"#).unwrap();
    let data = cluster.request("staff", "PATCH", MOVE, body(), 200)["data"].take();
    assert_eq!(payment(&data[0], "payment"), "UNPAID");
    assert_eq!(payment(&data[0], "booking-payment"), "UNPAID");
    let template = json!({"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-template-defaults",
       "extension":[{"url":"templateKind","valueString":"FORM"},{"url":"source","valueString":"LIBRARY_DEFAULT"}]});
    assert!(data[0]["extension"].as_array().unwrap().contains(&template));
    assert!(!data[1]["extension"].as_array().unwrap().contains(&template));
}

#[test]
fn unreadable_or_missing_returned_rows_abort_cancellation() {
    let (cluster, mut db) = setup();
    for sql in [
        r#"UPDATE "Appointment" SET patient='42' WHERE id='two'"#,
        r#"UPDATE "Appointment" SET patient='{"id":"pet","parent":{"id":"parent"}}' WHERE id='two';
           CREATE FUNCTION lose_visit() RETURNS trigger LANGUAGE plpgsql AS $$
           BEGIN DELETE FROM "Appointment" WHERE id=NEW.id; RETURN NEW; END $$;
           CREATE TRIGGER lost AFTER UPDATE ON "Appointment"
           FOR EACH ROW WHEN (NEW.id='two') EXECUTE FUNCTION lose_visit()"#,
        r#"DROP TRIGGER lost ON "Appointment";
           CREATE FUNCTION bad_date() RETURNS trigger LANGUAGE plpgsql AS $$
           BEGIN NEW."endTime"='infinity'; RETURN NEW; END $$;
           CREATE TRIGGER invalid_date BEFORE UPDATE ON "Appointment" FOR EACH ROW EXECUTE FUNCTION bad_date()"#,
        r#"DROP TRIGGER invalid_date ON "Appointment"; ALTER TABLE "Payment" RENAME TO unavailable"#,
    ] {
        db.batch_execute(sql).unwrap();
        let before = snapshot(&mut db);
        cluster.request("staff", "PATCH", CANCEL, json!({"scope":"following"}), 500);
        assert_eq!(snapshot(&mut db), before);
    }
}

#[test]
fn failed_reservation_reads_and_writes_leave_all_visits_intact() {
    let (cluster, mut db) = setup();
    let before = snapshot(&mut db);
    db.batch_execute(r#"ALTER TABLE "CalendarBlock" RENAME TO unavailable"#)
        .unwrap();
    cluster.request("staff", "POST", PREVIEW, body(), 500);
    cluster.request("staff", "PATCH", MOVE, body(), 500);
    db.batch_execute(r#"ALTER TABLE unavailable RENAME TO "CalendarBlock";
        ALTER TABLE "Occupancy" ADD CONSTRAINT closed CHECK ("startTime" < '2026-03-22 09:00') NOT VALID"#).unwrap();
    cluster.request("staff", "PATCH", MOVE, body(), 500);
    db.batch_execute(r#"CREATE FUNCTION reject_release() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN RAISE EXCEPTION 'test'; END $$;
        CREATE TRIGGER reject BEFORE DELETE ON "Occupancy" FOR EACH ROW EXECUTE FUNCTION reject_release()"#).unwrap();
    cluster.request("staff", "PATCH", MOVE, body(), 500);
    cluster.request("staff", "PATCH", CANCEL, json!({"scope":"following"}), 500);
    assert_eq!(snapshot(&mut db), before);
    db.batch_execute(r#"ALTER TABLE "Occupancy" RENAME TO unavailable"#)
        .unwrap();
    cluster.request("staff", "POST", PREVIEW, body(), 500);
}

#[test]
fn incompatible_series_columns_and_missing_membership_fail_closed() {
    let (cluster, mut db) = setup();
    for sql in [
        r#"UPDATE "Appointment" SET "startTime"='infinity' WHERE id='one'"#,
        r#"UPDATE "Appointment" SET "startTime"='2026-03-22' WHERE id='one';
           UPDATE "Appointment" SET "endTime"='infinity' WHERE id='two'"#,
        r#"UPDATE "Appointment" SET "endTime"='2026-03-29 07:30' WHERE id='two';
           ALTER TABLE "Appointment" RENAME COLUMN room TO missing"#,
        r#"ALTER TABLE "Appointment" RENAME COLUMN missing TO room;
           ALTER TABLE "Appointment" ALTER COLUMN "recurrenceTimeZone" TYPE bytea USING "recurrenceTimeZone"::bytea"#,
        r#"ALTER TABLE "Appointment" ALTER COLUMN "recurrenceTimeZone" TYPE text USING convert_from("recurrenceTimeZone",'UTF8');
           ALTER TABLE "Appointment" ALTER COLUMN "recurrenceSeriesIndex" TYPE bigint"#,
        r#"ALTER TABLE "Appointment" ALTER COLUMN "recurrenceSeriesIndex" TYPE integer;
           ALTER TABLE "Appointment" ALTER COLUMN "recurrenceSeriesId" TYPE bytea USING "recurrenceSeriesId"::bytea"#,
        r#"ALTER TABLE "Appointment" ALTER COLUMN "recurrenceSeriesId" TYPE text USING convert_from("recurrenceSeriesId",'UTF8');
           ALTER TABLE "UserOrganization" RENAME TO unavailable"#,
        r#"ALTER TABLE unavailable RENAME TO "UserOrganization";
           ALTER TABLE "Appointment" ALTER COLUMN "organisationId" DROP NOT NULL;
           UPDATE "Appointment" SET "organisationId"=NULL WHERE id='one'"#,
        r#"ALTER TABLE "Appointment" RENAME TO unavailable_visits"#,
    ] {
        db.batch_execute(sql).unwrap();
        cluster.request("staff", "POST", PREVIEW, body(), 500);
    }
}
