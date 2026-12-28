#[path = "support/postgres.rs"]
mod fixture;
#[path = "support/projection.rs"]
mod projection;

use bytes::Bytes;
use fixture::Cluster;
use http::Request;
use http_body_util::{BodyExt, Full};
use postgres::Client;
use serde_json::{Value, json};
use std::num::NonZeroU16;
use yc_auth::{Context, Primary, Profile, Provider, Session};
use yc_backend::availability_api::{Timestamp, transport::session::StaffRequests};

fn setup(extra: &str) -> (Cluster, Client) {
    projection::start(&[
        "CREATE TYPE \"AuditEventType\" AS ENUM ();",
        include_str!(
            "../../../packages/database/prisma/migrations/20260630740000_add_inventory_count/migration.sql"
        ),
        include_str!(
            "../../../packages/database/prisma/migrations/20260930120000_inventory_batch_counts/migration.sql"
        ),
        include_str!("inventory/records.sql"),
        extra,
    ])
}

struct SignedIn(&'static str);

impl Primary for SignedIn {
    fn get(&self, _: &mut Context<'_>) -> yc_auth::Result<Option<Session>> {
        if self.0 == "anonymous" {
            return Ok(None);
        }
        Ok(Some(Session {
            provider: Provider::Cognito,
            provider_user_id: "old".into(),
            app_user_id: self.0.into(),
            auth_profile: Some(if self.0 == "parent" {
                Profile::Mobile
            } else {
                Profile::Web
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

fn exchange(
    cluster: &Cluster,
    actor: &'static str,
    method: &str,
    uri: &str,
    expected: u16,
) -> (usize, Bytes) {
    let route = StaffRequests::new(SignedIn(actor), None, NonZeroU16::MIN);
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .body(Full::new(Bytes::new()))
        .unwrap();
    let client =
        (!matches!(actor, "anonymous" | "parent")).then(|| Box::new(cluster.session(false)));
    let (parts, raw) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let reply = route
                .serve(request, Timestamp::from_millis(0).unwrap(), move || {
                    Ok(client.expect("no checkout before web sign-in"))
                })
                .await
                .ok()
                .unwrap();
            let (parts, body) = reply.into_parts();
            (parts, body.collect().await.unwrap().to_bytes())
        });
    assert_eq!(parts.status, expected, "{method} {uri}: {raw:?}");
    assert_eq!(
        parts.headers["content-type"],
        "application/json; charset=utf-8"
    );
    let len = parts.headers["content-length"]
        .to_str()
        .unwrap()
        .parse::<usize>()
        .unwrap();
    if method == "HEAD" {
        assert!(raw.is_empty())
    } else {
        assert_eq!(len, raw.len())
    }
    (len, raw)
}

fn get(cluster: &Cluster, actor: &'static str, suffix: &str, status: u16) -> Value {
    let uri = format!("/v1/pms/organisation/org/inventory-counts{suffix}");
    let (_, bytes) = exchange(cluster, actor, "GET", &uri, status);
    serde_json::from_slice(&bytes).unwrap()
}

fn ids(list: Value) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|record| record["id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn web_profile_and_current_view_access_are_both_required() {
    let (cluster, _db) = setup("");
    let rows = get(&cluster, "member", "/unreconciled", 200);
    assert_eq!(ids(rows), ["current", "earlier"]);
    for (actor, code, msg) in [
        ("anonymous", 401, "Authentication required"),
        ("parent", 403, "Session not valid for this resource"),
        (
            "inactive",
            403,
            "You are not associated with this organisation",
        ),
        ("editor", 403, "Forbidden – insufficient permissions"),
        ("removed", 403, "Forbidden – insufficient permissions"),
    ] {
        for tail in ["", "/current", "/unreconciled"] {
            assert_eq!(get(&cluster, actor, tail, code), json!({"message":msg}));
        }
    }
}

#[test]
fn a_count_in_another_practice_is_absent_even_for_a_shared_member() {
    let (cluster, _db) = setup("");
    assert_eq!(
        get(&cluster, "member", "/outside", 404),
        json!({"error":"Inventory count record not found."})
    );
    let (_, bytes) = exchange(
        &cluster,
        "member",
        "GET",
        "/v1/pms/organisation/other/inventory-counts/outside",
        200,
    );
    let entry: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(entry["id"], "outside");
    assert_eq!(entry["organisationId"], "other");
    assert_eq!(
        ids(get(&cluster, "member", "", 200)),
        ["current", "closed", "earlier"]
    );
}

#[test]
fn outstanding_counts_ignore_list_filters_and_take_priority_over_an_id() {
    let (cluster, _db) = setup("");
    for suffix in [
        "/unreconciled",
        "/Unreconciled/?inventoryItemId=none&reconciled=true&fromDate=bad",
    ] {
        assert_eq!(
            ids(get(&cluster, "member", suffix, 200)),
            ["current", "earlier"]
        );
    }
}

#[test]
fn item_batch_and_reconciliation_filters_can_be_combined() {
    let (cluster, _db) = setup("");
    for (query, expected) in [
        ("inventoryItemId=supply", vec!["current", "closed"]),
        ("inventoryItemId=second&inventoryBatchId=a", vec![]),
        ("inventoryBatchId=b", vec!["closed"]),
        ("inventoryBatchId=b&reconciled=false", vec![]),
        ("inventoryItemId=supply&reconciled=true", vec!["closed"]),
        (
            "inventoryItemId=&reconciled=TRUE",
            vec!["current", "closed", "earlier"],
        ),
        (
            "inventoryBatchId=b&inventoryBatchId=a&reconciled=false&reconciled=true",
            vec!["current", "closed", "earlier"],
        ),
    ] {
        assert_eq!(
            ids(get(&cluster, "member", &format!("?{query}"), 200)),
            expected,
            "{query}"
        );
    }
}

#[test]
fn boundaries_include_the_exact_instant_and_preserve_milliseconds() {
    let (cluster, _db) = setup("");
    for (query, expected) in [
        ("fromDate=2024-02-29&toDate=2024-02-29", vec!["closed"]),
        ("fromDate=2024-02-29T13:00:00.123%2B01:00", vec!["current"]),
        ("toDate=2024-02-29T12:00:00.122Z", vec!["closed", "earlier"]),
        ("fromDate=2024-02-29T12:00:00.124Z", vec![]),
        ("fromDate=&toDate=", vec!["current", "closed", "earlier"]),
    ] {
        assert_eq!(
            ids(get(&cluster, "member", &format!("?{query}"), 200)),
            expected
        );
    }
}

#[test]
fn an_invalid_filter_cannot_silently_return_the_full_list() {
    let (cluster, _db) = setup("");
    for query in [
        "fromDate=invalid",
        "toDate=invalid",
        "inventoryItemId=x&inventoryItemId=y",
        "toDate=2024&toDate=2025",
    ] {
        assert_eq!(
            get(&cluster, "member", &format!("?{query}"), 500),
            json!({"error":"Internal server error."})
        );
    }
}

#[test]
fn response_fields_and_head_length_match_the_count_detail() {
    let (cluster, _db) = setup("");
    let path = "/v1/pms/organisation/org/inventory-counts/current?reconciled=true&toDate=invalid";
    let (length, bytes) = exchange(&cluster, "member", "GET", path, 200);
    let expected = r#"{"id":"current","organisationId":"org","inventoryItemId":"supply","inventoryBatchId":"a","countedBy":"member","countedAt":"2024-02-29T12:00:00.123Z","systemCount":7,"physicalCount":4,"discrepancy":-3,"notes":"Recount","resolution":null,"resolutionNotes":null,"reconciled":false,"reconciledAt":null,"reconciledBy":null,"createdAt":"2024-02-29T12:01:00.000Z","updatedAt":"2024-02-29T12:01:01.000Z"}"#;
    assert_eq!(bytes, expected);
    let (head, _) = exchange(&cluster, "member", "HEAD", path, 200);
    assert_eq!(length, head);
    let closed = get(&cluster, "member", "/closed", 200);
    assert_eq!(closed["resolution"], "NO_CHANGE");
    assert_eq!(closed["reconciledAt"], "2024-02-29T00:01:02.345Z");
}

#[test]
fn a_failed_query_retains_the_original_read_error() {
    let (cluster, _db) = setup(r#"ALTER TABLE "InventoryCount" RENAME TO "RetiredCount";"#);
    assert_eq!(
        get(&cluster, "member", "", 500),
        json!({"error":"Internal server error."})
    );
}

#[test]
fn other_paths_do_not_select_a_count() {
    let (cluster, _db) = setup("");
    for (method, path) in [
        (
            "GET",
            "/v1/pms/organisation/org/inventory-counts/nested/item",
        ),
        (
            "GET",
            "/v1/pms/organisation/org/inventory-counts/current/item",
        ),
        ("GET", "/v1/pms/organisation/org/inventory-counts//"),
        ("GET", "/v1/pms/organisation//inventory-counts"),
        ("GET", "/v1/pms/organisation/org/inventory"),
        ("GET", "/v1/pms/organisation/org"),
        ("GET", "/v1/pms/organisation"),
        ("GET", "/v1/pms"),
        ("GET", "/"),
        ("POST", "/v1/pms/organisation/org/inventory-counts"),
        ("GET", "/other"),
    ] {
        exchange(&cluster, "member", method, path, 404);
    }
}
