use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

fn receipt() -> Value {
    let head = "a".repeat(40);
    let checkout = "b".repeat(40);
    let lint = json!({
        "app": "mobile", "job": "lint", "platform": "android", "job_id": 11,
        "artifact": {"source_tree": "c".repeat(40)}, "kind": "files_scanned"
    });
    let tests = json!({
        "app": "mobile", "job": "native", "platform": "ios", "job_id": 12,
        "artifact": {"package_sha256": "d".repeat(64)}, "kind": "tests_run"
    });
    json!({
        "version": 1, "head": head, "checkout": checkout, "run_id": 7,
        "expected": [{"check": tests}, {"check": lint}],
        "actual": [
            {"check": lint, "head": head, "checkout": checkout, "run_id": 7,
             "status": "success", "count": 20},
            {"check": tests, "head": head, "checkout": checkout, "run_id": 7,
             "status": "success", "count": 3}
        ]
    })
}

fn invoke(args: &[&str], input: &[u8], code: i32) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_yc-xtask"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    let (message, empty) = if code == 2 {
        (output.stderr, output.stdout)
    } else {
        (output.stdout, output.stderr)
    };
    assert!(empty.is_empty());
    assert!(!message.is_empty());
    String::from_utf8(message).unwrap()
}

fn run(input: &Value, code: i32) -> String {
    invoke(&["doctor"], &serde_json::to_vec(input).unwrap(), code)
}

#[test]
fn mixed_evidence_is_matched_by_identity_and_sorted() {
    let mut doc = receipt();
    let expected = "mobile/lint/android PASS\nmobile/native/ios PASS\n2 passed, 0 failed, 0 N/A\n";
    assert_eq!(run(&doc, 0), expected);
    doc["actual"].as_array_mut().unwrap().reverse();
    assert_eq!(run(&doc, 0), expected);
}

#[test]
fn a_failed_platform_cannot_hide_behind_a_success() {
    let mut doc = receipt();
    let mut android = doc["expected"][0]["check"].clone();
    android["platform"] = json!("android");
    android["job_id"] = json!(11);
    android["artifact"] = json!({"package_sha256": "e".repeat(64)});
    doc["expected"][1]["check"] = android.clone();
    doc["actual"][0]["check"] = android;
    for status in ["failure", "cancelled", "timed_out"] {
        doc["actual"][1]["status"] = json!(status);
        assert_eq!(
            run(&doc, 1),
            "mobile/native/android PASS\nmobile/native/ios job did not succeed\n1 passed, 1 failed, 0 N/A\n"
        );
    }
}

#[test]
fn missing_platforms_and_unlisted_results_are_reported_separately() {
    let mut doc = receipt();
    doc["actual"].as_array_mut().unwrap().pop();
    assert!(run(&doc, 1).contains("mobile/native/ios missing receipt"));
    doc["actual"][0]["check"]["job"] = json!("aggregate");
    assert_eq!(
        run(&doc, 1),
        "mobile/aggregate/android unexpected receipt\nmobile/lint/android missing receipt\n\
         mobile/native/ios missing receipt\n0 passed, 3 failed, 0 N/A\n"
    );
    doc["actual"] = json!([]);
    assert!(run(&doc, 1).ends_with("0 passed, 2 failed, 0 N/A\n"));
}

#[test]
fn counts_must_be_known_positive_integers_of_the_expected_kind() {
    for index in 0..2 {
        let mut doc = receipt();
        let kind = if index == 0 {
            "tests_run"
        } else {
            "files_scanned"
        };
        doc["actual"][index]["check"]["kind"] = json!(kind);
        assert!(run(&doc, 1).contains("wrong evidence kind"));
        let mut doc = receipt();
        doc["actual"][index]["count"] = json!(0);
        assert!(run(&doc, 1).contains("zero count"));
        for bad in [Value::Null, json!("unknown"), json!(-1), json!(1.5)] {
            doc["actual"][index]["count"] = bad;
            run(&doc, 2);
        }
        doc["actual"][index]
            .as_object_mut()
            .unwrap()
            .remove("count");
        run(&doc, 2);
    }
}

#[test]
fn only_an_exact_predeclared_skip_is_not_applicable() {
    let mut doc = receipt();
    doc["actual"][1]["status"] = json!("skipped");
    doc["actual"][1]["count"] = json!(0);
    assert!(run(&doc, 1).contains("mobile/native/ios unexpected skip"));
    doc["expected"][0]["na_reason"] = json!("unsupported target");
    assert!(run(&doc, 1).contains("N/A does not match"));
    doc["actual"][1]["reason"] = json!("different target");
    assert!(run(&doc, 1).contains("N/A does not match"));
    doc["actual"][1]["reason"] = json!("unsupported target");
    assert_eq!(
        run(&doc, 0),
        "mobile/lint/android PASS\nmobile/native/ios N/A\n1 passed, 0 failed, 1 N/A\n"
    );
    doc["actual"][1]["head"] = json!("f".repeat(40));
    assert!(run(&doc, 1).contains("stale head"));
    doc["actual"][1]["head"] = doc["head"].clone();
    doc["actual"][1]["count"] = json!(5);
    run(&doc, 1);
    doc["actual"][1]["status"] = json!("success");
    run(&doc, 2);
    doc["actual"][1].as_object_mut().unwrap().remove("reason");
    run(&doc, 1);
}

