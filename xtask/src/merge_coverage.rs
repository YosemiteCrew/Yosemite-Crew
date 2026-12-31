//! Combine Istanbul shards by source range. Numeric IDs are local to each shard.
pub(super) mod compare;

use super::Object;
use super::diff_coverage::{Floor, Unique};
use serde::ser::{SerializeMap, Serializer};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::{BufWriter, Write};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

type Result<T> = std::result::Result<T, String>;
type Extra = BTreeMap<String, serde_json::Value>;
const METRICS: [&str; 4] = ["statements", "branches", "functions", "lines"];
const MAX_COUNT: u64 = (1 << 53) - 1;

#[derive(Clone, Copy, Deserialize, Serialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(deny_unknown_fields)]
struct Position {
    line: NonZeroU32,
    column: i64,
}

#[derive(Clone, Copy, Deserialize, Serialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(deny_unknown_fields)]
struct Span {
    start: Position,
    end: Position,
}

impl Span {
    fn valid(self, v8: bool) -> bool {
        // A V8 range at the preceding newline starts one column before the next line.
        let newline = v8 && self.start.line.get() > 1 && self.start.column == -1;
        (newline || u32::try_from(self.start.column).is_ok())
            && u32::try_from(self.end.column).is_ok()
            && self.start <= self.end
    }
}

#[derive(Deserialize, Serialize, PartialEq)]
struct Function {
    name: String,
    loc: Span,
    #[serde(skip_serializing_if = "Option::is_none")]
    decl: Option<Span>,
    #[serde(flatten)]
    extra: Extra,
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(untagged)]
enum Arm {
    Measured(Span),
    Unmapped(serde_json::Value),
}

#[derive(Deserialize, Serialize, PartialEq)]
struct Branch {
    loc: Span,
    locations: Vec<Arm>,
    #[serde(flatten)]
    extra: Extra,
}

