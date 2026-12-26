//! Record an invoice refund after the provider event and practice have been verified.
use chrono::{NaiveDateTime, SecondsFormat};
use postgres::{Client, IsolationLevel, Transaction};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub struct Movement<'a> {
    pub id: &'a str,
    pub amount: f64,
    pub occurred_at: NaiveDateTime,
}

/// Provider amounts are in the invoice's major currency units. Individual
/// movements, when supplied, are the complete, reconciled, oldest-first list.
pub struct Refund<'a> {
    pub invoice_id: Option<&'a str>,
    pub payment_intent_id: Option<&'a str>,
    pub charge_id: Option<&'a str>,
    pub amount: f64,
    pub currency: &'a str,
    pub reason: Option<&'a str>,
    pub occurred_at: Option<NaiveDateTime>,
    pub movements: &'a [Movement<'a>],
}

#[derive(Serialize)]
#[serde(tag = "action", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Outcome {
    NoInvoice,
    AlreadyRefunded { invoice: Value },
    Refunded { invoice: Value },
}

#[derive(Debug)]
pub enum Error {
    Invalid,
    Storage(postgres::Error),
}

impl From<postgres::Error> for Error {
    fn from(error: postgres::Error) -> Self {
        Self::Storage(error)
    }
}
type Result<T> = std::result::Result<T, Error>;

fn invoice_id(tx: &mut Transaction<'_>, refund: &Refund<'_>) -> Result<Option<String>> {
    if let Some(id) = refund.invoice_id.filter(|s| !s.is_empty()) {
        return Ok(Some(id.into()));
    }
    let Some(intent) = refund.payment_intent_id.filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let row = tx.query_one(
        r#"SELECT coalesce(
               (SELECT "invoiceId" FROM "PaymentAttempt" WHERE "providerPaymentIntentId"=$1 LIMIT 1),
               (SELECT "invoiceId" FROM "Payment" WHERE "providerPaymentId"=$1 LIMIT 1))"#,
        &[&intent],
    )?;
    Ok(row.try_get(0)?)
}

fn date_revision(tx: &mut Transaction<'_>, invoice: &str, at: NaiveDateTime) -> Result<()> {
    // Keep each refund after earlier amendments and reassignments.
    // Invoices without a refund revision need no date adjustment.
    tx.query_one(
        r#"WITH target AS (
               SELECT id FROM "InvoiceRevision" WHERE "invoiceId"=$1
               AND status='REFUNDED' ORDER BY id DESC LIMIT 1
           ), changed AS (
               UPDATE "InvoiceRevision" r SET "recordedAt"=GREATEST($2,
                   (SELECT max(p."recordedAt") FROM "InvoiceRevision" p
                    WHERE p."invoiceId"=$1 AND p.id<r.id))
               FROM target WHERE r.id=target.id RETURNING r.id
           )
           SELECT 1 WHERE NOT EXISTS (SELECT FROM target) OR EXISTS (SELECT FROM changed)"#,
        &[&invoice, &at],
    )?;
    Ok(())
}

fn one(count: u64) -> Result<()> {
    if count == 1 {
        Ok(())
    } else {
        Err(Error::Invalid)
    }
}

/// Replace the earlier cumulative row as soon as the exact movements arrive.
fn reconcile(
    tx: &mut Transaction<'_>,
    invoice: &str,
    payment: &str,
    refund: &Refund<'_>,
    seen: &mut HashSet<Option<String>>,
) -> Result<bool> {
    let Some(first) = refund.movements.first() else {
        return Ok(false);
    };
    let mut aggregate = None;
    for prior in tx.query(
        r#"SELECT id, "providerRefundId", amount FROM "Refund"
           WHERE "paymentId"=$1 AND status='SUCCEEDED'"#,
        &[&payment],
    )? {
        let id: Option<String> = prior.try_get(1)?;
        if id.as_deref() == refund.charge_id {
            aggregate = Some((prior.try_get::<_, String>(0)?, prior.try_get::<_, f64>(2)?));
        }
        seen.insert(id);
    }
    if let Some((id, amount)) = aggregate {
        if amount > refund.amount {
            return Ok(true);
        }
        one(tx.execute(
            r#"UPDATE "Refund" SET "providerRefundId"=$2,amount=$3,"createdAt"=$4,
                  "updatedAt"=statement_timestamp() AT TIME ZONE 'UTC'
               WHERE id=$1 AND "paymentId"=$5"#,
            &[&id, &first.id, &first.amount, &first.occurred_at, &payment],
        )?)?;
        seen.insert(Some(first.id.into()));
        date_revision(tx, invoice, first.occurred_at)?;
    }
    Ok(false)
}

