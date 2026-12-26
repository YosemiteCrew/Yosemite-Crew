//! Requires PostgreSQL 17 pg_config on PATH and a non-root Unix user.
//! Each test owns a private peer-authenticated socket and cluster.
#[path = "statement_account/issuance.rs"]
mod issuance;
#[path = "statement_account/refund.rs"]
mod refund;
#[path = "support/postgres.rs"]
mod test_db;

use jiff::Timestamp;
use postgres::{IsolationLevel, Transaction};
use test_db::Cluster;
use yc_backend::statement::{
    StatementInput,
    account::{LoadError, load},
    build_client_statement_snapshot,
};

fn migrated() -> (Cluster, postgres::Client) {
    let cluster = Cluster::start();
    let mut app = cluster.connect();
    let version: String = app.query_one("SHOW server_version", &[]).unwrap().get(0);
    assert!(version.starts_with("17."));
    for migration in [
        include_str!(
            "../../../packages/database/prisma/migrations/20260403050659_yc_term_migration/migration.sql"
        ),
        include_str!(
            "../../../packages/database/prisma/migrations/20260618233000_add_invoice_finalized_at/migration.sql"
        ),
        include_str!(
            "../../../packages/database/prisma/migrations/20260618240000_add_invoice_payments/migration.sql"
        ),
        include_str!(
            "../../../packages/database/prisma/migrations/20260618250000_add_invoice_visit_billing_fields/migration.sql"
        ),
        include_str!(
            "../../../packages/database/prisma/migrations/20260618270000_finance_events/migration.sql"
        ),
        include_str!(
            "../../../packages/database/prisma/migrations/20260618280000_credit_notes/migration.sql"
        ),
        include_str!(
            "../../../packages/database/prisma/migrations/20260918110000_provider_receipt_journal/migration.sql"
        ),
        include_str!(
            "../../../packages/database/prisma/migrations/20260918150000_provider_receipt_refunded_amount/migration.sql"
        ),
        include_str!(
            "../../../packages/database/prisma/migrations/20260921120000_provider_receipt_allocation/migration.sql"
        ),
        include_str!(
            "../../../packages/database/prisma/migrations/20260926170000_client_statements/migration.sql"
        ),
        include_str!(
            "../../../packages/database/prisma/migrations/20260930120000_client_payment_terms/migration.sql"
        ),
        include_str!(
            "../../../packages/database/prisma/migrations/20261003190000_invoice_revisions/migration.sql"
        ),
        include_str!(
            "../../../packages/database/prisma/migrations/20261003210000_receipt_refund_history/migration.sql"
        ),
        include_str!(
            "../../../packages/database/prisma/migrations/20261003220000_undated_receipt_refunds/migration.sql"
        ),
        include_str!(
            "../../../packages/database/prisma/migrations/20261003230000_individual_receipt_refunds/migration.sql"
        ),
    ] {
        app.batch_execute(migration).unwrap();
    }
    assert!(app.query_one(r#"SELECT count(*)=6 AND bool_and(relrowsecurity AND pg_get_userbyid(relowner)=current_user)
        FROM pg_class WHERE relnamespace='public'::regnamespace AND relname IN
        ('ProviderReceipt','ProviderReceiptAllocation','ProviderReceiptRefund','ClientStatement','ClientPaymentTerm','InvoiceRevision')"#,&[]).unwrap().get::<_,bool>(0));
    (cluster, app)
}
fn database(run: impl FnOnce(&mut Transaction<'_>)) {
    let (_cluster, mut app) = migrated();
    let mut tx = app
        .build_transaction()
        .isolation_level(IsolationLevel::RepeatableRead)
        .start()
        .unwrap();
    tx.batch_execute(r#"SET LOCAL TIME ZONE 'Pacific/Auckland';
    INSERT INTO "Parent"(id,"firstName",email,"createdFrom","updatedAt") VALUES('p','Pat','p@example.invalid','pms',now());"#).unwrap();
    run(&mut tx);
    tx.rollback().unwrap();
}

fn ts(day: &str) -> Timestamp {
    format!("2024-{day}T00:00:00Z").parse().unwrap()
}
fn read(tx: &mut Transaction<'_>) -> Result<StatementInput, LoadError> {
    load(tx, "o", "p", ts("02-01"), ts("03-01"), ts("04-01"))
}
fn reject(tx: &mut Transaction<'_>, code: u16, message: &str) {
    match read(tx) {
        Err(LoadError::Client(status, text)) => assert_eq!((status, text), (code, message)),
        other => panic!("{other:?}"),
    }
}
const NOT_FOUND: &str = "Client account not found.";
const SIZE: &str = "This client account exceeds the supported statement size.";
const SEED: &str = include_str!("statement_account/seed.sql");

#[test]
fn account_scope_and_dates() {
    database(|tx| {
        reject(tx, 404, NOT_FOUND);
        tx.batch_execute(SEED).unwrap();
        let input = read(tx).unwrap();
        assert_eq!(input.time_zone.as_deref(), Some("America/New_York"));
        assert_eq!(input.client.first_name, "Pat");
        assert_eq!(input.invoices.len(), 1);
        let i = &input.invoices[0];
        assert_eq!(i.credit_notes.len(), 2);
        assert_eq!(
            i.credit_notes
                .iter()
                .find(|n| n.id == "v")
                .unwrap()
                .voided_at,
            Some(ts("02-10"))
        );
        assert_eq!(i.payments.len(), 1);
        assert_eq!(i.payments[0].refunds.len(), 1);
        assert!(i.refund_closes_later);
        assert_eq!(i.revisions.as_ref().unwrap().len(), 1);
        assert_eq!(
            i.payments[0].amount.to_bits(),
            10.123456789012345_f64.to_bits()
        );
        assert!(matches!(
            load(
                tx,
                "o",
                "p' OR true --",
                ts("02-01"),
                ts("03-01"),
                ts("04-01")
            ),
            Err(LoadError::Client(404, _))
        ));
        oracle(input, include_str!("statement_account/expected.json"));
        tx.batch_execute(
            r#"UPDATE "UserProfile" SET "personalDetails"='{"timezone":"invalid/zone"}';
        UPDATE "CreditNote" SET metadata='{"voidedAt":"2024-02-10T00:00:00"}' WHERE id='v'"#,
        )
        .unwrap();
        assert_eq!(read(tx).unwrap().time_zone.as_deref(), Some("UTC"));
        tx.batch_execute(
            r#"UPDATE "CreditNote" SET metadata='{"voidedAt":"2024-02-10"}' WHERE id='v'"#,
        )
        .unwrap();
        read(tx).unwrap();
        tx.batch_execute(
            r#"UPDATE "CreditNote" SET metadata='{"voidedAt":"2024-01-01"}' WHERE id='v'"#,
        )
        .unwrap();
        reject(tx, 409, "A credit note is missing its reversal date.");
        tx.batch_execute(
            r#"UPDATE "CreditNote" SET metadata='{"voidedAt":"not-a-date"}' WHERE id='v'"#,
        )
        .unwrap();
        reject(tx, 409, "A credit note is missing its reversal date.");
        tx.batch_execute(r#"DELETE FROM "Parent""#).unwrap();
        reject(tx, 404, NOT_FOUND);
    })
}

// All synthetic labels in these snapshots have identical binary and en-US order
// for the comparisons performed. The caller supplies the production collator.
fn oracle(input: StatementInput, expected: &str) {
    let snapshot = build_client_statement_snapshot(input, str::cmp).unwrap();
    let mut actual = serde_json::to_value(snapshot).unwrap();
    let mut expected: serde_json::Value = serde_json::from_str(expected).unwrap();
    fn numbers(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Number(n) => *v = serde_json::json!(n.as_f64().unwrap()),
            serde_json::Value::Array(a) => a.iter_mut().for_each(numbers),
            serde_json::Value::Object(o) => o.values_mut().for_each(numbers),
            _ => {}
        }
    }
    numbers(&mut actual);
    numbers(&mut expected);
    assert_eq!(actual, expected);
}

#[test]
fn ownership_and_missing_rows() {
    database(|tx| {
        tx.batch_execute(include_str!("statement_account/ownership.sql"))
            .unwrap();
        let input = read(tx).unwrap();
        let mut ids: Vec<_> = input.invoices.iter().map(|i| i.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, ["capture", "cash", "early", "gone", "moved"]);
        assert_eq!(input.receipts.len(), 1);
        let gone = input.invoices.iter().find(|i| i.id == "gone").unwrap();
        assert_eq!((gone.total_amount, gone.created_at), (22., ts("02-02")));
        let moved = input.invoices.iter().find(|i| i.id == "moved").unwrap();
        assert_eq!(moved.revisions.as_ref().unwrap()[0].id, 9007199254740994);
        oracle(input, include_str!("statement_account/historical.json"));
    })
}

#[test]
fn receipt_links_and_refunds() {
    database(|tx| {
        tx.batch_execute(SEED).unwrap();
        tx.batch_execute(include_str!("statement_account/journal.sql"))
            .unwrap();
        let input = read(tx).unwrap();
        let p = &input.invoices[0].payments[0];
        assert_eq!(p.paid_at, Some(ts("02-04")));
        assert_eq!(p.receipt_id.as_deref(), Some("a"));
        assert_eq!(input.receipts.len(), 2);
        assert_eq!(
            input
                .receipts
                .iter()
                .map(|r| r.refunds.len())
                .sum::<usize>(),
            2
        );
        oracle(input, include_str!("statement_account/scoped.json"));
        tx.batch_execute(
            r#"UPDATE "ProviderReceipt" SET "paymentRef"='changed' WHERE id='a';
        UPDATE "ProviderReceipt" SET "paymentRef"='ref' WHERE id='b'"#,
        )
        .unwrap();
        let expected: serde_json::Value =
            serde_json::from_str(include_str!("statement_account/conflict.json")).unwrap();
        reject(
            tx,
            expected["status"].as_u64().unwrap() as u16,
            expected["message"].as_str().unwrap(),
        );
        const BAD: &str = "A payment is missing its dated allocation history.";
        tx.batch_execute(r#"UPDATE "ProviderReceiptAllocation" SET amount=1 WHERE id='b'"#)
            .unwrap();
        reject(tx, 409, BAD);
        tx.batch_execute(
            r#"UPDATE "ProviderReceiptAllocation" SET "paymentId"='missing' WHERE id='b'"#,
        )
        .unwrap();
        reject(tx, 409, BAD);
        tx.batch_execute(r#"UPDATE "ProviderReceiptAllocation" SET "paymentId"='p1',amount=10.123456789012345,"appliedAt"='2024-02-03' WHERE id='b'"#).unwrap();
        reject(tx, 409, BAD);
        tx.batch_execute(
            r#"DELETE FROM "ProviderReceiptAllocation" WHERE id='b';
        UPDATE "ProviderReceiptAllocation" SET "appliedAt"=NULL WHERE id='a'"#,
        )
        .unwrap();
        reject(tx, 409, BAD);
        tx.batch_execute(r#"UPDATE "ProviderReceiptAllocation" SET "appliedAt"='2024-02-04', amount=8 WHERE id='a'"#).unwrap();
        reject(tx, 409, BAD);
        tx.batch_execute(
            r#"UPDATE "ProviderReceiptAllocation" SET amount=10.123456789012345 WHERE id='a';
        UPDATE "ProviderReceipt" SET "capturedAt"='2024-03-02' WHERE id='a'"#,
        )
        .unwrap();
        assert_eq!(
            read(tx).unwrap().invoices[0].payments[0]
                .receipt_id
                .as_deref(),
            Some("b")
        );
    })
}

#[test]
fn dated_deposits() {
    database(|tx| {
        tx.batch_execute(SEED).unwrap();
        tx.batch_execute(r#"UPDATE "Invoice" SET "depositCollectedAmount"=2,currency='GBP' WHERE id='i';
        INSERT INTO "FinanceEvents"(id,"organisationId","eventType","entityType","entityId","occurredAt",payload,"updatedAt")
        SELECT g,'o','PAYMENT_SUCCEEDED','PAYMENT','d','2024-02-03',
        '{"invoiceId":"i","paymentId":"d","amount":2,"currency":" usd ","settlementChannel":"DEPOSIT"}',now()
        FROM generate_series(1,3) g;
        UPDATE "FinanceEvents" SET payload=payload || '{"depositAppliedAmount":2}' WHERE id='2';
        UPDATE "FinanceEvents" SET payload=payload - 'settlementChannel' WHERE id='3';
        INSERT INTO "FinanceEvents"(id,"organisationId","eventType","entityType","entityId","occurredAt",payload,"updatedAt")
        VALUES ('x','other','PAYMENT_SUCCEEDED','PAYMENT','d','2024-02-03','{"invoiceId":"i"}',now());"#).unwrap();
        let input = read(tx).unwrap();
        let d = &input.invoices[0].deposits;
        assert_eq!(d.len(), 1);
        assert_eq!((d[0].amount, d[0].occurred_at), (2., ts("02-03")));
        const BAD: &str = "A deposit is missing its dated payment history.";
        for patch in [
            r#"{"currency":"GBP"}"#,
            r#"{"depositAppliedAmount":3}"#,
            r#"{"depositAppliedAmount":1}"#,
            r#"{"paymentId":"wrong"}"#,
            r#"{"settlementChannel":true}"#,
            r#"{"amount":0}"#,
            r#"{"currency":" "}"#,
            r#"{"depositAppliedAmount":null}"#,
            r#"{"paymentId":""}"#,
            r#"{"amount":null}"#,
            r#"{"currency":null}"#,
        ] {
            tx.batch_execute("SAVEPOINT bad").unwrap();
            let value: serde_json::Value = serde_json::from_str(patch).unwrap();
            tx.execute(
                r#"UPDATE "FinanceEvents" SET payload=payload || $1::jsonb WHERE id='2'"#,
                &[&value],
            )
            .unwrap();
            reject(tx, 409, BAD);
            tx.batch_execute("ROLLBACK TO bad").unwrap();
        }
        tx.batch_execute(r#"UPDATE "FinanceEvents" SET "occurredAt"='2024-02-04' WHERE id='2'"#)
            .unwrap();
        reject(tx, 409, BAD);
    })
}

#[test]
fn discovery_limits() {
    database(|tx| {
        tx.batch_execute(r#"INSERT INTO "InvoiceRevision"("invoiceId","organisationId","parentId","totalAmount",currency,status,"recordedAt")
        SELECT 'gone','o','p',1,'USD','PAID','2024-01-01' FROM generate_series(1,10000)"#).unwrap();
        reject(tx, 422, SIZE);
        tx.batch_execute(r#"DELETE FROM "InvoiceRevision" WHERE id=1"#)
            .unwrap();
        assert_eq!(
            read(tx).unwrap().invoices[0]
                .revisions
                .as_ref()
                .unwrap()
                .len(),
            9999
        );
        tx.batch_execute(r#"DELETE FROM "InvoiceRevision";
        INSERT INTO "Invoice"(id,"organisationId","parentId",items,subtotal,"totalAmount",currency,"createdAt","updatedAt")
        SELECT 'i'||g,'o','p','[]',1,1,'USD','2024-03-02',now() FROM generate_series(1,10000) g;
        INSERT INTO "Payment"(id,"invoiceId",provider,amount,currency,status,"paidAt")
        SELECT id,id,'MANUAL',1,'USD','SUCCEEDED','2024-02-02' FROM "Invoice";
        -- Make the discovery limit observable before reading the invoice body.
        UPDATE "Invoice" SET "depositCollectedAmount"='NaN' WHERE id='i9999';"#).unwrap();
        reject(tx, 422, SIZE);
        tx.batch_execute(r#"UPDATE "InvoiceRevision" SET "parentId"='next' WHERE substring("invoiceId" FROM 2)::int>5000"#).unwrap();
        assert_eq!(read(tx).unwrap().invoices.len(), 5000);
    })
}

#[test]
fn account_budget() {
    database(|tx| {
        tx.batch_execute(r#"INSERT INTO "Invoice"(id,"organisationId","parentId",items,subtotal,"totalAmount",currency,"createdAt","updatedAt")
        VALUES('a','o','p','[]',1,1,'USD','2024-02-01',now());
        INSERT INTO "Payment"(id,"invoiceId",provider,amount,currency,status)
        SELECT g,'a','STRIPE',1,'USD','SUCCEEDED' FROM generate_series(1,10000) g"#).unwrap();
        reject(tx, 422, SIZE);
        tx.batch_execute(r#"DELETE FROM "Payment" WHERE id='1'"#)
            .unwrap();
        assert_eq!(read(tx).unwrap().invoices[0].payments.len(), 9999);
        for sql in [
            r#"INSERT INTO "Refund"(id,"paymentId",provider,amount,currency,status) VALUES ('f','2','STRIPE',1,'USD','SUCCEEDED')"#,
            r#"INSERT INTO "CreditNote"(id,"invoiceId","creditNoteNumber",amount,status,"updatedAt") VALUES ('n','a','n',2,'ISSUED',now())"#,
        ] {
            tx.batch_execute("SAVEPOINT excess").unwrap();
            tx.batch_execute(sql).unwrap();
            reject(tx, 422, SIZE);
            tx.batch_execute("ROLLBACK TO excess").unwrap();
        }
        tx.batch_execute(r#"UPDATE "InvoiceRevision" SET "recordedAt"='2024-02-01'"#)
            .unwrap();
        reject(tx, 422, SIZE);
        tx.batch_execute(r#"DELETE FROM "Payment" WHERE id='2';
        INSERT INTO "ProviderReceipt"(id,provider,"merchantAccountRef","paymentRef","organisationId","invoiceId",amount,currency,"capturedAt","updatedAt")
        VALUES('a','STRIPE','shop','a','o','a',3,'USD','2024-02-02',now())"#).unwrap();
        reject(tx, 422, SIZE);
        tx.batch_execute(r#"DELETE FROM "Payment" WHERE id='3';
        INSERT INTO "ProviderReceiptAllocation"(id,"receiptId","invoiceId",amount,"idempotencyKey","actorId","updatedAt")
        VALUES ('r','a','a',0,'k','user',now())"#).unwrap();
        reject(tx, 422, SIZE);
        tx.batch_execute(r#"DELETE FROM "ProviderReceiptAllocation";
        INSERT INTO "ProviderReceiptRefund"(id,"receiptId","providerEventId","cumulativeAmount",currency,"occurredAt")
        VALUES('a','a','a',1,'USD','2024-02-03')"#).unwrap();
        reject(tx, 422, SIZE);
        tx.batch_execute(r#"DELETE FROM "Payment" WHERE id='4';
        UPDATE "Invoice" SET "depositCollectedAmount"=1;
        INSERT INTO "FinanceEvents"(id,"organisationId","eventType","entityType","entityId",payload,"updatedAt")
        VALUES ('a','o','PAYMENT_SUCCEEDED','PAYMENT','d','{"invoiceId":"a"}',now())"#).unwrap();
        reject(tx, 422, SIZE);
    })
}

#[test]
fn invalid_and_storage_errors() {
    database(|tx| {
        tx.batch_execute(SEED).unwrap();
        tx.batch_execute(r#"UPDATE "Invoice" SET "totalAmount"='NaN' WHERE id='i'"#)
            .unwrap();
        assert!(matches!(read(tx), Err(LoadError::Invalid)));
        tx.batch_execute(
            r#"UPDATE "Invoice" SET "totalAmount"=1,"dueAt"='12000-02-01' WHERE id='i'"#,
        )
        .unwrap();
        assert!(matches!(read(tx), Err(LoadError::Invalid)));
        tx.batch_execute(r#"UPDATE "Invoice" SET "dueAt"='infinity' WHERE id='i'"#)
            .unwrap();
        assert!(matches!(read(tx), Err(LoadError::Invalid)));
        tx.batch_execute(r#"SET LOCAL search_path=pg_catalog"#)
            .unwrap();
        match read(tx) {
            Err(LoadError::Storage(e)) => {
                assert_eq!(e.code(), Some(&postgres::error::SqlState::UNDEFINED_TABLE))
            }
            other => panic!("{other:?}"),
        }
    })
}

// Model schema drift through transaction-local projections. The real migration
// tables, their constraints, triggers and row policies remain in force.
#[test]
fn rejects_malformed_projections() {
    database(|tx| {
        tx.batch_execute(SEED).unwrap();
        tx.batch_execute(include_str!("statement_account/journal.sql"))
            .unwrap();
        tx.batch_execute(r#"UPDATE "Invoice" SET "depositCollectedAmount"=1 WHERE id='i';
        INSERT INTO "FinanceEvents"(id,"organisationId","eventType","entityType","entityId",payload,"updatedAt")
        VALUES ('a','o','PAYMENT_SUCCEEDED','PAYMENT','d','{"invoiceId":"i","paymentId":"d","amount":1,"currency":"USD","depositAppliedAmount":1}',now())"#).unwrap();
        read(tx).unwrap();
        for (table, invalid, missing) in [
            ("Parent", "firstName lastName email", "email"),
            ("UserProfile", "personalDetails", "personalDetails"),
            (
                "InvoiceRevision",
                "invoiceId id totalAmount currency status finalizedAt dueAt baseline recordedAt",
                "id status",
            ),
            (
                "Invoice",
                "id currency depositCollectedAmount finalizedAt createdAt",
                "currency",
            ),
            (
                "Payment",
                "id provider providerPaymentId amount currency paidAt createdAt",
                "paidAt provider",
            ),
            ("Refund", "id amount currency createdAt", "currency"),
            ("CreditNote", "metadata id amount createdAt", "metadata"),
            (
                "ProviderReceipt",
                "id provider paymentRef currency amount allocatedAmount refundedAmount capturedAt",
                "paymentRef",
            ),
            (
                "ProviderReceiptAllocation",
                "paymentId amount appliedAt",
                "appliedAt",
            ),
            (
                "ProviderReceiptRefund",
                "id cumulativeAmount amount currency occurredAt",
                "currency",
            ),
            ("FinanceEvents", "entityId occurredAt", "occurredAt"),
        ] {
            for (columns, omit) in [(invalid, false), (missing, true)] {
                for name in columns.split_whitespace() {
                    tx.batch_execute("SAVEPOINT drift").unwrap();
                    let projection:String=tx.query_one(r#"SELECT format(
                      'CREATE TEMP VIEW %I WITH (security_invoker=true) AS SELECT %s FROM public.%I',
                      $1::text,string_agg(CASE WHEN attname=$2::text THEN
                        CASE WHEN $3 THEN NULL
                             WHEN $2 IN ('recordedAt','createdAt','capturedAt','paidAt') THEN format('''-infinity''::timestamp AS %I',attname)
                             WHEN $2 IN ('lastName','providerPaymentId','paymentId','currency') THEN format('1 AS %I',attname)
                             ELSE format('NULL::text AS %I',attname) END
                      ELSE quote_ident(attname) END,',' ORDER BY attnum),$1::text)
                      FROM pg_attribute WHERE attrelid=format('public.%I',$1::text)::regclass
                      AND attnum>0 AND NOT attisdropped"#,&[&table,&name,&omit]).unwrap().get(0);
                    tx.batch_execute(&projection).unwrap();
                    let result = read(tx);
                    if omit {
                        assert!(
                            matches!(result, Err(LoadError::Storage(_))),
                            "{table}.{name}: {result:?}"
                        );
                    } else {
                        assert!(
                            matches!(result, Err(LoadError::Invalid)),
                            "{table}.{name}: {result:?}"
                        );
                    }
                    tx.batch_execute("ROLLBACK TO drift").unwrap();
                }
            }
        }
        read(tx).unwrap();
    })
}

// Captured under Node 24.22.3 (UTC), Prisma 6.19.3 and the dev statement
// service. Check the reversal instant even when it falls outside the period.
#[test]
fn reversal_metadata_matches_service() {
    database(|tx| {
        tx.batch_execute(SEED).unwrap();
        let cases: Vec<(String, Option<Timestamp>)> =
            serde_json::from_str(include_str!("statement_account/dates.json")).unwrap();
        assert_eq!(cases.len(), 72);
        for (value, expected) in cases {
            let meta = serde_json::json!({"voidedAt":value});
            tx.execute(
                r#"UPDATE "CreditNote" SET metadata=$1 WHERE id='v'"#,
                &[&meta],
            )
            .unwrap();
            if let Some(date) = expected {
                let input = read(tx).unwrap();
                let note = input.invoices[0]
                    .credit_notes
                    .iter()
                    .find(|n| n.id == "v")
                    .unwrap();
                assert_eq!(note.voided_at, Some(date), "{value}");
            } else {
                reject(tx, 409, "A credit note is missing its reversal date.");
            }
        }
    })
}

// Aging crosses the 30-day boundary at different instants in these zones.
#[test]
fn profile_aliases_match_service() {
    database(|tx| {
        tx.batch_execute(SEED).unwrap();
        tx.batch_execute(r#"UPDATE "InvoiceRevision" SET "dueAt"='2024-01-30T12:30:00'"#)
            .unwrap();
        let cases: Vec<(String, f64)> =
            serde_json::from_str(include_str!("statement_account/zones.json")).unwrap();
        assert_eq!(cases.len(), 19);
        for (zone, amount) in cases {
            let details = serde_json::json!({"timezone":format!(" {zone} ")});
            tx.execute(
                r#"UPDATE "UserProfile" SET "personalDetails"=$1 WHERE id='2'"#,
                &[&details],
            )
            .unwrap();
            let snapshot = build_client_statement_snapshot(read(tx).unwrap(), str::cmp).unwrap();
            assert_eq!(snapshot.currencies[0].aging.days1_to30, amount, "{zone}");
        }
    })
}

#[test]
fn legacy_practice_rules_keep_the_thirtieth_day_in_the_current_band() {
    database(|tx| {
        tx.batch_execute(SEED).unwrap();
        tx.batch_execute(r#"UPDATE "InvoiceRevision" SET "dueAt"='2024-01-30T12:30:00'"#)
            .unwrap();
        for name in ["CST6CDT", "EST5EDT", "MST7MDT", "PST8PDT"] {
            let details = serde_json::json!({"timezone":format!(" {} ", name.to_lowercase())});
            tx.execute(
                r#"UPDATE "UserProfile" SET "personalDetails"=$1 WHERE id='2'"#,
                &[&details],
            )
            .unwrap();
            let input = read(tx).unwrap();
            assert_eq!(input.time_zone.as_deref(), Some(name));
            let result = build_client_statement_snapshot(input, str::cmp).unwrap();
            assert_eq!(result.currencies[0].aging.days1_to30, 34.88, "{name}");
            assert_eq!(result.currencies[0].aging.days31_to60, 0., "{name}");
        }
    })
}

#[test]
fn private_cluster_teardown() {
    let root;
    {
        let cluster = Cluster::start();
        root = cluster.root.clone();
        assert!(root.join("data/postmaster.pid").is_file());
        let mut app = cluster.connect();
        assert_eq!(
            app.query_one("SELECT current_user::text", &[])
                .unwrap()
                .get::<_, String>(0),
            "test_app"
        );
    }
    assert!(!root.try_exists().unwrap());
}

#[test]
fn unicode_profile_lowercasing_matches_moment() {
    database(|tx| {
        tx.batch_execute(SEED).unwrap();
        tx.batch_execute(r#"UPDATE "InvoiceRevision" SET "dueAt"='2024-01-30T12:30:00'"#)
            .unwrap();
        for (profile, expected, balance) in [
            (" America/New_YorK ", "America/New_York", 34.88),
            ("America/New_YorＫ", "UTC", 0.),
        ] {
            let details = serde_json::json!({"timezone":profile});
            tx.execute(
                r#"UPDATE "UserProfile" SET "personalDetails"=$1 WHERE id='2'"#,
                &[&details],
            )
            .unwrap();
            let input = read(tx).unwrap();
            assert_eq!(input.time_zone.as_deref(), Some(expected));
            let result = build_client_statement_snapshot(input, str::cmp).unwrap();
            assert_eq!(result.currencies[0].aging.days1_to30, balance, "{profile}");
        }
    });
}
