use super::*;
const ALLOCATION: LoadError = Public(409, "A payment is missing its dated allocation history.");
const DEPOSIT: LoadError = Public(409, "A deposit is missing its dated payment history.");
type Reference = (String, String, String);

impl Account {
    pub(super) fn journal(
        &mut self,
        tx: &mut Transaction<'_>,
        org: &str,
        end: NaiveDateTime,
        cutoff: Timestamp,
    ) -> Read<Vec<Receipt>> {
        let ids: Vec<_> = self.positions.keys().cloned().collect();
        // An allocation is scoped by the TARGET invoice and source practice.
        // Its receipt may be out of period or captured for a different invoice.
        let allocations = self.budget.charge(tx.query(
            r#"SELECT a."paymentId",a."receiptId",a."invoiceId",a.amount,a."appliedAt"
        FROM "ProviderReceiptAllocation" a JOIN "ProviderReceipt" r ON r.id=a."receiptId"
        WHERE r."organisationId"=$1 AND a."invoiceId"=ANY($2) LIMIT $3"#,
            &[&org, &ids, &self.budget.limit()],
        )?)?;
        let captures = self.budget.charge(tx.query(
            r#"SELECT id,"invoiceId",provider::text AS source,"paymentRef",amount,currency,"capturedAt","allocatedAmount","refundedAmount"
        FROM "ProviderReceipt" WHERE "organisationId"=$1 AND "invoiceId"=ANY($2) AND "capturedAt"<=$3 LIMIT $4"#,
            &[&org, &ids, &end, &self.budget.limit()],
        )?)?;
        let mut receipts = Vec::new();
        let mut positions = HashMap::new();
        let mut references: HashMap<Reference, Vec<String>> = HashMap::new();
        for r in captures {
            let id: String = field(&r, "id")?;
            let invoice_id: String = field(&r, "invoiceId")?;
            positions.insert(id.clone(), receipts.len());
            references
                .entry((
                    invoice_id.clone(),
                    field(&r, "source")?,
                    field(&r, "paymentRef")?,
                ))
                .or_default()
                .push(id.clone());
            receipts.push(Receipt {
                id,
                invoice_id,
                currency: field(&r, "currency")?,
                amount: number(&r, "amount")?,
                allocated_amount: number(&r, "allocatedAmount")?,
                refunded_amount: number(&r, "refundedAmount")?,
                captured_at: date(&r, "capturedAt")?,
                refunds: vec![],
            });
        }
        let receipt_ids: Vec<_> = positions.keys().collect();
        let refunds = self.budget.charge(tx.query(
            r#"SELECT id,"receiptId","cumulativeAmount",amount,currency,"occurredAt" FROM "ProviderReceiptRefund"
        WHERE "receiptId"=ANY($1) LIMIT $2"#,
            &[&receipt_ids, &self.budget.limit()],
        )?)?;
        let returned = !refunds.is_empty()
            || self
                .invoices
                .iter()
                .flat_map(|i| &i.payments)
                .flat_map(|p| &p.refunds)
                .any(|r| r.created_at <= cutoff);
        for r in refunds {
            let index = positions[&field::<String>(&r, "receiptId")?];
            receipts[index].refunds.push(ReceiptRefund {
                id: field(&r, "id")?,
                cumulative_amount: number(&r, "cumulativeAmount")?,
                amount: field(&r, "amount")?,
                currency: field(&r, "currency")?,
                occurred_at: date(&r, "occurredAt")?,
            });
        }
        self.deposits(tx, org)?;
        self.apply(allocations, &positions, &references)?;
        if returned {
            let closes = tx.query(
                r#"SELECT DISTINCT "invoiceId" FROM "InvoiceRevision"
            WHERE "invoiceId"=ANY($1) AND status='REFUNDED' AND "recordedAt">$2"#,
                &[&ids, &end],
            )?;
            for r in closes {
                self.invoices[self.positions[&field::<String>(&r, "invoiceId")?]]
                    .refund_closes_later = true;
            }
        }
        Ok(receipts)
    }

