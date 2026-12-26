use super::*;

fn revision(r: &Row) -> Read<Revision> {
    Ok(Revision {
        id: field(r, "id")?,
        total_amount: number(r, "totalAmount")?,
        currency: field(r, "currency")?,
        status: field(r, "state")?,
        finalized_at: optional(r, "finalizedAt")?,
        organisation_id: field(r, "organisationId")?,
        parent_id: field(r, "parentId")?,
        due_at: optional(r, "dueAt")?,
        recorded_at: date(r, "recordedAt")?,
        baseline: field(r, "baseline")?,
    })
}

impl Account {
    pub(super) fn history(
        tx: &mut Transaction<'_>,
        org: &str,
        parent: &str,
        end: NaiveDateTime,
    ) -> Read<Self> {
        let historical = tx.query(
            r#"SELECT "invoiceId" FROM "InvoiceRevision"
        WHERE "organisationId"=$1 AND "parentId"=$2 AND "recordedAt"<=$3 LIMIT 10000"#,
            &[&org, &parent, &end],
        )?;
        if historical.len() >= MAX {
            return Err(LARGE);
        }
        let mut ids = HashSet::<String>::new();
        for r in historical {
            ids.insert(field(&r, "invoiceId")?);
        }
        let history_ids: Vec<_> = ids.iter().collect();
        // EXISTS gives one candidate per invoice even when payments straddle a
        // legacy page boundary. Filter ownership only AFTER taking the first id.
        let early = tx.query(
            r#"SELECT first.*, first.status::text AS state FROM "Invoice" i
        CROSS JOIN LATERAL (SELECT * FROM "InvoiceRevision" WHERE "invoiceId"=i.id ORDER BY id LIMIT 1) first
        WHERE i."organisationId"=$1 AND i."createdAt">$3
        AND first."organisationId"=$1 AND first."parentId"=$2
        AND EXISTS (SELECT FROM "Payment" p WHERE p."invoiceId"=i.id
            AND p.status IN ('SUCCEEDED','PARTIALLY_REFUNDED','REFUNDED') AND p."paidAt"<=$3)
        ORDER BY i.id LIMIT 10000"#,
            &[&org, &parent, &end],
        )?;
        if early.len() >= MAX {
            return Err(LARGE);
        }
        let mut early_ids = Vec::<String>::new();
        for r in &early {
            early_ids.push(field(r, "invoiceId")?);
        }
        let mut a = Self {
            invoices: vec![],
            positions: HashMap::new(),
            payments: HashMap::new(),
            references: HashMap::new(),
            notes: vec![],
            budget: Budget(MAX),
        };
        let rows = tx.query(
            r#"SELECT id,currency,"totalAmount","depositCollectedAmount","finalizedAt","dueAt","createdAt"
        FROM "Invoice" WHERE (("organisationId"=$1 AND "parentId"=$2 OR id=ANY($4)) AND "createdAt"<=$3)
        OR id=ANY($5) LIMIT $6"#,
            &[&org, &parent, &end, &history_ids, &early_ids, &a.budget.limit()],
        )?;
        for r in a.budget.charge(rows)? {
            let id: String = field(&r, "id")?;
            ids.insert(id.clone());
            a.positions.insert(id.clone(), a.invoices.len());
            a.invoices.push(Invoice {
                id,
                currency: field(&r, "currency")?,
                total_amount: number(&r, "totalAmount")?,
                deposit_collected_amount: number(&r, "depositCollectedAmount")?,
                finalized_at: optional(&r, "finalizedAt")?,
                due_at: optional(&r, "dueAt")?,
                created_at: date(&r, "createdAt")?,
                statement_organisation_id: Some(org.into()),
                statement_parent_id: Some(parent.into()),
                refund_closes_later: false,
                payments: vec![],
                deposits: vec![],
                revisions: Some(vec![]),
                credit_notes: vec![],
            });
        }
        a.activity(tx)?;
        let all: Vec<_> = ids.into_iter().collect();
        let versions = tx.query(
            r#"SELECT *, status::text AS state FROM "InvoiceRevision"
        WHERE "invoiceId"=ANY($1) AND "recordedAt"<=$2 ORDER BY id DESC LIMIT $3"#,
            &[&all, &end, &a.budget.limit()],
        )?;
        // Early first versions are appended separately, even if also in the dated set.
        let mut groups: HashMap<String, Vec<Revision>> = HashMap::new();
        let mut order = vec![];
        for r in a.budget.charge(versions)?.into_iter().chain(early) {
            let id: String = field(&r, "invoiceId")?;
            let group = groups.entry(id.clone()).or_default();
            if group.is_empty() {
                order.push(id)
            }
            group.push(revision(&r)?);
        }
        for id in order {
            let mut h = groups.remove(&id).ok_or(Invalid)?;
            h.sort_by_key(|r| (r.recorded_at, r.id));
            if let Some(&index) = a.positions.get(&id) {
                a.invoices[index].revisions = Some(h)
            } else {
                let latest = h.last().ok_or(Invalid)?;
                a.positions.insert(id.clone(), a.invoices.len());
                a.invoices.push(Invoice {
                    id,
                    currency: latest.currency.clone(),
                    total_amount: latest.total_amount,
                    deposit_collected_amount: 0.,
                    finalized_at: latest.finalized_at,
                    due_at: latest.due_at,
                    created_at: h[0].recorded_at,
                    statement_organisation_id: Some(org.into()),
                    statement_parent_id: Some(parent.into()),
                    refund_closes_later: false,
                    payments: vec![],
                    deposits: vec![],
                    revisions: Some(h),
                    credit_notes: vec![],
                });
            }
        }
        Ok(a)
    }

