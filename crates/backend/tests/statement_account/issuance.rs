use super::{SEED, database, ts};
use postgres::{Client, IsolationLevel, Transaction, error::SqlState};
use serde_json::{Value, json};
use yc_backend::statement::{
    account::LoadError,
    issuance::{IssueError, Request, generate},
};

fn request() -> Request<'static> {
    Request {
        organisation: "o",
        parent: "p",
        actor: "staff-a",
        key: "first",
        period_start: ts("02-01"),
        period_end: ts("03-01"),
        generated_at: ts("04-01"),
    }
}

// These fixture labels have the same ordering as the original service.
fn issue(tx: &mut Transaction<'_>, request: &Request<'_>) -> Value {
    generate(tx, request, str::cmp).unwrap()
}

fn error(tx: &mut Transaction<'_>, request: &Request<'_>, expected: u16, text: &str) {
    match generate(tx, request, str::cmp) {
        Err(IssueError::Read(LoadError::Client(status, detail))) => {
            assert_eq!((status, detail), (expected, text))
        }
        _ => panic!("missing statement error"),
    }
}

fn count(tx: &mut Transaction<'_>) -> i64 {
    tx.query_one(r#"SELECT count(*) FROM "ClientStatement""#, &[])
        .unwrap()
        .get(0)
}

#[test]
fn issuance_preserves_the_original_account_response_and_audited_actor() {
    database(|tx| {
        tx.batch_execute(SEED).unwrap();
        let issued = issue(tx, &request());
        let oracle: Value = serde_json::from_str(include_str!("expected.json")).unwrap();
        assert_eq!(issued["snapshot"], oracle);
        assert!(issued["id"].as_str().is_some_and(|id| id.len() == 36));
        let id = issued["id"].as_str().unwrap();
        let row = tx
            .query_one(
                r#"SELECT "generatedById", "createdAt" FROM "ClientStatement" WHERE id=$1"#,
                &[&id],
            )
            .unwrap();
        assert_eq!(row.get::<_, String>(0), "staff-a");
        let at: chrono::NaiveDateTime = row.get(1);
        assert_eq!(
            issued["createdAt"],
            at.and_utc()
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        );
        assert_eq!(
            issued["snapshot"]["currencies"][0]["openingBalance"],
            json!(0)
        );
        assert_eq!(
            issued["snapshot"]["currencies"][0]["closingBalance"],
            json!(34.88)
        );
    });
}

#[test]
fn a_retry_reads_the_immutable_document_after_history_changes() {
    database(|tx| {
        tx.batch_execute(SEED).unwrap();
        let first = issue(tx, &request());
        tx.batch_execute(
            r#"UPDATE "Parent" SET "firstName"='Updated';
            UPDATE "Invoice" SET "totalAmount"=75;"#,
        )
        .unwrap();
        let retry = Request {
            actor: "someone-else",
            generated_at: ts("04-02"),
            ..request()
        };
        assert_eq!(issue(tx, &retry), first);
        assert_eq!(count(tx), 1);
        let fresh = issue(
            tx,
            &Request {
                key: "second",
                ..request()
            },
        );
        assert_ne!(first["id"], fresh["id"]);
        assert_eq!(fresh["snapshot"]["client"]["firstName"], "Updated");
        assert_eq!(count(tx), 2);
    })
}

#[test]
fn a_key_cannot_be_reused_for_another_end_or_start() {
    database(|tx| {
        tx.batch_execute(SEED).unwrap();
        issue(tx, &request());
        for change in [
            Request {
                period_start: ts("01-31"),
                ..request()
            },
            Request {
                period_end: ts("03-02"),
                ..request()
            },
        ] {
            error(
                tx,
                &change,
                409,
                "This idempotency key was already used for a different statement period.",
            );
        }
        assert_eq!(count(tx), 1);
    })
}

#[test]
fn invalid_periods_never_replay_a_previous_document() {
    database(|tx| {
        tx.batch_execute(SEED).unwrap();
        issue(tx, &request());
        let mut req = request();
        req.period_start = req.period_end;
        error(
            tx,
            &req,
            400,
            "Statement period start must be before its end.",
        );
        req.period_start = ts("02-01");
        req.generated_at = ts("02-29");
        error(tx, &req, 400, "Statement period cannot end in the future.");
        req.generated_at = "2025-02-03T00:00:00Z".parse().unwrap();
        req.period_end = "2025-02-01T00:00:00.001Z".parse().unwrap();
        error(tx, &req, 400, "Statement period must be 366 days or less.");
        req.period_end = "2025-02-01T00:00:00Z".parse().unwrap();
        error(
            tx,
            &req,
            409,
            "This idempotency key was already used for a different statement period.",
        );
    })
}

#[test]
fn each_practice_and_parent_has_a_separate_key_space() {
    database(|tx| {
        tx.batch_execute(SEED).unwrap();
        let first = issue(tx, &request());
        let other = issue(
            tx,
            &Request {
                organisation: "other",
                ..request()
            },
        );
        assert_ne!(first["id"], other["id"]);
        error(
            tx,
            &Request {
                parent: "unknown",
                ..request()
            },
            404,
            "Client account not found.",
        );
        assert_eq!(count(tx), 2);
    })
}

#[test]
fn a_dropped_insert_cannot_report_success() {
    database(|tx| {
        tx.batch_execute(SEED).unwrap();
        tx.batch_execute(
            r#"CREATE FUNCTION skip_statement() RETURNS trigger LANGUAGE plpgsql AS $$
            BEGIN RETURN NULL; END $$;
            CREATE TRIGGER skip_statement BEFORE INSERT ON "ClientStatement"
            FOR EACH ROW EXECUTE FUNCTION skip_statement()"#,
        )
        .unwrap();
        assert!(matches!(
            generate(tx, &request(), str::cmp),
            Err(IssueError::Read(LoadError::Invalid))
        ));
        assert_eq!(count(tx), 0);
    })
}

#[test]
fn the_caller_can_rollback_a_new_issuance_without_extending_its_deadline() {
    database(|tx| {
        tx.batch_execute(SEED).unwrap();
        tx.batch_execute("SET LOCAL statement_timeout = '4s'")
            .unwrap();
        let mut child = tx.transaction().unwrap();
        issue(&mut child, &request());
        assert_eq!(count(&mut child), 1);
        let timeout: String = child
            .query_one("SHOW statement_timeout", &[])
            .unwrap()
            .get(0);
        assert_eq!(timeout, "4s");
        child.rollback().unwrap();
        assert_eq!(count(tx), 0);
    })
}

fn seeded() -> (super::Cluster, Client) {
    let (cluster, mut app) = super::migrated();
    app.batch_execute(
        r#"INSERT INTO "Parent"(id,"firstName",email,"createdFrom","updatedAt")
    VALUES('p','Pat','p@example.invalid','pms',now())"#,
    )
    .unwrap();
    app.batch_execute(SEED).unwrap();
    (cluster, app)
}

fn begin(app: &mut Client) -> Transaction<'_> {
    app.build_transaction()
        .isolation_level(IsolationLevel::RepeatableRead)
        .start()
        .unwrap()
}

