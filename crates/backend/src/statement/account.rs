//! Read a single account inside the caller's authorized, isolated transaction.
//! PostgreSQL timestamp(3) columns contain UTC wall times, regardless of session zone.
mod dates;
mod history;
mod journal;
mod zones;
use super::{
    Client, CreditNote, Deposit, Invoice, Payment, Receipt, ReceiptRefund, Refund, Revision,
    StatementInput, key,
};
use chrono::{DateTime, NaiveDateTime};
use jiff::Timestamp;
use postgres::{Row, Transaction, types::FromSqlOwned};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Debug)]
pub enum LoadError {
    Storage(postgres::Error),
    Invalid,
    Client(u16, &'static str),
}
use LoadError::{Client as Public, Invalid};
impl From<postgres::Error> for LoadError {
    fn from(err: postgres::Error) -> Self {
        Self::Storage(err)
    }
}
type Read<T> = Result<T, LoadError>;
const MISSING: LoadError = Public(404, "Client account not found.");
const LARGE: LoadError = Public(
    422,
    "This client account exceeds the supported statement size.",
);
const MAX: usize = 10_000;

fn field<T: FromSqlOwned>(r: &Row, name: &str) -> Read<T> {
    r.try_get(name).map_err(|_| Invalid)
}
fn instant(d: NaiveDateTime) -> Read<Timestamp> {
    Timestamp::from_millisecond(d.and_utc().timestamp_millis()).map_err(|_| Invalid)
}
fn date(r: &Row, name: &str) -> Read<Timestamp> {
    instant(field(r, name)?)
}
fn optional(r: &Row, name: &str) -> Read<Option<Timestamp>> {
    field::<Option<NaiveDateTime>>(r, name)?
        .map(instant)
        .transpose()
}
fn number(r: &Row, name: &str) -> Read<f64> {
    let n: f64 = field(r, name)?;
    if !n.is_finite() {
        return Err(Invalid);
    }
    Ok(n)
}

// A bounded select reads at most one excess row. All charged relations share
// this budget. The two discovery limits are independent and exclusive.
struct Budget(usize);
impl Budget {
    fn charge(&mut self, rows: Vec<Row>) -> Read<Vec<Row>> {
        self.0 = self.0.checked_sub(rows.len()).ok_or(LARGE)?;
        Ok(rows)
    }
    fn limit(&self) -> i64 {
        self.0 as i64 + 1
    }
}
struct Account {
    invoices: Vec<Invoice>,
    positions: HashMap<String, usize>,
    payments: HashMap<String, (usize, usize)>,
    references: HashMap<String, (String, Option<String>)>,
    notes: Vec<(usize, usize, Option<Value>)>,
    budget: Budget,
}
impl Account {
    fn eligible(&self, start: Timestamp, end: Timestamp, receipts: &[Receipt]) -> HashSet<String> {
        let mut ids = HashSet::new();
        for i in &self.invoices {
            let history = i.revisions.as_deref().unwrap_or_default();
            let belongs = |r: &Revision| {
                r.organisation_id == i.statement_organisation_id
                    && r.parent_id == i.statement_parent_id
            };
            if history.is_empty()
                || i.payments.iter().any(|p| i.owns(p.at()))
                || history
                    .iter()
                    .rev()
                    .find(|r| r.recorded_at <= start)
                    .is_some_and(belongs)
                || history
                    .iter()
                    .any(|r| (start..=end).contains(&r.recorded_at) && belongs(r))
            {
                ids.insert(i.id.clone());
            }
        }
        for r in receipts {
            if self.invoices[self.positions[&r.invoice_id]].owns(r.captured_at) {
                ids.insert(r.invoice_id.clone());
            }
        }
        ids
    }
}

fn reversal(value: Option<Value>, created: Timestamp) -> Read<Timestamp> {
    let text = value
        .as_ref()
        .and_then(|v| v.get("voidedAt"))
        .and_then(Value::as_str);
    text.and_then(dates::parse)
        .filter(|d| *d >= created)
        .ok_or(Public(409, "A credit note is missing its reversal date."))
}

fn zone(details: Option<Value>) -> Read<String> {
    let name = details
        .as_ref()
        .and_then(|v| v.get("timezone"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim_matches(yc_shared::ecma_whitespace);
    // Moment folds case and treats slashes and underscores alike. A host
    // may ship only the primary IANA zone and omit backward links.
    // Moment lowercases the input before looking up its ASCII zone names.
    let normalized = name.to_lowercase().replace('/', "_");
    for group in zones::GROUPS.lines() {
        for candidate in group.split_ascii_whitespace() {
            if candidate
                .replace('/', "_")
                .eq_ignore_ascii_case(&normalized)
            {
                for id in std::iter::once(candidate).chain(group.split_ascii_whitespace()) {
                    if super::Zone::get(id).is_some() {
                        return Ok(id.to_owned());
                    }
                }
                // The practice selected a known zone. Missing host data is
                // not permission to age this account against UTC.
                return Err(Invalid);
            }
        }
    }
    Ok("UTC".into())
}

/// The caller validates the dates and provides repeatable read or serializable isolation.
pub fn load(
    tx: &mut Transaction<'_>,
    organisation_id: &str,
    parent_id: &str,
    period_start: Timestamp,
    period_end: Timestamp,
    generated_at: Timestamp,
) -> Read<StatementInput> {
    let end = DateTime::from_timestamp_millis(period_end.as_millisecond())
        .ok_or(Invalid)?
        .naive_utc();
    let mut a = Account::history(tx, organisation_id, parent_id, end)?;
    let mut receipts = a.journal(tx, organisation_id, end, period_end)?;
    let ids = a.eligible(period_start, period_end, &receipts);
    if ids.is_empty() {
        return Err(MISSING);
    }
    let row = tx
        .query_opt(
            r#"SELECT id,"firstName","lastName",email FROM "Parent" WHERE id=$1"#,
            &[&parent_id],
        )?
        .ok_or(MISSING)?;
    let client = Client {
        id: field(&row, "id")?,
        first_name: field(&row, "firstName")?,
        last_name: field(&row, "lastName")?,
        email: field(&row, "email")?,
    };
    let profile = tx.query_opt(
        r#"SELECT "personalDetails" FROM "UserProfile" WHERE "organizationId"=$1
           ORDER BY "createdAt" LIMIT 1"#,
        &[&organisation_id],
    )?;
    let details = match profile {
        Some(r) => field(&r, "personalDetails")?,
        None => None,
    };
    // A malformed void on a former owner's excluded invoice must not block this account.
    for (i, n, value) in a.notes {
        let invoice = &mut a.invoices[i];
        if ids.contains(&invoice.id) {
            let note = &mut invoice.credit_notes[n];
            note.voided_at = Some(reversal(value, note.created_at)?);
        }
    }
    a.invoices.retain(|i| ids.contains(&i.id));
    receipts.retain(|r| ids.contains(&r.invoice_id));
    for i in &mut a.invoices {
        if let Some(h) = &mut i.revisions {
            h.reverse()
        }
    }
    Ok(StatementInput {
        client,
        period_start,
        period_end,
        generated_at,
        time_zone: Some(zone(details)?),
        invoices: a.invoices,
        receipts,
    })
}
