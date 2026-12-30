//! Check that LCOV source paths resolve. This does not measure line hits.
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

const MAX_LINE_BYTES: usize = 64 * 1024;
const SAMPLES: usize = 3;

pub(super) fn run(args: impl Iterator<Item = OsString>) -> ExitCode {
    match check(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("lcov-check: {message}");
            ExitCode::FAILURE
        }
    }
}

fn check(args: impl Iterator<Item = OsString>) -> Result<(), Box<dyn std::error::Error>> {
    let mut args = args.map_while(|s| s.into_string().ok());
    let usage = "usage: --resolve <app-dir> <lcov>";
    let (Some(mode), Some(dir), Some(lcov)) = (args.next(), args.next(), args.next()) else {
        return Err(usage.into());
    };
    if mode != "--resolve" || dir.is_empty() || lcov.is_empty() {
        return Err(usage.into());
    }

    let cwd = std::env::current_dir()?;
    let root = normalize(&cwd.join(&dir));
    let file = match open_report(&cwd, &cwd.join(&lcov)) {
        Ok(Some(file)) => file,
        Ok(None) => return Err(format!("{lcov} is not a regular file").into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(format!("{lcov} does not exist").into());
        }
        Err(e) => return Err(format!("cannot read {lcov}: {e}").into()),
    };
    let base = direct_directory(&cwd, &root).then_some(root.as_path());
    let stats = scan(BufReader::new(file), base).map_err(|e| format!("{lcov} {e}"))?;
    stats.report(&dir, &lcov)?;
    Ok(())
}

// Keep missing paths distinct from unreadable files and non-file inputs.
fn open_report(cwd: &Path, path: &Path) -> io::Result<Option<File>> {
    if path.parent().is_some_and(|p| !direct_directory(cwd, p)) {
        return Err(io::ErrorKind::NotFound.into());
    }
    if !path.symlink_metadata()?.is_file() {
        return Ok(None);
    }
    File::open(path).map(Some)
}

// Resolve dot segments lexically before probing anything named by an SF entry.
// In particular, do not canonicalize a candidate outside the app directory.
fn normalize(path: &Path) -> PathBuf {
    let mut clean = PathBuf::new();
    for component in path.components() {
        if component == Component::ParentDir {
            clean.pop();
        } else {
            clean.push(component);
        }
    }
    clean
}

// Walk the explicit inputs from the trusted working directory. Check each
// directory before looking up its children, including the app root itself.
fn direct_directory(cwd: &Path, dir: &Path) -> bool {
    let mut path = PathBuf::new();
    for part in dir.components() {
        path.push(part);
        if !cwd.starts_with(&path) && !path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return false;
        }
    }
    true
}

fn resolves(root: &Path, entry: &str) -> bool {
    let target = normalize(&root.join(entry));
    let Ok(relative) = target.strip_prefix(root) else {
        return false;
    };
    let mut path = root.to_path_buf();
    let mut components = relative.components().peekable();
    while let Some(part) = components.next() {
        path.push(part);
        let Ok(meta) = path.symlink_metadata() else {
            return false;
        };
        if components.peek().is_none() {
            return meta.is_file() && meta.len() > 0;
        }
        if !meta.is_dir() {
            return false;
        }
    }
    false
}

#[derive(Default)]
struct Stats {
    total: u64,
    resolved: u64,
    sample: Vec<String>,
    missing: Vec<String>,
}

// String.prototype.trim includes the BOM and excludes NEXT LINE.
fn whitespace(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

fn scan(mut input: impl BufRead, root: Option<&Path>) -> Result<Stats, &'static str> {
    let mut stats = Stats::default();
    let mut nonempty = false;
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        // Limit the read itself, including space for a CRLF terminator.
        let mut line = (&mut input).take(MAX_LINE_BYTES as u64 + 2);
        if line
            .read_until(b'\n', &mut bytes)
            .map_err(|_| "could not be read")?
            == 0
        {
            break;
        }
        if bytes.last() == Some(&b'\n') {
            bytes.pop();
            if bytes.last() == Some(&b'\r') {
                bytes.pop();
            }
        }
        if bytes.len() > MAX_LINE_BYTES {
            return Err("contains a line longer than 65536 bytes");
        }
        let line = std::str::from_utf8(&bytes)
            .map_err(|_| "is not valid UTF-8")?
            .trim_matches(whitespace);
        nonempty |= !line.is_empty();
        let Some(entry) = line.strip_prefix("SF:") else {
            continue;
        };
        stats.total += 1;
        if stats.sample.len() < SAMPLES {
            stats.sample.push(entry.to_owned());
        }
        if root.is_some_and(|dir| resolves(dir, entry)) {
            stats.resolved += 1;
        } else if stats.missing.len() < SAMPLES {
            stats.missing.push(entry.to_owned());
        }
    }
    if !nonempty {
        return Err("is empty");
    }
    if stats.total == 0 {
        return Err("records no SF: entries, so it measures nothing");
    }
    Ok(stats)
}

// Match JS toFixed(1) on the binary percentage, including half-up ties.
// Fusing the subtraction avoids rounding a value just below a tie up to it.
fn percentage(resolved: u64, total: u64) -> String {
    let pct = resolved as f64 / total as f64 * 100.0;
    let lower = (pct * 10.0).floor();
    let tenths = lower as u64 + u64::from(pct.mul_add(10.0, -lower) >= 0.5);
    format!("{}.{}", tenths / 10, tenths % 10)
}

impl Stats {
    fn report(&self, dir: &str, lcov: &str) -> Result<(), String> {
        let share = percentage(self.resolved, self.total);
        println!("lcov-check: {lcov}");
        println!("  SF entries:     {}", self.total);
        println!("  resolved under: {dir}");
        println!("  resolved:       {} ({share}%)", self.resolved);
        println!(
            "  sample SF:      {}",
            self.sample.join("\n                  ")
        );

        if self.resolved == 0 {
            return Err(format!(
                "no SF: path resolves under '{dir}'. Sonar would report 0% coverage for this project and pass its gate without measuring anything."
            ));
        }
        if self.resolved < self.total - self.resolved {
            return Err(format!(
                "only {share}% of SF: paths resolve under '{dir}', which means the paths are mis-rooted rather than stale. First unresolved: {}",
                self.missing.join(", ")
            ));
        }
        Ok(())
    }
}
