//! Developer key verification, monthly usage and deferred reporting.
use postgres::Client;
use serde_json::Value;
use std::time::{Duration, SystemTime};
use uuid::Uuid;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    DigestUnavailable,
    Storage,
}
impl From<postgres::Error> for Error {
    fn from(_: postgres::Error) -> Self {
        Self::Storage
    }
}

/// Use this identity for the verified request only.
pub struct Verified {
    id: String,
    owner: String,
    scopes: Vec<String>,
    environment: String,
}
impl Verified {
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn owner(&self) -> &str {
        &self.owner
    }
    pub fn scopes(&self) -> &[String] {
        &self.scopes
    }
    pub fn environment(&self) -> &str {
        &self.environment
    }
}

/// The host computes HMAC-SHA256 with its protected pepper for each presented key.
pub fn verify(
    client: &mut Client,
    key: &str,
    now: SystemTime,
    digest: &dyn Fn(&str) -> Option<[u8; 32]>,
) -> Result<Option<Verified>, Error> {
    if !key.starts_with("yc_") {
        return Ok(None);
    }
    let bytes = digest(key).ok_or(Error::DigestUnavailable)?;
    let mut hash = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write;
        write!(hash, "{b:02x}").expect("string formatting");
    }
    let row = client.query_opt(
        r#"SELECT k.id,k."ownerUserId",k.scopes,k.environment::text,
           k."lastUsedAt" IS NULL OR k."lastUsedAt" < ($2::timestamptz AT TIME ZONE 'UTC') - interval '1 minute'
           FROM "DeveloperApiKeys" k JOIN "User" u ON u."userId"=k."ownerUserId"
           WHERE k."hashedKey"=$1 AND k.status='active' AND u."isActive"
           AND k.environment IN ('test','live') AND k.scopes IS NOT NULL AND array_position(k.scopes,NULL) IS NULL
           AND (k."expiresAt" IS NULL OR k."expiresAt" > ($2::timestamptz AT TIME ZONE 'UTC'))"#,
        &[&hash, &now],
    )?;
    Ok(row.map(|r| {
        let id: String = r.get(0);
        if r.get(4) {
            // Concurrent requests may already have recorded this use.
            let _ = client.execute(
                r#"UPDATE "DeveloperApiKeys" SET "lastUsedAt"=$2::timestamptz AT TIME ZONE 'UTC',
           "updatedAt"=$2::timestamptz AT TIME ZONE 'UTC' WHERE id=$1 AND ("lastUsedAt" IS NULL OR
           "lastUsedAt" < ($2::timestamptz AT TIME ZONE 'UTC') - interval '1 minute')"#,
                &[&id, &now],
            );
        }
        Verified {
            id,
            owner: r.get(1),
            scopes: r.get(2),
            environment: r.get(3),
        }
    }))
}

#[derive(Debug, PartialEq, Eq)]
pub struct Usage {
    pub allowed: bool,
    pub call_count: i32,
}

/// Count every live call, including those over the free quota.
pub fn increment_and_check(
    client: &mut Client,
    key: &Verified,
    now: SystemTime,
) -> Result<Usage, Error> {
    if key.environment == "test" {
        return Ok(Usage {
            allowed: true,
            call_count: 0,
        });
    }
    let row = client.query_one(
        r#"WITH account AS (
           SELECT coalesce(s.plan,'free') AS plan,s."stripeCustomerId", $2::timestamptz AT TIME ZONE 'UTC' AS stamp
           FROM (VALUES ($1::text)) v(owner) LEFT JOIN "DeveloperSubscriptions" s ON s."ownerUserId"=v.owner
           ), counted AS (
           INSERT INTO "DeveloperApiUsage" (id,"ownerUserId","billingPeriod","callCount","meteredCallCount","createdAt","updatedAt")
           SELECT $3,$1,to_char(stamp,'YYYY-MM'),1,(plan='pro')::int,stamp,stamp FROM account
           ON CONFLICT ("ownerUserId","billingPeriod") DO UPDATE SET
           "callCount"="DeveloperApiUsage"."callCount"+1,
           "meteredCallCount"="DeveloperApiUsage"."meteredCallCount"+excluded."meteredCallCount",
           "updatedAt"=excluded."updatedAt" RETURNING "billingPeriod","callCount"
           ), queued AS (
           INSERT INTO "DeveloperMeterEvent" (id,"ownerUserId","billingPeriod","callSequence","stripeCustomerId","createdAt","nextAttemptAt")
           SELECT $4,$1,"billingPeriod","callCount","stripeCustomerId",stamp,stamp FROM counted,account WHERE plan='pro'
           ) SELECT "callCount",plan IN ('pro','enterprise') OR (plan='free' AND "callCount"<=1000) FROM counted,account"#,
        &[&key.owner, &now, &Uuid::new_v4().to_string(), &Uuid::new_v4().to_string()],
    )?;
    Ok(Usage {
        call_count: row.get(0),
        allowed: row.get(1),
    })
}