impl Branch {
    fn v8_range(&self) -> bool {
        self.extra.get("type").is_some_and(|kind| kind == "branch")
            && self.extra.get("line").and_then(serde_json::Value::as_u64)
                == Some(self.loc.start.line.get().into())
            && matches!(&self.locations[..], [Arm::Measured(arm)] if *arm == self.loc)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Input {
    path: String,
    statement_map: Unique<Object<Span>>,
    fn_map: Unique<Object<Function>>,
    branch_map: Unique<Object<Branch>>,
    s: Unique<u64>,
    f: Unique<u64>,
    b: Unique<Vec<u64>>,
    #[serde(flatten)]
    extra: Extra,
}

struct Site<T, H> {
    id: u32,
    key: Span,
    range: Span,
    meta: T,
    hits: H,
}

fn sites<T: PartialEq, H>(
    map: Unique<Object<T>>,
    hits: Unique<H>,
    repeatable: impl Fn(&T) -> bool,
    spans: impl Fn(&T, &H) -> Option<(Span, Span)>,
) -> Result<Vec<Site<T, H>>> {
    if !map.0.keys().eq(hits.0.keys()) {
        return Err("metadata and count keys differ".into());
    }
    let mut keys = BTreeMap::new();
    let mut result: Vec<Site<T, H>> = Vec::with_capacity(map.0.len());
    for ((id, Object(meta)), hits) in map.0.into_iter().zip(hits.0.into_values()) {
        let index = id.parse::<u32>().map_err(|_| "invalid index")?;
        if index.to_string() != id || index == u32::MAX {
            return Err("noncanonical index".into());
        }
        let (key, range) = spans(&meta, &hits).ok_or("invalid metadata or count")?;
        if let Some(i) = keys.insert(key, result.len())
            && (!repeatable(&meta) || result[i].meta != meta)
        {
            return Err("invalid or ambiguous source range".into());
        }
        result.push(Site {
            id: index,
            key,
            range,
            meta,
            hits,
        });
    }
    result.sort_unstable_by_key(|s| s.id);
    Ok(result)
}

fn add(a: u64, b: u64) -> Result<u64> {
    if a + b > MAX_COUNT {
        return Err("count exceeds exact integer range".into());
    }
    Ok(a + b)
}

// An unmatched inner range inherits only the closest enclosing range's hits.
// Search the unmodified opposite shard so inherited hits cannot feed back.
fn nearest<T, H>(range: Span, other: &[Site<T, H>]) -> Option<&H> {
    let mut best: Option<&Site<T, H>> = None;
    for site in other {
        if site.range.start <= range.start
            && site.range.end >= range.end
            && best.is_none_or(|old| {
                // Columns break ties only on the corresponding line of the inner range.
                let next = site.range;
                let prior = old.range;
                next.start.line > prior.start.line
                    || next.end.line < prior.end.line
                    || (next.start.line == range.start.line
                        && next.start.column > prior.start.column)
                    || (next.end.line == range.end.line && next.end.column < prior.end.column)
            })
        {
            best = Some(site);
        }
    }
    best.map(|s| &s.hits)
}

fn combine<T, H: Clone>(
    left: &mut Vec<Site<T, H>>,
    right: Vec<Site<T, H>>,
    sum: impl Fn(&H, &H) -> Result<H>,
    compatible: impl Fn(&T, &T) -> bool,
) -> Result<()> {
    // Repeated mapped branches keep their first slot and last count on each side.
    // Containment still uses every original range in numeric ID order.
    let lhs: BTreeMap<_, _> = left.iter().map(|s| (s.key, s)).collect();
    let rhs: BTreeMap<_, _> = right.iter().map(|s| (s.key, s)).collect();
    let mut counts = BTreeMap::new();
    for (&key, site) in &lhs {
        let other = if let Some(pair) = rhs.get(&key) {
            if !compatible(&site.meta, &pair.meta) {
                return Err("incompatible ranges for matching counters".into());
            }
            Some(&pair.hits)
        } else {
            nearest(site.range, &right)
        };
        let hits = match other {
            Some(h) => sum(&site.hits, h)?,
            None => site.hits.clone(),
        };
        counts.insert(key, hits);
    }
    for (&key, site) in &rhs {
        if lhs.contains_key(&key) {
            continue;
        }
        let hits = match nearest(site.range, left) {
            Some(h) => sum(&site.hits, h)?,
            None => site.hits.clone(),
        };
        counts.insert(key, hits);
    }
    left.extend(right);
    let mut id = 0;
    left.retain_mut(|site| {
        let Some(hits) = counts.remove(&site.key) else {
            return false;
        };
        site.hits = hits;
        site.id = id;
        id += 1;
        true
    });
    Ok(())
}

struct File {
    path: String,
    statements: Vec<Site<Span, u64>>,
    functions: Vec<Site<Function, u64>>,
    branches: Vec<Site<Branch, Vec<u64>>>,
    extra: Extra,
}

impl File {
    fn parse(input: Input) -> Result<Self> {
        if input.extra.contains_key("bT") || input.extra.get("all").is_some_and(|v| !v.is_boolean())
        {
            return Err("unsupported coverage flags".into());
        }
        let statements = sites(
            input.statement_map,
            input.s,
            |_| false,
            |s, h| (*h <= MAX_COUNT && s.valid(false)).then_some((*s, *s)),
        )?;
        let functions = sites(
            input.fn_map,
            input.f,
            |_| false,
            |f, h| {
                let v8 = f.decl == Some(f.loc)
                    && f.extra.get("line").and_then(serde_json::Value::as_u64)
                        == Some(f.loc.start.line.get().into());
                (*h <= MAX_COUNT
                    && f.loc.valid(v8)
                    && !f.name.contains(char::is_control)
                    && f.decl.is_none_or(|decl| decl.valid(v8)))
                .then_some((f.loc, f.loc))
            },
        )?;
        let branches = sites(input.branch_map, input.b, Branch::v8_range, |b, h| {
            let Arm::Measured(first) = b.locations.first()? else {
                return None;
            };
            let v8 = b.v8_range();
            if !first.valid(v8) || !b.loc.valid(v8) {
                return None;
            }
            // An if without an explicit else still has a counter for its unlocated second arm.
            let valid = b.locations.iter().skip(1).all(|arm| match arm {
                Arm::Measured(span) => span.valid(false),
                Arm::Unmapped(value) => {
                    b.locations.len() == 2
                        && b.extra.get("type").is_some_and(|kind| kind == "if")
                        && *value == serde_json::json!({"start":{},"end":{}})
                }
            });
            (b.locations.len() == h.len() && valid && h.iter().all(|n| *n <= MAX_COUNT))
                .then_some((*first, b.loc))
        })?;
        Ok(Self {
            path: input.path,
            statements,
            functions,
            branches,
            extra: input.extra,
        })
    }

    fn placeholder(&self) -> bool {
        self.extra.get("all").and_then(|v| v.as_bool()) == Some(true)
    }

    fn merge(&mut self, other: Self) -> Result<()> {
        if other.placeholder() {
            return Ok(());
        }
        if self.placeholder() {
            *self = other;
            return Ok(());
        }
        combine(
            &mut self.statements,
            other.statements,
            |a, b| add(*a, *b),
            |_, _| true,
        )?;
        combine(
            &mut self.functions,
            other.functions,
            |a, b| add(*a, *b),
            |_, _| true,
        )?;
        combine(
            &mut self.branches,
            other.branches,
            |a, b| {
                if a.len() != b.len() {
                    return Err("incompatible branch widths".into());
                }
                a.iter().zip(b).map(|(&x, &y)| add(x, y)).collect()
            },
            |a, b| a.locations == b.locations,
        )
    }
}

fn write_sites<S: SerializeMap, T: Serialize, H: Serialize>(
    map: &mut S,
    name: &str,
    counts: &str,
    sites: &[Site<T, H>],
) -> std::result::Result<(), S::Error> {
    map.serialize_entry(
        name,
        &sites
            .iter()
            .map(|s| (s.id, &s.meta))
            .collect::<BTreeMap<_, _>>(),
    )?;
    map.serialize_entry(
        counts,
        &sites
            .iter()
            .map(|s| (s.id, &s.hits))
            .collect::<BTreeMap<_, _>>(),
    )
}

impl Serialize for File {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("path", &self.path)?;
        write_sites(&mut map, "statementMap", "s", &self.statements)?;
        write_sites(&mut map, "fnMap", "f", &self.functions)?;
        write_sites(&mut map, "branchMap", "b", &self.branches)?;
        for (k, v) in &self.extra {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

#[derive(Default, Clone, Copy)]
struct Count {
    covered: usize,
    total: usize,
}

impl Count {
    fn from_hits(values: impl Iterator<Item = u64>) -> Self {
        let mut count = Self::default();
        for n in values {
            count.total += 1;
            count.covered += usize::from(n != 0);
        }
        count
    }

    fn percent(self) -> f64 {
        if self.total == 0 {
            return 100.0;
        }
        ((self.covered as u128 * 10_000) / self.total as u128) as f64 / 100.0
    }
}

fn record(output: &mut impl Write, path: &str, file: &File) -> std::io::Result<[Count; 4]> {
    let mut lines = BTreeMap::new();
    for site in &file.statements {
        let n = lines.entry(site.range.start.line).or_insert(0_u64);
        *n = (*n).max(site.hits);
    }
    let counts = [
        Count::from_hits(file.statements.iter().map(|s| s.hits)),
        Count::from_hits(file.branches.iter().flat_map(|s| s.hits.iter().copied())),
        Count::from_hits(file.functions.iter().map(|s| s.hits)),
        Count::from_hits(lines.values().copied()),
    ];
    let [_, branches, functions, source] = counts;
    writeln!(output, "TN:\nSF:{path}")?;
    for s in &file.functions {
        let line = s.meta.decl.unwrap_or(s.meta.loc).start.line;
        writeln!(output, "FN:{line},{}", s.meta.name)?;
    }
    writeln!(output, "FNF:{}\nFNH:{}", functions.total, functions.covered)?;
    for s in &file.functions {
        writeln!(output, "FNDA:{},{}", s.hits, s.meta.name)?;
    }
    for (line, n) in lines {
        writeln!(output, "DA:{line},{n}")?;
    }
    writeln!(output, "LF:{}\nLH:{}", source.total, source.covered)?;
    for s in &file.branches {
        for (i, n) in s.hits.iter().enumerate() {
            writeln!(output, "BRDA:{},{},{i},{n}", s.range.start.line, s.id)?;
        }
    }
    writeln!(
        output,
        "BRF:{}\nBRH:{}\nend_of_record",
        branches.total, branches.covered
    )?;
    Ok(counts)
}

fn source_name<'a>(cwd: &Path, key: &'a str) -> Result<&'a str> {
    let file = Path::new(key);
    let rel = file.strip_prefix(cwd).unwrap_or(file);
    if rel.is_absolute()
        || key.trim() != key
        || key.contains(char::is_control)
        || key.contains('\\')
        || key
            .strip_prefix('/')
            .unwrap_or(key)
            .split('/')
            .any(|p| matches!(p, "" | "." | ".."))
        || rel.as_os_str().is_empty()
    {
        return Err("invalid source path".into());
    }
    Ok(rel.to_str().unwrap())
}

fn collect_reports(
    dir: &Path,
    stack: &mut Vec<PathBuf>,
    files: &mut Vec<PathBuf>,
) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            return Err(std::io::Error::other("unexpected link in shard directory"));
        }
        if kind.is_dir() {
            stack.push(entry.path());
        } else if entry.file_name() == "coverage-final.json" {
            if !kind.is_file() || entry.path().to_str().is_none() {
                return Err(std::io::Error::other("invalid shard report"));
            }
            files.push(entry.path());
        }
    }
    Ok(())
}

