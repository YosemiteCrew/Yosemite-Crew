use super::*;

#[derive(Default)]
pub(super) struct Charges {
    pub entries: Vec<Movement>,
    pub due: Vec<(String, Timestamp)>,
    pub terminal: Vec<Timestamp>,
    previous: Option<(String, f64)>,
}

struct Change<'a> {
    revision: &'a Revision,
    at: Timestamp,
    total: f64,
    terminal: bool,
    refund: Option<&'a str>,
}

impl Charges {
    fn apply(&mut self, invoice: &Invoice, change: Change<'_>) -> Result<()> {
        let Change {
            revision: r,
            at,
            total,
            terminal,
            refund,
        } = change;
        let baseline = refund.is_none() && r.baseline;
        if terminal {
            self.terminal.push(at)
        }
        if !terminal
            && !baseline
            && r.finalized_at.is_none()
            && !matches!(
                r.status.as_str(),
                "PAID" | "PARTIALLY_REFUNDED" | "REFUNDED"
            )
        {
            return Ok(());
        }
        let code = key(&r.currency);
        let mut before = 0.;
        if let Some((old, value)) = self.previous.take() {
            if old == code {
                before = value
            } else if value != 0. {
                let mut entry = Movement::new(
                    &invoice.id,
                    format!("invoice:{}:revision:{}:previous", invoice.id, r.id),
                    at,
                    Kind::Invoice,
                    Credit,
                    value,
                    &old,
                )?;
                entry.revision = Some(r.id);
                self.entries.push(entry);
            }
        }
        let amount = if terminal || !invoice.owns(at) {
            0.
        } else {
            money(&code, total)?
        };
        let delta = money(&code, amount - before)?;
        if delta != 0. {
            let suffix = match refund.filter(|s| !s.is_empty()) {
                Some(id) => format!("refund:{id}"),
                None => format!("revision:{}", r.id),
            };
            let mut entry = Movement::new(
                &invoice.id,
                format!("invoice:{}:{suffix}", invoice.id),
                at,
                Kind::Invoice,
                if delta < 0. { Credit } else { Debit },
                delta.abs(),
                &code,
            )?;
            entry.revision = Some(r.id);
            entry.opening_only = baseline;
            self.entries.push(entry);
        }
        self.due.push((code.clone(), r.due_at.unwrap_or(at)));
        self.previous = Some((code, amount));
        Ok(())
    }
}

struct Return<'a> {
    id: &'a str,
    at: Timestamp,
    amount: f64,
    code: String,
}
type Totals = HashMap<String, f64>;
fn accumulate(totals: &mut Totals, c: &str, amount: f64) -> Result<()> {
    let balance = totals.entry(c.into()).or_default();
    *balance = money(c, *balance + amount)?;
    Ok(())
}
impl Invoice {
    fn returns<'a>(&'a self, direct: &'a [Movement], end: Timestamp) -> Vec<Return<'a>> {
        let mut events = Vec::new();
        for p in &self.payments {
            for r in &p.refunds {
                events.push(Return {
                    id: &r.id,
                    at: r.created_at,
                    amount: r.amount,
                    code: key(r
                        .currency
                        .as_ref()
                        .or(p.currency.as_ref())
                        .unwrap_or(&self.currency)),
                })
            }
        }
        for m in direct
            .iter()
            .filter(|m| m.entry.kind == Kind::ReceiptRefund)
        {
            events.push(Return {
                id: &m.entry.id,
                at: m.at,
                amount: m.entry.amount,
                code: m.currency.clone(),
            });
        }
        events.retain(|e| e.at <= end);
        events.sort_by_key(|e| e.at);
        events
    }
    fn funding(&self, direct: &[Movement]) -> Vec<(Timestamp, String, f64)> {
        let mut events = Vec::new();
        for p in &self.payments {
            events.push((
                p.at(),
                key(p.currency.as_ref().unwrap_or(&self.currency)),
                p.amount,
            ))
        }
        for d in self.unique_deposits() {
            events.push((d.occurred_at, self.currency_at(d.occurred_at), d.amount))
        }
        for m in direct.iter().filter(|m| m.entry.kind == Kind::Receipt) {
            events.push((m.at, m.currency.clone(), m.entry.amount))
        }
        for n in &self.credit_notes {
            let c = self.currency_at(n.created_at);
            events.push((n.created_at, c.clone(), n.amount));
            if let Some(at) = n.voided_at {
                events.push((at, c, -n.amount))
            }
        }
        events.sort_by_key(|e| e.0);
        events
    }