    fn apply(
        &mut self,
        allocations: Vec<Row>,
        positions: &HashMap<String, usize>,
        references: &HashMap<Reference, Vec<String>>,
    ) -> Read<()> {
        let mut applied = HashSet::new();
        for r in allocations {
            let amount = number(&r, "amount")?;
            let id: Option<String> = field(&r, "paymentId")?;
            let at = optional(&r, "appliedAt")?;
            if amount == 0. && id.as_deref().unwrap_or_default().is_empty() && at.is_none() {
                continue;
            }
            let id = id.ok_or(ALLOCATION)?;
            let &(i, p) = self.payments.get(&id).ok_or(ALLOCATION)?;
            let invoice = &mut self.invoices[i];
            let payment = &mut invoice.payments[p];
            if invoice.id != field::<String>(&r, "invoiceId")?
                || amount != payment.amount
                || !applied.insert(id)
            {
                return Err(ALLOCATION);
            }
            payment.paid_at = Some(at.ok_or(ALLOCATION)?);
            let receipt: String = field(&r, "receiptId")?;
            if positions.contains_key(&receipt) {
                payment.receipt_id = Some(receipt)
            }
        }
        for invoice in &mut self.invoices {
            for p in &mut invoice.payments {
                let (provider, reference) = &self.references[&p.id];
                if let Some(reference) = reference
                    && let Some(matches) =
                        references.get(&(invoice.id.clone(), provider.clone(), reference.clone()))
                {
                    for id in matches {
                        if p.receipt_id.as_ref().is_some_and(|r| r != id) {
                            return Err(Public(409, "A payment matches more than one receipt."));
                        }
                        p.receipt_id = Some(id.clone());
                    }
                }
            }
        }
        Ok(())
    }

    fn deposits(&mut self, tx: &mut Transaction<'_>, org: &str) -> Read<()> {
        let ids: Vec<_> = self
            .invoices
            .iter()
            .filter(|i| i.deposit_collected_amount > 0.)
            .map(|i| &i.id)
            .collect();
        if ids.is_empty() {
            return Ok(());
        }
        let events = self.budget.charge(tx.query(
            r#"SELECT "entityId","occurredAt",payload FROM "FinanceEvents"
        WHERE "organisationId"=$1 AND "eventType"='PAYMENT_SUCCEEDED' AND "entityType"='PAYMENT'
        AND jsonb_typeof(payload->'invoiceId')='string' AND payload->>'invoiceId'=ANY($2) LIMIT $3"#,
            &[&org, &ids, &self.budget.limit()],
        )?)?;
        let mut seen = HashMap::new();
        for r in events {
            let id: String = field(&r, "entityId")?;
            let occurred_at = date(&r, "occurredAt")?;
            let payload: Value = field(&r, "payload")?;
            let invoice_id = text(&payload["invoiceId"])?;
            let payment = text(&payload["paymentId"])?;
            let currency = key(text(&payload["currency"])?);
            let total = payload["amount"].as_f64().ok_or(DEPOSIT)?;
            let channel = &payload["settlementChannel"];
            if id.is_empty()
                || currency.is_empty()
                || total <= 0.
                || !(channel.is_null() || channel.is_string())
            {
                return Err(DEPOSIT);
            }
            let amount = match payload.get("depositAppliedAmount") {
                Some(n) => n.as_f64().ok_or(DEPOSIT)?,
                None if channel == "DEPOSIT" => total,
                None => 0.,
            };
            if amount == 0. {
                continue;
            }
            let i = self.positions[invoice_id];
            let invoice = &mut self.invoices[i];
            if amount < 0.
                || amount > total
                || id != payment
                || currency != invoice.currency_at(occurred_at)
            {
                return Err(DEPOSIT);
            }
            if let Some(previous) = seen.insert((i, id.clone()), (amount, occurred_at)) {
                if previous != (amount, occurred_at) {
                    return Err(DEPOSIT);
                }
            } else {
                invoice.deposits.push(Deposit {
                    id,
                    amount,
                    occurred_at,
                })
            }
        }
        Ok(())
    }
}
fn text(v: &Value) -> Read<&str> {
    v.as_str().filter(|s| !s.is_empty()).ok_or(DEPOSIT)
}
