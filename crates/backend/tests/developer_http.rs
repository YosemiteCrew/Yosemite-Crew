#[path = "support/developer.rs"]
mod developer;
#[path = "developer_http/portal.rs"]
mod portal;
#[path = "support/postgres.rs"]
mod test_db;

use bytes::Bytes;
use http::{Method, Request, header};
use http_body_util::{BodyExt, Full};
use serde_json::{Value, json};
use std::{num::NonZeroU16, sync::Arc};
use test_db::Cluster;
use yc_backend::availability_api::{
    StorageError, Timestamp, transport::developer::DeveloperRequests,
};

type Input = Request<Full<Bytes>>;
const A: &str = "128c535f-0000-4000-8000-000000000001";
const B: &str = "128c535f-0000-4000-8000-000000000002";

fn server() -> DeveloperRequests {
    DeveloperRequests::new(
        |value| match value {
            "yc_first" => Some([0x11; 32]),
            "yc_limited" => Some([0x22; 32]),
            "yc_wildcard" => Some([0x33; 32]),
            "yc_unavailable" => None,
            _ => Some([0x44; 32]),
        },
        NonZeroU16::new(1).unwrap(),
    )
}

fn fixture() -> (Arc<Cluster>, postgres::Client) {
    let store = Arc::new(Cluster::start());
    let mut db = store.connect();
    developer::migrate(&mut db);
    db.batch_execute(r#"
CREATE TABLE "User" ("userId" text PRIMARY KEY, "isActive" boolean NOT NULL);
INSERT INTO "User" VALUES ('member',true);
INSERT INTO "DeveloperApiKeys" (id,"ownerUserId",name,prefix,"hashedKey",last4,scopes,"createdBy","updatedAt") VALUES
('one','member','first','one',repeat('1',64),'one',ARRAY['appointments:read'],'member',now()),
('two','member','second','two',repeat('2',64),'two',ARRAY[]::text[],'member',now()),
('three','member','third','three',repeat('3',64),'tri',ARRAY['*'],'member',now());
CREATE TABLE "UserOrganization" (id text PRIMARY KEY,"practitionerReference" text,"organizationReference" text,
 "roleCode" text,"roleDisplay" text,active boolean,"extraPermissions" text[],"revokedPermissions" text[],
 "effectivePermissions" text[],"updatedAt" timestamp(3));
INSERT INTO "UserOrganization" VALUES ('member-a','member','Organization/a','OWNER',null,true,'{}','{}','{stale}',now()),
 ('other','someone','b','OWNER',null,true,'{}','{}','{}',now());
CREATE TYPE "OrganizationType" AS ENUM ('HOSPITAL','BREEDER','BOARDER','GROOMER');
CREATE TABLE "Organization" (id text PRIMARY KEY, name text, type "OrganizationType");
INSERT INTO "Organization" VALUES ('a','North','HOSPITAL'),('b','South','BREEDER');
CREATE TYPE "AppointmentStatus" AS ENUM ('REQUESTED','UPCOMING','CHECKED_IN','IN_PROGRESS','COMPLETED','CANCELLED','NO_SHOW');
CREATE TYPE "AppointmentKind" AS ENUM ('OUTPATIENT','INPATIENT');
CREATE TABLE "Appointment" (
 id text PRIMARY KEY, "organisationId" text, patient jsonb NOT NULL DEFAULT '{"id":"pet"}', lead jsonb,
 "appointmentType" jsonb, room jsonb,"appointmentKind" "AppointmentKind" DEFAULT 'OUTPATIENT',
 "appointmentDate" timestamp(3) DEFAULT '2025-01-03',"startTime" timestamp(3) DEFAULT '2025-01-03 10:00',
 "endTime" timestamp(3) DEFAULT '2025-01-03 10:30',"timeSlot" text DEFAULT '10:00',"durationMinutes" integer DEFAULT 30,
 status "AppointmentStatus" DEFAULT 'UPCOMING',"isEmergency" boolean DEFAULT false,concern text,
 "caseId" text,"encounterId" text, "createdAt" timestamp(3) DEFAULT '2025-01-01', "updatedAt" timestamp(3) DEFAULT '2025-01-01',
 attachments jsonb DEFAULT '[{"note":"private"}]');
"#).unwrap();
    db.execute(
        r#"INSERT INTO "Appointment" (id,"organisationId") VALUES ($1,'a'),($2,'b')"#,
        &[&A, &B],
    )
    .unwrap();
    (store, db)
}

fn get(path: &str, key: &str) -> Input {
    let mut builder = Request::get(format!("/v1/developer/{path}"));
    if !key.is_empty() {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {key}"));
    }
    builder.body(Full::new(Bytes::new())).unwrap()
}

fn run(store: &Arc<Cluster>, request: Input) -> (u16, Value, usize) {
    run_at(store, request, 1735689600000)
}

fn run_at(store: &Arc<Cluster>, request: Input, millis: i64) -> (u16, Value, usize) {
    let store = Arc::clone(store);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let response = server()
                .route(
                    request,
                    Timestamp::from_millis(millis).unwrap(),
                    move || Ok(Box::new(store.session(false))),
                )
                .await
                .unwrap();
            let status = response.status().as_u16();
            let length = response.headers()[header::CONTENT_LENGTH]
                .to_str()
                .unwrap()
                .parse()
                .unwrap();
            let body = response.into_body().collect().await.unwrap().to_bytes();
            let value = if body.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&body).unwrap()
            };
            (status, value, length)
        })
}

