use super::{ROWS, Route, exchange_at, fixture::Cluster, projection, registered};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use yc_backend::due_reminders::ENDPOINT;
use yc_mobile::due_reminders::{self as mobile, Transport};

const MIDNIGHT: i64 = 1_709_164_800_123;
const DUE: &str = include_str!("due.sql");
const FIRST: &str = "00000000-0000-4000-8000-000000000001";
const NEXT: &str = "00000000-0000-4000-8000-000000000002";

fn page(db: &Cluster, actor: &'static str, suffix: &str, status: u16) -> Value {
    let path = format!("{ENDPOINT}{suffix}");
    let (_, bytes) = exchange_at(
        Some(db.session(false)),
        actor,
        "GET",
        Route::Due(&path),
        MIDNIGHT,
        registered,
        status,
    );
    serde_json::from_slice(&bytes).unwrap()
}

#[test]
fn cursor_years_follow_the_store_boundary_only_when_a_read_is_needed() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let (db, _) = projection::start(&[ROWS, DUE]);
    for (ms, status) in [
        (-62_167_219_200_001_i64, 500),
        (-62_167_219_200_000, 200),
        (253_402_300_799_999, 200),
        (253_402_300_800_000, 500),
    ] {
        let cursor = URL_SAFE_NO_PAD.encode(format!("{ms}|{FIRST}"));
        let suffix = format!("?cursor={cursor}");
        let found = page(&db, "owner", &suffix, status);
        if status == 500 {
            assert_eq!(found, json!({"message":"Failed to list care reminders."}));
        } else {
            let count = if ms < 0 { 2 } else { 0 };
            assert_eq!(found["reminders"].as_array().unwrap().len(), count);
        }
        assert_eq!(page(&db, "empty", &suffix, 200)["reminders"], json!([]));
    }
}

#[test]
fn active_records_use_due_time_and_id_across_both_practices() {
    let (db, mut app) = projection::start(&[ROWS, DUE]);
    app.batch_execute("SET TIME ZONE 'America/New_York'")
        .unwrap();
    let (len, first) = exchange_at(
        Some(app),
        "owner",
        "GET",
        Route::Due("/V1/CARE-REMINDERS/MOBILE/DUE/?limit=1"),
        MIDNIGHT,
        registered,
        200,
    );
    let cursor = serde_json::from_slice::<Value>(&first).unwrap()["nextCursor"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        std::str::from_utf8(&first).unwrap(),
        format!(
            r#"{{"reminders":[{{"id":"{FIRST}","patientId":"p","patientName":"Milo","organisationId":"west","reminderType":"ANNUAL_CHECKUP","message":"Milo is due for an annual health check. Please book an appointment at your earliest convenience.","dueDate":"2024-02-29T00:00:00.123Z","overdue":false,"status":"PENDING"}}],"nextCursor":"{cursor}","hasMore":true,"limit":1}}"#
        )
    );
    let (head, _) = exchange_at(
        Some(db.session(false)),
        "owner",
        "HEAD",
        Route::Due("/v1/care-reminders/mobile/due?limit=1"),
        MIDNIGHT,
        registered,
        200,
    );
    assert_eq!(head, len);
    let path = format!("{ENDPOINT}?limit=1&cursor={cursor}");
    let (_, next) = exchange_at(
        Some(db.session(false)),
        "owner",
        "GET",
        Route::Due(&path),
        MIDNIGHT + 1,
        registered,
        200,
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&next).unwrap(),
        json!({
            "reminders":[{"id":NEXT,"patientId":"c","patientName":"Léo","organisationId":"east","reminderType":"CUSTOM",
              "message":"","dueDate":"2024-02-29T00:00:00.123Z","overdue":true,"status":"SENT","sentAt":"1969-12-31T23:59:59.999Z"}],
            "nextCursor":null,"hasMore":false,"limit":1
        })
    );
}

