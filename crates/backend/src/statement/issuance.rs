//! Generate or reopen one dated statement within the authorized account transaction.
use super::{
    StatementError,
    account::{LoadError, load},
    build_client_statement_snapshot,
};
use chrono::{DateTime, NaiveDateTime};
use jiff::Timestamp;
use postgres::Transaction;
use serde_json::{Value, json};
use std::cmp::Ordering;
use std::time::{Duration, Instant};

pub struct Request<'a> {
    pub organisation: &'a str,
    pub parent: &'a str,
    pub actor: &'a str,
    pub key: &'a str,
    pub period_start: Timestamp,
    pub period_end: Timestamp,
    pub generated_at: Timestamp,
}

#[derive(Debug)]
pub enum IssueError {
    Read(LoadError),
    Build(StatementError),
}

impl From<LoadError> for IssueError {
    fn from(error: LoadError) -> Self {
        Self::Read(error)
    }
}

impl From<postgres::Error> for IssueError {
    fn from(error: postgres::Error) -> Self {
        Self::Read(LoadError::Storage(error))
    }
}

// Use the same JS Date precision for history selection, replay and storage.
fn boundary(ms: i64) -> Result<(Timestamp, NaiveDateTime), LoadError> {
    let timestamp = Timestamp::from_millisecond(ms).map_err(|_| LoadError::Invalid)?;
    DateTime::from_timestamp_millis(ms)
        .map(|instant| (timestamp, instant.naive_utc()))
        .ok_or(LoadError::Invalid)
}

fn stored(
    tx: &mut Transaction<'_>,
    request: &Request<'_>,
    start: NaiveDateTime,
    end: NaiveDateTime,
) -> Result<Option<Value>, LoadError> {
    let Some(row) = tx.query_opt(
        r#"SELECT id, "createdAt", snapshot,
               ("periodStart"=$4 AND "periodEnd"=$5) AS matches
           FROM "ClientStatement"
           WHERE "organisationId"=$1 AND "parentId"=$2 AND "idempotencyKey"=$3"#,
        &[
            &request.organisation,
            &request.parent,
            &request.key,
            &start,
            &end,
        ],
    )?
    else {
        return Ok(None);
    };
    if !row.try_get::<_, bool>("matches")? {
        return Err(LoadError::Client(
            409,
            "This idempotency key was already used for a different statement period.",
        ));
    }
    let at = row.try_get::<_, NaiveDateTime>("createdAt")?.and_utc();
    Ok(Some(json!({
        "id":row.try_get::<_,String>("id")?,
        "createdAt":at.to_rfc3339_opts(chrono::SecondsFormat::Millis,true),
        "snapshot":row.try_get::<_,Value>("snapshot")?
    })))
}

// Integer money amounts are JSON integers in issued documents, including zero.
fn normalize_amounts(value: &mut Value) {
    match value {
        Value::Object(map) => map.values_mut().for_each(normalize_amounts),
        Value::Array(values) => values.iter_mut().for_each(normalize_amounts),
        Value::Number(number) if number.is_f64() => {
            if let Some(n) = number.as_f64()
                && n.fract() == 0.0
                && n.abs() <= 9_007_199_254_740_991.0
            {
                *number = (n as i64).into();
            }
        }
        _ => {}
    }
}

/// The caller checks practice access and supplies the same ordering as the statement viewer.
/// Return the stored document only after the caller's transaction commits.
pub fn generate(
    tx: &mut Transaction<'_>,
    request: &Request<'_>,
    compare: impl Fn(&str, &str) -> Ordering,
) -> Result<Value, IssueError> {
    let start = request.period_start.as_millisecond();
    let end = request.period_end.as_millisecond();
    if start >= end {
        return Err(
            LoadError::Client(400, "Statement period start must be before its end.").into(),
        );
    }
    if end > request.generated_at.as_millisecond() {
        return Err(LoadError::Client(400, "Statement period cannot end in the future.").into());
    }
    if end - start > 366 * 86_400_000 {
        return Err(LoadError::Client(400, "Statement period must be 366 days or less.").into());
    }
    let (period_start, start) = boundary(start)?;
    let (period_end, end) = boundary(end)?;
    let began = Instant::now();
    // Bound the read without lengthening any existing statement deadline.
    tx.query_one(
        "SELECT set_config(name, LEAST(COALESCE(NULLIF(setting::int,0),10000),10000)::text, true)
         FROM pg_settings WHERE name='statement_timeout'
         AND current_setting('transaction_isolation') IN ('repeatable read','serializable')",
        &[],
    )?;
    if let Some(previous) = stored(tx, request, start, end)? {
        return Ok(previous);
    }
    let input = load(
        tx,
        request.organisation,
        request.parent,
        period_start,
        period_end,
        request.generated_at,
    )?;
    if began.elapsed() >= Duration::from_secs(10) {
        return Err(LoadError::Invalid.into());
    }
    let snapshot = build_client_statement_snapshot(input, compare).map_err(IssueError::Build)?;
    let mut value = serde_json::to_value(snapshot).map_err(|_| LoadError::Invalid)?;
    normalize_amounts(&mut value);
    tx.execute(
        r#"INSERT INTO "ClientStatement"
           (id, "organisationId", "parentId", "periodStart", "periodEnd", "generatedById",
            "idempotencyKey", snapshot, "createdAt")
           VALUES (gen_random_uuid()::text,$1,$2,$3,$4,$5,$6,$7,statement_timestamp() AT TIME ZONE 'UTC')
           ON CONFLICT ("organisationId","parentId","idempotencyKey") DO NOTHING"#,
        &[&request.organisation, &request.parent, &start,
          &end, &request.actor, &request.key, &value],
    )?;
    stored(tx, request, start, end)?.ok_or(LoadError::Invalid.into())
}