#[test]
fn empty_and_all_not_applicable_lists_never_pass() {
    let mut doc = receipt();
    for index in 0..2 {
        doc["expected"][index]["na_reason"] = json!("unavailable here");
        doc["actual"][index]["status"] = json!("skipped");
        doc["actual"][index]["count"] = json!(0);
        doc["actual"][index]["reason"] = json!("unavailable here");
    }
    assert!(run(&doc, 1).ends_with("No applicable checks\n0 passed, 0 failed, 2 N/A\n"));
    doc["expected"] = json!([]);
    run(&doc, 2);
    doc["actual"] = json!([]);
    run(&doc, 2);
}

#[test]
fn duplicate_keys_and_reused_job_ids_are_invalid() {
    for side in ["expected", "actual"] {
        let mut doc = receipt();
        doc[side][1]["check"]["job_id"] = doc[side][0]["check"]["job_id"].clone();
        assert!(run(&doc, 2).contains("duplicate"));
        doc[side][1]["check"] = doc[side][0]["check"].clone();
        doc[side][1]["check"]["job_id"] = json!(99);
        assert!(run(&doc, 2).contains("duplicate"));
    }
}

#[test]
fn each_result_is_bound_to_the_run_and_tested_artifact() {
    for (field, value, message) in [
        ("head", json!("1".repeat(40)), "stale head"),
        ("checkout", json!("2".repeat(40)), "wrong checkout"),
        ("run_id", json!(70), "wrong run"),
    ] {
        let mut doc = receipt();
        doc["actual"][1][field] = value;
        assert!(run(&doc, 1).contains(&format!("mobile/native/ios {message}")));
    }
    let mut doc = receipt();
    doc["actual"][1]["check"]["job_id"] = json!(21);
    assert!(run(&doc, 1).contains("wrong job ID"));
    for artifact in [
        json!({"source_tree":"c".repeat(40)}),
        json!({"package_sha256":"e".repeat(64)}),
    ] {
        let mut doc = receipt();
        doc["expected"][0]["check"]["artifact"] = artifact;
        assert!(run(&doc, 1).contains("wrong artifact"));
    }
}

#[test]
fn strict_input_rejects_malformed_receipts_without_echoing_them() {
    let valid = receipt().to_string();
    for bad in [
        String::new(),
        "{}".into(),
        "[]".into(),
        format!("{valid} null"),
        valid.replacen('{', "{\"version\":1,", 1),
        valid.replacen("\"count\":", "\"count\":4,\"count\":", 1),
        valid.replacen("\"check\":{", "\"check\":{\"extra\":1,", 1),
        valid.replacen("\"run_id\":", "\"extra\":0,\"run_id\":", 1),
    ] {
        invoke(&["doctor"], bad.as_bytes(), 2);
    }
    for (path, bad) in [
        ("/version", json!(2)),
        ("/run_id", json!(0)),
        ("/head", json!("a".repeat(39))),
        ("/checkout", json!("0".repeat(40))),
        ("/actual/0/head", json!("x".repeat(40))),
        ("/actual/0/checkout", json!("")),
        ("/actual/0/run_id", json!(0)),
        ("/actual/0/status", json!("pending")),
        ("/expected/0/check/job_id", json!(0)),
        ("/actual/0/check/app", json!(" ")),
        ("/actual/0/check/job", json!("unsafe\nlabel")),
        ("/actual/0/check/platform", json!("ios ")),
        ("/actual/0/check/kind", json!("other")),
        (
            "/actual/0/check/artifact",
            json!({"source_tree": "a".repeat(64)}),
        ),
        (
            "/expected/0/check/artifact",
            json!({"package_sha256": "a".repeat(40)}),
        ),
        (
            "/expected/0/check/artifact",
            json!({"unknown": "private text"}),
        ),
    ] {
        let mut doc = receipt();
        *doc.pointer_mut(path).unwrap() = bad;
        assert!(!run(&doc, 2).contains("private text"));
    }
    let mut doc = receipt();
    doc["expected"][0] = json!([doc["expected"][0]["check"]]);
    run(&doc, 2);
    for reason in [json!("  "), Value::Null] {
        let mut doc = receipt();
        doc["expected"][0]["na_reason"] = reason;
        run(&doc, 2);
    }
}

#[test]
fn doctor_accepts_only_stdin_and_no_extra_arguments() {
    for args in [&[][..], &["other"], &["doctor", "receipt.json"]] {
        assert!(invoke(args, b"", 2).starts_with("Usage:"));
    }
    assert!(invoke(&["doctor"], &[0xff], 2).contains("cannot read receipt"));
}
