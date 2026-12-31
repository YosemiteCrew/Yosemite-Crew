//! Gate added executable lines in a unified diff against an Istanbul coverage map.
use super::Object;
use serde::de::{Error, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt;
use std::io::{self, Write};
use std::num::NonZeroU64;
use std::process::ExitCode;

const USAGE: &str = "usage: --coverage <json> --diff <diff|-> --floor <pct> [--app-dir <dir>]";

pub(super) fn run(args: impl Iterator<Item = OsString>) -> ExitCode {
    match gate(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("diff-coverage: {message}");
            ExitCode::FAILURE
        }
    }
}

// Compare the exact decimal input with the integer counts. A floating-point
// conversion here can turn a floor just above a rational boundary into a tie.
pub(super) struct Floor {
    units: u128,
    scale: u128,
    pub(super) display: String,
    legacy: f64,
}

impl Floor {
    pub(super) fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let text = text.strip_prefix('+').unwrap_or(text);
        let (base, exponent) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
        let (integer, fraction) = base.split_once('.').unwrap_or((base, ""));
        let digits = format!("{integer}{fraction}");
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let power = i32::try_from(fraction.len())
            .ok()?
            .checked_sub(exponent.parse().ok()?)?;
        let mut units = digits.parse::<u128>().ok()?;
        let scale = if power < 0 {
            units = units.checked_mul(10_u128.checked_pow(power.unsigned_abs())?)?;
            1
        } else {
            // Bound precision so cross products fit even at usize::MAX.
            10_u128.checked_pow(power as u32)?
        };
        if scale > 100_000_000_000_000_000 || units > scale * 100 {
            return None;
        }
        let mut display = (units / scale).to_string();
        if !units.is_multiple_of(scale) {
            let places = scale.ilog10() as usize;
            let fraction = format!("{:0places$}", units % scale);
            display.push('.');
            display.push_str(fraction.trim_end_matches('0'));
        }
        Some(Self {
            units,
            scale,
            display,
            legacy: text.parse().ok()?,
        })
    }

    pub(super) fn accepts(&self, covered: usize, total: usize, displayed: f64) -> bool {
        // Keep legacy rejections as well as preventing a rounded-up pass.
        covered as u128 * 100 * self.scale >= total as u128 * self.units && displayed >= self.legacy
    }
}

fn read(kind: &str, path: &str) -> Result<String, String> {
    let result = if kind == "diff" && path == "-" {
        io::read_to_string(io::stdin().lock())
    } else {
        std::fs::read_to_string(path)
    };
    result.map_err(|e| {
        let detail = match e.kind() {
            io::ErrorKind::NotFound => format!("ENOENT: no such file or directory, open '{path}'"),
            io::ErrorKind::IsADirectory => "EISDIR: illegal operation on a directory, read".into(),
            _ => e.to_string(),
        };
        format!("cannot read {kind} '{path}': {detail}")
    })
}

fn gate(args: impl Iterator<Item = OsString>) -> Result<(), String> {
    let mut args = args.peekable();
    let json = args.next_if(|arg| arg == "--json").is_some();
    let mut args = args.map(|arg| arg.into_string().map_err(|_| "invalid UTF-8 argument"));
    let [mut coverage, mut diff, mut floor, mut app] = std::array::from_fn(|_| String::new());
    while let Some(flag) = args.next() {
        let flag = flag?;
        let dest = match flag.as_str() {
            "--coverage" => &mut coverage,
            "--diff" => &mut diff,
            "--floor" => &mut floor,
            "--app-dir" => &mut app,
            _ => return Err(format!("unknown argument '{flag}'")),
        };
        *dest = args
            .next()
            .ok_or_else(|| format!("{flag} requires a value"))??;
    }
    if coverage.is_empty() || diff.is_empty() || floor.is_empty() {
        return Err(USAGE.into());
    }
    let floor = Floor::parse(&floor).ok_or_else(|| format!("bad floor value '{floor}'"))?;
    let text = read("diff", &diff)?;
    let raw = read("coverage", &coverage)?;
    let map: Unique<Object<Entry>> = serde_json::from_str(&raw)
        .map_err(|e| format!("cannot read coverage '{coverage}': {e}"))?;
    if map.0.is_empty() {
        return Err(format!("coverage map '{coverage}' contains no files"));
    }
    let added = parse_diff(&text)?;
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let index = index(map, &cwd.to_string_lossy())?;
    report(added, &index, &app, floor, json)
}

type Added = BTreeMap<String, BTreeSet<u64>>;

struct Hunk {
    old: u64,
    new: u64,
    line: u64,
}

fn range(text: &str) -> Option<(u64, u64)> {
    let (start, count) = text.split_once(',').unwrap_or((text, "1"));
    if !start
        .bytes()
        .chain(count.bytes())
        .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let start = start.parse::<u64>().ok()?;
    let count = count.parse().ok()?;
    start.checked_add(count)?;
    (start != 0 || count == 0).then_some((start, count))
}

