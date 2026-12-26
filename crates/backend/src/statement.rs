//! Rebuild a v1 statement from an already scoped, dated account history.
pub mod account;
mod activity;
mod charges;
pub mod issuance;
mod model;
mod receipts;

use crate::pricing::{PricingError, round_money};
use Direction::{Credit, Debit};
use jiff::{Timestamp, tz::TimeZone};
pub use model::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, PartialEq)]
pub enum StatementError {
    DateRange,
    InvoiceHistory,
    DepositHistory,
    ReceiptHistory,
    Pricing(PricingError),
}

impl StatementError {
    pub fn status_code(&self) -> Option<u16> {
        match self {
            Self::DateRange | Self::Pricing(_) => None,
            _ => Some(409),
        }
    }
}
impl std::fmt::Display for StatementError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvoiceHistory => "An invoice is missing its dated charge history.",
            Self::DepositHistory => "A deposit is missing its dated payment history.",
            Self::ReceiptHistory => "A receipt is missing its dated payment history.",
            Self::DateRange => "Invalid time value",
            Self::Pricing(e) => return e.fmt(f),
        })
    }
}
impl std::error::Error for StatementError {}
type Result<T> = std::result::Result<T, StatementError>;
fn money(currency: &str, value: f64) -> Result<f64> {
    round_money(value, Some(currency)).map_err(StatementError::Pricing)
}
fn key(c: &str) -> String {
    c.trim_matches(yc_shared::ecma_whitespace).to_lowercase()
}
fn iso(at: Timestamp) -> String {
    format!("{at:.3}")
}

type Collation<'a> = dyn Fn(&str, &str) -> std::cmp::Ordering + 'a;

fn local_start(zone: &TimeZone, at: Timestamp) -> Result<jiff::civil::DateTime> {
    // Midnight can be skipped. Moment compares the civil times reached by
    // startOf("day"), which need not both be 00:00.
    zone.to_datetime(at)
        .date()
        .to_zoned_datetime(zone.clone())
        .map(|z| z.datetime())
        .map_err(|_| StatementError::DateRange)
}

#[derive(Clone)]
struct Movement {
    entry: Entry,
    at: Timestamp,
    currency: String,
    revision: Option<i64>,
    opening_only: bool,
}
impl Movement {
    fn new(
        invoice: &str,
        id: String,
        at: Timestamp,
        kind: Kind,
        direction: Direction,
        amount: f64,
        currency: &str,
    ) -> Result<Self> {
        Ok(Self {
            entry: Entry {
                id,
                invoice_id: invoice.into(),
                occurred_at: iso(at),
                kind,
                direction,
                amount: money(currency, amount)?,
            },
            at,
            currency: key(currency),
            revision: None,
            opening_only: false,
        })
    }
    fn signed(&self) -> f64 {
        if self.entry.direction == Debit {
            self.entry.amount
        } else {
            -self.entry.amount
        }
    }
    fn compare(&self, other: &Self, compare: &Collation<'_>) -> std::cmp::Ordering {
        self.at.cmp(&other.at).then_with(|| {
            if self.entry.invoice_id == other.entry.invoice_id
                && let (Some(a), Some(b)) = (self.revision, other.revision)
                && a != b
            {
                return a.cmp(&b);
            }
            compare(&self.entry.id, &other.entry.id)
        })
    }
}

#[derive(Default)]
struct Bucket {
    movements: Vec<Movement>,
    // Retain input order when rounding each addition to an aging band.
    invoices: Vec<(Timestamp, f64)>,
    positions: HashMap<String, usize>,
}
// Distinct currency keys can collate equally. Keep first insertion order
// until the stable locale sort, exactly as in the source Map.
#[derive(Default)]
struct Ledger {
    positions: HashMap<String, usize>,
    buckets: Vec<(String, Bucket)>,
}
impl Ledger {
    fn bucket(&mut self, code: &str) -> &mut Bucket {
        let i = *self.positions.entry(code.into()).or_insert_with(|| {
            self.buckets.push((code.into(), Bucket::default()));
            self.buckets.len() - 1
        });
        &mut self.buckets[i].1
    }
}

impl Bucket {
    fn record(&mut self, id: &str, due: Timestamp, balance: f64) {
        let idx = *self
            .positions
            .entry(id.into())
            .or_insert(self.invoices.len());
        if idx == self.invoices.len() {
            self.invoices.push((due, balance))
        } else {
            self.invoices[idx] = (due, balance)
        }
    }
    fn finish(
        mut self,
        currency: String,
        start: Timestamp,
        end: Timestamp,
        zone: &TimeZone,
        compare: &Collation<'_>,
    ) -> Result<Currency> {
        self.movements.retain(|m| m.at <= end);
        self.movements.sort_by(|a, b| a.compare(b, compare));
        let mut opening_balance = 0.;
        let mut closing_balance = 0.;
        let mut entries = Vec::new();
        for m in self.movements {
            closing_balance = money(&currency, closing_balance + m.signed())?;
            if m.at < start || m.opening_only {
                opening_balance = money(&currency, opening_balance + m.signed())?
            } else {
                entries.push(m.entry)
            }
        }
        let mut aging = Aging::default();
        let today = local_start(zone, end)?;
        for (due, balance) in self.invoices {
            if balance <= 0. {
                continue;
            }
            let days = today.duration_since(local_start(zone, due)?).as_secs() / 86400;
            let band = match days {
                ..=0 => &mut aging.current,
                1..=30 => &mut aging.days1_to30,
                31..=60 => &mut aging.days31_to60,
                61..=90 => &mut aging.days61_to90,
                _ => &mut aging.days91_plus,
            };
            *band = money(&currency, *band + balance)?;
            aging.total_outstanding = money(&currency, aging.total_outstanding + balance)?;
        }
        Ok(Currency {
            currency,
            opening_balance,
            closing_balance,
            entries,
            aging,
        })
    }
}

/// The host supplies its string collation (the same locale, ICU data and
/// options as JavaScript String.localeCompare). Equal keys remain stable.
/// Never use this comparator for identity or authorization.
pub fn build_client_statement_snapshot(
    mut input: StatementInput,
    compare: impl Fn(&str, &str) -> std::cmp::Ordering,
) -> Result<ClientStatementSnapshot> {
    let start = input.period_start;
    let end = input.period_end;
    for invoice in &mut input.invoices {
        if let Some(history) = &mut invoice.revisions {
            history.sort_by_key(|r| (r.recorded_at, r.id))
        }
    }
    let summaries = receipts::prepare(&input)?;
    let mut ledger = Ledger::default();
    for invoice in &input.invoices {
        let direct = summaries
            .direct
            .get(invoice.id.as_str())
            .map_or(&[][..], Vec::as_slice);
        invoice.post(start, end, direct, &mut ledger)?;
    }
    summaries.append(&mut ledger)?;
    let zone = TimeZone::get(input.time_zone.as_deref().unwrap_or("UTC")).unwrap_or(TimeZone::UTC);
    let mut currencies = ledger
        .buckets
        .into_iter()
        .map(|(code, b)| b.finish(code, start, end, &zone, &compare))
        .collect::<Result<Vec<_>>>()?;
    currencies.sort_by(|a, b| compare(&a.currency, &b.currency));
    Ok(ClientStatementSnapshot {
        version: 1,
        client: input.client,
        period: Period {
            start: iso(start),
            end: iso(end),
        },
        generated_at: iso(input.generated_at),
        currencies,
    })
}
