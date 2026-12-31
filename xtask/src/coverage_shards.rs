//! Verify the planned jobs against the downloaded artifacts before reading any totals.
use super::{Object, diff_coverage::Unique};
use serde::Deserialize;
use serde::de::IgnoredAny;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Error};
use std::num::NonZeroU32;
use std::path::Path;
use std::process::ExitCode;

#[derive(Deserialize)]
struct Plan {
    include: Vec<Object<Leg>>,
}

#[derive(Deserialize, PartialEq)]
struct Leg {
    app_key: String,
    dir: String,
    workspace: String,
    shard: NonZeroU32,
    shards: NonZeroU32,
    coverage: bool,
    uses_jest: bool,
}

fn expected(plan: Plan, app: &str, dir: &str) -> io::Result<BTreeMap<OsString, Leg>> {
    let mut legs = BTreeMap::new();
    for Object(leg) in plan.include {
        if leg.app_key != app && leg.dir != dir {
            continue;
        }
        if leg.app_key != app
            || leg.dir != dir
            || !leg.coverage
            || !leg.uses_jest
            || leg.workspace.trim().is_empty()
            || leg.shard > leg.shards
        {
            return Err(Error::other("invalid coverage leg"));
        }
        let name = format!("coverage-{app}-shard-{}", leg.shard);
        if legs.insert(OsString::from(name), leg).is_some() {
            return Err(Error::other("duplicate coverage leg"));
        }
    }
    let Some(first) = legs.values().next() else {
        return Err(Error::other("no planned coverage legs"));
    };
    if legs
        .values()
        .any(|leg| leg.shards.get() as usize != legs.len() || leg.workspace != first.workspace)
    {
        return Err(Error::other("inconsistent coverage plan"));
    }
    Ok(legs)
}

#[derive(Deserialize)]
struct Branch {
    locations: Vec<Object<IgnoredAny>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Source {
    path: String,
    statement_map: Unique<Object<IgnoredAny>>,
    fn_map: Unique<Object<IgnoredAny>>,
    branch_map: Unique<Object<Branch>>,
    s: Unique<u64>,
    f: Unique<u64>,
    b: Unique<Vec<u64>>,
}

fn verify_report(bytes: &[u8], dir: &Path) -> io::Result<()> {
    let files: Unique<Object<Source>> = serde_json::from_slice(bytes)?;
    let root = std::env::current_dir()?;
    let mut measured = false;
    for (name, Object(source)) in files.0 {
        let path = Path::new(&name);
        let relative = path.strip_prefix(&root).unwrap_or(path);
        if name != source.path
            || relative.is_absolute()
            || relative
                .components()
                .any(|c| c == std::path::Component::ParentDir)
            || (relative.starts_with("apps") && !relative.starts_with(dir))
            || !source.statement_map.0.keys().eq(source.s.0.keys())
            || !source.fn_map.0.keys().eq(source.f.0.keys())
            || !source.branch_map.0.keys().eq(source.b.0.keys())
            || source.b.0.values().zip(source.branch_map.0.values()).any(
                |(hits, Object(branch))| hits.is_empty() || hits.len() != branch.locations.len(),
            )
        {
            return Err(Error::other("inconsistent coverage report"));
        }
        measured |= relative.starts_with(dir) && !source.s.0.is_empty();
    }
    if !measured {
        return Err(Error::other("no measured app statements"));
    }
    Ok(())
}

fn entries(path: &Path) -> io::Result<Vec<(OsString, fs::FileType)>> {
    fs::read_dir(path)?
        .map(|item| {
            let entry = item?;
            Ok((entry.file_name(), entry.file_type()?))
        })
        .collect()
}

fn verify_artifact(path: &Path, leg: &Leg) -> io::Result<()> {
    let mut names = Vec::new();
    for (name, kind) in entries(path)? {
        if !kind.is_file() {
            return Err(Error::other("expected regular report files"));
        }
        names.push(name);
    }
    names.sort();
    if names != ["coverage-final.json", "shard.json"] {
        return Err(Error::other("expected one report and one shard identity"));
    }
    let Object(actual) =
        serde_json::from_slice::<Object<Leg>>(&fs::read(path.join("shard.json"))?)?;
    if &actual != leg {
        return Err(Error::other("shard identity differs from plan"));
    }
    verify_report(
        &fs::read(path.join("coverage-final.json"))?,
        Path::new(&leg.dir),
    )
}

fn verify_download(root: &Path, mut missing: BTreeMap<OsString, Leg>) -> io::Result<()> {
    let artifacts = entries(root)?;
    // A single matching artifact may be unpacked directly into the download root.
    if artifacts
        .iter()
        .any(|(name, _)| name == "coverage-final.json")
    {
        let mut planned = missing.values();
        let (Some(leg), None) = (planned.next(), planned.next()) else {
            return Err(Error::other(
                "flat download requires a single planned shard",
            ));
        };
        return verify_artifact(root, leg);
    }
    for (name, kind) in artifacts {
        let Some(leg) = missing.remove(&name) else {
            return Err(Error::other(format!("unexpected artifact {name:?}")));
        };
        if !kind.is_dir() {
            return Err(Error::other("expected an artifact directory"));
        }
        verify_artifact(&root.join(&name), &leg)
            .map_err(|e| Error::other(format!("{name:?}: {e}")))?;
    }
    if !missing.is_empty() {
        return Err(Error::other(format!(
            "missing artifacts: {:?}",
            missing.keys()
        )));
    }
    Ok(())
}

fn check(mut args: impl Iterator<Item = OsString>) -> io::Result<()> {
    let (Some(app), Some(dir), None) = (args.next(), args.next(), args.next()) else {
        return Err(Error::other("usage: check-shards <app> <app-dir>"));
    };
    let (Some(app), Some(dir)) = (app.to_str(), dir.to_str()) else {
        return Err(Error::other("invalid argument encoding"));
    };
    if app.is_empty()
        || !app.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || !dir.starts_with("apps/")
        || dir.split('/').any(|p| matches!(p, "" | "." | ".."))
    {
        return Err(Error::other("invalid app or directory"));
    }
    let Object(plan) = serde_json::from_str(&io::read_to_string(io::stdin().lock())?)?;
    let planned = expected(plan, app, dir)?;
    let total = planned.len();
    let root = Path::new("shards");
    if !root.symlink_metadata()?.is_dir() {
        return Err(Error::other("expected a direct shard directory"));
    }
    verify_download(root, planned)?;
    println!("Verified {total} planned coverage shards for {app}");
    Ok(())
}

pub(super) fn run(args: impl Iterator<Item = OsString>) -> ExitCode {
    match check(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("check-shards: {e}");
            ExitCode::FAILURE
        }
    }
}