fn record(
    tx: &mut Transaction<'_>,
    invoice: &str,
    refund: &Refund<'_>,
    replay: bool,
) -> Result<bool> {
    let intent = refund.payment_intent_id.filter(|v| !v.is_empty());
    let Some(row) = tx.query_opt(
        r#"SELECT id FROM "Payment"
           WHERE "invoiceId"=$1 AND ($2::text IS NULL OR "providerPaymentId"=$2)
           ORDER BY "createdAt" DESC LIMIT 1 FOR UPDATE"#,
        &[&invoice, &intent],
    )?
    else {
        return Ok(false);
    };
    let payment: String = row.try_get(0)?;
    let mut seen = HashSet::new();
    if reconcile(tx, invoice, &payment, refund, &mut seen)? {
        return Ok(true);
    }
    let payload = json!({
        "source":"finance.markInvoiceRefundedFromWebhook","invoiceId":invoice,
        "paymentIntentId":refund.payment_intent_id,"chargeId":refund.charge_id,
    });
    let aggregate = refund.movements.is_empty().then_some((
        refund.charge_id,
        refund.amount,
        refund.occurred_at,
    ));
    let events = refund
        .movements
        .iter()
        .map(|event| (Some(event.id), event.amount, Some(event.occurred_at)));
    for (id, amount, at) in events.chain(aggregate) {
        if !seen.insert(id.map(String::from)) {
            continue;
        }
        one(tx.execute(
            r#"INSERT INTO "Refund"(id,"paymentId",provider,"providerRefundId",amount,currency,status,
                   reason,"rawProviderPayload","createdAt","updatedAt")
              SELECT gen_random_uuid()::text,id,provider,$2,$3,$4,'SUCCEEDED',$5,$6,
                  COALESCE($7,CURRENT_TIMESTAMP AT TIME ZONE 'UTC'),statement_timestamp() AT TIME ZONE 'UTC'
              FROM "Payment" WHERE id=$1"#,
            &[&payment,&id,&amount,&refund.currency,&refund.reason,&payload,&at],
        )?)?;
    }
    if !replay {
        one(tx.execute(
            r#"UPDATE "Payment" SET status='REFUNDED',"updatedAt"=statement_timestamp() AT TIME ZONE 'UTC' WHERE id=$1"#,
            &[&payment],
        )?)?;
    }
    Ok(false)
}

fn iso(at: NaiveDateTime) -> String {
    at.and_utc().to_rfc3339_opts(SecondsFormat::Millis, true)
}

// Return the same invoice fields on first delivery and replay.
const INVOICE_FIELDS: &[&str] = &[
    "id",
    "parentId",
    "patientId",
    "organisationId",
    "appointmentId",
    "estimateId",
    "providerPaymentIntentId",
    "items",
    "subtotal",
    "discountTotal",
    "invoiceDiscountType",
    "invoiceDiscountValue",
    "invoiceDiscountTotal",
    "taxTotal",
    "taxPercent",
    "taxProvider",
    "totalAmount",
    "currency",
    "paymentCollectionMethod",
    "billingCollectionMode",
    "visitBillingStage",
    "readyForBillingAt",
    "readyForBillingActorId",
    "depositTargetAmount",
    "depositCollectedAmount",
    "status",
    "metadata",
    "paidAt",
    "finalizedAt",
    "dueAt",
    "collectionsReviewedAt",
    "collectionsReviewedBy",
    "createdAt",
    "updatedAt",
];

