//! Credit previews use the same accounts as issued statements.
#[path = "support/finance.rs"]
mod finance;
#[path = "support/postgres.rs"]
mod test_db;
use finance::migrated;
use serde_json::{Value, json};
use std::{cmp::Ordering, collections::HashSet};
use test_db::Cluster;
use yc_backend::credit::*;

// Compare only the labels with known ordering in these examples.
fn compare(a: &str, b: &str) -> Ordering {
    let rank = |s: &str| {
        [
            " KWD ", "ä", "cancel", "closed", "dinar", "eur", "EUR", "extra", "jpy", "kwd",
            "later", "notMine", "old", "platform", "unused", "usd", "USD", "yen", "z",
        ]
        .iter()
        .position(|x| *x == s)
        .unwrap()
    };
    rank(a).cmp(&rank(b))
}
fn fixture(run: impl FnOnce(&mut postgres::Transaction<'_>, &Value)) {
    let (_cluster, mut db) = migrated();
    db.batch_execute(include_str!("credit/seed.sql")).unwrap();
    let mut tx = db
        .build_transaction()
        .read_only(true)
        .isolation_level(postgres::IsolationLevel::RepeatableRead)
        .start()
        .unwrap();
    assert!(
        tx.query_one(
            "SELECT current_setting('transaction_read_only')='on' AND current_user='test_app'",
            &[]
        )
        .unwrap()
        .get::<_, bool>(0)
    );
    run(
        &mut tx,
        &serde_json::from_str(include_str!("credit/prisma.json")).unwrap(),
    );
    tx.rollback().unwrap();
}

#[test]
fn credit_matches_prisma() {
    fixture(|tx, oracle| {
        for (key, result) in oracle.as_object().unwrap() {
            let (org, parent) = key.split_once('/').unwrap();
            assert_eq!(
                json!(get_account_credit(tx, org, parent, &compare).unwrap()),
                result[0],
                "{key}"
            );
        }
    })
}
#[test]
fn proposal_matches_prisma() {
    fixture(|tx, oracle| {
        for (key, result) in oracle.as_object().unwrap() {
            let (org, parent) = key.split_once('/').unwrap();
            assert_eq!(
                json!(propose_allocation(tx, org, parent, &compare).unwrap()),
                result[1],
                "{key}"
            );
        }
    })
}
#[test]
fn closed_sources_keep_unapplied_credit() {
    let (_cluster, mut db) = migrated();
    db.batch_execute(include_str!("credit/seed.sql")).unwrap();
    db.batch_execute(r#"UPDATE "Invoice" SET status='CANCELLED' WHERE "organisationId"='o'"#)
        .unwrap();
    let mut tx = db.build_transaction().read_only(true).start().unwrap();
    let plans = propose_allocation(&mut tx, "o", "p", &compare).unwrap();
    assert_eq!(plans.len(), 4);
    assert!(plans.iter().all(|p| p.lines.is_empty()
        && p.residual_credit == p.available_credit
        && p.outstanding_before == 0.));
}
#[test]
fn unusable_receipts_are_not_credit() {
    let receipt = |id: Option<&str>, amount| Receipt {
        id: "r".into(),
        invoice_id: id.map(str::to_owned),
        amount,
        allocated: 1.,
        refunded: 1.,
        currency: "usd".into(),
        captured_at: "2024-01-01T00:00:00".parse().unwrap(),
        payment_ref: "p".into(),
        provider: "MANUAL".into(),
        merchant: "PLATFORM".into(),
        version: 0,
    };
    assert!(
        summarise_client_credit(
            vec![
                receipt(None, 10.),
                receipt(Some(""), 20.),
                receipt(Some("i"), 1.)
            ],
            &compare
        )
        .unwrap()
        .is_empty()
    );
    assert!(matches!(
        summarise_client_credit(vec![receipt(Some("i"), f64::NAN)], &compare),
        Err(Error::Pricing(_))
    ));
}
#[test]
fn exhausted_capture_cannot_pay_twice() {
    let at = "2024-02-01T00:00:00".parse().unwrap();
    let credits = [Credit {
        receipt_id: "r".into(),
        captured_at: at,
        available_credit: 2.,
        version: 1,
    }];
    let debts = ["z", "ä"].map(|id| Debt {
        invoice_id: id.into(),
        due_at: at,
        balance: 3.,
    });
    let lines = plan_client_allocation(&credits, &debts, &HashSet::new(), None, &compare).unwrap();
    assert_eq!(
        json!(lines),
        json!([{"receiptId":"r","invoiceId":"ä","amount":2.0}])
    );
}

#[test]
fn database_errors_do_not_look_like_empty_accounts() {
    let cluster = Cluster::start();
    let mut db = cluster.connect();
    let mut tx = db.build_transaction().read_only(true).start().unwrap();
    assert!(
        matches!(get_account_credit(&mut tx,"o","p",&compare),Err(Error::Storage(e)) if e.code()==Some(&postgres::error::SqlState::UNDEFINED_TABLE))
    );
}

// Neither read may turn a failed query into a partial account.
#[test]
fn missing_relations_abort_the_preview() {
    let (_cluster, mut db) = migrated();
    db.batch_execute(include_str!("credit/seed.sql")).unwrap();
    for table in [
        "Invoice",
        "Organization",
        "ProviderReceipt",
        "Payment",
        "Refund",
        "CreditNote",
        "ProviderReceiptAllocation",
    ] {
        let mut tx = db.transaction().unwrap();
        tx.batch_execute(&format!(r#"ALTER TABLE "{table}" RENAME TO unavailable"#))
            .unwrap();
        assert!(
            matches!(propose_allocation(&mut tx,"o","p",&compare),Err(Error::Storage(e)) if e.code()==Some(&postgres::error::SqlState::UNDEFINED_TABLE)),
            "{table}"
        );
        tx.rollback().unwrap();
    }
    let mut tx = db.transaction().unwrap();
    tx.batch_execute(r#"ALTER TABLE "ProviderReceipt" RENAME TO unavailable"#)
        .unwrap();
    assert!(
        matches!(get_account_credit(&mut tx,"o","p",&compare),Err(Error::Storage(e)) if e.code()==Some(&postgres::error::SqlState::UNDEFINED_TABLE))
    );
    tx.rollback().unwrap();
}

// Check each projected field separately.
#[test]
fn incompatible_columns_never_return_partial_results() {
    let (_cluster, mut db) = migrated();
    db.batch_execute(include_str!("credit/seed.sql")).unwrap();
    for (table, columns) in [
        (
            "Invoice",
            "id status currency totalAmount depositCollectedAmount createdAt",
        ),
        ("Organization", "stripeAccountId"),
        (
            "ProviderReceipt",
            "id provider paymentRef merchantAccountRef version capturedAt currency amount refundedAmount allocatedAmount",
        ),
        ("Payment", "amount"),
        ("Refund", "amount"),
        ("CreditNote", "amount"),
        ("ProviderReceiptAllocation", "invoiceId"),
    ] {
        for column in columns.split_whitespace() {
            let ty = match column {
                "status" => r#""InvoiceStatus""#,
                "createdAt" => "timestamp",
                _ => "boolean",
            };
            let mut tx = db.transaction().unwrap();
            tx.batch_execute(&format!(
                r#"ALTER TABLE "{table}" RENAME COLUMN "{column}" TO original_field;
 ALTER TABLE "{table}" ADD COLUMN "{column}" {ty}"#
            ))
            .unwrap();
            if table == "Invoice" && column == "id" {
                assert!(
                    matches!(get_account_credit(&mut tx,"o","p",&compare),Err(Error::Storage(e)) if e.code().is_none())
                );
            }
            assert!(
                matches!(propose_allocation(&mut tx,"o","p",&compare),Err(Error::Storage(e)) if e.code().is_none()),
                "{table}.{column}"
            );
            tx.rollback().unwrap();
        }
    }
}

#[test]
fn invalid_amounts_and_overflow_abort_the_entire_currency() {
    let (_cluster, mut db) = migrated();
    db.batch_execute(include_str!("credit/seed.sql")).unwrap();
    for change in [
        r#"UPDATE "ProviderReceipt" SET amount='NaN' WHERE id='z'"#,
        r#"UPDATE "Payment" SET amount='NaN' WHERE id='a'"#,
        r#"UPDATE "CreditNote" SET amount='NaN' WHERE id='n'"#,
        r#"UPDATE "Invoice" SET "depositCollectedAmount"='NaN' WHERE id='z'"#,
        r#"UPDATE "Invoice" SET "totalAmount"='NaN' WHERE id='z'"#,
        r#"UPDATE "Payment" SET amount=60000000000000 WHERE id IN ('a','b')"#,
        r#"UPDATE "ProviderReceipt" SET amount=60000000000000 WHERE id IN ('z','ä')"#,
        r#"UPDATE "Invoice" SET "totalAmount"=60000000000000 WHERE id IN ('z','ä')"#,
    ] {
        let mut tx = db.transaction().unwrap();
        tx.batch_execute(change).unwrap();
        assert!(
            matches!(
                propose_allocation(&mut tx, "o", "p", &compare),
                Err(Error::Pricing(_))
            ),
            "{change}"
        );
        if change.contains("ProviderReceipt") {
            assert!(matches!(
                get_account_credit(&mut tx, "o", "p", &compare),
                Err(Error::Pricing(_))
            ));
        }
        tx.rollback().unwrap();
    }
}
