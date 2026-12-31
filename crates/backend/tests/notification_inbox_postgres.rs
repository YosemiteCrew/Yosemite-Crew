#[path = "inbox/due.rs"]
mod due;
#[path = "support/postgres.rs"]
mod fixture;
#[path = "support/projection.rs"]
mod projection;

use bytes::Bytes;
use http::Request;
use http_body_util::{BodyExt, Full};
use postgres::Client;
use serde_json::{Value, json};
use std::num::NonZeroU16;
use std::sync::{
    Arc, Barrier,
    atomic::{AtomicU32, Ordering},
};
use yc_auth::{Context, Primary, Profile, Provider, Session};
use yc_backend::availability_api::{
    StorageError, Timestamp,
    transport::session::{MobileRegistration, SessionRequests},
};

const ROWS: &str = include_str!("inbox/rows.sql");
const START: i64 = 1_709_208_000_123;

struct SignedIn(&'static str);

impl Primary for SignedIn {
    fn get(&self, _: &mut Context<'_>) -> yc_auth::Result<Option<Session>> {
        if self.0 == "out" {
            return Ok(None);
        }
        Ok(Some(Session {
            provider: Provider::SuperTokens,
            provider_user_id: "device".into(),
            app_user_id: if self.0 == "missing" {
                String::new()
            } else {
                self.0.into()
            },
            auth_profile: Some(if self.0 == "staff" {
                Profile::Web
            } else {
                Profile::Mobile
            }),
            login_method: "unknown".into(),
            email: None,
            email_verified: None,
            first_name: None,
            last_name: None,
            roles: vec![],
            permissions: vec![],
            claims: Default::default(),
            mfa: None,
        }))
    }
}

type Registration = Result<Option<MobileRegistration>, StorageError>;

fn registered(session: &Session) -> Registration {
    match session.app_user_id.as_str() {
        "detached" => return Ok(None),
        "offline" => return Err(StorageError("Registration unavailable")),
        _ => {}
    }
    Ok(Some(MobileRegistration {
        provider: Provider::SuperTokens,
        generation: 1,
    }))
}

fn exchange(
    client: Option<Client>,
    actor: &'static str,
    method: &str,
    path: &str,
    now: i64,
    current: impl Fn(&Session) -> Registration + Send + 'static,
    expected: u16,
) -> (usize, Bytes) {
    exchange_at(
        client,
        actor,
        method,
        Route::Inbox(path),
        now,
        current,
        expected,
    )
}

enum Route<'a> {
    Inbox(&'a str),
    Due(&'a str),
}

fn exchange_at(
    client: Option<Client>,
    actor: &'static str,
    method: &str,
    target: Route<'_>,
    now: i64,
    current: impl Fn(&Session) -> Registration + Send + 'static,
    expected: u16,
) -> (usize, Bytes) {
    let path = match target {
        Route::Inbox(suffix) => format!("/v1/notification/mobile{suffix}"),
        Route::Due(full) => full.to_owned(),
    };
    let route = SessionRequests::new(SignedIn(actor), None, NonZeroU16::MIN);
    let request = Request::builder()
        .method(method)
        .uri(&path)
        .body(Full::new(Bytes::new()))
        .unwrap();
    let (parts, raw) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let checkout = move || client.map(Box::new).ok_or(StorageError("No connection"));
            let clock = move || Timestamp::from_millis(now).unwrap();
            let reply = match target {
                Route::Inbox(_) => route.serve_inbox(request, clock(), current, checkout).await,
                Route::Due(_) => {
                    route
                        .serve_due_reminders(request, clock, current, checkout)
                        .await
                }
            }
            .ok()
            .unwrap();
            let (parts, body) = reply.into_parts();
            (parts, body.collect().await.unwrap().to_bytes())
        });
    assert_eq!(parts.status, expected, "{method} {path}: {raw:?}");
    assert_eq!(parts.headers["cache-control"], "no-store");
    let len = parts.headers["content-length"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    if method == "HEAD" {
        assert!(raw.is_empty())
    } else {
        assert_eq!(len, raw.len())
    }
    (len, raw)
}

fn send(db: &fixture::Cluster, who: &'static str, path: &str, now: i64, status: u16) -> Value {
    let method = if path.is_empty() { "GET" } else { "POST" };
    let (_, bytes) = exchange(
        Some(db.session(false)),
        who,
        method,
        path,
        now,
        registered,
        status,
    );
    serde_json::from_slice(&bytes).unwrap()
}

fn state(db: &mut Client, id: &str) -> (bool, Option<i64>, i64) {
    let row=db.query_one(r#"SELECT "isSeen",
        (EXTRACT(EPOCH FROM "archivedAt")*1000)::bigint, (EXTRACT(EPOCH FROM "updatedAt")*1000)::bigint
        FROM "Notification" WHERE id=$1"#,&[&id]).unwrap();
    (row.get(0), row.get(1), row.get(2))
}

#[test]
fn the_owner_sees_archived_and_disabled_messages_in_newest_order() {
    let (db, _) = projection::start(&[ROWS]);
    let (length, bytes) = exchange(
        Some(db.session(false)),
        "owner",
        "GET",
        "?userId=second",
        START,
        registered,
        200,
    );
    let (head, _) = exchange(
        Some(db.session(false)),
        "owner",
        "HEAD",
        "/",
        START,
        registered,
        200,
    );
    assert_eq!(head, length);
    let data: Value = serde_json::from_slice(&bytes).unwrap();
    let rows = data["notifications"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["d", "b", "a", "e", "c"]
    );
    assert_eq!(rows[1]["enabled"], false);
    assert_eq!(rows[1]["body"], "Δ → 🐾");
    assert_eq!(rows[4]["archivedAt"], "2024-01-02T07:04:13.104Z");
    assert_eq!(
        send(&db, "empty", "", START, 200),
        json!({"notifications":[]})
    );
}

#[test]
fn reads_and_updates_stay_with_the_current_parent() {
    let (db, mut client) = projection::start(&[ROWS]);
    let before = state(&mut client, "foreign");
    for id in ["foreign", "absent"] {
        for action in ["seen", "archive"] {
            let reply = send(&db, "owner", &format!("/{id}/{action}"), START, 404);
            assert_eq!(reply, json!({"message":"Notification not found."}));
        }
    }
    assert_eq!(state(&mut client, "foreign"), before);
    assert_eq!(
        send(&db, "other", "", START, 200)["notifications"][0]["id"],
        "foreign"
    );
    for actor in ["unlinked", "unknown"] {
        assert_eq!(
            send(&db, actor, "", START, 404),
            json!({"message":"User not found."})
        );
    }
}

#[test]
fn archive_replay_preserves_the_original_time_and_seen_changes_independently() {
    let (db, mut client) = projection::start(&[ROWS]);
    send(&db, "owner", "/a/archive", START, 200);
    send(&db, "owner", "/a/archive", START + 1000, 200);
    assert_eq!(state(&mut client, "a"), (false, Some(START), START));
    send(&db, "owner", "/a/seen", START + 2000, 200);
    assert_eq!(state(&mut client, "a"), (true, Some(START), START + 2000));
    send(&db, "owner", "/a/seen", START + 3000, 200);
    assert_eq!(state(&mut client, "a"), (true, Some(START), START + 3000));
}

#[test]
fn a_replaced_mobile_registration_cannot_confirm_a_change() {
    let (db, mut client) = projection::start(&[ROWS]);
    let before = state(&mut client, "a");
    let generation = AtomicU32::new(1);
    exchange(
        Some(db.session(false)),
        "owner",
        "POST",
        "/a/seen",
        START,
        move |_| {
            Ok(Some(MobileRegistration {
                provider: Provider::SuperTokens,
                generation: u64::from(generation.fetch_add(1, Ordering::SeqCst)),
            }))
        },
        401,
    );
    assert_eq!(state(&mut client, "a"), before);
}

#[test]
fn a_relinked_parent_cancels_the_in_flight_update() {
    let (db, mut client) = projection::start(&[
        ROWS,
        r#"
        ALTER TABLE "AuthUser" RENAME TO "Account";
        CREATE VIEW "AuthUser" AS SELECT id, "providerUserId", "authProvider", xmin,
        CASE WHEN (SELECT "isSeen" FROM "Notification" WHERE id='a') THEN 'second' ELSE "parentId" END AS "parentId"
        FROM "Account";
        GRANT SELECT ON "AuthUser" TO test_app;"#,
    ]);
    let before = state(&mut client, "a");
    send(&db, "owner", "/a/seen", START, 401);
    assert_eq!(state(&mut client, "a"), before);
}

#[test]
fn concurrent_archive_requests_keep_the_first_write() {
    let (db, mut client) = projection::start(&[ROWS]);
    let started = Arc::new(Barrier::new(2));
    let jobs = [START, START + 7000].map(|now| {
        let client = db.session(false);
        let gate = Arc::clone(&started);
        std::thread::spawn(move || {
            gate.wait();
            exchange(
                Some(client),
                "owner",
                "POST",
                "/b/archive",
                now,
                registered,
                200,
            )
        })
    });
    for job in jobs {
        let (_, reply) = job.join().unwrap();
        assert_eq!(&reply[..], br#"{"message":"Notification archived."}"#);
    }
    let (_, at, updated) = state(&mut client, "b");
    assert!([START, START + 7000].contains(&updated));
    assert_eq!(at, Some(updated));
    send(&db, "owner", "/b/archive", START + 8000, 200);
    assert_eq!(state(&mut client, "b"), (false, at, updated));
}

#[test]
fn unmatched_paths_and_non_mobile_sessions_never_open_the_inbox() {
    for (actor, method, path, status) in [
        ("out", "GET", "", 401),
        ("staff", "GET", "", 403),
        ("owner", "GET", "/a/seen", 404),
        ("owner", "POST", "", 404),
        ("owner", "POST", "/a", 404),
        ("owner", "POST", "//seen", 404),
        ("owner", "POST", "/a/delete", 404),
        ("owner", "POST", "/a/seen/extra", 404),
    ] {
        exchange(
            None,
            actor,
            method,
            path,
            START,
            |_| panic!("unexpected lookup"),
            status,
        );
    }
    exchange(None, "owner", "GET", "", START, |_| Ok(None), 401);
    exchange(
        None,
        "owner",
        "GET",
        "",
        START,
        |_| Err(StorageError("Offline")),
        500,
    );
    exchange(None, "owner", "GET", "", START, registered, 500);
}

#[test]
fn registration_outcomes_are_distinct_from_missing_routes_and_storage_failures() {
    for (actor, path, status, reason) in [
        ("owner", "/unmapped", 404, "Not found"),
        ("detached", "", 401, "Authentication required."),
        ("offline", "", 500, "Registration unavailable"),
        ("owner", "", 500, "No connection"),
    ] {
        let (_, body) = exchange(None, actor, "GET", path, START, registered, status);
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"message":reason})
        );
    }
}