fn invoice_value(row: &postgres::Row) -> Result<Value> {
    let mut invoice: Value = row.try_get("invoice")?;
    invoice
        .as_object_mut()
        .ok_or(Error::Invalid)?
        .retain(|key, _| INVOICE_FIELDS.contains(&key.as_str()));
    for key in [
        "paidAt",
        "createdAt",
        "updatedAt",
        "finalizedAt",
        "dueAt",
        "readyForBillingAt",
        "collectionsReviewedAt",
    ] {
        if let Some(Value::String(field)) = invoice.get_mut(key) {
            *field = iso(field.parse().map_err(|_| Error::Invalid)?);
        }
    }
    Ok(invoice)
}

fn apply(tx: &mut Transaction<'_>, practice: Option<&str>, refund: &Refund<'_>) -> Result<Outcome> {
    let Some(id) = invoice_id(tx, refund)? else {
        return Ok(Outcome::NoInvoice);
    };
    tx.query_one(
        "SELECT pg_advisory_xact_lock(hashtext($1))",
        &[&format!("invoice-payment:{id}")],
    )?;
    let Some(row) = tx.query_opt(
        r#"SELECT to_jsonb(i) AS invoice, statement_timestamp() AT TIME ZONE 'UTC' AS received
           FROM "Invoice" i WHERE i.id=$1 AND "organisationId" IS NOT DISTINCT FROM $2 FOR UPDATE"#,
        &[&id, &practice],
    )?
    else {
        return Ok(Outcome::NoInvoice);
    };
    let mut invoice = invoice_value(&row)?;
    let replay = invoice["status"] == "REFUNDED";
    if replay && refund.movements.is_empty() {
        return Ok(Outcome::AlreadyRefunded { invoice });
    }
    if record(tx, &id, refund, replay)? || replay {
        return Ok(Outcome::AlreadyRefunded { invoice });
    }
    let mut metadata = match invoice["metadata"].take() {
        Value::Object(object) => object,
        Value::Null => Map::new(),
        _ => return Err(Error::Invalid),
    };
    for (key, value) in [
        ("refundId", refund.charge_id),
        ("cancellationReason", refund.reason),
    ] {
        match value {
            Some(text) => {
                metadata.insert(key.into(), Value::String(text.into()));
            }
            None => {
                metadata.remove(key);
            }
        }
    }
    metadata.insert("amount".into(), json!(refund.amount));
    metadata.insert(
        "refundDate".into(),
        Value::String(iso(refund.occurred_at.unwrap_or(row.try_get("received")?))),
    );
    let updated = tx.query_one(
        r#"UPDATE "Invoice" i SET status='REFUNDED', metadata=$2,"updatedAt"=statement_timestamp() AT TIME ZONE 'UTC'
           WHERE i.id=$1 RETURNING to_jsonb(i) AS invoice"#,
        &[&id,&Value::Object(metadata)],
    )?;
    if let Some(at) = refund.occurred_at {
        date_revision(tx, &id, at)?;
    }
    Ok(Outcome::Refunded {
        invoice: invoice_value(&updated)?,
    })
}

/// None selects an unassigned invoice only. A transaction waiting behind
/// a concurrent delivery must read its committed status after taking the lock.
pub fn record_refund(
    client: &mut Client,
    practice: Option<&str>,
    refund: &Refund<'_>,
) -> Result<Outcome> {
    if !refund.amount.is_finite()
        || refund.amount < 0.
        || refund
            .movements
            .iter()
            .any(|m| !m.amount.is_finite() || m.amount < 0.)
    {
        return Err(Error::Invalid);
    }
    let mut tx = client
        .build_transaction()
        .isolation_level(IsolationLevel::ReadCommitted)
        .start()?;
    let outcome = apply(&mut tx, practice, refund)?;
    tx.commit()?;
    Ok(outcome)
}