fn reports(root: &Path) -> Result<Vec<PathBuf>> {
    let mut stack = vec![root.to_path_buf()];
    let mut files = Vec::new();
    while let Some(dir) = stack.pop() {
        collect_reports(&dir, &mut stack, &mut files)
            .map_err(|e| format!("cannot read shard directory '{}': {e}", dir.display()))?;
    }
    if files.is_empty() {
        return Err(format!(
            "no coverage-final.json found under '{}'",
            root.display()
        ));
    }
    files.sort_by(|a, b| {
        a.to_str()
            .unwrap()
            .encode_utf16()
            .cmp(b.to_str().unwrap().encode_utf16())
    });
    Ok(files)
}

type Coverage = BTreeMap<String, File>;

fn read_shard(path: &Path, cwd: &Path, map: &mut Coverage) -> Result<()> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let input: Unique<Object<Input>> = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if input.0.is_empty() {
        return Err("empty shard".into());
    }
    for (key, Object(data)) in input.0 {
        if key != data.path {
            return Err("file key differs from path".into());
        }
        let relative = source_name(cwd, &key)?;
        let file = File::parse(data).map_err(|e| format!("{key}: {e}"))?;
        if let Some(first) = map.get_mut(relative) {
            if first.path != key {
                return Err("ambiguous coverage path".into());
            }
            first.merge(file)?;
        } else {
            map.insert(relative.to_owned(), file);
        }
    }
    Ok(())
}

