#[path = "support/developer.rs"]
mod developer;
#[path = "support/postgres.rs"]
mod test_db;

use postgres::Client;
use serde_json::json;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use test_db::Cluster;
use yc_backend::developer_meter::*;
fn at(s: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1738368000 + s)
}

fn fixture() -> (Cluster, Client) {
    let db = Cluster::start();
    let mut c = db.connect();
    developer::migrate(&mut c);
    c.batch_execute(r#"CREATE TABLE "User" ("userId" TEXT UNIQUE NOT NULL,"isActive" BOOLEAN NOT NULL DEFAULT true);
 INSERT INTO "User" VALUES ('a',true),('b',true);
 INSERT INTO "DeveloperApiKeys" (id,"ownerUserId",name,prefix,"hashedKey","last4",scopes,"createdBy","updatedAt")
 SELECT "userId","userId",'sample',"userId",repeat(CASE "userId" WHEN 'a' THEN 'ab' ELSE '01' END,32),'demo',ARRAY['read'],"userId",now() FROM "User";
 SET TIME ZONE 'America/Los_Angeles'"#).unwrap();
    (db, c)
}
fn key(c: &mut Client, owner: &str) -> Verified {
    let input = format!("yc_live_{}", uuid::Uuid::new_v4());
    verify(c, &input, at(0), &|s| {
        assert!(s == input);
        Some([if owner == "a" { 171 } else { 1 }; 32])
    })
    .unwrap()
    .unwrap()
}
fn pro(c: &mut Client) {
    c.batch_execute(r#"INSERT INTO "DeveloperSubscriptions" (id,"ownerUserId",plan,"stripeCustomerId","updatedAt") VALUES ('s','a','pro','one',now())"#).unwrap()
}
fn count(c: &mut Client, sql: &str) -> i64 {
    c.query_one(sql, &[]).unwrap().get(0)
}
#[test]
fn identity_and_throttle() {
    let (_db, mut c) = fixture();
    let input = format!("yc_live_{}", uuid::Uuid::new_v4());
    let check = |c: &mut Client, t| verify(c, &input, at(t), &|_| Some([171; 32])).unwrap();
    assert!(
        verify(&mut c, "invalid", at(0), &|_| panic!())
            .unwrap()
            .is_none()
    );
    assert_eq!(
        verify(&mut c, &input, at(0), &|_| None).err(),
        Some(Error::DigestUnavailable)
    );
    assert!(
        verify(&mut c, &input, at(0), &|_| Some([0; 32]))
            .unwrap()
            .is_none()
    );
    let k = check(&mut c, 0).unwrap();
    assert_eq!((k.id(), k.owner(), k.environment()), ("a", "a", "live"));
    assert_eq!(k.scopes(), ["read"]);
    let stamp =
        r#"SELECT extract(epoch FROM "lastUsedAt")::bigint FROM "DeveloperApiKeys" WHERE id='a'"#;
    assert!(check(&mut c, 60).is_some());
    assert_eq!(count(&mut c, stamp), 1738368000);
    assert!(check(&mut c, 61).is_some());
    assert_eq!(count(&mut c, stamp), 1738368061);
    c.batch_execute(r#"UPDATE "DeveloperApiKeys" SET "expiresAt"='2025-02-01 00:02:00'"#)
        .unwrap();
    assert!(check(&mut c, 119).is_some());
    assert!(check(&mut c, 120).is_none());
    c.batch_execute(r#"UPDATE "DeveloperApiKeys" SET status='revoked'"#)
        .unwrap();
    assert!(check(&mut c, 0).is_none());
    c.batch_execute(r#"UPDATE "DeveloperApiKeys" SET status='active'; UPDATE "User" SET "isActive"=false WHERE "userId"='a'"#).unwrap();
    assert!(check(&mut c, 0).is_none());
    c.batch_execute(r#"DELETE FROM "User" WHERE "userId"='a'"#)
        .unwrap();
    assert!(check(&mut c, 0).is_none());
    c.batch_execute(r#"DROP TABLE "User""#).unwrap();
    assert_eq!(
        verify(&mut c, &input, at(0), &|_| Some([171; 32])).err(),
        Some(Error::Storage)
    );
}
#[test]
fn quota_and_period() {
    let (_db, mut c) = fixture();
    let a = key(&mut c, "a");
    let b = key(&mut c, "b");
    assert_eq!(
        increment_and_check(&mut c, &a, at(0)).unwrap().call_count,
        1
    );
    c.batch_execute(r#"UPDATE "DeveloperApiUsage" SET "callCount"=999"#)
        .unwrap();
    for n in 1000..=1002 {
        assert_eq!(
            increment_and_check(&mut c, &a, at(0)).unwrap(),
            Usage {
                allowed: n == 1000,
                call_count: n
            }
        );
    }
    assert_eq!(
        get_usage(&mut c, &a, None, at(0)).unwrap(),
        json!({"billingPeriod":"2025-02","callCount":1002,"limit":1000,"metering":null})
    );
    assert_eq!(get_usage(&mut c, &b, None, at(0)).unwrap()["callCount"], 0);
    assert_eq!(
        increment_and_check(&mut c, &a, at(0) - Duration::from_millis(1))
            .unwrap()
            .call_count,
        1
    );
    assert_eq!(
        get_usage(&mut c, &a, Some("2025-01"), at(0)).unwrap()["callCount"],
        1
    );
    pro(&mut c);
    c.batch_execute(r#"UPDATE "DeveloperApiKeys" SET environment='test'"#)
        .unwrap();
    let test = key(&mut c, "a");
    assert_eq!(
        increment_and_check(&mut c, &test, at(0)).unwrap(),
        Usage {
            allowed: true,
            call_count: 0
        }
    );
    assert_eq!(
        get_usage(&mut c, &a, None, at(0)).unwrap()["callCount"],
        1002
    );
    c.batch_execute(r#"UPDATE "DeveloperSubscriptions" SET plan='enterprise'"#)
        .unwrap();
    assert!(increment_and_check(&mut c, &a, at(0)).unwrap().allowed);
    assert_eq!(
        count(&mut c, r#"SELECT count(*) FROM "DeveloperMeterEvent""#),
        0
    );
}
#[test]
fn atomic_concurrent_counts() {
    let (db, mut c) = fixture();
    pro(&mut c);
    let a = key(&mut c, "a");
    let mut other = db.session(false);
    let barrier = std::sync::Barrier::new(2);
    let mut calls = std::thread::scope(|scope| {
        let run = |conn: &mut Client| {
            barrier.wait();
            (0..10)
                .map(|_| increment_and_check(conn, &a, at(0)).unwrap().call_count)
                .collect::<Vec<_>>()
        };
        let second = scope.spawn(move || run(&mut other));
        let mut v = run(&mut c);
        v.extend(second.join().unwrap());
        v
    });
    calls.sort();
    assert_eq!(calls, (1..=20).collect::<Vec<_>>());
    assert_eq!(
        count(
            &mut c,
            r#"SELECT count(DISTINCT "callSequence") FROM "DeveloperMeterEvent" WHERE "ownerUserId"='a' AND "callSequence" BETWEEN 1 AND 20"#
        ),
        20
    );
    c.batch_execute(r#"ALTER TABLE "DeveloperMeterEvent" ADD CHECK ("callSequence"<=20)"#)
        .unwrap();
    assert_eq!(increment_and_check(&mut c, &a, at(0)), Err(Error::Storage));
    let usage = get_usage(&mut c, &a, None, at(0)).unwrap();
    assert_eq!(usage["callCount"], 20);
    assert_eq!(usage["metering"]["recorded"], 20);
}
#[test]
fn retry_and_reconcile() {
    let (_db, mut c) = fixture();
    pro(&mut c);
    let a = key(&mut c, "a");
    c.batch_execute(r#"UPDATE "DeveloperSubscriptions" SET "stripeCustomerId"=NULL"#)
        .unwrap();
    increment_and_check(&mut c, &a, at(0)).unwrap();
    let usage = |c: &mut Client| get_usage(c, &a, None, at(0)).unwrap()["metering"].clone();
    assert_eq!(
        usage(&mut c),
        json!({"recorded":1,"reported":0,"pending":1,"oldestPendingAt":"2025-02-01T00:00:00.000Z","failureCode":null,"status":"pending"})
    );
    let mut no_call = |_: &str, _: u32, _: &str| panic!();
    let d = drain_meter_events(&mut c, &mut || at(1), &mut no_call).unwrap();
    assert_eq!(
        d,
        Drain {
            delivered: 0,
            retrying: 1,
            pending: 1,
            oldest_pending_seconds: Some(1)
        }
    );
    assert_eq!(usage(&mut c)["failureCode"], "missing_stripe_customer");
    assert_eq!(
        drain_meter_events(&mut c, &mut || at(120), &mut no_call)
            .unwrap()
            .retrying,
        0
    );
    c.batch_execute(r#"UPDATE "DeveloperSubscriptions" SET "stripeCustomerId"='two';UPDATE "DeveloperApiUsage" SET "meteredCallCount"=2"#).unwrap();
    let mut ids = Vec::new();
    for (t, err, status) in [
        (
            121,
            DeliveryError::MissingConfiguration,
            "configuration_error",
        ),
        (361, DeliveryError::Failed, "delivery_error"),
    ] {
        let mut error = Some(err);
        let r = drain_meter_events(&mut c, &mut || at(t), &mut |customer, n, id| {
            assert_eq!((customer, n), ("two", 1));
            ids.push(id.to_owned());
            Err(error.take().unwrap())
        })
        .unwrap();
        assert_eq!(r.retrying, 1);
        assert_eq!(usage(&mut c)["status"], status);
    }
    c.batch_execute(r#"UPDATE "DeveloperMeterEvent" SET attempts=6;ALTER TABLE "DeveloperApiUsage" ADD CONSTRAINT down CHECK ("lastReportedAt" IS NULL)"#).unwrap();
    let mut accept = |_: &str, _: u32, id: &str| {
        ids.push(id.to_owned());
        Ok(())
    };
    assert_eq!(
        drain_meter_events(&mut c, &mut || at(841), &mut accept)
            .unwrap()
            .retrying,
        1
    );
    assert_eq!(usage(&mut c)["reported"], 0);
    assert_eq!(
        drain_meter_events(&mut c, &mut || at(4440), &mut no_call)
            .unwrap()
            .delivered,
        0
    );
    c.batch_execute(r#"ALTER TABLE "DeveloperApiUsage" DROP CONSTRAINT down"#)
        .unwrap();
    assert_eq!(
        drain_meter_events(&mut c, &mut || at(4441), &mut accept).unwrap(),
        Drain {
            delivered: 1,
            ..Drain::default()
        }
    );
    assert_eq!(ids, vec![ids[0].clone(); 4]);
    assert_eq!(usage(&mut c)["status"], "reconciliation_error");
    assert_eq!(usage(&mut c)["failureCode"], "usage_count_mismatch");
    c.batch_execute(r#"UPDATE "DeveloperApiUsage" SET "meteredCallCount"=1"#)
        .unwrap();
    assert_eq!(usage(&mut c)["status"], "current");
    assert_eq!(
        count(
            &mut c,
            r#"SELECT count(*) FROM "DeveloperApiUsage" WHERE "lastReportedAt" IS NOT NULL"#
        ),
        1
    );
}

#[test]
fn batch_order_budget_and_owner() {
    let (_db, mut c) = fixture();
    pro(&mut c);
    let a = key(&mut c, "a");
    let b = key(&mut c, "b");
    c.batch_execute(r#"INSERT INTO "DeveloperSubscriptions" (id,"ownerUserId",plan,"stripeCustomerId","updatedAt") VALUES ('t','b','pro','other',now())"#).unwrap();
    increment_and_check(&mut c, &a, at(0)).unwrap();
    increment_and_check(&mut c, &b, at(0)).unwrap();
    c.batch_execute(r#"UPDATE "DeveloperMeterEvent" SET id="ownerUserId";
 UPDATE "DeveloperSubscriptions" SET "stripeCustomerId"='new' WHERE id='s';
 INSERT INTO "DeveloperMeterEvent" (id,"ownerUserId","billingPeriod","callSequence","createdAt","nextAttemptAt")
 SELECT 'e'||lpad(i::text,3,'0'),'a','2025-02',i,'2025-02-01','2025-02-01' FROM generate_series(2,200) i;
 UPDATE "DeveloperApiUsage" SET "callCount"=200,"meteredCallCount"=200 WHERE "ownerUserId"='a';
 UPDATE "DeveloperMeterEvent" SET "nextAttemptAt"='2025-01-31' WHERE id='e200'"#).unwrap();
    let mut times = [at(0), at(45)].into_iter();
    let mut trace = Vec::new();
    let mut send = |cust: &str, n: u32, id: &str| {
        trace.push((cust.to_owned(), n, id.to_owned()));
        Ok(())
    };
    let first = drain_meter_events(&mut c, &mut || times.next().unwrap(), &mut send).unwrap();
    assert_eq!((first.delivered, first.pending), (100, 101));
    let second = drain_meter_events(&mut c, &mut || at(46), &mut send).unwrap();
    assert_eq!((second.delivered, second.pending), (101, 0));
    let mut expected = vec![
        ("new".to_owned(), 1, "e200".to_owned()),
        ("one".to_owned(), 1, "a".to_owned()),
        ("other".to_owned(), 1, "b".to_owned()),
    ];
    expected.extend((2..200).map(|i| ("new".to_owned(), 1, format!("e{i:03}"))));
    assert_eq!(trace, expected);
    for (k, n) in [(&a, 200), (&b, 1)] {
        let value = get_usage(&mut c, k, None, at(0)).unwrap();
        assert_eq!(value["metering"]["reported"], n);
        assert_eq!(value["metering"]["status"], "current");
    }
}

#[test]
fn competing_workers_and_storage_failures() {
    let (db, mut c) = fixture();
    pro(&mut c);
    let a = key(&mut c, "a");
    increment_and_check(&mut c, &a, at(0)).unwrap();
    let mut other = db.session(false);
    other.batch_execute("SET lock_timeout='500ms'").unwrap();
    let first = drain_meter_events(&mut c, &mut || at(0), &mut |_, _, _| {
        let nested = drain_meter_events(&mut other, &mut || at(0), &mut |_, _, _| {
            Err(DeliveryError::Failed)
        })
        .unwrap();
        assert_eq!(
            (nested.delivered, nested.retrying, nested.pending),
            (0, 0, 1)
        );
        Ok(())
    })
    .unwrap();
    assert_eq!(first.delivered, 1);
    increment_and_check(&mut c, &a, at(0)).unwrap();
    c.batch_execute(r#"ALTER TABLE "DeveloperMeterEvent" ADD CHECK(attempts=0)"#)
        .unwrap();
    let mut fail = |_: &str, _: u32, _: &str| Err(DeliveryError::Failed);
    assert_eq!(
        drain_meter_events(&mut c, &mut || at(0), &mut fail),
        Err(Error::Storage)
    );
    assert_eq!(
        get_usage(&mut c, &a, None, at(0)).unwrap()["metering"]["status"],
        "pending"
    );
    c.batch_execute(r#"DROP TABLE "DeveloperMeterEvent""#)
        .unwrap();
    assert_eq!(
        drain_meter_events(&mut c, &mut || at(0), &mut fail),
        Err(Error::Storage)
    );
    assert_eq!(get_usage(&mut c, &a, None, at(0)), Err(Error::Storage));
}

#[test]
fn failed_commit_preserves_pending_receipt() {
    let (_db, mut c) = fixture();
    pro(&mut c);
    let a = key(&mut c, "a");
    for _ in 0..2 {
        increment_and_check(&mut c, &a, at(0)).unwrap();
    }
    c.batch_execute(r#"ALTER TABLE "DeveloperMeterEvent" ADD CONSTRAINT receipt UNIQUE ("lastAttemptAt") DEFERRABLE INITIALLY DEFERRED"#).unwrap();
    let mut ids = Vec::new();
    let mut accepted = |_: &str, _: u32, id: &str| {
        ids.push(id.to_owned());
        Ok(())
    };
    assert_eq!(
        drain_meter_events(&mut c, &mut || at(0), &mut accepted),
        Err(Error::Storage)
    );
    let stats = get_usage(&mut c, &a, None, at(0)).unwrap();
    assert_eq!(stats["metering"]["reported"], 1);
    assert_eq!(stats["metering"]["pending"], 1);
    assert_eq!(
        drain_meter_events(&mut c, &mut || at(0), &mut |_, _, _| Err(
            DeliveryError::Failed
        )),
        Err(Error::Storage)
    );
    assert_eq!(
        drain_meter_events(&mut c, &mut || at(1), &mut accepted)
            .unwrap()
            .delivered,
        1
    );
    assert_eq!(ids.len(), 3);
    assert_eq!(ids[1], ids[2]);
}