fn count(db: &mut postgres::Client) -> i32 {
    db.query_one(r#"SELECT coalesce(sum("callCount"),0)::integer FROM "DeveloperApiUsage" WHERE "ownerUserId"='member' AND "billingPeriod"='2025-01'"#,&[]).unwrap().get(0)
}

#[test]
fn usage_follows_each_utc_month_boundary_to_the_millisecond() {
    let (store, mut db) = fixture();
    for (millis, period) in [
        (-1, "1969-12"),
        (0, "1970-01"),
        (1, "1970-01"),
        (1_735_689_599_999, "2024-12"),
        (1_735_689_600_000, "2025-01"),
        (1_735_689_600_001, "2025-01"),
    ] {
        let (status, body, _) = run_at(&store, get("usage", "yc_first"), millis);
        assert_eq!(status, 200);
        assert_eq!(body["data"]["billingPeriod"], period);
        assert_eq!(body["data"]["callCount"], 0);
    }
    assert_eq!(count(&mut db), 0);
}

#[test]
fn failed_verification_or_metering_never_reaches_a_read() {
    let (store, mut db) = fixture();
    let failure = json!({"message":"Internal server error","code":"internal_error"});
    let response = run(&store, get("organizations", "yc_unavailable"));
    assert_eq!((response.0, response.1), (500, failure.clone()));
    assert_eq!(count(&mut db), 0);
    db.batch_execute(r#"ALTER TABLE "DeveloperApiUsage" RENAME TO "UnavailableUsage""#)
        .unwrap();
    for path in ["organizations", "usage"] {
        let response = run(&store, get(path, "yc_first"));
        assert_eq!((response.0, response.1), (500, failure.clone()));
    }
}

#[test]
fn a_failed_membership_read_is_distinct_from_a_missing_membership() {
    let (store, mut db) = fixture();
    db.batch_execute(r#"ALTER TABLE "UserOrganization" RENAME TO "UnavailableUserOrganization""#)
        .unwrap();
    let response = run(&store, get("appointments?organisationId=a", "yc_first"));
    assert_eq!(
        (response.0, response.1),
        (500, json!({"message":"Failed to resolve permissions"}))
    );
    assert_eq!(count(&mut db), 1);
}

#[test]
fn malformed_input_never_spends_a_call() {
    let (store, mut db) = fixture();
    let mut invalid = get("organizations", "yc_first");
    invalid
        .headers_mut()
        .insert("x-org-id", http::HeaderValue::from_bytes(&[0x80]).unwrap());
    assert_eq!(run(&store, invalid).0, 400);
    assert_eq!(run(&store, get("appointments/a%2Fb", "yc_first")).0, 400);
    let mut malformed = get("usage", "yc_first");
    malformed
        .headers_mut()
        .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
    *malformed.body_mut() = Full::new(Bytes::from_static(b"{"));
    assert_eq!(run(&store, malformed).0, 500);
    assert_eq!(count(&mut db), 0);
}

#[test]
fn usage_remains_readable_at_the_limit_without_spending_another_call() {
    let (store, mut db) = fixture();
    assert_eq!(run(&store, get("organizations", "yc_first")).0, 200);
    db.batch_execute(r#"UPDATE "DeveloperApiUsage" SET "callCount"=1000"#)
        .unwrap();
    let (status, body, _) = run(&store, get("appointments", "yc_limited"));
    assert_eq!(
        (status, body),
        (
            429,
            json!({"message":"Monthly API quota exceeded. Upgrade to Pro to continue."})
        )
    );
    let (status, body, _) = run(&store, get("usage", "yc_limited"));
    assert_eq!(status, 200);
    assert_eq!(
        body,
        json!({"data":{"billingPeriod":"2025-01","callCount":1001,"limit":1000,"metering":null}})
    );
    assert_eq!(count(&mut db), 1001);
}

#[test]
fn request_identity_is_independent_of_a_browser_session() {
    let (store, mut db) = fixture();
    let mut request = get("organizations", "");
    request
        .headers_mut()
        .insert(header::COOKIE, "fixture=sample".parse().unwrap());
    assert_eq!(run(&store, request).0, 401);
    let mut blank = get("organizations", "");
    blank
        .headers_mut()
        .insert(header::AUTHORIZATION, "Bearer ".parse().unwrap());
    blank
        .headers_mut()
        .insert("x-api-key", "yc_first".parse().unwrap());
    assert_eq!(run(&store, blank).0, 401);
    let mut twice = get("organizations", "yc_first");
    twice
        .headers_mut()
        .append(header::AUTHORIZATION, "Bearer yc_first".parse().unwrap());
    assert_eq!(run(&store, twice).0, 400);
    let mut invalid = get("organizations", "yc_unknown");
    invalid
        .headers_mut()
        .insert("x-api-key", "yc_first".parse().unwrap());
    assert_eq!(
        run(&store, invalid).1,
        json!({"message":"Invalid or expired API key"})
    );
    assert_eq!(count(&mut db), 0);
    let mut alternate = get("organizations", "");
    alternate
        .headers_mut()
        .insert("x-api-key", "yc_limited".parse().unwrap());
    assert_eq!(
        run(&store, alternate).1,
        json!({"data":[{"id":"a","name":"North","type":"HOSPITAL","roleCode":"OWNER","roleDisplay":null}]})
    );
    assert_eq!(count(&mut db), 1);
}

#[test]
fn appointment_details_use_the_practice_on_the_visit() {
    let (store, mut db) = fixture();
    for (id, header, expected) in [(A, "b", 200), (B, "a", 403), ("absent", "a", 404)] {
        let mut req = get(&format!("appointments/{id}"), "yc_wildcard");
        req.headers_mut()
            .insert("x-org-id", header.parse().unwrap());
        let (status, body, _) = run(&store, req);
        assert_eq!(status, expected);
        if expected == 200 {
            assert_eq!(body["data"]["id"], A);
            assert_eq!(body["data"]["organisationId"], "a");
            assert!(body["data"].get("attachments").is_none());
        }
    }
    assert_eq!(count(&mut db), 3);
}

#[test]
fn list_checks_a_live_membership_before_the_first_filter_error() {
    let (store, mut db) = fixture();
    let path = "appointments?organizationId=a&from=invalid&cursor=wrong";
    assert_eq!(
        run(&store, get(path, "yc_first")).1,
        json!({"message":"from and to must be ISO 8601 date-times","code":"invalid_request"})
    );
    db.batch_execute(r#"UPDATE "UserOrganization" SET "revokedPermissions"=ARRAY['appointments:view:any'] WHERE id='member-a'"#).unwrap();
    assert_eq!(
        run(&store, get(path, "yc_first")).1,
        json!({"message":"Forbidden – insufficient permissions"})
    );
    db.batch_execute(r#"UPDATE "UserOrganization" SET active=false WHERE id='member-a'"#)
        .unwrap();
    assert_eq!(
        run(&store, get(path, "yc_first")).1,
        json!({"message":"You are not associated with this organisation"})
    );
    assert_eq!(
        run(&store, get("organizations", "yc_first")).1,
        json!({"data":[]})
    );
    assert_eq!(count(&mut db), 4);
}

#[test]
fn list_keeps_an_unambiguous_practice_and_header_precedence() {
    let (store, _db) = fixture();
    let mut list = get(
        "appointments?organisationId=b&status=upcoming&limit=2x",
        "yc_first",
    );
    list.headers_mut().insert("x-org-id", "a".parse().unwrap());
    let (status, body, _) = run(&store, list);
    assert_eq!(status, 200);
    assert_eq!(body["pagination"], json!({"nextCursor":null,"limit":2}));
    assert_eq!(body["data"][0]["id"], A);
    for (query, body, expected) in [
        (
            "appointments",
            json!([{"organisationId":"a"},{"organisationId":"a"}]),
            200,
        ),
        (
            "appointments",
            json!([{"organisationId":"a"},{"organisationId":"b"}]),
            400,
        ),
        ("appointments", json!({"organisationId":" a "}), 200),
        (
            "appointments?organisationId=a&organisationId=b",
            json!({}),
            400,
        ),
        (
            "appointments?organisationId=b&organizationId=a",
            json!({"organisationId":"a"}),
            403,
        ),
        (
            "appointments?organizationId=a",
            json!({"organisationId":"b"}),
            200,
        ),
    ] {
        let mut req = get(query, "yc_first");
        req.headers_mut()
            .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        *req.body_mut() = Full::new(Bytes::from(body.to_string()));
        assert_eq!(run(&store, req).0, expected, "{query} {body}");
    }
}

#[test]
fn scope_precedes_lookup_and_its_denial_is_counted() {
    let (store, mut db) = fixture();
    db.batch_execute(r#"ALTER TABLE "Appointment" RENAME TO "UnavailableVisit""#)
        .unwrap();
    let (status, body, _) = run(&store, get("appointments/unknown", "yc_limited"));
    assert_eq!(
        (status, body),
        (
            403,
            json!({"message":"Insufficient scope for this API key"})
        )
    );
    assert_eq!(
        run(&store, get("appointments/unknown", "yc_first")).1,
        json!({"message":"Invalid appointmentId"})
    );
    assert_eq!(count(&mut db), 2);
}

#[test]
fn head_has_the_same_length_as_the_original_representation() {
    let (store, _db) = fixture();
    let (status, _, len) = run(&store, get("organizations", "yc_first"));
    assert_eq!(status, 200);
    assert!(len > 0);
    let mut head = get("ORGANIZATIONS/", "yc_first");
    *head.method_mut() = Method::HEAD;
    assert_eq!(run(&store, head), (200, Value::Null, len));
}

#[tokio::test]
async fn unrelated_paths_keep_the_original_request_and_body() {
    let host = server();
    for (path, method) in [
        ("/v1/developers/usage", "GET"),
        ("/v1/developer/usage/1", "GET"),
        ("/v1/developer/appointments/a/b", "GET"),
        ("/v1/developer/appointments//", "GET"),
        ("/v1/developer/organizations", "POST"),
        ("/v1/developer/else", "GET"),
        ("/v2/developer/usage", "GET"),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .body(Full::new(Bytes::from_static(b"content")))
            .unwrap();
        let fallback = host
            .route(
                request,
                Timestamp::from_millis(0).unwrap(),
                || -> Result<Box<postgres::Client>, StorageError> { panic!("unexpected checkout") },
            )
            .await
            .unwrap_err();
        assert_eq!(fallback.uri().path(), path);
        assert_eq!(
            fallback.into_body().collect().await.unwrap().to_bytes(),
            Bytes::from_static(b"content")
        );
    }
}

#[tokio::test]
async fn cancelled_waiter_never_checks_out_a_connection() {
    use std::{
        future::Future,
        sync::{
            atomic::{AtomicUsize, Ordering},
            mpsc,
        },
        task::{Context, Waker},
        time::Duration,
    };
    let host = Arc::new(server());
    let active = Arc::clone(&host);
    let now = Timestamp::from_millis(0).unwrap();
    let (entered, ready) = tokio::sync::oneshot::channel();
    let (release, blocked) = mpsc::channel();
    let current = tokio::spawn(async move {
        active
            .route(
                get("usage", "yc_first"),
                now,
                move || -> Result<Box<postgres::Client>, StorageError> {
                    entered.send(()).unwrap();
                    blocked.recv_timeout(Duration::from_secs(10)).unwrap();
                    Err(StorageError("fixture detail"))
                },
            )
            .await
            .unwrap()
    });
    ready.await.unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let mut waiting = Box::pin(host.route(
        get("usage", "yc_first"),
        now,
        move || -> Result<Box<postgres::Client>, StorageError> {
            counter.fetch_add(1, Ordering::SeqCst);
            Err(StorageError("unexpected checkout"))
        },
    ));
    assert!(
        waiting
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    drop(waiting);
    release.send(()).unwrap();
    assert_eq!(current.await.unwrap().status(), 500);
    assert_eq!(Arc::strong_count(&calls), 1);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn unavailable_storage_returns_a_generic_error() {
    for panic_in_worker in [false, true] {
        let request = get("usage", "yc_first");
        let response = server()
            .route(
                request,
                Timestamp::from_millis(0).unwrap(),
                move || -> Result<Box<postgres::Client>, StorageError> {
                    assert!(!panic_in_worker, "fixture worker failure");
                    Err(StorageError("fixture detail"))
                },
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 500);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"message":"Internal server error","code":"internal_error"})
        );
    }
}
