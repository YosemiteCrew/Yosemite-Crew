use super::{Cluster, migrated};
use chrono::NaiveDateTime;
use postgres::Client;
use serde_json::{Value, json};
use std::sync::Barrier;
use yc_backend::refund::{Error, Movement, Outcome, Refund, record_refund};

fn instant(s: &str) -> NaiveDateTime {
    s.parse().unwrap()
}

fn fixture() -> (Cluster, Client) {
    let (cluster, mut db) = migrated();
    db.batch_execute(r#"
        SET lock_timeout='3s'; SET statement_timeout='6s';
        SET TIME ZONE 'Pacific/Auckland';
        INSERT INTO "Invoice"(id,"organisationId","parentId",items,subtotal,"totalAmount",currency,status,
                "paidAt",metadata,"createdAt","updatedAt")
        VALUES ('visit','p','client','[]',60,60,'USD','PAID','2024-01-03 02:05:07.123',
                '{"keep":true,"refundId":"obsolete","cancellationReason":"obsolete"}','2024-01-01','2024-01-03'),
               ('other','p','client','[]',80,80,'USD','PAID',null,null,'2024-01-01','2024-01-01'),
               ('unassigned',null,'client','[]',60,60,'USD','PAID',null,null,'2024-01-01','2024-01-01');
        UPDATE "InvoiceRevision" SET "recordedAt"='2024-01-02';
        INSERT INTO "Payment"(id,"invoiceId",provider,"providerPaymentId",amount,currency,status,"createdAt","updatedAt")
        VALUES ('latest','visit','STRIPE','intent',60,'USD','SUCCEEDED','2024-01-03','2024-01-03'),
               ('older','visit','MANUAL',null,5,'USD','SUCCEEDED','2024-01-02','2024-01-02');
    "#).unwrap();
    (cluster, db)
}
fn complete_invoice(db: &mut Client) {
    let rename = include_str!(
        "../../../../packages/database/prisma/migrations/20260615110000_patient_rename/migration.sql"
    );
    let patient = rename
        .lines()
        .find(|line| line.starts_with("ALTER TABLE \"Invoice\" RENAME COLUMN"))
        .unwrap();
    let billing = include_str!(
        "../../../../packages/database/prisma/migrations/20260624123000_invoice_ready_billing_audit/migration.sql"
    );
    let invoice_billing = &billing[billing.find("ALTER TABLE \"Invoice\"").unwrap()..];
    for change in [
        patient,
        include_str!(
            "../../../../packages/database/prisma/migrations/20260617200000_add_invoice_discount_fields/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20260618210000_add_invoice_tax_snapshot/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20260618233000_remove_invoice_stripe_fields/migration.sql"
        ),
        invoice_billing,
        include_str!(
            "../../../../packages/database/prisma/migrations/20260625163315_invoice_appointment_unique/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20260823140000_estimate_convert_to_invoice/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20260825090000_invoice_provider_payment_intent/migration.sql"
        ),
    ] {
        db.batch_execute(change).unwrap();
    }
}

#[test]
fn the_same_invoice_fields_are_returned_for_new_and_repeated_refunds() {
    let (_cluster, mut db) = fixture();
    complete_invoice(&mut db);
    let columns: std::collections::BTreeSet<String> = db.query(
        "SELECT column_name::text FROM information_schema.columns WHERE table_schema='public' AND table_name='Invoice'",
        &[],
    ).unwrap().iter().map(|row| row.get(0)).collect();
    assert_eq!(columns.len(), 34);
    db.batch_execute(
        r#"ALTER TABLE "Invoice" ADD COLUMN "displayOrder" integer DEFAULT 1;
        UPDATE "Invoice" SET "patientId"='pet', "estimateId"='quote',
          "providerPaymentIntentId"='intent', "invoiceDiscountType"='PERCENT',
          "invoiceDiscountValue"=5, "invoiceDiscountTotal"=3,
          "readyForBillingAt"='2024-01-03T02:01:00.001', "readyForBillingActorId"='staff',
          "collectionsReviewedAt"='2024-01-04T12:05:45.123'
        WHERE id='visit'"#,
    )
    .unwrap();
    let first = send(&mut db, &event());
    let again = send(&mut db, &event());
    assert_eq!(first["action"], "REFUNDED");
    assert_eq!(again["action"], "ALREADY_REFUNDED");
    let invoice = &first["invoice"];
    assert_eq!(invoice, &again["invoice"]);
    let fields = invoice
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(fields, columns);
    assert_eq!(invoice["patientId"], "pet");
    assert_eq!(invoice["estimateId"], "quote");
    assert_eq!(invoice["providerPaymentIntentId"], "intent");
    assert_eq!(invoice["invoiceDiscountTotal"].as_f64(), Some(3.));
    assert_eq!(invoice["readyForBillingAt"], "2024-01-03T02:01:00.001Z");
    assert_eq!(invoice["collectionsReviewedAt"], "2024-01-04T12:05:45.123Z");
    assert_eq!(
        db.query_one(
            r#"SELECT "displayOrder" FROM "Invoice" WHERE id='visit'"#,
            &[]
        )
        .unwrap()
        .get::<_, i32>(0),
        1
    );
}

fn event() -> Refund<'static> {
    Refund {
        invoice_id: Some("visit"),
        payment_intent_id: Some("intent"),
        charge_id: Some("charge"),
        amount: 20.,
        currency: "usd",
        reason: Some("cancelled"),
        occurred_at: Some(instant("2024-01-10T12:15:00.001")),
        movements: &[],
    }
}
fn send(db: &mut Client, r: &Refund<'_>) -> Value {
    serde_json::to_value(record_refund(db, Some("p"), r).unwrap()).unwrap()
}
fn snapshot(db: &mut Client) -> Value {
    db.query_one(
        r#"SELECT jsonb_build_array(
       (SELECT jsonb_agg(to_jsonb(i) ORDER BY i.id) FROM "Invoice" i),
       (SELECT jsonb_agg(to_jsonb(p) ORDER BY p.id) FROM "Payment" p),
       (SELECT jsonb_agg(to_jsonb(r) ORDER BY r.id) FROM "Refund" r),
       (SELECT jsonb_agg(to_jsonb(h) ORDER BY h.id) FROM "InvoiceRevision" h))"#,
        &[],
    )
    .unwrap()
    .get(0)
}
fn refunded_at(db: &mut Client) -> NaiveDateTime {
    db.query_one(r#"SELECT "recordedAt" FROM "InvoiceRevision" WHERE "invoiceId"='visit' AND status='REFUNDED'"#,&[]).unwrap().get(0)
}

#[test]
fn a_direct_refund_retains_invoice_fields_and_provider_occurrence() {
    let (_cluster, mut db) = fixture();
    let result = send(&mut db, &event());
    assert_eq!(result["action"], "REFUNDED");
    let bill = &result["invoice"];
    assert_eq!(bill["status"], "REFUNDED");
    assert_eq!(bill["parentId"], "client");
    assert_eq!(bill["paidAt"], "2024-01-03T02:05:07.123Z");
    assert_eq!(bill["createdAt"], "2024-01-01T00:00:00.000Z");
    assert_eq!(bill["metadata"]["keep"], true);
    assert_eq!(bill["metadata"]["amount"].as_f64(), Some(20.));
    assert_eq!(bill["metadata"]["refundDate"], "2024-01-10T12:15:00.001Z");
    assert_eq!(bill["metadata"]["refundId"], "charge");
    assert_eq!(bill["metadata"]["cancellationReason"], "cancelled");
    assert_eq!(refunded_at(&mut db), event().occurred_at.unwrap());
    let saved = snapshot(&mut db);
    let refund = &saved[2][0];
    assert_eq!(refund["paymentId"], "latest");
    assert_eq!(refund["provider"], "STRIPE");
    assert_eq!(refund["reason"], "cancelled");
    assert_eq!(refund["currency"], "usd");
    assert_eq!(refund["createdAt"], "2024-01-10T12:15:00.001");
    assert_eq!(
        refund["rawProviderPayload"],
        json!({"source":"finance.markInvoiceRefundedFromWebhook",
        "invoiceId":"visit","paymentIntentId":"intent","chargeId":"charge"})
    );
    assert_eq!(saved[1][0]["status"], "REFUNDED");
    assert_eq!(saved[1][1]["status"], "SUCCEEDED");
    assert_eq!(send(&mut db, &event())["action"], "ALREADY_REFUNDED");
    assert_eq!(snapshot(&mut db), saved);
}

#[test]
fn identifiers_are_resolved_in_service_order_and_rechecked_in_scope() {
    let (_cluster, mut db) = fixture();
    let prior = snapshot(&mut db);
    for id in [Some("missing"), Some("unassigned"), None, Some("")] {
        let r = Refund {
            invoice_id: id,
            payment_intent_id: None,
            ..event()
        };
        assert_eq!(send(&mut db, &r), json!({"action":"NO_INVOICE"}));
    }
    assert!(matches!(
        record_refund(&mut db, Some("q"), &event()),
        Ok(Outcome::NoInvoice)
    ));
    assert!(matches!(
        record_refund(&mut db, None, &event()),
        Ok(Outcome::NoInvoice)
    ));
    assert_eq!(snapshot(&mut db), prior);
    db.batch_execute(
        r#"INSERT INTO "PaymentAttempt"(id,"invoiceId",provider,"providerPaymentIntentId",currency)
        VALUES ('try','other','STRIPE','intent','USD')"#,
    )
    .unwrap();
    let by_intent = Refund {
        invoice_id: None,
        ..event()
    };
    assert_eq!(send(&mut db, &by_intent)["invoice"]["id"], "other");
    assert!(snapshot(&mut db)[2].is_null());
    db.batch_execute(r#"DELETE FROM "PaymentAttempt""#).unwrap();
    assert_eq!(send(&mut db, &by_intent)["invoice"]["id"], "visit");
    assert_eq!(snapshot(&mut db)[2][0]["paymentId"], "latest");
    let no_tenant = Refund {
        invoice_id: Some("unassigned"),
        ..event()
    };
    assert!(matches!(
        record_refund(&mut db, None, &no_tenant),
        Ok(Outcome::Refunded { .. })
    ));
}

#[test]
fn aggregate_is_replaced_by_individual_movements_only_once() {
    let (_cluster, mut db) = fixture();
    let aggregate = Refund {
        occurred_at: None,
        ..event()
    };
    send(&mut db, &aggregate);
    let before = snapshot(&mut db);
    let id = before[2][0]["id"].clone();
    let movements = [
        Movement {
            id: "first",
            amount: 20.,
            occurred_at: instant("2024-01-05T05:30:00"),
        },
        Movement {
            id: "second",
            amount: 30.,
            occurred_at: instant("2024-01-17T05:30:00"),
        },
    ];
    let stale = Refund {
        amount: 10.,
        movements: &movements[..1],
        ..event()
    };
    assert_eq!(send(&mut db, &stale)["action"], "ALREADY_REFUNDED");
    assert_eq!(snapshot(&mut db), before);
    let complete = Refund {
        amount: 50.,
        movements: &movements,
        ..event()
    };
    assert_eq!(send(&mut db, &complete)["action"], "ALREADY_REFUNDED");
    let updated = snapshot(&mut db);
    assert_eq!(updated[0], before[0]);
    assert_eq!(updated[1], before[1]);
    let rows = updated[2].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let first = rows
        .iter()
        .find(|r| r["providerRefundId"] == "first")
        .unwrap();
    assert_eq!(first["id"], id);
    assert_eq!(first["createdAt"], "2024-01-05T05:30:00");
    assert_eq!(first["amount"].as_f64(), Some(20.));
    let second = rows
        .iter()
        .find(|r| r["providerRefundId"] == "second")
        .unwrap();
    assert_eq!(second["amount"].as_f64(), Some(30.));
    assert_eq!(second["createdAt"], "2024-01-17T05:30:00");
    assert_eq!(refunded_at(&mut db), movements[0].occurred_at);
    send(&mut db, &complete);
    assert_eq!(snapshot(&mut db), updated);
}

#[test]
fn a_late_delivery_cannot_move_a_refund_ahead_of_earnings_or_reassignments() {
    let (_cluster, mut db) = fixture();
    db.batch_execute(r#"UPDATE "Invoice" SET "parentId"='new' WHERE id='visit';
       UPDATE "InvoiceRevision" SET "recordedAt"='2024-02-14 08:15:00.123' WHERE "parentId"='new';
       INSERT INTO "InvoiceRevision"("invoiceId","organisationId","parentId","totalAmount",currency,status,"recordedAt")
       VALUES ('visit','p','new',60,'USD','PAID','2024-01-21'),
              ('other','p','client',80,'USD','PAID','2025-03-01')"#).unwrap();
    assert_eq!(send(&mut db, &event())["invoice"]["parentId"], "new");
    assert_eq!(refunded_at(&mut db), instant("2024-02-14T08:15:00.123"));
    assert_eq!(
        snapshot(&mut db)[2][0]["createdAt"],
        "2024-01-10T12:15:00.001"
    );
}

#[test]
fn missing_charge_metadata_and_repeated_event_ids_do_not_duplicate_money() {
    let (_cluster, mut db) = fixture();
    let movements = [
        Movement {
            id: "same",
            amount: 20.,
            occurred_at: instant("2024-01-05T05:30:00"),
        },
        Movement {
            id: "same",
            amount: 20.,
            occurred_at: instant("2024-01-05T05:30:00"),
        },
    ];
    let r = Refund {
        payment_intent_id: None,
        reason: None,
        charge_id: None,
        movements: &movements,
        ..event()
    };
    let result = send(&mut db, &r);
    let meta = &result["invoice"]["metadata"];
    assert!(meta.get("refundId").is_none());
    assert!(meta.get("cancellationReason").is_none());
    assert_eq!(meta["keep"], true);
    let state = snapshot(&mut db);
    assert_eq!(state[2].as_array().unwrap().len(), 1);
    assert_eq!(state[2][0]["paymentId"], "latest");
    assert_eq!(state[2][0]["providerRefundId"], "same");
    assert_eq!(state[2][0]["reason"], Value::Null);
}

#[test]
fn two_simultaneous_deliveries_record_one_refund() {
    let (cluster, mut db) = fixture();
    let mut second = cluster.session(false);
    second
        .batch_execute("SET lock_timeout='3s'; SET statement_timeout='6s'")
        .unwrap();
    let barrier = Barrier::new(2);
    let invoke = |client: &mut Client| {
        barrier.wait();
        send(client, &event())["action"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let mut actions = std::thread::scope(|s| {
        let first = s.spawn(|| invoke(&mut second));
        [invoke(&mut db), first.join().unwrap()]
    });
    actions.sort();
    assert_eq!(actions, ["ALREADY_REFUNDED", "REFUNDED"]);
    let state = snapshot(&mut db);
    assert_eq!(state[2].as_array().unwrap().len(), 1);
    assert_eq!(state[3].as_array().unwrap().len(), 4);
}

#[test]
fn a_failed_last_write_rolls_back_every_prior_change() {
    let (_cluster, mut db) = fixture();
    db.batch_execute(
        r#"CREATE FUNCTION prevent_redate() RETURNS TRIGGER LANGUAGE plpgsql AS $$
       BEGIN RAISE EXCEPTION 'synthetic write failure'; END; $$;
       CREATE TRIGGER prevent BEFORE UPDATE ON "InvoiceRevision"
       FOR EACH ROW EXECUTE FUNCTION prevent_redate()"#,
    )
    .unwrap();
    let before = snapshot(&mut db);
    assert!(matches!(
        record_refund(&mut db, Some("p"), &event()),
        Err(Error::Storage(_))
    ));
    assert_eq!(snapshot(&mut db), before);
}

#[test]
fn partial_writes_or_invalid_provider_amounts_never_report_success() {
    let (_cluster, mut db) = fixture();
    let before = snapshot(&mut db);
    for amount in [f64::INFINITY, f64::NAN, -5.] {
        let invalid = Refund { amount, ..event() };
        assert!(matches!(
            record_refund(&mut db, Some("p"), &invalid),
            Err(Error::Invalid)
        ));
        let item = [Movement {
            id: "bad",
            amount,
            occurred_at: event().occurred_at.unwrap(),
        }];
        let invalid = Refund {
            movements: &item,
            ..event()
        };
        assert!(matches!(
            record_refund(&mut db, Some("p"), &invalid),
            Err(Error::Invalid)
        ));
    }
    db.batch_execute(
        r#"CREATE FUNCTION decline() RETURNS TRIGGER LANGUAGE plpgsql AS $$
        BEGIN RETURN NULL; END; $$;
        CREATE TRIGGER prevent BEFORE INSERT ON "Refund" FOR EACH ROW EXECUTE FUNCTION decline()"#,
    )
    .unwrap();
    assert!(matches!(
        record_refund(&mut db, Some("p"), &event()),
        Err(Error::Invalid)
    ));
    assert_eq!(snapshot(&mut db), before);
}

#[test]
fn only_the_named_invoice_waits_for_its_advisory_lock() {
    let (cluster, mut db) = fixture();
    let mut peer = cluster.session(false);
    peer.batch_execute("SET lock_timeout='200ms'; SET statement_timeout='4s'")
        .unwrap();
    let mut hold = db.transaction().unwrap();
    hold.query_one(
        "SELECT pg_advisory_xact_lock(hashtext('invoice-payment:visit'))",
        &[],
    )
    .unwrap();
    assert_eq!(
        send(
            &mut peer,
            &Refund {
                invoice_id: Some("other"),
                ..event()
            }
        )["action"],
        "REFUNDED"
    );
    let before = snapshot(&mut peer);
    assert!(
        matches!(record_refund(&mut peer,Some("p"),&event()),Err(Error::Storage(e)) if e.code()==Some(&postgres::error::SqlState::LOCK_NOT_AVAILABLE))
    );
    assert_eq!(snapshot(&mut peer), before);
    hold.execute(
        r#"UPDATE "Invoice" SET "organisationId"='q' WHERE id='visit'"#,
        &[],
    )
    .unwrap();
    hold.commit().unwrap();
    let moved = snapshot(&mut peer);
    assert_eq!(
        send(
            &mut peer,
            &Refund {
                invoice_id: None,
                ..event()
            }
        )["action"],
        "NO_INVOICE"
    );
    assert_eq!(snapshot(&mut peer), moved);
}

#[test]
fn a_missing_revision_is_allowed_but_a_suppressed_redate_rolls_back() {
    let (_cluster, mut db) = fixture();
    db.batch_execute(r#"ALTER TABLE "Invoice" DISABLE TRIGGER invoice_revision_after_write"#)
        .unwrap();
    assert_eq!(
        send(
            &mut db,
            &Refund {
                invoice_id: Some("other"),
                ..event()
            }
        )["action"],
        "REFUNDED"
    );
    db.batch_execute(r#"ALTER TABLE "Invoice" ENABLE TRIGGER invoice_revision_after_write;
        CREATE FUNCTION skip_date() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NULL; END $$;
        CREATE TRIGGER skip_date BEFORE UPDATE ON "InvoiceRevision" FOR EACH ROW EXECUTE FUNCTION skip_date()"#).unwrap();
    let before = snapshot(&mut db);
    assert!(matches!(
        record_refund(&mut db, Some("p"), &event()),
        Err(Error::Storage(_))
    ));
    assert_eq!(snapshot(&mut db), before);
}

#[test]
fn failed_ledger_writes_and_deferred_checks_are_atomic() {
    let (_cluster, mut db) = fixture();
    db.batch_execute(
        r#"CREATE FUNCTION prevent_write() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN IF TG_ARGV[0]='skip' THEN RETURN NULL; END IF;
        RAISE EXCEPTION 'synthetic rejection'; END $$;"#,
    )
    .unwrap();
    let before = snapshot(&mut db);
    for (target, when, skip) in [
        ("Refund", "BEFORE INSERT", false),
        ("Payment", "BEFORE UPDATE", false),
        ("Payment", "BEFORE UPDATE", true),
        ("Invoice", "BEFORE UPDATE", true),
        ("Invoice", "AFTER UPDATE", false),
    ] {
        let deferred = when == "AFTER UPDATE";
        let kind = if deferred { "CONSTRAINT" } else { "" };
        let delay = if deferred {
            "DEFERRABLE INITIALLY DEFERRED"
        } else {
            ""
        };
        let mode = if skip { "skip" } else { "raise" };
        db.batch_execute(&format!(
            r#"CREATE {kind} TRIGGER reject {when} ON "{target}" {delay}
            FOR EACH ROW EXECUTE FUNCTION prevent_write('{mode}')"#
        ))
        .unwrap();
        let result = record_refund(&mut db, Some("p"), &event());
        if skip && target == "Payment" {
            assert!(matches!(result, Err(Error::Invalid)));
        } else {
            assert!(matches!(result, Err(Error::Storage(_))));
        }
        assert_eq!(snapshot(&mut db), before);
        db.batch_execute(&format!(r#"DROP TRIGGER reject ON "{target}""#))
            .unwrap();
    }
}

#[test]
fn reconciliation_requires_a_complete_write_and_redated_revision() {
    let (_cluster, mut db) = fixture();
    send(&mut db, &event());
    let before = snapshot(&mut db);
    let moves = [Movement {
        id: "exact",
        amount: 20.,
        occurred_at: instant("2024-01-12T00:00:00"),
    }];
    let r = Refund {
        movements: &moves,
        ..event()
    };
    db.batch_execute(
        r#"CREATE FUNCTION prevent_replace() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN IF TG_ARGV[0]='skip' THEN RETURN NULL; END IF;
        RAISE EXCEPTION 'synthetic rejection'; END $$;"#,
    )
    .unwrap();
    for (table, mode) in [
        ("Refund", "skip"),
        ("Refund", "raise"),
        ("InvoiceRevision", "raise"),
    ] {
        db.batch_execute(&format!(
            r#"CREATE TRIGGER reject BEFORE UPDATE ON "{table}"
            FOR EACH ROW EXECUTE FUNCTION prevent_replace('{mode}')"#
        ))
        .unwrap();
        let result = record_refund(&mut db, Some("p"), &r);
        if mode == "skip" {
            assert!(matches!(result, Err(Error::Invalid)));
        } else {
            assert!(matches!(result, Err(Error::Storage(_))));
        }
        assert_eq!(snapshot(&mut db), before);
        db.batch_execute(&format!(r#"DROP TRIGGER reject ON "{table}""#))
            .unwrap();
    }
}

#[test]
fn invalid_invoice_fields_never_publish_an_incomplete_result() {
    let (_cluster, mut db) = fixture();
    for change in ["metadata='[]'", r#""paidAt"='infinity'"#] {
        db.batch_execute(&format!(
            r#"UPDATE "Invoice" SET {change} WHERE id='visit'"#
        ))
        .unwrap();
        let before = snapshot(&mut db);
        assert!(matches!(
            record_refund(&mut db, Some("p"), &event()),
            Err(Error::Invalid)
        ));
        assert_eq!(snapshot(&mut db), before);
    }
    db.batch_execute(r#"UPDATE "Invoice" SET "paidAt"=null,metadata=null;
        CREATE FUNCTION invalid_date() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN NEW."paidAt"='infinity'; RETURN NEW; END $$;
        CREATE TRIGGER invalid_date BEFORE UPDATE ON "Invoice" FOR EACH ROW EXECUTE FUNCTION invalid_date()"#).unwrap();
    let before = snapshot(&mut db);
    assert!(matches!(
        record_refund(&mut db, Some("p"), &event()),
        Err(Error::Invalid)
    ));
    assert_eq!(snapshot(&mut db), before);
}

#[test]
fn unavailable_reference_and_history_tables_fail_closed() {
    let (_cluster, mut db) = fixture();
    let moves = [Movement {
        id: "exact",
        amount: 20.,
        occurred_at: instant("2024-01-12T00:00:00"),
    }];
    let r = Refund {
        invoice_id: None,
        movements: &moves,
        ..event()
    };
    let before = snapshot(&mut db);
    for table in ["PaymentAttempt", "Invoice", "Payment", "Refund"] {
        db.batch_execute(&format!(r#"ALTER TABLE "{table}" RENAME TO hidden"#))
            .unwrap();
        let request = if table == "Payment" { &event() } else { &r };
        assert!(
            matches!(record_refund(&mut db,Some("p"),request),Err(Error::Storage(e)) if e.code()==Some(&postgres::error::SqlState::UNDEFINED_TABLE))
        );
        db.batch_execute(&format!(r#"ALTER TABLE hidden RENAME TO "{table}""#))
            .unwrap();
        assert_eq!(snapshot(&mut db), before);
    }
}

#[test]
fn the_last_refunded_revision_wins_a_millisecond_tie_by_integer_id() {
    let (_cluster, mut db) = fixture();
    db.batch_execute(
        r#"UPDATE "Invoice" SET status='REFUNDED' WHERE id='visit';
           UPDATE "Invoice" SET status='PAID' WHERE id='visit';
           UPDATE "InvoiceRevision" SET "recordedAt"='2024-01-11' WHERE "invoiceId"='visit';
           ALTER SEQUENCE "InvoiceRevision_id_seq" RESTART WITH 9007199254740993;"#,
    )
    .unwrap();
    let mut r = event();
    r.occurred_at = Some(instant("2024-01-12T00:00:00"));
    assert_eq!(send(&mut db, &r)["action"], "REFUNDED");
    let rows = db
        .query(
            r#"SELECT id,"recordedAt" FROM "InvoiceRevision" WHERE "invoiceId"='visit'
                         AND status='REFUNDED' ORDER BY id"#,
            &[],
        )
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0].get::<_, NaiveDateTime>(1),
        instant("2024-01-11T00:00:00")
    );
    assert_eq!(rows[1].get::<_, i64>(0), 9_007_199_254_740_993);
    assert_eq!(rows[1].get::<_, NaiveDateTime>(1), r.occurred_at.unwrap());
}