#[test]
fn simultaneous_requests_retry_in_a_new_snapshot() {
    let (cluster, mut a) = seeded();
    let mut b = cluster.session(false);
    for conflict in [false, true] {
        let key = if conflict { "different" } else { "same" };
        let left = Request { key, ..request() };
        let right = Request {
            key,
            actor: "staff-b",
            period_start: if conflict {
                ts("01-31")
            } else {
                left.period_start
            },
            ..request()
        };
        let barrier = std::sync::Barrier::new(2);
        let attempt = |app: &mut Client, req: &Request<'_>| {
            let mut tx = begin(app);
            // Establish both snapshots before either insert can win.
            count(&mut tx);
            barrier.wait();
            match generate(&mut tx, req, str::cmp) {
                Ok(doc) => {
                    tx.commit().unwrap();
                    Some(doc)
                }
                Err(IssueError::Read(LoadError::Storage(e))) => {
                    tx.rollback().unwrap();
                    assert_eq!(e.code(), Some(&SqlState::T_R_SERIALIZATION_FAILURE));
                    None
                }
                e => panic!("unexpected outcome: {e:?}"),
            }
        };
        let (one, two) = std::thread::scope(|s| {
            let handle = s.spawn(|| attempt(&mut a, &left));
            let two = attempt(&mut b, &right);
            (handle.join().unwrap(), two)
        });
        let (winner, loser, doc) = match (one, two) {
            (Some(doc), None) => (&left, &right, doc),
            (None, Some(doc)) => (&right, &left, doc),
            _ => panic!("expected exactly one committed issuance"),
        };
        let mut retry = begin(&mut a);
        if conflict {
            error(
                &mut retry,
                loser,
                409,
                "This idempotency key was already used for a different statement period.",
            );
        } else {
            assert_eq!(issue(&mut retry, loser), doc);
        }
        let row = retry
            .query_one(
                r#"SELECT id,"generatedById",snapshot FROM "ClientStatement"
               WHERE "idempotencyKey"=$1"#,
                &[&key],
            )
            .unwrap();
        assert_eq!(row.get::<_, String>(0), doc["id"]);
        assert_eq!(row.get::<_, String>(1), winner.actor);
        assert_eq!(row.get::<_, Value>(2), doc["snapshot"]);
        retry.commit().unwrap();
    }
}