fn emit(
    map: &Coverage,
    lcov: &mut impl Write,
    json: &mut impl Write,
) -> std::io::Result<[Count; 4]> {
    let mut files = map.iter().collect::<Vec<_>>();
    files.sort_by_cached_key(|(name, _)| {
        let (dir, file) = name.rsplit_once('/').unwrap_or(("", name));
        (
            dir.encode_utf16().collect::<Vec<_>>(),
            file.encode_utf16().collect::<Vec<_>>(),
        )
    });
    let mut totals = [Count::default(); 4];
    let mut serializer = serde_json::Serializer::new(&mut *json);
    let mut entries = serializer.serialize_map(Some(map.len()))?;
    for (path, file) in files {
        entries.serialize_entry(&file.path, file)?;
        for (total, count) in totals.iter_mut().zip(record(lcov, path, file)?) {
            total.covered += count.covered;
            total.total += count.total;
        }
    }
    entries.end()?;
    lcov.flush()?;
    json.flush()?;
    Ok(totals)
}

// Only discard files created by this invocation. Keep complete reports on floor failures.
fn create_report(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<fs::File>) -> std::io::Result<[Count; 4]>,
) -> std::io::Result<[Count; 4]> {
    let mut file = BufWriter::new(fs::File::create_new(path)?);
    let result = write(&mut file);
    if result.is_err() {
        drop(file);
        fs::remove_file(path)?;
    }
    result
}

