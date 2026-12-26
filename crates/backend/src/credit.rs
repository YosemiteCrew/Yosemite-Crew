//! Read-only account credit and allocation previews. The host supplies an
//! authorized account, a consistent transaction and the verified locale order.
use crate::pricing::{Payment, PricingError, Refund, get_net_payment_amount, round_money};
use chrono::{NaiveDateTime, SecondsFormat};
use postgres::Transaction;
use serde::{Serialize, Serializer};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
};

type Compare<'a> = dyn Fn(&str, &str) -> Ordering + 'a;
#[derive(Debug)]
pub enum Error {
    Storage(postgres::Error),
    Pricing(PricingError),
}
impl From<postgres::Error> for Error {
    fn from(e: postgres::Error) -> Self {
        Self::Storage(e)
    }
}
impl From<PricingError> for Error {
    fn from(e: PricingError) -> Self {
        Self::Pricing(e)
    }
}
type Result<T> = std::result::Result<T, Error>;

fn iso<S: Serializer>(at: &NaiveDateTime, s: S) -> std::result::Result<S::Ok, S::Error> {
    s.serialize_str(&at.and_utc().to_rfc3339_opts(SecondsFormat::Millis, true))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Credit {
    pub receipt_id: String,
    pub version: i32,
    #[serde(serialize_with = "iso")]
    pub captured_at: NaiveDateTime,
    pub available_credit: f64,
}
pub struct Debt {
    pub invoice_id: String,
    pub due_at: NaiveDateTime,
    pub balance: f64,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Allocation {
    pub receipt_id: String,
    pub invoice_id: String,
    pub amount: f64,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub currency: String,
    pub available_credit: f64,
    pub proposed_amount: f64,
    pub residual_credit: f64,
    pub outstanding_before: f64,
    pub outstanding_after: f64,
    pub lines: Vec<Allocation>,
    pub credits: Vec<Credit>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    pub receipt_id: String,
    pub provider: String,
    pub payment_ref: String,
    pub invoice_id: String,
    #[serde(serialize_with = "iso")]
    pub captured_at: NaiveDateTime,
    pub available_credit: f64,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountCredit {
    pub currency: String,
    pub available_credit: f64,
    pub lines: Vec<Line>,
}

pub struct Receipt {
    pub id: String,
    pub invoice_id: Option<String>,
    pub provider: String,
    pub payment_ref: String,
    pub merchant: String,
    pub version: i32,
    pub captured_at: NaiveDateTime,
    pub currency: String,
    pub amount: f64,
    pub refunded: f64,
    pub allocated: f64,
}

fn positive(n: f64) -> f64 {
    if n < 0.0 { 0.0 } else { n }
}
impl Receipt {
    fn residual(&self) -> Result<f64> {
        Ok(round_money(
            positive(self.amount - self.refunded - self.allocated),
            Some(&self.currency),
        )?)
    }
}

// Keep insertion order even when the host collator treats two keys as equal.
fn group<T>(groups: &mut Vec<(String, Vec<T>)>, key: String, item: T) {
    if let Some((_, items)) = groups.iter_mut().find(|(k, _)| *k == key) {
        items.push(item)
    } else {
        groups.push((key, vec![item]))
    }
}

pub fn summarise_client_credit(
    receipts: Vec<Receipt>,
    cmp: &Compare<'_>,
) -> Result<Vec<AccountCredit>> {
    let mut groups = vec![];
    for r in receipts {
        let Some(invoice_id) = r.invoice_id.as_ref().filter(|id| !id.is_empty()) else {
            continue;
        };
        let available_credit = r.residual()?;
        if available_credit > 0.0 {
            group(
                &mut groups,
                r.currency,
                Line {
                    receipt_id: r.id,
                    provider: r.provider,
                    payment_ref: r.payment_ref,
                    invoice_id: invoice_id.clone(),
                    captured_at: r.captured_at,
                    available_credit,
                },
            );
        }
    }
    groups.sort_by(|a, b| cmp(&a.0, &b.0));
    groups
        .into_iter()
        .map(|(currency, mut lines)| {
            let available_credit = round_money(
                lines.iter().map(|l| l.available_credit).sum(),
                Some(&currency),
            )?;
            lines.sort_by(|a, b| {
                b.captured_at
                    .cmp(&a.captured_at)
                    .then_with(|| cmp(&b.receipt_id, &a.receipt_id))
            });
            Ok(AccountCredit {
                currency,
                available_credit,
                lines,
            })
        })
        .collect()
}

// Match the journal's legacy preview key exactly.
fn pair(receipt: &str, invoice: &str) -> String {
    format!("{receipt}:{invoice}")
}

/// Allocate oldest money to oldest debt. Existing keys use receiptId:invoiceId.
/// Sort borrowed views so the original credit list remains in read order.
pub fn plan_client_allocation(
    credits: &[Credit],
    debts: &[Debt],
    pairs: &HashSet<String>,
    currency: Option<&str>,
    cmp: &Compare<'_>,
) -> Result<Vec<Allocation>> {
    let mut remaining: HashMap<_, _> = credits
        .iter()
        .map(|c| (&c.receipt_id, c.available_credit))
        .collect();
    let mut ordered: Vec<_> = credits.iter().collect();
    ordered.sort_by(|a, b| {
        a.captured_at
            .cmp(&b.captured_at)
            .then_with(|| cmp(&a.receipt_id, &b.receipt_id))
    });
    let mut due: Vec<_> = debts.iter().collect();
    due.sort_by(|a, b| {
        a.due_at
            .cmp(&b.due_at)
            .then_with(|| cmp(&a.invoice_id, &b.invoice_id))
    });
    let mut lines = vec![];
    for d in due {
        let mut owed = d.balance;
        for c in &ordered {
            if owed <= 0.0 {
                break;
            }
            if pairs.contains(&pair(&c.receipt_id, &d.invoice_id)) {
                continue;
            }
            let available = remaining[&c.receipt_id];
            let amount = round_money(available.min(owed), currency)?;
            if amount <= 0.0 {
                continue;
            }
            lines.push(Allocation {
                receipt_id: c.receipt_id.clone(),
                invoice_id: d.invoice_id.clone(),
                amount,
            });
            remaining.insert(&c.receipt_id, round_money(available - amount, currency)?);
            owed = round_money(owed - amount, currency)?;
        }
    }
    Ok(lines)
}

fn receipts(tx: &mut Transaction<'_>, org: &str, ids: &[String]) -> Result<Vec<Receipt>> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    tx.query(
        r#"SELECT id,"invoiceId",provider::text,"paymentRef","merchantAccountRef",version,
 "capturedAt",currency,amount,"refundedAmount","allocatedAmount" FROM "ProviderReceipt"
 WHERE "organisationId"=$1 AND "invoiceId"=ANY($2)"#,
        &[&org, &ids],
    )?
    .into_iter()
    .map(|r| {
        Ok(Receipt {
            id: r.try_get(0)?,
            invoice_id: r.try_get(1)?,
            provider: r.try_get(2)?,
            payment_ref: r.try_get(3)?,
            merchant: r.try_get(4)?,
            version: r.try_get(5)?,
            captured_at: r.try_get(6)?,
            currency: r.try_get(7)?,
            amount: r.try_get(8)?,
            refunded: r.try_get(9)?,
            allocated: r.try_get(10)?,
        })
    })
    .collect()
}

/// All residuals attributed to this account, including other merchants.
/// Currency spelling and case are significant for this read.
pub fn get_account_credit(
    tx: &mut Transaction<'_>,
    org: &str,
    parent: &str,
    cmp: &Compare<'_>,
) -> Result<Vec<AccountCredit>> {
    let ids = tx
        .query(
            r#"SELECT id FROM "Invoice" WHERE "organisationId"=$1 AND "parentId"=$2"#,
            &[&org, &parent],
        )?
        .iter()
        .map(|r| r.try_get(0))
        .collect::<std::result::Result<Vec<String>, _>>()?;
    summarise_client_credit(receipts(tx, org, &ids)?, cmp)
}

fn key(code: &str) -> String {
    code.trim_matches(yc_shared::ecma_whitespace).to_lowercase()
}

struct Invoice {
    id: String,
    currency: String,
    total: f64,
    deposit: f64,
    due: NaiveDateTime,
}
fn balances(tx: &mut Transaction<'_>, open: Vec<Invoice>) -> Result<HashMap<String, Vec<Debt>>> {
    let mut buckets = HashMap::new();
    if open.is_empty() {
        return Ok(buckets);
    }
    let codes: HashMap<_, _> = open.iter().map(|i| (&i.id, i.currency.as_str())).collect();
    let ids: Vec<_> = open.iter().map(|i| &i.id).collect();
    let mut paid = HashMap::<String, f64>::new();
    for r in tx.query(
        r#"SELECT p."invoiceId",p.amount,ARRAY(
 SELECT amount FROM "Refund" WHERE "paymentId"=p.id AND status='SUCCEEDED')
 FROM "Payment" p WHERE p."invoiceId"=ANY($1)
 AND p.status IN ('SUCCEEDED','PARTIALLY_REFUNDED','REFUNDED')"#,
        &[&ids],
    )? {
        let id: String = r.try_get(0)?;
        let refunds = r
            .try_get::<_, Vec<f64>>(2)?
            .into_iter()
            .map(|amount| Refund {
                amount,
                status: "SUCCEEDED".into(),
            })
            .collect();
        let payment = Payment {
            amount: r.try_get(1)?,
            refunds: Some(refunds),
        };
        let net = get_net_payment_amount(&payment, Some(codes[&id]))?;
        *paid.entry(id).or_default() += net;
    }
    let mut notes = HashMap::<String, f64>::new();
    for r in tx.query(
        r#"SELECT "invoiceId", amount FROM "CreditNote"
           WHERE "invoiceId"=ANY($1) AND status='ISSUED'"#,
        &[&ids],
    )? {
        *notes.entry(r.try_get(0)?).or_default() += r.try_get::<_, f64>(1)?;
    }
    for i in open {
        let money = |v| round_money(v, Some(&i.currency));
        let received = money(paid.remove(&i.id).unwrap_or_default())?;
        let credited = money(notes.remove(&i.id).unwrap_or_default())?;
        // A collected deposit may already be included in the payment journal.
        let effective = money(received.max(money(i.deposit)?))?;
        let balance = money(positive(i.total - effective - credited))?;
        buckets
            .entry(key(&i.currency))
            .or_insert_with(Vec::new)
            .push(Debt {
                invoice_id: i.id,
                due_at: i.due,
                balance,
            });
    }
    Ok(buckets)
}

/// Only platform and practice captures are spendable. Preserve their read
/// order and versions in the preview, even if no line draws on them.
pub fn propose_allocation(
    tx: &mut Transaction<'_>,
    org: &str,
    parent: &str,
    cmp: &Compare<'_>,
) -> Result<Vec<Proposal>> {
    let mut ids = vec![];
    let mut open = vec![];
    for r in tx.query(
        r#"SELECT id,currency,"totalAmount","depositCollectedAmount",
 COALESCE("dueAt","finalizedAt","createdAt"),status NOT IN ('CANCELLED','REFUNDED')
 FROM "Invoice" WHERE "organisationId"=$1 AND "parentId"=$2"#,
        &[&org, &parent],
    )? {
        let id: String = r.try_get(0)?;
        if r.try_get(5)? {
            open.push(Invoice {
                id: id.clone(),
                currency: r.try_get(1)?,
                total: r.try_get(2)?,
                deposit: r.try_get(3)?,
                due: r.try_get(4)?,
            })
        }
        ids.push(id);
    }
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let merchant = tx
        .query_opt(
            r#"SELECT "stripeAccountId" FROM "Organization" WHERE id=$1"#,
            &[&org],
        )?
        .map(|r| r.try_get::<_, Option<String>>(0))
        .transpose()?
        .flatten();
    let mut groups = vec![];
    let mut spendable = vec![];
    for r in receipts(tx, org, &ids)? {
        if r.merchant != "PLATFORM" && merchant.as_ref() != Some(&r.merchant) {
            continue;
        }
        let available_credit = r.residual()?;
        if available_credit > 0.0 {
            spendable.push(r.id.clone());
            group(
                &mut groups,
                key(&r.currency),
                Credit {
                    receipt_id: r.id,
                    version: r.version,
                    captured_at: r.captured_at,
                    available_credit,
                },
            );
        }
    }
    if spendable.is_empty() {
        return Ok(vec![]);
    }
    let mut debts = balances(tx, open)?;
    let mut pairs = HashSet::new();
    for r in tx.query(
        r#"SELECT "receiptId","invoiceId" FROM "ProviderReceiptAllocation"
           WHERE "receiptId"=ANY($1)"#,
        &[&spendable],
    )? {
        pairs.insert(pair(r.try_get(0)?, r.try_get(1)?));
    }
    groups.sort_by(|a, b| cmp(&a.0, &b.0));
    groups
        .into_iter()
        .map(|(currency, credits)| {
            let debt = debts.remove(&currency).unwrap_or_default();
            let lines = plan_client_allocation(&credits, &debt, &pairs, Some(&currency), cmp)?;
            let money = |v| round_money(v, Some(&currency));
            let available_credit = money(credits.iter().map(|c| c.available_credit).sum())?;
            let outstanding_before = money(debt.iter().map(|d| d.balance).sum())?;
            let proposed_amount = money(lines.iter().map(|l| l.amount).sum())?;
            Ok(Proposal {
                residual_credit: money(available_credit - proposed_amount)?,
                outstanding_after: money(outstanding_before - proposed_amount)?,
                currency,
                available_credit,
                proposed_amount,
                outstanding_before,
                lines,
                credits,
            })
        })
        .collect()
}