#[test]
fn replay_requires_snapshot_isolation_and_caps_long_deadlines() {
    let (_cluster, mut app) = seeded();
    let mut initial = begin(&mut app);
    let doc = issue(&mut initial, &request());
    initial.commit().unwrap();
    let mut weak = app
        .build_transaction()
        .isolation_level(IsolationLevel::ReadCommitted)
        .start()
        .unwrap();
    assert!(matches!(
        generate(&mut weak, &request(), str::cmp),
        Err(IssueError::Read(LoadError::Storage(_)))
    ));
    weak.rollback().unwrap();
    let mut strong = app
        .build_transaction()
        .isolation_level(IsolationLevel::Serializable)
        .start()
        .unwrap();
    strong
        .batch_execute("SET LOCAL statement_timeout='45s'")
        .unwrap();
    assert_eq!(issue(&mut strong, &request()), doc);
    assert_eq!(
        strong
            .query_one("SHOW statement_timeout", &[])
            .unwrap()
            .get::<_, String>(0),
        "10s"
    );
    strong.commit().unwrap();
}

#[test]
fn failed_reads_writes_and_commits_leave_no_document() {
    let (_cluster, mut app) = seeded();
    for (setup, code) in [
        (
            "SET LOCAL search_path=pg_catalog",
            SqlState::UNDEFINED_TABLE,
        ),
        (
            r#"ALTER TABLE "ClientStatement" ADD CHECK ("generatedById" <> 'staff-a')"#,
            SqlState::CHECK_VIOLATION,
        ),
        (
            r#"CREATE FUNCTION hide_statement() RETURNS trigger LANGUAGE plpgsql AS $$
            BEGIN PERFORM set_config('search_path','pg_catalog',true); RETURN NEW; END $$;
            CREATE TRIGGER hide_statement BEFORE INSERT ON "ClientStatement"
            FOR EACH ROW EXECUTE FUNCTION hide_statement()"#,
            SqlState::UNDEFINED_TABLE,
        ),
    ] {
        let mut tx = begin(&mut app);
        tx.batch_execute(setup).unwrap();
        assert!(matches!(
         generate(&mut tx, &request(), str::cmp),
         Err(IssueError::Read(LoadError::Storage(e))) if e.code() == Some(&code)
        ));
        tx.rollback().unwrap();
    }
    let mut tx = begin(&mut app);
    assert_eq!(count(&mut tx), 0);
    tx.batch_execute(
        r#"CREATE FUNCTION reject_document() RETURNS trigger LANGUAGE plpgsql AS $$
           BEGIN RAISE EXCEPTION 'deferred'; END $$;
           CREATE CONSTRAINT TRIGGER reject_commit AFTER INSERT ON "ClientStatement"
           DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION reject_document()"#,
    )
    .unwrap();
    issue(&mut tx, &request());
    assert_eq!(count(&mut tx), 1);
    assert_eq!(
        tx.commit().unwrap_err().code(),
        Some(&SqlState::RAISE_EXCEPTION)
    );
    assert_eq!(count(&mut begin(&mut app)), 0);
}

