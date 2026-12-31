use super::{Cluster, fixture};
use bytes::Bytes;
use http::{Method, Request, header};
use http_body_util::{BodyExt, Full};
use serde_json::{Value, json};
use std::num::NonZeroU16;
use std::sync::Arc;
use yc_auth::{Context, Primary, Profile, Provider, Session};
use yc_backend::availability_api::{StorageError, Timestamp, transport::session::StaffRequests};

struct Account(&'static str, Profile);

impl Primary for Account {
    fn get(&self, _: &mut Context<'_>) -> yc_auth::Result<Option<Session>> {
        Ok(Some(Session {
            provider: Provider::SuperTokens,
            provider_user_id: "member".into(),
            app_user_id: self.0.into(),
            auth_profile: Some(self.1),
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

fn request(
    store: Option<&Arc<Cluster>>,
    account: Account,
    method: Method,
    path: &str,
) -> (u16, Value, usize) {
    let store = store.cloned();
    let input = Request::builder()
        .method(method)
        .uri(path)
        .header("x-user-id", "member")
        .header("x-org-id", "a")
        .body(Full::new(Bytes::new()))
        .unwrap();
    let server = StaffRequests::new(account, None, NonZeroU16::MIN);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let response = server
                .serve(
                    input,
                    Timestamp::from_millis(1735689600000).unwrap(),
                    move || {
                        let cluster = store.ok_or(StorageError("pool unavailable"))?;
                        let mut db = cluster.session(false);
                        db.batch_execute("SET TIME ZONE 'America/Los_Angeles'")
                            .unwrap();
                        Ok(Box::new(db))
                    },
                )
                .await
                .unwrap_or_else(|_| panic!("unexpected provider error"));
            let status = response.status().as_u16();
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            let length = response.headers()[header::CONTENT_LENGTH]
                .to_str()
                .unwrap()
                .parse()
                .unwrap();
            let body = response.into_body().collect().await.unwrap().to_bytes();
            let value = if body.is_empty() {
                Value::Null
            } else {
                assert_eq!(body.len(), length);
                serde_json::from_slice(&body).unwrap()
            };
            (status, value, length)
        })
}

fn get(store: &Arc<Cluster>, owner: &'static str, path: &str) -> (u16, Value, usize) {
    request(Some(store), Account(owner, Profile::Web), Method::GET, path)
}

const PLAN: &str = "/v1/developers/billing";
const USAGE: &str = "/v1/developers/usage";

#[test]
fn an_active_account_without_a_practice_or_key_has_its_own_free_plan() {
    let (store, mut db) = fixture();
    db.batch_execute(r#"INSERT INTO "User" VALUES ('new',true);
        INSERT INTO "DeveloperSubscriptions"(id,"ownerUserId",plan,"updatedAt") VALUES('wrong','member','enterprise',now());"#).unwrap();
    let (status, body, length) = get(&store, "new", "/V1/Developers/Billing/?ownerUserId=member");
    assert_eq!(status, 200);
    assert_eq!(
        body,
        json!({"data":{"id":null,"ownerUserId":"new","plan":"free","status":"active",
        "stripeSubscriptionItemId":null,"currentPeriodStart":null,"currentPeriodEnd":null,
        "cancelAtPeriodEnd":false,"createdAt":null,"updatedAt":null}})
    );
    assert_eq!(
        request(
            Some(&store),
            Account("new", Profile::Web),
            Method::HEAD,
            PLAN
        ),
        (200, Value::Null, length)
    );
    assert_eq!(
        get(&store, "new", USAGE).1,
        json!({"data":{"billingPeriod":"2025-01","callCount":0,"limit":1000,"metering":null}})
    );
    assert_eq!(
        db.query_one(r#"SELECT count(*) FROM "DeveloperSubscriptions""#, &[])
            .unwrap()
            .get::<_, i64>(0),
        1
    );
}

#[test]
fn a_subscription_returns_only_the_portal_fields_with_utc_milliseconds() {
    let (store, mut db) = fixture();
    db.batch_execute(r#"INSERT INTO "DeveloperSubscriptions"
       (id,"ownerUserId",plan,status,"stripeSubscriptionItemId","currentPeriodStart","currentPeriodEnd",
        "cancelAtPeriodEnd","createdAt","updatedAt","stripeCustomerId","lastStripeEventId")
       VALUES ('s','member','pro','past_due','item','2024-12-01','2025-01-01',true,
        '2024-12-01 03:04:05.001','2024-12-31 23:59:59.999','private','event')"#).unwrap();
    let (status, body, _) = get(&store, "member", PLAN);
    assert_eq!(status, 200);
    assert_eq!(
        body,
        json!({"data":{"id":"s","ownerUserId":"member","plan":"pro","status":"past_due",
        "stripeSubscriptionItemId":"item","currentPeriodStart":"2024-12-01T00:00:00.000Z",
        "currentPeriodEnd":"2025-01-01T00:00:00.000Z","cancelAtPeriodEnd":true,
        "createdAt":"2024-12-01T03:04:05.001Z","updatedAt":"2024-12-31T23:59:59.999Z"}})
    );
}

#[test]
fn period_filters_and_reconciliation_are_read_only_and_owner_scoped() {
    let (store, mut db) = fixture();
    db.batch_execute(r#"INSERT INTO "User" VALUES ('other',true);
       INSERT INTO "DeveloperSubscriptions"(id,"ownerUserId",plan,"updatedAt") VALUES('s','other','pro',now());
       INSERT INTO "DeveloperApiUsage"(id,"ownerUserId","billingPeriod","callCount","meteredCallCount","updatedAt")
       VALUES ('a','member','2024-12',97,0,now()),('b','other','2024-12',9,2,now()),('c','other','2025-01',10,1,now());
       INSERT INTO "DeveloperMeterEvent"(id,"ownerUserId","billingPeriod","callSequence","createdAt","failureCode","deliveredAt")
       VALUES ('a','member','2024-12',1,'2024-12-01','other',null),
              ('b','other','2024-12',1,'2024-12-03 02:00:00.001','missing_customer',null),
              ('c','other','2024-12',2,'2024-12-01',null,'2024-12-02')"#).unwrap();
    let past = "/v1/developers/usage/?period=2024%2D12&ownerUserId=member";
    let (status, body, length) = get(&store, "other", past);
    assert_eq!(status, 200);
    assert_eq!(
        body,
        json!({"data":{"billingPeriod":"2024-12","callCount":9,"limit":null,"metering":{
        "recorded":2,"reported":1,"pending":1,"oldestPendingAt":"2024-12-03T02:00:00.001Z",
        "failureCode":"missing_customer","status":"configuration_error"}}})
    );
    assert_eq!(
        request(
            Some(&store),
            Account("other", Profile::Web),
            Method::HEAD,
            past
        ),
        (200, Value::Null, length)
    );
    for path in [USAGE, "/v1/developers/usage?period=2024-12&period=2024-12"] {
        let data = &get(&store, "other", path).1["data"];
        assert_eq!(data["billingPeriod"], "2025-01");
        assert_eq!(data["callCount"], 10);
        assert_eq!(data["metering"]["status"], "reconciliation_error");
    }
    assert_eq!(
        get(&store, "other", "/v1/developers/usage?period=").1["data"]["billingPeriod"],
        ""
    );
    assert_eq!(get(&store, "member", past).1["data"]["callCount"], 97);
    assert_eq!(
        db.query_one(r#"SELECT sum("callCount") FROM "DeveloperApiUsage""#, &[])
            .unwrap()
            .get::<_, i64>(0),
        116
    );
    assert_eq!(
        db.query_one(r#"SELECT count(*) FROM "DeveloperMeterEvent""#, &[])
            .unwrap()
            .get::<_, i64>(0),
        3
    );
}

#[test]
fn deleted_missing_and_ambiguous_accounts_cannot_read_the_portal() {
    let (store, mut db) = fixture();
    assert_eq!(get(&store, "member", USAGE).0, 200);
    db.batch_execute(
        r#"UPDATE "User" SET "isActive"=false WHERE "userId"='member';
         INSERT INTO "User" VALUES ('active',true),(' active ',true)"#,
    )
    .unwrap();
    db.execute(
        r#"INSERT INTO "User" VALUES ($1,true),($2,true)"#,
        &[&"\u{feff}active", &"\u{85}active"],
    )
    .unwrap();
    assert_eq!(
        get(&store, "\u{85}active", PLAN).1["data"]["ownerUserId"],
        "\u{85}active"
    );
    for path in [USAGE, PLAN] {
        for owner in ["member", "unknown", "", " active ", "\u{feff}active"] {
            let (status, body, _) = get(&store, owner, path);
            assert_eq!((status, body), (401, json!({"error":"Unauthorized"})));
        }
        assert_eq!(
            request(None, Account("member", Profile::Mobile), Method::GET, path).0,
            403
        );
    }
}

#[test]
fn portal_reads_do_not_claim_key_requests_or_account_actions() {
    for (method, path) in [
        (Method::GET, "/v1/developer/usage"),
        (Method::GET, "/v1/developers/billing/portal"),
        (Method::GET, "/v1/developers/%75sage"),
        (Method::POST, PLAN),
        (Method::POST, USAGE),
    ] {
        let (status, body, _) = request(None, Account("member", Profile::Web), method, path);
        assert_eq!(
            (status, body),
            (500, json!({"message":"pool unavailable"})),
            "{path}"
        );
    }
}

#[test]
fn reports_distinguish_account_resolution_from_data_failures() {
    let (store, mut db) = fixture();
    let (status, body, _) = request(None, Account("member", Profile::Web), Method::GET, USAGE);
    assert_eq!(
        (status, body),
        (500, json!({"error":"Failed to resolve the account"}))
    );
    db.batch_execute(r#"ALTER TABLE "DeveloperSubscriptions" RENAME TO "Paused""#)
        .unwrap();
    for path in [PLAN, USAGE] {
        let (status, body, _) = get(&store, "member", path);
        assert_eq!(
            (status, body),
            (500, json!({"error":"Internal server error"}))
        );
    }
    db.batch_execute(r#"ALTER TABLE "User" RENAME TO "Offline""#)
        .unwrap();
    assert_eq!(
        get(&store, "member", USAGE).1,
        json!({"error":"Failed to resolve the account"})
    );
}

const KEYS: &str = "/v1/developers/api-keys";

#[test]
fn key_history_includes_expired_and_revoked_entries_in_creation_order() {
    let (store, mut db) = fixture();
    db.batch_execute(r#"INSERT INTO "User" VALUES ('reader', true);
        INSERT INTO "DeveloperApiKeys"
          (id,"ownerUserId",name,prefix,"hashedKey",last4,scopes,environment,status,
           "createdBy","createdAt","updatedAt","lastUsedAt","expiresAt","revokedAt")
        VALUES
          ('old','reader','Archive','past','old-record','0001','{}','test','revoked',
           'reader','2024-01-03','2024-04-04',NULL,NULL,'2024-04-04 04:04:04.004'),
          ('new','reader','Sample 🐾','recent','new-record','0002',ARRAY['read','list'],'live','active',
           'reader','2024-11-03 01:10:02.321','2024-12-01','2024-11-04 02:15:00.001','2024-12-01',NULL)"#)
        .unwrap();
    let (status, body, length) = get(
        &store,
        "reader",
        "/V1/Developers/API-Keys/?ownerUserId=member",
    );
    assert_eq!(status, 200);
    assert_eq!(
        body,
        json!({"data":[
            {"id":"new","name":"Sample 🐾","prefix":"recent","last4":"0002","scopes":["read","list"],
             "environment":"live","status":"active","lastUsedAt":"2024-11-04T02:15:00.001Z",
             "expiresAt":"2024-12-01T00:00:00.000Z","revokedAt":null,"createdAt":"2024-11-03T01:10:02.321Z"},
            {"id":"old","name":"Archive","prefix":"past","last4":"0001","scopes":[],
             "environment":"test","status":"revoked","lastUsedAt":null,"expiresAt":null,
             "revokedAt":"2024-04-04T04:04:04.004Z","createdAt":"2024-01-03T00:00:00.000Z"}
        ]})
    );
    assert_eq!(
        request(
            Some(&store),
            Account("reader", Profile::Web),
            Method::HEAD,
            KEYS
        ),
        (200, Value::Null, length)
    );
    assert_eq!(get(&store, "reader", KEYS).1, body);
}

#[test]
fn a_new_account_gets_an_empty_list_and_a_closed_account_gets_no_list() {
    let (store, mut db) = fixture();
    db.batch_execute(
        r#"INSERT INTO "User" VALUES ('reader', true);
        UPDATE "User" SET "isActive"=false WHERE "userId"='member'"#,
    )
    .unwrap();
    let (status, body, _) = get(&store, "reader", KEYS);
    assert_eq!((status, body), (200, json!({"data":[]})));
    let (status, body, _) = get(&store, "member", KEYS);
    assert_eq!((status, body), (401, json!({"error":"Unauthorized"})));
}

#[test]
fn listing_errors_keep_the_key_page_response_format() {
    let (store, mut db) = fixture();
    db.batch_execute(r#"ALTER TABLE "DeveloperApiKeys" RENAME TO "Paused""#)
        .unwrap();
    let (status, body, _) = get(&store, "member", KEYS);
    assert_eq!(
        (status, body),
        (500, json!({"message":"Internal server error"}))
    );
}

#[test]
fn invalid_paths_and_non_portal_routes_keep_their_own_errors() {
    let (store, _db) = fixture();
    let (status, body, _) = get(&store, "member", "/v1/developers%2Fusage");
    assert_eq!((status, body), (400, json!({"message":"Invalid path"})));

    // A singular route still goes through practice identity resolution.
    let (status, body, _) = get(&store, "", "/v1/developer/usage");
    assert_eq!(
        (status, body),
        (500, json!({"message":"Invalid user identifier"}))
    );
}
