use super::*;

impl Payment {
    pub(super) fn at(&self) -> Timestamp {
        self.paid_at.unwrap_or(self.created_at)
    }
}
impl Invoice {
    fn version_at(&self, at: Timestamp) -> Option<&Revision> {
        let versions = self.revisions.as_ref()?;
        let index = versions.partition_point(|r| r.recorded_at <= at);
        index.checked_sub(1).map(|i| &versions[i])
    }
    pub(super) fn owns(&self, at: Timestamp) -> bool {
        if self
            .statement_organisation_id
            .as_deref()
            .unwrap_or_default()
            .is_empty()
            || self
                .statement_parent_id
                .as_deref()
                .unwrap_or_default()
                .is_empty()
        {
            return true;
        }
        // Cash can predate the first revision. Attribute it to the first recorded owner.
        self.version_at(at)
            .or_else(|| self.revisions.as_ref()?.first())
            .is_some_and(|r| {
                r.organisation_id == self.statement_organisation_id
                    && r.parent_id == self.statement_parent_id
            })
    }
    pub(super) fn currency_at(&self, at: Timestamp) -> String {
        key(self.version_at(at).map_or(&self.currency, |r| &r.currency))
    }
    pub(super) fn unique_deposits(&self) -> impl Iterator<Item = &Deposit> {
        let ids: HashSet<_> = self.payments.iter().map(|p| &p.id).collect();
        self.deposits.iter().filter(move |d| !ids.contains(&d.id))
    }
    fn payments_and_deposits(&self, entries: &mut Vec<Movement>) -> Result<()> {
        for p in &self.payments {
            if !self.owns(p.at()) {
                continue;
            }
            let c = p.currency.as_deref().unwrap_or(&self.currency);
            entries.push(Movement::new(
                &self.id,
                format!("payment:{}", p.id),
                p.at(),
                Kind::Payment,
                Credit,
                p.amount,
                c,
            )?);
            // Refunds follow the original payer even across a transfer.
            for r in &p.refunds {
                entries.push(Movement::new(
                    &self.id,
                    format!("refund:{}", r.id),
                    r.created_at,
                    Kind::Refund,
                    Debit,
                    r.amount,
                    r.currency.as_deref().unwrap_or(c),
                )?);
            }
        }
        let recorded = self
            .deposits
            .iter()
            .try_fold(0., |sum, d| money(&self.currency, sum + d.amount))?;
        if money(&self.currency, self.deposit_collected_amount - recorded)? > 0. {
            return Err(StatementError::DepositHistory);
        }
        for d in self.unique_deposits().filter(|d| self.owns(d.occurred_at)) {
            entries.push(Movement::new(
                &self.id,
                format!("payment:{}", d.id),
                d.occurred_at,
                Kind::Payment,
                Credit,
                d.amount,
                &self.currency_at(d.occurred_at),
            )?);
        }
        Ok(())
    }
    fn notes(&self, terminal: &[Timestamp], entries: &mut Vec<Movement>) -> Result<()> {
        for n in &self.credit_notes {
            if !self.owns(n.created_at) {
                continue;
            }
            let c = self.currency_at(n.created_at);
            entries.push(Movement::new(
                &self.id,
                format!("credit-note:{}", n.id),
                n.created_at,
                Kind::CreditNote,
                Credit,
                n.amount,
                &c,
            )?);
            let closed = terminal
                .get(terminal.partition_point(|at| *at < n.created_at))
                .copied();
            if let Some(at) = closed.into_iter().chain(n.voided_at).min() {
                entries.push(Movement::new(
                    &self.id,
                    format!("credit-note-void:{}", n.id),
                    at,
                    Kind::CreditNoteVoid,
                    Debit,
                    n.amount,
                    &c,
                )?);
            }
        }
        Ok(())
    }
    pub(super) fn post(
        &self,
        start: Timestamp,
        end: Timestamp,
        direct: &[Movement],
        ledger: &mut Ledger,
    ) -> Result<()> {
        let mut charges = self.charges(start, end, direct)?;
        self.payments_and_deposits(&mut charges.entries)?;
        self.notes(&charges.terminal, &mut charges.entries)?;
        for (code, _) in &charges.due {
            ledger.bucket(code);
        }
        let mut balances: BTreeMap<_, _> = charges
            .due
            .into_iter()
            .map(|(c, due)| (c, (due, 0.)))
            .collect();
        for m in charges.entries {
            let (_, balance) = balances.entry(m.currency.clone()).or_insert((end, 0.));
            if m.at <= end {
                *balance = money(&m.currency, *balance + m.signed())?
            }
            ledger.bucket(&m.currency).movements.push(m);
        }
        for (code, (due, balance)) in balances {
            ledger.bucket(&code).record(&self.id, due, balance.max(0.));
        }
        Ok(())
    }
}