fn header(raw: &str) -> Option<Hunk> {
    let (before, after) = raw.strip_prefix("@@ -")?.split_once(" +")?;
    let (_, old) = range(before)?;
    let (line, new) = range(after.split_once(" @@")?.0)?;
    Some(Hunk { old, new, line })
}

// Git quotes paths containing non-ASCII bytes using three-digit octal escapes.
fn path(target: &str) -> Option<String> {
    let name = target.split_once('\t').map_or(target, |(name, _)| name);
    let decoded = if let Some(quoted) = name.strip_prefix('"') {
        let mut bytes = quoted.strip_suffix('"')?.bytes();
        let mut out = Vec::new();
        while let Some(b) = bytes.next() {
            out.push(if b == b'\\' {
                match bytes.next()? {
                    b @ (b'"' | b'\\') => b,
                    a @ b'0'..=b'3' => {
                        let triplet = [a, bytes.next()?, bytes.next()?];
                        u8::from_str_radix(std::str::from_utf8(&triplet).ok()?, 8).ok()?
                    }
                    _ => return None,
                }
            } else if b == b'"' {
                return None;
            } else {
                b
            });
        }
        String::from_utf8(out).ok()?
    } else {
        name.to_owned()
    };
    if name == "/dev/null" {
        return Some(decoded);
    }
    let file = decoded.strip_prefix("b/").unwrap_or(&decoded);
    (!file.contains(char::is_control)
        && !file.split('/').any(|part| matches!(part, "" | "." | "..")))
    .then(|| file.to_owned())
}

fn parse_diff(text: &str) -> Result<Added, String> {
    let mut added = Added::new();
    let mut file = None;
    let mut hunk = Hunk {
        old: 0,
        new: 0,
        line: 0,
    };
    let mut recognized = text.is_empty();
    for raw in text.lines() {
        if raw == "\\ No newline at end of file" {
            continue;
        }
        // Within a hunk even "+++ " and "--- " are source text.
        if hunk.new != 0 || hunk.old != 0 {
            match raw.as_bytes().first() {
                Some(b'-') if hunk.old > 0 => {
                    hunk.old -= 1;
                    continue;
                }
                Some(b'+') if hunk.new > 0 => {
                    let name: &String = file.as_ref().ok_or("addition without post-image")?;
                    added.entry(name.clone()).or_default().insert(hunk.line);
                }
                Some(b' ') if hunk.old > 0 && hunk.new > 0 => hunk.old -= 1,
                _ => return Err("invalid or incomplete diff hunk".into()),
            }
            hunk.line += 1;
            hunk.new -= 1;
        } else if let Some(target) = raw.strip_prefix("+++ ") {
            recognized = true;
            let name = path(target).ok_or("invalid post-image path")?;
            file = (name != "/dev/null").then_some(name);
        } else if raw.starts_with("@@") {
            hunk = header(raw).ok_or_else(|| format!("cannot parse hunk header: {raw}"))?;
        } else if raw.starts_with("diff --git ") || raw.starts_with("--- ") {
            recognized |= raw.starts_with("diff --git ");
            file = None;
        } else if raw.starts_with(['+', '-']) {
            return Err("change outside diff hunk".into());
        }
    }
    if hunk.new != 0 || hunk.old != 0 {
        return Err("incomplete diff hunk".into());
    }
    if !recognized {
        return Err("unrecognized unified diff".into());
    }
    Ok(added)
}

// Deserializing straight into a map would silently overwrite duplicate paths,
// statement IDs or counts, potentially dropping an uncovered line.
#[derive(Default)]
pub(super) struct Unique<T>(pub(super) BTreeMap<String, T>);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Unique<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Entries<T>(std::marker::PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for Entries<T> {
            type Value = Unique<T>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object with unique keys")
            }

            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut values = BTreeMap::new();
                while let Some((id, item)) = map.next_entry()? {
                    if values.insert(id, item).is_some() {
                        return Err(M::Error::custom("duplicate coverage key"));
                    }
                }
                Ok(Unique(values))
            }
        }

        d.deserialize_map(Entries(std::marker::PhantomData))
    }
}

#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "statementMap")]
    statements: Unique<Object<Location>>,
    #[serde(default)]
    s: Unique<u64>,
}

#[derive(Deserialize)]
struct Location {
    start: Object<Start>,
}

#[derive(Deserialize)]
struct Start {
    line: NonZeroU64,
}

type Index = BTreeMap<String, Entry>;

fn index(map: Unique<Object<Entry>>, cwd: &str) -> Result<Index, String> {
    let prefix = format!("{}/", cwd.trim_end_matches('/'));
    let mut files = Index::new();
    for (key, Object(entry)) in map.0 {
        let file = key.strip_prefix(&prefix).unwrap_or(&key);
        if entry
            .s
            .0
            .keys()
            .any(|id| !entry.statements.0.contains_key(id))
        {
            return Err(format!("hit without statement in '{file}'"));
        }
        if file.is_empty() || files.insert(file.to_owned(), entry).is_some() {
            return Err(format!("invalid or duplicate coverage path '{file}'"));
        }
    }
    Ok(files)
}