fn write_reports(out: &Path, map: &Coverage) -> Result<[Count; 4]> {
    create_report(&out.join("lcov.info"), |lcov| {
        create_report(&out.join("coverage-final.json"), |json| {
            emit(map, lcov, json)
        })
    })
    .map_err(|e| format!("cannot write merged coverage: {e}"))
}

fn directory(path: &Path, create: bool) -> Result<()> {
    let mut current = PathBuf::new();
    for part in path.components() {
        if part == std::path::Component::ParentDir {
            return Err("unexpected parent directory".into());
        }
        current.push(part);
        match current.symlink_metadata() {
            Ok(meta) if !meta.is_dir() => return Err("expected a direct directory".into()),
            Err(e) if create && e.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&current).map_err(|e| e.to_string())?
            }
            Err(e) => {
                return Err(format!(
                    "cannot read shard directory '{}': {e}",
                    current.display()
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

fn floors(spec: &str) -> Result<Vec<(usize, Floor)>> {
    let mut values = Vec::new();
    if spec.is_empty() {
        return Ok(values);
    }
    for part in spec.split(',') {
        let (name, value) = part.split_once('=').ok_or("expected metric=value")?;
        let i = METRICS
            .iter()
            .position(|m| *m == name.trim())
            .ok_or_else(|| format!("unknown metric '{name}'"))?;
        if values.iter().any(|(n, _)| *n == i) {
            return Err("duplicate floor".into());
        }
        values.push((
            i,
            Floor::parse(value).ok_or_else(|| format!("bad floor value in '{part}'"))?,
        ));
    }
    Ok(values)
}

fn check(args: impl Iterator<Item = OsString>) -> Result<()> {
    let mut args = args.map(|arg| arg.into_string().map_err(|_| "invalid UTF-8 argument"));
    let [mut shards, mut out, mut spec] = std::array::from_fn(|_| String::new());
    while let Some(arg) = args.next() {
        let arg = arg?;
        let dest = match arg.as_str() {
            "--shards" => &mut shards,
            "--out" => &mut out,
            "--floor" => &mut spec,
            _ => return Err(format!("unknown argument '{arg}'")),
        };
        if !dest.is_empty() {
            return Err(format!("duplicate argument '{arg}'"));
        }
        *dest = args
            .next()
            .transpose()?
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("{arg} requires a value"))?;
    }
    if shards.is_empty() || out.is_empty() {
        return Err("usage: --shards <dir> --out <dir> [--floor spec]".into());
    }
    let floors = floors(&spec)?;
    let shards = Path::new(&shards);
    directory(shards, false)?;
    let files = reports(shards)?;
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let mut map = Coverage::new();
    for file in &files {
        read_shard(file, &cwd, &mut map)
            .map_err(|e| format!("cannot merge {}: {e}", file.display()))?;
    }
    if map.values().all(|f| f.statements.is_empty()) {
        return Err("no executable statements".into());
    }
    let out = Path::new(&out);
    directory(out, true)?;
    let totals = write_reports(out, &map)?;
    compare::verify_output(&map, out, &cwd).map_err(|e| e.to_string())?;
    println!(
        "merge-coverage: merged {} shard report(s), {} files",
        files.len(),
        map.len()
    );
    for (name, count) in METRICS.iter().zip(totals) {
        println!(
            "  {name:<11} {:>6}%  ({}/{})",
            count.percent(),
            count.covered,
            count.total
        );
    }
    let mut failures = Vec::new();
    for (i, floor) in floors {
        let m = totals[i];
        if !floor.accepts(m.covered, m.total, m.percent()) {
            failures.push(format!(
                "{} {}% < {}%",
                METRICS[i],
                m.percent(),
                floor.display
            ));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "merged coverage below floor: {}",
            failures.join(", ")
        ))
    }
}

pub(super) fn run(args: impl Iterator<Item = OsString>) -> ExitCode {
    match check(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("merge-coverage: {message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
