//! Match counters by source location and check each LCOV against its own JSON.
use super::{Coverage, File, Site, Span, directory, read_shard};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::{Error, Result};
use std::path::Path;
use std::process::ExitCode;

fn indexed<T, H>(sites: &[Site<T, H>]) -> BTreeMap<Span, Vec<(&T, &H)>> {
    let mut groups = BTreeMap::new();
    for site in sites {
        groups
            .entry(site.key)
            .or_insert_with(Vec::new)
            .push((&site.meta, &site.hits));
    }
    groups
}

fn equivalent(left: &File, right: &File) -> bool {
    left.extra == right.extra
        && indexed(&left.statements) == indexed(&right.statements)
        && indexed(&left.functions) == indexed(&right.functions)
        && indexed(&left.branches) == indexed(&right.branches)
}

fn totals(rows: &mut Vec<String>, metric: &str, hits: impl Iterator<Item = u64>) {
    let (found, hit) = hits.fold((0_usize, 0_usize), |(n, h), count| {
        (n + 1, h + usize::from(count > 0))
    });
    rows.push(format!("{metric}F:{found}"));
    rows.push(format!("{metric}H:{hit}"));
}

fn expected_rows(file: &File) -> Vec<String> {
    let mut rows = Vec::new();
    let mut lines = BTreeMap::new();
    for site in &file.statements {
        let n = lines.entry(site.meta.start.line).or_insert(0_u64);
        *n = site.hits.max(*n);
    }
    for (line, hits) in &lines {
        rows.push(format!("DA:{line},{hits}"));
    }
    totals(&mut rows, "L", lines.into_values());
    for site in &file.functions {
        let f = &site.meta;
        let line = f.decl.as_ref().unwrap_or(&f.loc).start.line;
        rows.push(format!("FN:{line},{}", f.name));
        rows.push(format!("FNDA:{},{}", site.hits, f.name));
    }
    totals(&mut rows, "FN", file.functions.iter().map(|s| s.hits));
    for branch in &file.branches {
        for (arm, hits) in branch.hits.iter().enumerate() {
            rows.push(format!(
                "BRDA:{},{},{arm},{hits}",
                branch.meta.loc.start.line, branch.id
            ));
        }
    }
    totals(
        &mut rows,
        "BR",
        file.branches.iter().flat_map(|b| b.hits.iter().copied()),
    );
    rows
}

// Row order is incidental except for occurrences sharing a function name.
// Keep every occurrence so duplicated rows cannot hide missing ones.
fn grouped<'a>(rows: impl Iterator<Item = &'a str>) -> BTreeMap<(&'a str, &'a str), Vec<&'a str>> {
    let mut groups = BTreeMap::new();
    for row in rows {
        let key = match row.split_once(':') {
            Some((tag @ ("FN" | "FNDA"), value)) => {
                (tag, value.split_once(',').map_or("", |(_, name)| name))
            }
            _ => (row, ""),
        };
        groups.entry(key).or_insert_with(Vec::new).push(row);
    }
    groups
}

fn verify_lcov(text: &str, files: &Coverage) -> Result<()> {
    let mut seen = BTreeSet::new();
    let mut lines = text.lines();
    while let Some(header) = lines.next() {
        let Some(path) = lines.next().and_then(|line| line.strip_prefix("SF:")) else {
            return Err(Error::other("missing source record"));
        };
        let Some(file) = files.get(path) else {
            return Err(Error::other(format!("unknown LCOV source: {path}")));
        };
        if header != "TN:" || !seen.insert(path) {
            return Err(Error::other(format!(
                "invalid or repeated LCOV record: {path}"
            )));
        }
        let rows = grouped(lines.by_ref().take_while(|line| *line != "end_of_record"));
        let expected = expected_rows(file);
        if rows != grouped(expected.iter().map(String::as_str)) {
            return Err(Error::other(format!(
                "LCOV counters differ from JSON: {path}"
            )));
        }
    }
    if seen.len() != files.len() || text.lines().next_back() != Some("end_of_record") {
        return Err(Error::other("incomplete LCOV report"));
    }
    Ok(())
}

fn read(dir: &Path, cwd: &Path) -> Result<Coverage> {
    directory(dir, false).map_err(Error::other)?;
    let json = dir.join("coverage-final.json");
    let lcov = dir.join("lcov.info");
    if !json.symlink_metadata()?.is_file() || !lcov.symlink_metadata()?.is_file() {
        return Err(Error::other("expected regular reports"));
    }
    let mut files = Coverage::new();
    read_shard(&json, cwd, &mut files).map_err(Error::other)?;
    if files.values().all(|f| f.statements.is_empty()) {
        return Err(Error::other("no executable statements"));
    }
    verify_lcov(&fs::read_to_string(lcov)?, &files)?;
    Ok(files)
}

fn compare(args: impl Iterator<Item = OsString>) -> Result<usize> {
    let paths = args.collect::<Vec<_>>();
    let [left, right] = paths.as_slice() else {
        return Err(Error::other("expected two report directories"));
    };
    let cwd = std::env::current_dir()?;
    if cwd.join(left) == cwd.join(right) {
        return Err(Error::other("expected distinct report directories"));
    }
    let left = read(Path::new(left), &cwd)?;
    verify_output(&left, Path::new(right), &cwd)?;
    Ok(left.len())
}

pub(super) fn verify_output(left: &Coverage, dir: &Path, cwd: &Path) -> Result<()> {
    let right = read(dir, cwd)?;
    if left.keys().ne(right.keys()) {
        return Err(Error::other("coverage sources differ"));
    }
    for (path, file) in left {
        if !equivalent(file, &right[path]) {
            return Err(Error::other(format!(
                "coverage counters or locations differ: {path}"
            )));
        }
    }
    Ok(())
}

pub(crate) fn run(args: impl Iterator<Item = OsString>) -> ExitCode {
    match compare(args) {
        Ok(n) => {
            println!("compare-coverage: matched {n} files");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("compare-coverage: {e}");
            ExitCode::FAILURE
        }
    }
}
