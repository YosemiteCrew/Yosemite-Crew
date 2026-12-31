use serde_json::{Value, json};
use std::collections::HashMap;
use yc_backend::statement::*;

// Reference collation for the synthetic labels only. Node 24.22.3, ICU 78.3,
// en-US default localeCompare. Equal ranks are intentional. No fallback.
fn assert_history(case: Value) {
    let ranks: HashMap<String, u32> =
        serde_json::from_str(include_str!("statement/collation.json")).unwrap();
    let name = &case["name"];
    let input =
        serde_json::from_value(case["input"].clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
    let result = match build_client_statement_snapshot(input, |a, b| ranks[a].cmp(&ranks[b])) {
        Ok(snapshot) => serde_json::to_value(snapshot).unwrap(),
        Err(e) => json!({"message":e.to_string(),"statusCode":e.status_code()}),
    };
    assert_eq!(result, case["output"], "{name}");
}

// Captured from buildClientStatementSnapshot at e58982a5313ead3f64a1426e0d869c048add5c18.
#[test]
fn matches_dated_history_oracle() {
    let history = include_str!("statement/history.jsonl");
    assert_eq!(history.lines().count(), 155);
    for line in history.lines() {
        assert_history(serde_json::from_str(line).unwrap())
    }
}

macro_rules! regression {
 ($($name:ident),+ $(,)?)=>{$(
 #[test]
 fn $name(){
 let case=include_str!("statement/unicode.jsonl").lines()
 .chain(include_str!("statement/boundaries.jsonl").lines())
 .map(|s|serde_json::from_str::<Value>(s).unwrap())
 .find(|case|case["name"]==stringify!($name)).unwrap();
 assert_history(case)
 }
 )+};
}
regression!(
    accent_order,
    stable_equal,
    supplementary,
    locale_case,
    currency_order,
    currency_case,
    owner_identity,
    practice_identity,
    owner_at_transfer,
    receipt_identity,
    spring_midnight,
    fall_fold,
    missing_midnight,
    period_millisecond,
    bigint_order,
    bigint_owner,
    trim_set,
    keep_next_line,
    accent_case_ties,
);

#[test]
fn rejects_lossy_revision_ids() {
    let mut case: Value = serde_json::from_str(
        include_str!("statement/boundaries.jsonl")
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    let row = &mut case["input"]["invoices"][0]["revisions"][0];
    for id in [
        json!("9223372036854775808"),
        json!("-9223372036854775809"),
        json!("1e3"),
        json!("1.5"),
        json!(1.5),
        json!(null),
    ] {
        row["id"] = id;
        assert!(
            serde_json::from_value::<Revision>(row.clone()).is_err(),
            "revision ID assertion failed for {row}"
        );
    }
    row["id"] = json!(9_007_199_254_740_993_i64);
    assert_eq!(
        serde_json::from_value::<Revision>(row.clone()).unwrap().id,
        9_007_199_254_740_993
    );
}