pub fn get_usage(
    client: &mut Client,
    key: &Verified,
    period: Option<&str>,
    now: SystemTime,
) -> Result<Value, Error> {
    usage_for_owner(client, key.owner(), period, now)
}

pub(crate) fn usage_for_owner(
    client: &mut impl postgres::GenericClient,
    owner: &str,
    period: Option<&str>,
    now: SystemTime,
) -> Result<Value, Error> {
    let r = client.query_one(
        r#"WITH scope AS (
           SELECT $1::text AS owner,coalesce($2::text,to_char($3::timestamptz AT TIME ZONE 'UTC','YYYY-MM')) AS period
           ), events AS (
           SELECT count(*) FILTER(WHERE "deliveredAt" IS NOT NULL) AS reported,
           count(*) FILTER(WHERE "deliveredAt" IS NULL) AS pending,
           min("createdAt") FILTER(WHERE "deliveredAt" IS NULL) AS oldest,
           (array_agg("failureCode" ORDER BY "lastAttemptAt" DESC,id) FILTER(WHERE "deliveredAt" IS NULL AND "failureCode" IS NOT NULL))[1] AS code
           FROM "DeveloperMeterEvent",scope WHERE "ownerUserId"=owner AND "billingPeriod"=period
           ), totals AS (
           SELECT period,coalesce(s.plan,'free') AS plan,coalesce(u."callCount",0) AS calls,
           coalesce(u."meteredCallCount",0) AS recorded,events.*
           FROM scope CROSS JOIN events LEFT JOIN "DeveloperSubscriptions" s ON s."ownerUserId"=owner
           LEFT JOIN "DeveloperApiUsage" u ON u."ownerUserId"=owner AND u."billingPeriod"=period
           ) SELECT jsonb_build_object('billingPeriod',period,'callCount',calls,'limit',CASE WHEN plan='free' THEN 1000 END,
           'metering',CASE WHEN plan='pro' THEN jsonb_build_object('recorded',recorded,'reported',reported,'pending',pending,
           'oldestPendingAt',to_char(oldest,'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
           'failureCode',coalesce(code,CASE WHEN recorded<>reported+pending THEN 'usage_count_mismatch' END),
           'status',CASE WHEN starts_with(code,'missing_') THEN 'configuration_error'
           WHEN code<>'' THEN 'delivery_error' WHEN recorded<>reported+pending THEN 'reconciliation_error'
           WHEN pending>0 THEN 'pending' ELSE 'current' END) END) FROM totals"#,
        &[&owner, &period, &now],
    )?;
    Ok(r.get(0))
}

pub enum DeliveryError {
    MissingConfiguration,
    Failed,
}
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Drain {
    pub delivered: i64,
    pub retrying: i64,
    pub pending: i64,
    pub oldest_pending_seconds: Option<i64>,
}

pub type Reporter<'a> = dyn FnMut(&str, u32, &str) -> Result<(), DeliveryError> + 'a;

