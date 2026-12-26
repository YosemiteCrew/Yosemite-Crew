use super::*;
use StatementError::ReceiptHistory;

pub(super) struct Summaries<'a> {
    pub direct: HashMap<&'a str, Vec<Movement>>,
    batches: Vec<(&'a Receipt, Vec<Movement>, bool)>,
}

pub(super) fn prepare(input: &StatementInput) -> Result<Summaries<'_>> {
    let mut owners = HashMap::new();
    let mut allocations: HashMap<_, Vec<_>> = HashMap::new();
    for invoice in &input.invoices {
        owners.insert(&invoice.id, invoice);
        for payment in &invoice.payments {
            if let Some(id) = payment.receipt_id.as_ref().filter(|s| !s.is_empty()) {
                allocations.entry(id).or_default().push((invoice, payment));
            }
        }
    }
    let mut summaries = Summaries {
        direct: HashMap::new(),
        batches: Vec::new(),
    };
    for r in &input.receipts {
        if owners
            .get(&r.invoice_id)
            .is_some_and(|i| !i.owns(r.captured_at))
        {
            continue;
        }
        let payments = allocations.get(&r.id).map_or(&[][..], Vec::as_slice);
        let direct = payments.is_empty()
            && money(&r.currency, r.allocated_amount)? == money(&r.currency, r.amount)?;
        let entries = r.movements(payments, direct)?;
        if direct {
            summaries
                .direct
                .entry(&r.invoice_id)
                .or_default()
                .extend(entries.iter().cloned())
        }
        summaries.batches.push((r, entries, direct));
    }
    Ok(summaries)
}
impl Summaries<'_> {
    pub fn append(self, ledger: &mut Ledger) -> Result<()> {
        for (receipt, entries, direct) in self.batches {
            let c = key(&receipt.currency);
            let bucket = ledger.bucket(&c);
            bucket.movements.extend(entries);
            if direct {
                let index = *bucket
                    .positions
                    .get(&receipt.invoice_id)
                    .ok_or(ReceiptHistory)?;
                let balance = &mut bucket.invoices[index].1;
                *balance = money(&c, *balance - receipt.allocated_amount)?.max(0.);
            }
        }
        Ok(())
    }
}
impl Receipt {
    fn movements(&self, payments: &[(&Invoice, &Payment)], direct: bool) -> Result<Vec<Movement>> {
        let c = key(&self.currency);
        let mut entries = vec![Movement::new(
            &self.invoice_id,
            format!("receipt:{}", self.id),
            self.captured_at,
            Kind::Receipt,
            Credit,
            self.amount,
            &c,
        )?];
        let mut refunds: Vec<_> = self.refunds.iter().collect();
        refunds.sort_by(|a, b| {
            a.occurred_at
                .cmp(&b.occurred_at)
                .then_with(|| a.cumulative_amount.total_cmp(&b.cumulative_amount))
        });
        let mut refunded = 0.;
        for r in refunds {
            let Some(amount) = r.amount else { continue };
            if key(&r.currency) != c
                || r.occurred_at < self.captured_at
                || !amount.is_finite()
                || amount <= 0.
            {
                return Err(ReceiptHistory);
            }
            let amount = money(&c, amount)?;
            if amount > 0. {
                entries.push(Movement::new(
                    &self.invoice_id,
                    format!("receipt-refund:{}", r.id),
                    r.occurred_at,
                    Kind::ReceiptRefund,
                    Debit,
                    amount,
                    &c,
                )?);
            }
            refunded = money(&c, refunded + amount)?;
        }
        if refunded > self.amount || money(&c, refunded)? != money(&c, self.refunded_amount)? {
            return Err(ReceiptHistory);
        }
        let mut allocated = 0.;
        for (invoice, p) in payments {
            if key(p.currency.as_deref().unwrap_or(&invoice.currency)) != c
                || p.at() < self.captured_at
            {
                return Err(ReceiptHistory);
            }
            allocated = money(&c, allocated + p.amount)?;
            entries.push(Movement::new(
                &invoice.id,
                format!("credit-allocation:{}", p.id),
                p.at(),
                Kind::CreditAllocation,
                Debit,
                p.amount,
                &c,
            )?);
            for r in &p.refunds {
                if key(r.currency.as_deref().unwrap_or(&c)) != c {
                    return Err(ReceiptHistory);
                }
                entries.push(Movement::new(
                    &invoice.id,
                    format!("credit-allocation-refund:{}", r.id),
                    r.created_at,
                    Kind::CreditAllocationRefund,
                    Credit,
                    r.amount,
                    &c,
                )?);
            }
        }
        if !direct && allocated != money(&c, self.allocated_amount)? {
            return Err(ReceiptHistory);
        }
        Ok(entries)
    }
}
