mod coverage_shards;
mod diff_coverage;
mod lcov_check;
mod merge_coverage;

use serde::de::{DeserializeOwned, Error};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read};
use std::num::NonZeroU64;
use std::process::ExitCode;

// Require named fields even where a deserializer would accept a positional array.
struct Object<T>(T);

impl<'de, T: DeserializeOwned> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let json = <&RawValue>::deserialize(d)?.get();
        if !json.starts_with('{') {
            return Err(D::Error::custom("expected an object"));
        }
        serde_json::from_str(json)
            .map(Self)
            .map_err(D::Error::custom)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    version: u8,
    head: String,
    checkout: String,
    run_id: NonZeroU64,
    expected: Vec<Object<Expected>>,
    actual: Vec<Object<Actual>>,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Artifact {
    SourceTree(String),
    PackageSha256(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Check {
    app: String,
    job: String,
    platform: String,
    job_id: NonZeroU64,
    artifact: Artifact,
    kind: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expected {
    check: Object<Check>,
    #[serde(default, deserialize_with = "reason")]
    na_reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Actual {
    check: Object<Check>,
    head: String,
    checkout: String,
    run_id: NonZeroU64,
    status: String,
    count: u64,
    #[serde(default, deserialize_with = "reason")]
    reason: Option<String>,
}

fn reason<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let value = String::deserialize(d)?;
    if value.trim().is_empty() {
        return Err(D::Error::custom("empty reason"));
    }
    Ok(Some(value))
}

fn digest(value: &str, width: usize) -> bool {
    value.len() == width
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && value.bytes().any(|b| b != b'0')
}

fn label(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" ._-".contains(&b))
}

type Key<'a> = (&'a str, &'a str, &'a str);

fn index<'a, T>(
    rows: impl Iterator<Item = (&'a Check, &'a T)>,
) -> Result<BTreeMap<Key<'a>, &'a T>, &'static str> {
    let mut ids = BTreeSet::new();
    let mut checks = BTreeMap::new();
    for (check, row) in rows {
        let valid_artifact = match &check.artifact {
            Artifact::SourceTree(oid) => digest(oid, 40),
            Artifact::PackageSha256(hash) => digest(hash, 64),
        };
        let key = (
            check.app.as_str(),
            check.job.as_str(),
            check.platform.as_str(),
        );
        if ![key.0, key.1, key.2].into_iter().all(label)
            || !valid_artifact
            || !matches!(check.kind.as_str(), "files_scanned" | "tests_run")
        {
            return Err("invalid check identity, artifact or evidence kind");
        }
        if !ids.insert(check.job_id) || checks.insert(key, row).is_some() {
            return Err("duplicate check or job ID");
        }
    }
    Ok(checks)
}

enum Outcome {
    Passed,
    NotApplicable,
    Failed(&'static str),
}

fn compare(receipt: &Receipt, expected: &Expected, actual: &Actual) -> Outcome {
    use Outcome::{Failed, NotApplicable, Passed};

    let want = &expected.check.0;
    let got = &actual.check.0;
    if actual.run_id != receipt.run_id {
        Failed("wrong run")
    } else if got.job_id != want.job_id {
        Failed("wrong job ID")
    } else if actual.head != receipt.head {
        Failed("stale head")
    } else if actual.checkout != receipt.checkout {
        Failed("wrong checkout")
    } else if got.artifact != want.artifact {
        Failed("wrong artifact")
    } else if got.kind != want.kind {
        Failed("wrong evidence kind")
    } else if let Some(reason) = &expected.na_reason {
        if actual.status == "skipped" && actual.reason.as_ref() == Some(reason) && actual.count == 0
        {
            NotApplicable
        } else {
            Failed("N/A does not match")
        }
    } else if actual.status == "skipped" {
        Failed("unexpected skip")
    } else if actual.status != "success" {
        Failed("job did not succeed")
    } else if actual.count == 0 {
        Failed("zero count")
    } else {
        Passed
    }
}

fn doctor(input: &str) -> Result<u8, &'static str> {
    let Object(receipt) =
        serde_json::from_str::<Object<Receipt>>(input).map_err(|_| "invalid receipt format")?;
    if receipt.version != 1 || !digest(&receipt.head, 40) || !digest(&receipt.checkout, 40) {
        return Err("invalid version or run context");
    }
    if receipt.expected.is_empty() {
        return Err("empty expected list");
    }
    let expected = index(
        receipt
            .expected
            .iter()
            .map(|Object(row)| (&row.check.0, row)),
    )?;
    let actual = index(receipt.actual.iter().map(|Object(row)| (&row.check.0, row)))?;
    for row in actual.values() {
        if !digest(&row.head, 40)
            || !digest(&row.checkout, 40)
            || !matches!(
                row.status.as_str(),
                "success" | "failure" | "cancelled" | "timed_out" | "skipped"
            )
            || (row.status != "skipped" && row.reason.is_some())
        {
            return Err("invalid job context or status");
        }
    }

    let keys: BTreeSet<_> = expected.keys().chain(actual.keys()).collect();
    let (mut passed, mut failed, mut na) = (0, 0, 0);
    for key in keys {
        let (app, job, platform) = key;
        let outcome = match (expected.get(key), actual.get(key)) {
            (Some(want), Some(got)) => compare(&receipt, want, got),
            (Some(_), None) => Outcome::Failed("missing receipt"),
            _ => Outcome::Failed("unexpected receipt"),
        };
        let message = match outcome {
            Outcome::Passed => {
                passed += 1;
                "PASS"
            }
            Outcome::NotApplicable => {
                na += 1;
                "N/A"
            }
            Outcome::Failed(reason) => {
                failed += 1;
                reason
            }
        };
        println!("{app}/{job}/{platform} {message}");
    }
    if passed == 0 && failed == 0 {
        println!("No applicable checks");
    }
    println!("{passed} passed, {failed} failed, {na} N/A");
    Ok(u8::from(failed != 0 || passed == 0))
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    match args.next().as_deref().and_then(std::ffi::OsStr::to_str) {
        Some("diff-coverage") => return diff_coverage::run(args),
        Some("lcov-check") => return lcov_check::run(args),
        Some("check-shards") => return coverage_shards::run(args),
        Some("compare-coverage") => return merge_coverage::compare::run(args),
        Some("merge-coverage") => return merge_coverage::run(args),
        Some("doctor") if args.next().is_none() => {}
        _ => {
            eprintln!("Usage: cargo xtask doctor < receipt.json");
            return ExitCode::from(2);
        }
    }
    let mut input = String::new();
    let result = io::stdin()
        .read_to_string(&mut input)
        .map_err(|_| "cannot read receipt")
        .and_then(|_| doctor(&input));
    match result {
        Ok(code) => ExitCode::from(code),
        Err(message) => {
            eprintln!("Invalid input: {message}");
            ExitCode::from(2)
        }
    }
}
