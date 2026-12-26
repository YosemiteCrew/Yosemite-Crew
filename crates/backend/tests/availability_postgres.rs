use postgres::{Client, Config, NoTls};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use tempfile::TempDir;
use yc_backend::availability_api::{
    Request, Response, StorageError, WebAuth, persistence::dispatch,
};

#[path = "availability_postgres/identity.rs"]
mod identity;
#[path = "availability_postgres/series.rs"]
mod series;

const ORIGINAL: &str = include_str!(
    "../../../packages/database/prisma/migrations/20260403050659_yc_term_migration/migration.sql"
);
const BLOCKS: &str = include_str!(
    "../../../packages/database/prisma/migrations/20260930150000_calendar_blocks/migration.sql"
);

struct Cluster {
    folder: TempDir,
    bin: PathBuf,
    child: Child,
}

impl Cluster {
    fn start() -> (Self, Client) {
        let config = Command::new("pg_config").arg("--bindir").output().unwrap();
        assert!(config.status.success());
        let bin = PathBuf::from(String::from_utf8(config.stdout).unwrap().trim());
        assert!(bin.is_absolute());
        let folder = tempfile::tempdir().unwrap();
        let data = folder.path().join("data");
        let init = Command::new(bin.join("initdb"))
            .env_clear()
            .args([
                "--auth-local=peer",
                "--auth-host=reject",
                "--encoding=UTF8",
                "--no-locale",
                "-D",
            ])
            .arg(&data)
            .output()
            .unwrap();
        assert!(
            init.status.success(),
            "{}",
            String::from_utf8_lossy(&init.stderr)
        );
        let child = Command::new(bin.join("postgres"))
            .env_clear()
            .arg("-D")
            .arg(&data)
            .arg("-k")
            .arg(&data)
            .args(["-c", "listen_addresses=", "-c", "log_min_messages=panic"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let cluster = Self { folder, bin, child };
        let mut client = cluster.connect();
        for start in [
            "CREATE TYPE \"DayOfWeek\"",
            "CREATE TYPE \"OccupancySourceType\"",
            "CREATE TABLE \"BaseAvailability\"",
            "CREATE TABLE \"WeeklyAvailabilityOverride\"",
            "CREATE TABLE \"Occupancy\"",
            "CREATE TABLE \"UserOrganization\"",
            "CREATE UNIQUE INDEX \"unique_user_org_role\"",
            "CREATE UNIQUE INDEX \"BaseAvailability_userId_",
            "CREATE UNIQUE INDEX \"WeeklyAvailabilityOverride_userId_",
        ] {
            let sql = &ORIGINAL[ORIGINAL.find(start).unwrap()..];
            client
                .batch_execute(&sql[..=sql.find(';').unwrap()])
                .unwrap();
        }
        client.batch_execute(BLOCKS).unwrap();
        (cluster, client)
    }

    fn connect(&self) -> Client {
        let data = self.folder.path().join("data");
        let mut config = Config::new();
        assert!(data.is_absolute());
        config
            .host(data.to_str().unwrap())
            .dbname("postgres")
            .connect_timeout(Duration::from_secs(2));
        let start = Instant::now();
        loop {
            match config.connect(NoTls) {
                Ok(mut client) => {
                    client
                        .batch_execute(
                            "SET TIME ZONE 'Asia/Kathmandu'; SET statement_timeout='15s'",
                        )
                        .unwrap();
                    return client;
                }
                Err(e) if start.elapsed() >= Duration::from_secs(15) => panic!("{e}"),
                Err(_) => thread::sleep(Duration::from_millis(30)),
            }
        }
    }
}

impl Drop for Cluster {
    fn drop(&mut self) {
        let stopped = Command::new(self.bin.join("pg_ctl"))
            .env_clear()
            .arg("-D")
            .arg(self.folder.path().join("data"))
            .args(["-m", "fast", "-t", "10", "stop"])
            .output()
            .is_ok_and(|s| s.status.success());
        if !stopped {
            let _ = self.child.kill();
        }
        self.child.wait().unwrap();
    }
}

struct Staff(&'static str);

impl WebAuth for Staff {
    fn verified_user(&self) -> Result<String, Response> {
        Ok(self.0.into())
    }
    fn permissions(&self, user: &str, _: &str) -> Result<Option<Vec<String>>, StorageError> {
        assert_eq!(user, self.0);
        Ok((user != "inactive").then(|| {
            vec![
                "appointments:view:any".into(),
                "appointments:edit:any".into(),
            ]
        }))
    }
    fn active_target(&self, user: &str, _: &str) -> Result<bool, StorageError> {
        Ok(user == "second")
    }
}

const NOW: &str = "2026-01-05T10:00:00.123Z";
const MONDAY: &str = "2026-01-05";

fn send(
    db: &mut Client,
    actor: &'static str,
    method: &str,
    path: &str,
    input: Value,
    expected: u16,
) -> Value {
    let response = dispatch(
        db,
        Request {
            method,
            path: &format!("/fhir/v1/availability/{path}"),
            query: &input,
            body: &input,
            now: serde_json::from_value(json!(NOW)).unwrap(),
        },
        &Staff(actor),
    );
    assert_eq!(response.status, expected, "{path} {}", response.body);
    response.body
}

fn schedule(day: &str) -> Value {
    json!({"dayOfWeek":day,"slots":[{"startTime":"09:00","endTime":"12:00","isAvailable":true}]})
}

fn save(db: &mut Client, path: &str) {
    send(
        db,
        "first",
        "POST",
        path,
        json!({"availabilities":[schedule("FRIDAY"),schedule("MONDAY")]}),
        201,
    );
}

fn week(db: &mut Client) -> Value {
    send(
        db,
        "first",
        "GET",
        "a/weekly",
        json!({"weekStartDate":MONDAY}),
        200,
    )["data"]
        .take()
}

fn override_day(day: &str) -> Value {
    json!({"weekStartDate":MONDAY,"overrides":schedule(day)})
}

#[test]
fn replacing_a_schedule_is_atomic_and_keeps_other_practitioners_and_practices() {
    let (_cluster, mut db) = Cluster::start();
    for path in ["a/base", "a/second/base", "b/base"] {
        save(&mut db, path);
    }
    let get = |db: &mut Client| send(db, "first", "GET", "a/base", Value::Null, 200);
    let initial = get(&mut db);
    assert_eq!(initial["data"][0]["dayOfWeek"], "MONDAY");
    assert_eq!(initial["data"][1]["dayOfWeek"], "FRIDAY");
    assert!(initial["data"][0]["_id"].is_string());
    let all = send(&mut db, "first", "GET", "a/base/all", Value::Null, 200);
    assert_eq!(all["data"].as_array().unwrap().len(), 4);
    assert_eq!(all["data"][2]["userId"], "second");

    let dup = json!({"availabilities":[schedule("MONDAY"),schedule("MONDAY")]});
    let failure = send(&mut db, "first", "POST", "a/base", dup, 500);
    assert_eq!(
        failure,
        json!({"message":"Unable to load or save availability"})
    );
    assert_eq!(get(&mut db), initial);
    send(&mut db, "inactive", "DELETE", "a/base", Value::Null, 403);
    assert_eq!(get(&mut db), initial);
    send(&mut db, "first", "DELETE", "a/base", Value::Null, 200);
    assert_eq!(get(&mut db), json!({"data":[]}));
    for (actor, path) in [("second", "a/base"), ("first", "b/base")] {
        assert_eq!(
            send(&mut db, actor, "GET", path, Value::Null, 200)["data"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }
}

#[test]
fn concurrent_week_edits_keep_both_days_and_the_original_record() {
    let (cluster, mut db) = Cluster::start();
    send(
        &mut db,
        "first",
        "POST",
        "a/weekly",
        override_day("MONDAY"),
        201,
    );
    let initial = week(&mut db);
    assert_eq!(initial["weekStartDate"], "2026-01-05T00:00:00.000Z");
    let mut second = cluster.connect();
    let pid: i32 = second
        .query_one("SELECT pg_backend_pid()", &[])
        .unwrap()
        .get(0);
    // Keep the first edit uncommitted until the other connection has read the old week.
    let mut edit = db.transaction().unwrap();
    edit.execute(
        r#"UPDATE "WeeklyAvailabilityOverride" SET overrides = overrides || $1::jsonb"#,
        &[&json!([schedule("TUESDAY")])],
    )
    .unwrap();
    let other = thread::spawn(move || {
        send(
            &mut second,
            "first",
            "POST",
            "a/weekly",
            override_day("FRIDAY"),
            201,
        )
    });
    let started = Instant::now();
    while !edit
        .query_one(
            "SELECT pg_backend_pid() = ANY(pg_blocking_pids($1))",
            &[&pid],
        )
        .unwrap()
        .get::<_, bool>(0)
    {
        assert!(started.elapsed() < Duration::from_secs(10) && !other.is_finished());
        thread::sleep(Duration::from_millis(10));
    }
    edit.commit().unwrap();
    other.join().unwrap();
    let updated = week(&mut db);
    for key in ["_id", "createdAt", "weekStartDate"] {
        assert_eq!(updated[key], initial[key]);
    }
    assert_eq!(
        updated["overrides"],
        json!([schedule("MONDAY"), schedule("TUESDAY"), schedule("FRIDAY")])
    );
    let query = json!({"weekStartDate":MONDAY});
    send(&mut db, "first", "DELETE", "a/weekly", query.clone(), 200);
    send(&mut db, "first", "GET", "a/weekly", query, 404);
}

#[test]
fn occupancy_preserves_precise_instants_and_only_applies_matching_staff_blocks() {
    let (_cluster, mut db) = Cluster::start();
    save(&mut db, "a/base");
    let visit = json!({"startTime":"2026-01-05T10:30:00.001+01:00","endTime":NOW,"sourceType":"APPOINTMENT","referenceId":"visit"});
    send(&mut db, "first", "POST", "a/occupancy", visit.clone(), 201);
    let list = |db: &mut Client, start: &str| {
        send(
            db,
            "first",
            "GET",
            "a/occupancy",
            json!({"startDate":start,"endDate":"2026-01-06"}),
            200,
        )
    };
    assert_eq!(list(&mut db, NOW), json!({"data":[]}));
    let rows = list(&mut db, MONDAY);
    let row = &rows["data"][0];
    assert_eq!(row["startTime"], "2026-01-05T09:30:00.001Z");
    assert_eq!(row["endTime"], NOW);
    assert_eq!(row["referenceId"], "visit");
    assert_eq!(row["sourceType"], "APPOINTMENT");
    assert!(row["id"].is_string() && row["createdAt"].is_string() && row["updatedAt"].is_string());
    assert_eq!(
        send(&mut db, "first", "GET", "a/status", Value::Null, 200)["status"],
        "Consulting"
    );
    db.batch_execute(
        r#"INSERT INTO "CalendarBlock"
        (id, "organisationId", "targetType", "targetId", "startAt", "endAt", reason, "updatedAt")
        VALUES ('1','a','STAFF','first','2026-01-05 11:00','2026-01-05 12:00','leave',now()),
               ('2','a','ROOM','first','2026-01-05 09:00','2026-01-05 12:00','room',now()),
               ('3','b','STAFF','first','2026-01-05 09:00','2026-01-05 12:00','leave',now()),
               ('4','a','STAFF','second','2026-01-05 09:00','2026-01-05 12:00','leave',now())"#,
    )
    .unwrap();
    let result = send(
        &mut db,
        "first",
        "GET",
        "a/final",
        json!({"referenceDate":MONDAY}),
        200,
    );
    assert_eq!(
        result["data"]["slots"],
        json!([
            {"startTime":"09:00","endTime":"09:30","isAvailable":true},
            {"startTime":"10:01","endTime":"11:00","isAvailable":true}
        ])
    );
    send(
        &mut db,
        "first",
        "POST",
        "a/occupancy/bulk",
        json!({
            "userId":"second","organisationId":"a","occupancies":[visit,
                {"startTime":MONDAY,"endTime":NOW,"sourceType":"BLOCKED"}]
        }),
        201,
    );
    assert_eq!(list(&mut db, MONDAY), rows);
    let second = send(
        &mut db,
        "second",
        "GET",
        "a/occupancy",
        json!({"startDate":MONDAY,"endDate":"2026-01-06"}),
        200,
    );
    let entries = second["data"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert!(
        entries
            .iter()
            .any(|e| e["sourceType"] == "BLOCKED" && e["referenceId"].is_null())
    );
}

#[test]
fn invalid_rows_and_short_writes_never_return_partial_success() {
    let (_cluster, mut db) = Cluster::start();
    save(&mut db, "a/base");
    db.batch_execute(r#"UPDATE "BaseAvailability" SET slots='[{}]' WHERE "dayOfWeek"='MONDAY'"#)
        .unwrap();
    let failure = send(&mut db, "first", "GET", "a/base", Value::Null, 500);
    assert_eq!(failure, json!({"message":"Invalid availability record"}));
    db.batch_execute(
        r#"CREATE FUNCTION omit_row() RETURNS trigger LANGUAGE plpgsql AS $$
            BEGIN RETURN NULL; END $$;
        CREATE TRIGGER omit BEFORE INSERT ON "Occupancy" FOR EACH ROW EXECUTE FUNCTION omit_row()"#,
    )
    .unwrap();
    let event = json!({"startTime":MONDAY,"endTime":NOW,"sourceType":"SURGERY"});
    send(&mut db, "first", "POST", "a/occupancy", event, 500);
    let rows = send(
        &mut db,
        "first",
        "GET",
        "a/occupancy",
        json!({"startDate":MONDAY,"endDate":"2026-01-06"}),
        200,
    );
    assert_eq!(rows, json!({"data":[]}));
}

#[test]
fn commit_failure_retries_only_transaction_conflicts_with_a_finite_limit() {
    let (_cluster, mut db) = Cluster::start();
    db.batch_execute(
        r#"CREATE SEQUENCE writes;
        CREATE FUNCTION refuse_edit() RETURNS trigger LANGUAGE plpgsql AS $$
          BEGIN
            PERFORM nextval('writes');
            IF NEW."userId"='first' THEN
              RAISE EXCEPTION 'concurrent edit' USING ERRCODE='40001';
            END IF;
            RAISE EXCEPTION 'invalid record';
          END $$;
        CREATE CONSTRAINT TRIGGER refuse AFTER INSERT ON "WeeklyAvailabilityOverride"
            DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION refuse_edit()"#,
    )
    .unwrap();
    for (actor, attempts) in [("first", 3_i64), ("second", 4)] {
        let failure = send(
            &mut db,
            actor,
            "POST",
            "a/weekly",
            override_day("SUNDAY"),
            500,
        );
        assert_eq!(
            failure,
            json!({"message":"Unable to load or save availability"})
        );
        assert_eq!(
            db.query_one("SELECT last_value FROM writes", &[])
                .unwrap()
                .get::<_, i64>(0),
            attempts
        );
        send(
            &mut db,
            actor,
            "GET",
            "a/weekly",
            json!({"weekStartDate":MONDAY}),
            404,
        );
    }
}

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use yc_backend::availability_api::persistence::identity::Principal;
use yc_backend::availability_api::transport::{VerifiedSession, serve_postgres};

fn identity(user: &str, profile: &str) -> VerifiedSession {
    VerifiedSession {
        principal: Principal::Mapped(user.into()),
        auth_profile: Some(profile.into()),
    }
}

fn http_request(method: &str, path: &str, payload: Value) -> http::Request<Full<Bytes>> {
    http::Request::builder()
        .method(method)
        .uri(if path.starts_with('/') {
            path.to_owned()
        } else {
            format!("/fhir/v1/availability/{path}")
        })
        .header("content-type", "application/json")
        .body(Full::new(if payload.is_null() {
            Bytes::new()
        } else {
            Bytes::from(payload.to_string())
        }))
        .unwrap()
}

#[tokio::test]
async fn postgres_route_rejects_missing_or_wrong_profile_before_checkout() {
    for (profile, status, message) in [
        (None, 401, "Authentication required"),
        (
            Some("pet_parent_mobile"),
            403,
            "Session not valid for this resource",
        ),
    ] {
        let result = serve_postgres(
            http_request("GET", "a/base", Value::Null),
            serde_json::from_value(json!(NOW)).unwrap(),
            |_| Ok(profile.map(|p| identity("first", p))),
            || -> Result<Box<Client>, StorageError> { panic!("unexpected checkout") },
        )
        .await;
        assert_eq!(result.status().as_u16(), status);
        let body = result.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"message":message})
        );
    }
    let failure = serve_postgres(
        http_request("GET", "a/base", Value::Null),
        serde_json::from_value(json!(NOW)).unwrap(),
        |_| Ok(Some(identity("first", "pims_web"))),
        || Err::<Box<Client>, _>(StorageError("Unavailable")),
    )
    .await;
    assert_eq!(failure.status(), 500);
}

impl Cluster {
    fn request(&self, user: &str, method: &str, path: &str, input: Value, status: u16) -> Value {
        let (actual, body) = self.response(user, method, path, input);
        assert_eq!(actual, status, "{method} {path} {body}");
        body
    }

    fn response(&self, user: &str, method: &str, path: &str, input: Value) -> (u16, Value) {
        self.verified(identity(user, "pims_web"), method, path, input)
    }

    fn verified(
        &self,
        session: VerifiedSession,
        method: &str,
        path: &str,
        input: Value,
    ) -> (u16, Value) {
        let socket = self.folder.path().join("data");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let response = serve_postgres(
                http_request(method, path, input),
                serde_json::from_value(json!(NOW)).unwrap(),
                |_| Ok(Some(session)),
                move || {
                    Config::new()
                        .host(socket.to_str().unwrap())
                        .dbname("postgres")
                        .connect(NoTls)
                        .map(Box::new)
                        .map_err(|_| StorageError("Unavailable"))
                },
            )
            .await;
            let status = response.status().as_u16();
            assert_eq!(response.headers()["cache-control"], "no-store");
            let body = response.into_body().collect().await.unwrap().to_bytes();
            if method == "HEAD" {
                assert!(body.is_empty());
                return (status, Value::Null);
            }
            (status, serde_json::from_slice(&body).unwrap())
        })
    }
}

#[test]
fn web_requests_use_current_practice_membership_and_per_user_changes() {
    let (cluster, mut db) = Cluster::start();
    db.batch_execute(
        r#"INSERT INTO "UserOrganization"
        (id, "practitionerReference", "organizationReference", "roleCode", active,
          "extraPermissions", "revokedPermissions", "effectivePermissions", "updatedAt")
        VALUES ('1','first','Organization/a','TECHNICIAN',true,
                    ARRAY[' appointments:view:any ', 'custom', 'custom', ' ', NULL],
                    ARRAY['appointments:edit:any'],ARRAY['appointments:edit:any'],now()),
               ('2','second','a','ASSISTANT',true,NULL,NULL,NULL,now()),
               ('3','third','a','OWNER',false,NULL,NULL,NULL,now()),
               ('4','other','b','ADMIN',true,NULL,NULL,NULL,now()),
               ('5','extra','a','UNKNOWN',true,ARRAY[' appointments:view:any '],NULL,NULL,now()),
               ('6','missing','a','',true,ARRAY['appointments:view:any'],NULL,NULL,now())"#,
    )
    .unwrap();
    let input = json!({"availabilities":[schedule("MONDAY")]});
    let view = |user, status| cluster.request(user, "GET", "a/base", Value::Null, status);
    for user in ["third", "other", "unknown"] {
        assert_eq!(
            view(user, 403)["message"],
            "You are not associated with this organisation"
        );
    }
    for user in ["first", "second", "extra", "missing"] {
        assert_eq!(view(user, 200), json!({"data":[]}));
    }
    let permissions: Vec<String> = db
        .query_one(
            r#"SELECT "effectivePermissions" FROM "UserOrganization" WHERE id='1'"#,
            &[],
        )
        .unwrap()
        .get(0);
    assert_eq!(
        permissions
            .iter()
            .filter(|v| v.as_str() == "custom")
            .count(),
        1
    );
    assert!(permissions.contains(&"appointments:view:any".to_string()));
    assert!(!permissions.contains(&"appointments:edit:any".to_string()));
    assert_eq!(
        cluster.request("first", "POST", "a/base", input.clone(), 403)["message"],
        "Forbidden – insufficient permissions"
    );
    cluster.request("second", "POST", "a/third/base", input.clone(), 403);
    cluster.request("second", "POST", "a/other/base", input.clone(), 403);
    cluster.request("second", "POST", "a/first/base", input, 201);
    assert_eq!(view("first", 200)["data"][0]["dayOfWeek"], "MONDAY");
    cluster.request("first", "HEAD", "a/base", Value::Null, 200);
    db.batch_execute(r#"UPDATE "UserOrganization" SET active=false WHERE id='1'"#)
        .unwrap();
    view("first", 403);
}

#[test]
fn every_role_matches_the_existing_practice_permissions_in_order() {
    let legacy = include_str!("../../../apps/backend/src/models/role-permission.ts");
    let new: Value = serde_json::from_str(include_str!(
        "../src/availability_api/persistence/role_permissions.json"
    ))
    .unwrap();
    let source = legacy
        .split_once("export const ROLE_PERMISSIONS")
        .unwrap()
        .1;
    let mut matched = 0;
    for block in source.split("  ],") {
        let Some((heading, entries)) = block.split_once(": [") else {
            continue;
        };
        let role = heading.lines().last().unwrap().trim();
        let permissions: Vec<&str> = entries
            .lines()
            .filter_map(|line| line.trim().strip_prefix('"')?.strip_suffix("\","))
            .collect();
        assert!(!permissions.is_empty());
        assert_eq!(new[role], json!(permissions), "{role}");
        matched += 1;
    }
    assert_eq!(matched, 7);
    assert_eq!(new.as_object().unwrap().len(), matched);
}

#[test]
fn incompatible_schedule_columns_fail_without_returning_partial_records() {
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
        json!({"startTime":MONDAY,"endTime":NOW,"sourceType":"BLOCKED"}),
        201,
    );
    // Shadow the real relations on this connection to simulate a mismatched deployment.
    for (table, path, input, columns) in [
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
            &["id", "createdAt", "overrides"],
        ),
        (
            "Occupancy",
            "a/occupancy",
            json!({"startDate":MONDAY,"endDate":"2026-01-06"}),
            &["id", "sourceType", "referenceId", "createdAt", "updatedAt"],
        ),
    ] {
        for column in columns {
            let damage = if *column == "userId" {
                r#"UPDATE pg_temp."BaseAvailability" SET "userId" = NULL"#.to_owned()
            } else {
                format!(
                    r#"ALTER TABLE pg_temp."{table}" ALTER COLUMN "{column}" TYPE integer USING 1"#
                )
            };
            db.batch_execute(&format!(
                r#"CREATE TEMP TABLE "{table}" AS TABLE public."{table}"; {damage}"#
            ))
            .unwrap();
            assert_eq!(
                send(&mut db, "first", "GET", path, input.clone(), 500),
                json!({"message":"Invalid availability record"}),
                "{table}.{column}"
            );
            db.batch_execute(&format!(r#"DROP TABLE pg_temp."{table}""#))
                .unwrap();
        }
        send(&mut db, "first", "GET", path, input, 200);
    }
}

#[test]
fn unavailable_relations_never_look_like_free_time_or_successful_deletion() {
    let (_cluster, mut db) = Cluster::start();
    save(&mut db, "a/base");
    let failure = json!({"message":"Unable to load or save availability"});
    for table in [
        "CalendarBlock",
        "Occupancy",
        "WeeklyAvailabilityOverride",
        "BaseAvailability",
    ] {
        db.batch_execute(&format!(r#"CREATE TEMP TABLE "{table}" (id text)"#))
            .unwrap();
        assert_eq!(
            send(
                &mut db,
                "first",
                "GET",
                "a/final",
                json!({"referenceDate":MONDAY}),
                500
            ),
            failure,
            "{table}"
        );
        if table == "BaseAvailability" {
            assert_eq!(
                send(&mut db, "first", "DELETE", "a/base", Value::Null, 500),
                failure
            );
        }
        db.batch_execute(&format!(r#"DROP TABLE pg_temp."{table}""#))
            .unwrap();
    }
    assert_eq!(
        send(&mut db, "first", "GET", "a/base", Value::Null, 200)["data"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn membership_lookup_and_refresh_fail_closed_before_writing() {
    let (cluster, mut db) = Cluster::start();
    db.batch_execute(r#"INSERT INTO "UserOrganization" (id,"practitionerReference","organizationReference","roleCode",active,"updatedAt")
        VALUES ('1','first','a','OWNER',true,now());
        ALTER TABLE "UserOrganization" ADD CONSTRAINT deny_refresh CHECK ("effectivePermissions" IS NULL OR cardinality("effectivePermissions")=0)"#).unwrap();
    let denied = || {
        assert_eq!(
            cluster.request(
                "first",
                "POST",
                "a/base",
                json!({"availabilities":[schedule("MONDAY")]}),
                500
            ),
            json!({"message":"Failed to resolve permissions"})
        )
    };
    denied();
    db.batch_execute(
        r#"ALTER TABLE "UserOrganization" ALTER COLUMN "extraPermissions" TYPE integer USING 1"#,
    )
    .unwrap();
    denied();
    db.batch_execute(
        r#"ALTER TABLE "UserOrganization" ALTER COLUMN "roleCode" TYPE integer USING 1"#,
    )
    .unwrap();
    denied();
    db.batch_execute(r#"ALTER TABLE "UserOrganization" RENAME TO unavailable"#)
        .unwrap();
    denied();
    assert_eq!(
        send(&mut db, "first", "GET", "a/base", Value::Null, 200),
        json!({"data":[]})
    );
}

#[tokio::test]
async fn postgres_session_provider_errors_are_preserved_before_checkout() {
    let response = serve_postgres(
        http_request("GET", "a/base", Value::Null),
        serde_json::from_value(json!(NOW)).unwrap(),
        |_| {
            Err(Response {
                status: 503,
                body: json!({"message":"Session unavailable"}),
            })
        },
        || -> Result<Box<Client>, StorageError> { panic!("unexpected checkout") },
    )
    .await;
    assert_eq!(response.status(), 503);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        json!({"message":"Session unavailable"})
    );
}

#[tokio::test]
async fn postgres_worker_failure_does_not_leak_internal_details() {
    let response = serve_postgres(
        http_request("GET", "a/base", Value::Null),
        serde_json::from_value(json!(NOW)).unwrap(),
        |_| Ok(Some(identity("first", "pims_web"))),
        || -> Result<Box<Client>, StorageError> { panic!("synthetic pool failure") },
    )
    .await;
    assert_eq!(response.status(), 500);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        json!({"message":"Internal server error."})
    );
}