// Keep the lock until the receipt or retry has been committed.
fn deliver_one(
    client: &mut Client,
    now: SystemTime,
    report: &mut Reporter<'_>,
) -> Result<Option<bool>, Error> {
    let mut tx = client.transaction()?;
    let Some(row) = tx.query_opt(
        r#"SELECT e.id,coalesce(e."stripeCustomerId",s."stripeCustomerId")
           FROM "DeveloperMeterEvent" e LEFT JOIN "DeveloperSubscriptions" s USING ("ownerUserId")
           WHERE e."deliveredAt" IS NULL AND e."nextAttemptAt"<=($1::timestamptz AT TIME ZONE 'UTC')
           ORDER BY e."nextAttemptAt",e.id LIMIT 1 FOR UPDATE OF e SKIP LOCKED"#,
        &[&now],
    )?
    else {
        return Ok(None);
    };
    let id: String = row.get(0);
    let customer: Option<String> = row.get(1);
    let code = match customer.as_deref().filter(|c| !c.is_empty()) {
        None => "missing_stripe_customer",
        Some(c) => match report(c, 1, &id) {
            Err(DeliveryError::MissingConfiguration) => "missing_meter_configuration",
            Err(DeliveryError::Failed) => "provider_delivery_failed",
            Ok(()) => {
                tx.batch_execute("SAVEPOINT delivery")?;
                let saved = tx.execute(
                    r#"WITH marked AS (
                       UPDATE "DeveloperMeterEvent" SET "stripeCustomerId"=$2,"deliveredAt"=$3::timestamptz AT TIME ZONE 'UTC',
                       "lastAttemptAt"=$3::timestamptz AT TIME ZONE 'UTC',"failureCode"=NULL WHERE id=$1 RETURNING *)
                       UPDATE "DeveloperApiUsage" u SET "lastReportedAt"=m."deliveredAt","updatedAt"=m."deliveredAt"
                       FROM marked m WHERE u."ownerUserId"=m."ownerUserId" AND u."billingPeriod"=m."billingPeriod""#,
                    &[&id, &c, &now],
                );
                if matches!(saved, Ok(1)) {
                    tx.commit()?;
                    return Ok(Some(true));
                }
                tx.batch_execute("ROLLBACK TO SAVEPOINT delivery")?;
                "provider_delivery_failed"
            }
        },
    };
    tx.execute(
        r#"UPDATE "DeveloperMeterEvent" SET attempts=attempts+1,
           "lastAttemptAt"=$2::timestamptz AT TIME ZONE 'UTC',"failureCode"=$3,
           "nextAttemptAt"=($2::timestamptz AT TIME ZONE 'UTC')+least(60,power(2,least(6,attempts+1)))*interval '1 minute'
           WHERE id=$1"#,
        &[&id, &now, &code],
    )?;
    tx.commit()?;
    Ok(Some(false))
}

/// The reporter must use the event identifier as the idempotency key.
pub fn drain_meter_events(
    client: &mut Client,
    clock: &mut dyn FnMut() -> SystemTime,
    report: &mut Reporter<'_>,
) -> Result<Drain, Error> {
    let now = clock();
    let mut stats = Drain::default();
    'batches: loop {
        for _ in 0..100 {
            match deliver_one(client, now, report)? {
                Some(true) => stats.delivered += 1,
                Some(false) => stats.retrying += 1,
                None => break 'batches,
            }
        }
        if clock().duration_since(now).unwrap_or(Duration::MAX) >= Duration::from_secs(45) {
            break;
        }
    }
    let row = client.query_one(
        r#"SELECT count(*),CASE WHEN count(*)>0 THEN greatest(0,floor(extract(epoch FROM
           (($1::timestamptz AT TIME ZONE 'UTC')-min("createdAt")))))::bigint END FROM "DeveloperMeterEvent" WHERE "deliveredAt" IS NULL"#,
        &[&now],
    )?;
    stats.pending = row.get(0);
    stats.oldest_pending_seconds = row.get(1);
    Ok(stats)
}