#[test]
fn an_owner_sees_only_permitted_companions_even_with_foreign_query_fields() {
    let (db, _) = projection::start(&[ROWS, DUE]);
    let found = page(
        &db,
        "owner",
        "?patientId=f&parentId=second&limit=1&limit=2",
        200,
    );
    let ids = found["reminders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(ids, [FIRST, NEXT]);
    assert_eq!(found["limit"], 20);
    assert_eq!(
        page(&db, "other", "", 200)["reminders"][0]["id"],
        "restricted-f"
    );
    assert_eq!(
        page(&db, "empty", "", 200),
        json!({"reminders":[],"nextCursor":null,"hasMore":false,"limit":20})
    );
}

#[test]
fn request_identity_is_checked_before_the_cursor_or_any_reads() {
    for (actor, method, target, status) in [
        ("out", "GET", ENDPOINT, 401),
        ("staff", "GET", ENDPOINT, 403),
        ("owner", "POST", ENDPOINT, 404),
        ("owner", "GET", "/v1/care-reminders/mobile/due/extra", 404),
    ] {
        exchange_at(
            None,
            actor,
            method,
            Route::Due(target),
            MIDNIGHT,
            |_| panic!("unexpected lookup"),
            status,
        );
    }
    let (db, _) = projection::start(&[ROWS, DUE]);
    let malformed = "?cursor=not-a-position";
    assert_eq!(
        page(&db, "unlinked", malformed, 404)["message"],
        "User not found."
    );
    assert_eq!(
        page(&db, "owner", malformed, 400)["message"],
        "Unknown or malformed cursor. Use nextCursor from the previous response."
    );
    assert_eq!(
        page(&db, "bad.id", "", 500)["message"],
        "Failed to list care reminders."
    );
}

fn change_during_read(view: &str, status: u16) -> (Cluster, Value) {
    let (db, client) = projection::start(&[ROWS, DUE, view]);
    let calls = AtomicUsize::new(0);
    let control = std::sync::Mutex::new(client);
    let (_, raw) = exchange_at(
        Some(db.session(false)),
        "owner",
        "GET",
        Route::Due(ENDPOINT),
        MIDNIGHT,
        move |session| {
            if calls.fetch_add(1, Ordering::SeqCst) == 1 {
                let count = control
                    .lock()
                    .unwrap()
                    .execute(
                        r#"UPDATE "Notification" SET "isSeen"=TRUE WHERE id='a'"#,
                        &[],
                    )
                    .unwrap();
                assert_eq!(count, 1);
            }
            registered(session)
        },
        status,
    );
    (db, serde_json::from_slice(&raw).unwrap())
}

#[test]
fn a_failed_owner_recheck_discards_the_whole_page() {
    let (_, body) = change_during_read(
        r#"
        ALTER TABLE "AuthUser" RENAME TO "OriginalUser";
        CREATE VIEW "AuthUser" AS
            SELECT *, xmin FROM "OriginalUser"
            UNION ALL
            SELECT *, xmin FROM "OriginalUser"
            WHERE (SELECT "isSeen" FROM "Notification" WHERE id='a');
        GRANT SELECT ON "AuthUser" TO test_app;
    "#,
        500,
    );
    assert_eq!(body, json!({"message":"Failed to list care reminders."}));
}

#[test]
fn an_unreadable_link_during_the_final_check_discards_the_whole_page() {
    let (_, body) = change_during_read(
        r#"
        ALTER TABLE "ParentPatient" RENAME TO "InitialLink";
        CREATE VIEW "ParentPatient" AS SELECT id, "parentId", role, permissions, status, xmin,
            CASE WHEN id='two' AND (SELECT "isSeen" FROM "Notification" WHERE id='a')
            THEN NULL ELSE "patientId" END AS "patientId" FROM "InitialLink";
        GRANT SELECT ON "ParentPatient" TO test_app;
    "#,
        500,
    );
    assert_eq!(body, json!({"message":"Failed to list care reminders."}));
}

#[test]
fn revoked_link_discards_the_whole_page_before_it_leaves_the_request() {
    let (db, body) = change_during_read(
        r#"
        ALTER TABLE "ParentPatient" RENAME TO "InitialLink";
        CREATE VIEW "ParentPatient" AS SELECT id, "parentId", "patientId", role, permissions, xmin,
           CASE WHEN id='two' AND (SELECT "isSeen" FROM "Notification" WHERE id='a')
           THEN 'REVOKED'::"ParentPatientStatus" ELSE status END AS status FROM "InitialLink";
        GRANT SELECT ON "ParentPatient" TO test_app;
    "#,
        401,
    );
    assert_eq!(body, json!({"message":"Authentication required."}));
    assert_eq!(
        page(&db, "owner", "", 200)["reminders"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn sign_out_during_a_read_cannot_release_an_earlier_page() {
    let (db, _) = projection::start(&[ROWS, DUE]);
    let calls = AtomicUsize::new(0);
    let (_, raw) = exchange_at(
        Some(db.session(false)),
        "owner",
        "GET",
        Route::Due(ENDPOINT),
        MIDNIGHT,
        move |session| {
            if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                registered(session)
            } else {
                Ok(None)
            }
        },
        401,
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&raw).unwrap(),
        json!({"message":"Authentication required."})
    );
}

#[test]
fn failed_reads_are_never_reported_as_a_successful_empty_page() {
    for table in ["ParentPatient", "Patient", "CareReminder", "AuthUser"] {
        let missing = format!(r#"ALTER TABLE "{table}" RENAME TO "Unavailable""#);
        let (db, _) = projection::start(&[ROWS, DUE, &missing]);
        assert_eq!(
            page(&db, "owner", "", 500),
            json!({"message":"Failed to list care reminders."})
        );
    }
}

struct Device<'a> {
    db: &'a Cluster,
    account: mobile::Session,
    calls: usize,
}

impl Transport for Device<'_> {
    type Error = ();
    fn session(&self) -> Option<&mobile::Session> {
        Some(&self.account)
    }
    fn signed_in(&mut self) -> Result<bool, ()> {
        Ok(true)
    }
    fn get(&mut self, path: &str, limit: usize, cursor: Option<&str>) -> Result<Vec<u8>, ()> {
        assert_eq!(path, ENDPOINT);
        assert_eq!(limit, 100);
        assert_eq!(cursor.is_none(), self.calls == 0);
        self.calls += 1;
        let mut uri = format!("{path}?limit={limit}");
        if let Some(position) = cursor {
            uri.push_str("&cursor=");
            uri.push_str(position);
        }
        let (_, body) = exchange_at(
            Some(self.db.session(false)),
            "owner",
            "GET",
            Route::Due(&uri),
            MIDNIGHT,
            registered,
            200,
        );
        Ok(body.to_vec())
    }
}

#[test]
fn mobile_reads_every_page_without_dropping_the_lookahead_row() {
    let (db, _) = projection::start(&[
        ROWS,
        DUE,
        r#"
        INSERT INTO "CareReminder" (id,"patientId","organisationId","reminderType","dueDate",status)
        SELECT '00000000-0000-4000-8000-' || lpad(n::text,12,'0'),'p','west','CUSTOM','2024-03-01','PENDING'
        FROM generate_series(3,105) n;
    "#,
    ]);
    let mut device = Device {
        db: &db,
        account: mobile::Session::default(),
        calls: 0,
    };
    let all = mobile::list(&mut device).unwrap();
    assert_eq!(device.calls, 2);
    assert_eq!(all.len(), 105);
    assert_eq!(all[1].patient_name, "Léo");
    for (i, item) in all.iter().enumerate() {
        assert_eq!(item.id, format!("00000000-0000-4000-8000-{:012}", i + 1));
    }
}