fn lookup<'a>(files: &'a Index, file: &str) -> Result<Option<&'a Entry>, String> {
    if let Some(entry) = files.get(file) {
        return Ok(Some(entry));
    }
    let suffix = format!("/{file}");
    let mut candidates = files.iter().filter(|(key, _)| key.ends_with(&suffix));
    let first = candidates.next();
    if candidates.next().is_some() {
        return Err(format!("ambiguous coverage path '{file}'"));
    }
    Ok(first.map(|(_, entry)| entry))
}

fn ranges(lines: &[u64]) -> String {
    let mut parts = Vec::new();
    for group in lines.chunk_by(|a, b| *b == a + 1) {
        let first = group[0];
        let last = group[group.len() - 1];
        parts.push(if first == last {
            first.to_string()
        } else {
            format!("{first}-{last}")
        });
    }
    parts.join(", ")
}

// Match the controller's English ordering for printable ASCII, including
// punctuation and lower-case first on ties. Other bytes sort deterministically.
fn sort_key(file: &str) -> (Vec<usize>, Vec<bool>) {
    const PUNCTUATION: &[u8] = b" _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
    file.bytes()
        .map(|b| {
            let primary = PUNCTUATION
                .iter()
                .position(|&p| p == b)
                .unwrap_or(usize::from(b.to_ascii_lowercase()) + PUNCTUATION.len());
            (primary, b.is_ascii_uppercase())
        })
        .unzip()
}

fn write_report(value: &impl serde::Serialize) -> io::Result<()> {
    let mut output = io::BufWriter::new(io::stdout().lock());
    serde_json::to_writer(&mut output, value)?;
    output.write_all(b"\n")?;
    output.flush()
}

fn report(added: Added, index: &Index, app: &str, floor: Floor, json: bool) -> Result<(), String> {
    let prefix = format!("{}/", app.strip_suffix('/').unwrap_or(app));
    let mut measured = Vec::new();
    // Both tools use byte-ordered paths and numeric line order. A missing
    // instrumented file is distinct from one with no executable additions.
    let mut rows = Vec::new();
    let (mut total, mut covered, mut unmeasured) = (0, 0, 0);
    for (file, lines) in added {
        if !app.is_empty() && !file.starts_with(&prefix) {
            continue;
        }
        let Some(entry) = lookup(index, &file)? else {
            unmeasured += 1;
            if json {
                rows.push((file, None));
            }
            continue;
        };
        let mut hits = BTreeMap::<u64, bool>::new();
        for (id, Object(location)) in &entry.statements.0 {
            let line = location.start.0.line.get();
            if lines.contains(&line) {
                *hits.entry(line).or_default() |= entry.s.0.get(id).copied().unwrap_or(0) > 0;
            }
        }
        let count = hits.len();
        let passed = hits.values().filter(|hit| **hit).count();
        total += count;
        covered += passed;
        if json {
            rows.push((file, Some(hits.into_iter().collect::<Vec<_>>())));
            continue;
        }
        if hits.is_empty() {
            continue;
        }
        let misses: Vec<_> = hits
            .into_iter()
            .filter_map(|(n, hit)| (!hit).then_some(n))
            .collect();
        measured.push((file, passed, count, misses));
    }

    if json {
        let report = (&floor.display, covered, total, rows);
        write_report(&report).map_err(|error| format!("cannot write report: {error}"))?;
    }
    measured.sort_by_cached_key(|row| sort_key(&row.0));
    for (file, passed, count, misses) in measured {
        if misses.is_empty() {
            println!("  ok   {file}  ({passed}/{count})");
        } else {
            println!(
                "  MISS {file}  ({passed}/{count})  uncovered: {}",
                ranges(&misses)
            );
        }
    }
    if !json && unmeasured > 0 {
        println!("  not instrumented (excluded from coverage): {unmeasured} file(s)");
    }
    if total == 0 {
        if !json {
            println!("diff-coverage: no added executable lines to measure, nothing to gate");
        }
        return Ok(());
    }

    let pct = (covered as f64 / total as f64 * 10000.0).round() / 100.0;
    let minimum = &floor.display;
    if !json {
        println!(
            "diff-coverage: {covered}/{total} added executable lines covered ({pct}%), floor {minimum}%"
        );
    }
    if !floor.accepts(covered, total, pct) {
        let value = if pct >= floor.legacy {
            format!("{covered}/{total} before rounding")
        } else {
            format!("{pct}% covered")
        };
        return Err(format!(
            "added lines are {value}, below the {minimum}% floor. Cover the lines marked MISS above, or move the change behind an existing tested path."
        ));
    }
    Ok(())
}