#[test]
fn missing_revisions_never_become_an_issued_snapshot() {
    database(|tx| {
        tx.batch_execute(SEED).unwrap();
        tx.batch_execute(r#"DELETE FROM "InvoiceRevision""#)
            .unwrap();
        assert!(matches!(
            generate(tx, &request(), str::cmp),
            Err(IssueError::Build(
                yc_backend::statement::StatementError::InvoiceHistory
            ))
        ));
        assert_eq!(count(tx), 0);
    });
}

#[test]
fn date_boundaries_match_js_millisecond_precision() {
    database(|tx| {
        tx.batch_execute(SEED).unwrap();
        let exact = issue(
            tx,
            &Request {
                period_start: ts("02-02"),
                ..request()
            },
        );
        let finer = issue(
            tx,
            &Request {
                key: "fine",
                period_start: "2024-02-02T00:00:00.000999Z".parse().unwrap(),
                ..request()
            },
        );
        assert_eq!(exact["snapshot"], finer["snapshot"]);
        let balances = tx
            .query_one(
                r#"SELECT snapshot #>> '{currencies,0,openingBalance}',
                      snapshot #>> '{currencies,0,closingBalance}'
               FROM "ClientStatement" WHERE "idempotencyKey"='fine'"#,
                &[],
            )
            .unwrap();
        assert_eq!(balances.get::<_, String>(0), "0");
        assert_eq!(balances.get::<_, String>(1), "34.88");
    })
}

#[test]
fn malformed_stored_records_are_never_replayed() {
    database(|tx| {
        tx.batch_execute(SEED).unwrap();
        issue(tx, &request());
        for field in ["id", "createdAt", "snapshot", "periodStart"] {
            let mut child = tx.transaction().unwrap();
            child
                .batch_execute(&format!(
                    r#"CREATE TEMP TABLE "ClientStatement" AS TABLE public."ClientStatement";
                UPDATE "ClientStatement" SET "{field}"=NULL"#
                ))
                .unwrap();
            assert!(matches!(
             generate(&mut child, &request(), str::cmp),
             Err(IssueError::Read(LoadError::Storage(e))) if e.code().is_none()
            ));
            child.rollback().unwrap();
        }
    });
}

#[test]
fn cumulative_read_budget_prevents_a_late_insert() {
    database(|tx| {
        tx.batch_execute(SEED).unwrap();
        // Each query stays under the SQL timeout, together they exceed the read budget.
        tx.batch_execute(
            r#"CREATE TEMP VIEW "Parent" AS
                 SELECT p.* FROM public."Parent" p CROSS JOIN pg_sleep(5.1);
               CREATE TEMP VIEW "UserProfile" AS
                 SELECT u.* FROM public."UserProfile" u CROSS JOIN pg_sleep(5.1);"#,
        )
        .unwrap();
        assert!(matches!(
            generate(tx, &request(), str::cmp),
            Err(IssueError::Read(LoadError::Invalid))
        ));
        assert_eq!(count(tx), 0);
    });
}