    pub(super) fn charges(
        &self,
        start: Timestamp,
        end: Timestamp,
        direct: &[Movement],
    ) -> Result<Charges> {
        let mut out = Charges::default();
        let Some(history) = &self.revisions else {
            let at = self.finalized_at.unwrap_or(self.created_at);
            out.entries.push(Movement::new(
                &self.id,
                format!("invoice:{}", self.id),
                at,
                Kind::Invoice,
                Debit,
                self.total_amount,
                &self.currency,
            )?);
            out.due
                .push((key(&self.currency), self.due_at.unwrap_or(at)));
            return Ok(out);
        };
        let first = history.first().ok_or(StatementError::InvoiceHistory)?;
        if first.baseline && start < first.recorded_at
            || self.created_at <= end && first.recorded_at > end
        {
            return Err(StatementError::InvoiceHistory);
        }
        let revisions = &history[..history.partition_point(|r| r.recorded_at <= end)];
        let last_close = revisions
            .iter()
            .rev()
            .find(|r| r.status == "REFUNDED")
            .map(|r| r.recorded_at);
        let returns = self.returns(direct, end);
        let mut funding = if returns.is_empty() {
            vec![]
        } else {
            self.funding(direct)
        }
        .into_iter()
        .peekable();
        let mut refunds = returns.iter().peekable();
        let mut funded = Totals::new();
        let mut totals = Totals::new();
        let mut early = Totals::new();
        let mut current = None;
        for (i, r) in revisions.iter().enumerate() {
            while let Some(event) = refunds.next_if(|e| e.at <= r.recorded_at) {
                accumulate(&mut totals, &event.code, event.amount)?;
                if self.refund_closes_later || last_close.is_some_and(|at| at > event.at) {
                    reduce_early(self, &mut out, current, event, &mut early)?;
                }
            }
            if r.status != "REFUNDED" {
                out.apply(self, r.adjusted(&early, None)?)?;
                current = Some(r);
                continue;
            }
            // The close releases unpaid debt. Later refunds reduce only the funded part.
            current = None;
            early.clear();
            while let Some((_, c, amount)) = funding.next_if(|e| e.0 <= r.recorded_at) {
                accumulate(&mut funded, &c, amount)?;
            }
            let code = key(&r.currency);
            let limit = r.total_amount.min(*funded.get(&code).unwrap_or(&0.));
            out.apply(self, r.closed(limit, totals.get(&code), None)?)?;
            let next = revisions.get(i + 1);
            while let Some(event) = refunds.next_if(|e| next.is_none_or(|n| e.at < n.recorded_at)) {
                accumulate(&mut totals, &event.code, event.amount)?;
                if event.code == code {
                    out.apply(self, r.closed(limit, totals.get(&code), Some(event))?)?
                }
            }
        }
        for event in refunds {
            accumulate(&mut totals, &event.code, event.amount)?;
            if self.refund_closes_later {
                reduce_early(self, &mut out, current, event, &mut early)?
            }
        }
        Ok(out)
    }
}

fn reduce_early(
    invoice: &Invoice,
    out: &mut Charges,
    current: Option<&Revision>,
    event: &Return<'_>,
    early: &mut Totals,
) -> Result<()> {
    accumulate(early, &event.code, event.amount)?;
    if let Some(r) = current {
        out.apply(invoice, r.adjusted(early, Some(event))?)?
    }
    Ok(())
}
impl Revision {
    fn adjusted<'a>(&'a self, early: &Totals, event: Option<&Return<'a>>) -> Result<Change<'a>> {
        let code = key(&self.currency);
        let total = match early.get(&code) {
            Some(v) if *v != 0. => money(&code, self.total_amount - v)?.max(0.),
            _ => self.total_amount,
        };
        Ok(self.change(total, self.status == "CANCELLED", event))
    }
    fn closed<'a>(
        &'a self,
        limit: f64,
        returned: Option<&f64>,
        event: Option<&Return<'a>>,
    ) -> Result<Change<'a>> {
        let remaining = match returned {
            Some(v) => money(&self.currency, limit - v)?,
            None => 0.,
        };
        Ok(self.change(remaining, remaining <= 0., event))
    }
    fn change<'a>(&'a self, total: f64, terminal: bool, event: Option<&Return<'a>>) -> Change<'a> {
        Change {
            revision: self,
            at: event.map_or(self.recorded_at, |e| e.at),
            total,
            terminal,
            refund: event.map(|e| e.id),
        }
    }
}