#[test]
fn ambiguous_or_invalid_mobile_identifiers_are_never_resolved_by_guessing() {
    let (db, mut client) = projection::start(&[
        ROWS,
        r#"INSERT INTO "AuthUser"
        (id,"authProvider","providerUserId",email,"parentId")
        VALUES ('five','supertokens','owner','five@example.invalid','second')"#,
    ]);
    let before = state(&mut client, "a");
    for who in ["owner", "invalid.name"] {
        assert_eq!(
            send(&db, who, "/a/seen", START, 500),
            json!({"message":"Failed to mark notification as seen."})
        );
    }
    assert_eq!(state(&mut client, "a"), before);
}

#[test]
fn unreadable_link_during_confirmation_rolls_back_the_change() {
    let (db, mut client) = projection::start(&[
        ROWS,
        r#"
        ALTER TABLE "AuthUser" RENAME TO "Account";
        CREATE VIEW "AuthUser" AS SELECT
            CASE WHEN (SELECT "isSeen" FROM "Notification" WHERE id='a') THEN NULL ELSE id END AS id,
            "providerUserId", "authProvider", xmin, "parentId" FROM "Account";
        GRANT SELECT ON "AuthUser" TO test_app;
    "#,
    ]);
    let before = state(&mut client, "a");
    assert_eq!(
        send(&db, "owner", "/a/seen", START, 500),
        json!({"message":"Failed to mark notification as seen."})
    );
    assert_eq!(state(&mut client, "a"), before);
}