    fn activity(&mut self, tx: &mut Transaction<'_>) -> Read<()> {
        let ids: Vec<_> = self.positions.keys().collect();
        let payments = tx.query(
            r#"SELECT id,"invoiceId",provider::text AS source,"providerPaymentId",amount,currency,"paidAt","createdAt"
        FROM "Payment" WHERE "invoiceId"=ANY($1) AND status IN ('SUCCEEDED','PARTIALLY_REFUNDED','REFUNDED') LIMIT $2"#,
            &[&ids, &self.budget.limit()],
        )?;
        for r in self.budget.charge(payments)? {
            let id: String = field(&r, "id")?;
            let i = self.positions[&field::<String>(&r, "invoiceId")?];
            let list = &mut self.invoices[i].payments;
            self.payments.insert(id.clone(), (i, list.len()));
            self.references.insert(
                id.clone(),
                (field(&r, "source")?, field(&r, "providerPaymentId")?),
            );
            list.push(Payment {
                id,
                receipt_id: None,
                amount: number(&r, "amount")?,
                currency: field(&r, "currency")?,
                paid_at: optional(&r, "paidAt")?,
                created_at: date(&r, "createdAt")?,
                refunds: vec![],
            });
        }
        let pids: Vec<_> = self.payments.keys().collect();
        let refunds = tx.query(
            r#"SELECT id,"paymentId",amount,currency,"createdAt" FROM "Refund" WHERE "paymentId"=ANY($1) AND status='SUCCEEDED' LIMIT $2"#,
            &[&pids, &self.budget.limit()],
        )?;
        for r in self.budget.charge(refunds)? {
            let (i, p) = self.payments[&field::<String>(&r, "paymentId")?];
            self.invoices[i].payments[p].refunds.push(Refund {
                id: field(&r, "id")?,
                amount: number(&r, "amount")?,
                currency: field(&r, "currency")?,
                created_at: date(&r, "createdAt")?,
            });
        }
        let notes = tx.query(
            r#"SELECT id,"invoiceId",amount,"createdAt",status='VOIDED' AS void,metadata
        FROM "CreditNote" WHERE "invoiceId"=ANY($1) AND status IN ('ISSUED','VOIDED') LIMIT $2"#,
            &[&ids, &self.budget.limit()],
        )?;
        for r in self.budget.charge(notes)? {
            let i = self.positions[&field::<String>(&r, "invoiceId")?];
            let list = &mut self.invoices[i].credit_notes;
            if field(&r, "void")? {
                self.notes.push((i, list.len(), field(&r, "metadata")?))
            }
            list.push(CreditNote {
                id: field(&r, "id")?,
                amount: number(&r, "amount")?,
                created_at: date(&r, "createdAt")?,
                voided_at: None,
            });
        }
        Ok(())
    }
}