#[test]
fn invalid_parent_projection_is_a_read_failure_and_not_a_missing_account() {
    let (db, _) = projection::start(&[
        ROWS,
        r#"
        ALTER TABLE "AuthUser" ALTER COLUMN "parentId" TYPE integer USING length("parentId");
    "#,
    ]);
    assert_eq!(
        send(&db, "owner", "", START, 500),
        json!({"message":"Failed to list notifications."})
    );
}

#[test]
fn commit_failure_returns_the_action_error_and_leaves_the_message_unchanged() {
    let (db, mut client) = projection::start(&[
        ROWS,
        r#"
        CREATE FUNCTION decline() RETURNS trigger LANGUAGE plpgsql AS $$
            BEGIN RAISE EXCEPTION 'synthetic commit failure'; END $$;
        CREATE CONSTRAINT TRIGGER decline AFTER UPDATE ON "Notification"
        DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION decline();
    "#,
    ]);
    let before = state(&mut client, "a");
    for (path, reason) in [
        ("/a/seen", "Failed to mark notification as seen."),
        ("/a/archive", "Failed to archive notification."),
    ] {
        assert_eq!(
            send(&db, "owner", path, START, 500),
            json!({"message":reason})
        );
        assert_eq!(state(&mut client, "a"), before);
    }
}

#[test]
fn missing_inbox_storage_does_not_look_empty_or_already_archived() {
    let (db, _) = projection::start(&[ROWS, r#"ALTER TABLE "Notification" RENAME TO unavailable"#]);
    for (path, reason) in [
        ("", "Failed to list notifications."),
        ("/a/seen", "Failed to mark notification as seen."),
        ("/a/archive", "Failed to archive notification."),
    ] {
        assert_eq!(
            send(&db, "owner", path, START, 500),
            json!({"message":reason})
        );
    }
}
