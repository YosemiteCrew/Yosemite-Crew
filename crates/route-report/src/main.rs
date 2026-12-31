mod routes;

use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::ambient_authority;
use cap_std::fs::{Dir, OpenOptions};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::io::{self, Error, ErrorKind, Read, Write};
use std::process::ExitCode;

const JSON: &str = "build-route-report.json";
const MARKDOWN: &str = "build-route-report.md";

fn read_local(dir: &Dir, name: &OsStr) -> io::Result<Vec<u8>> {
    let options = &mut OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    let mut bytes = Vec::new();
    dir.open_with(name, options)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn write_report(dir: &Dir, name: &str, data: &[u8]) -> io::Result<()> {
    let options = &mut OpenOptions::new();
    options
        .write(true)
        .create(true)
        .truncate(true)
        .follow(FollowSymlinks::No);
    dir.open_with(name, options)?.write_all(data)
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Report {
    generated_at: String,
    source: String,
    routes: Vec<routes::Route>,
}

fn valid_timestamp(s: &str) -> bool {
    let shape = regex::Regex::new(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}[Tt ][0-9]{2}:[0-9]{2}:[0-9]{2}(\.[0-9]+)?([Zz]|[+-]([01][0-9]|2[0-3]):[0-5][0-9])$").expect("timestamp syntax");
    shape.is_match(s) && s.parse::<Timestamp>().is_ok()
}

#[test]
fn report_time_requires_a_complete_timestamp_with_offset() {
    for value in [
        "2026-01-01T00:00:00.000Z",
        "2024-02-29T00:00:00-05:30",
        "2026-01-01 09:00:00+00:00",
    ] {
        assert!(valid_timestamp(value), "{value}");
    }
    for value in [
        "2026-01-01",
        "2026-01-01T09:00Z",
        "2026-01-01T00:00:00Z[UTC]",
        "2025-02-29T00:00:00Z",
        "2026-01-01T00:00:00+24:00",
    ] {
        assert!(!valid_timestamp(value), "{value}");
    }
}

impl Report {
    fn markdown(&self) -> String {
        let mut text = format!(
            "# Frontend Build Route Report\n\nSource: `{}` ({} routes)\n\n| Route | JS chunks | Total JS |\n| --- | ---: | ---: |\n",
            self.source,
            self.routes.len()
        );
        for route in &self.routes {
            text.push_str(&format!(
                "| `{}` | {} | {:.1} KiB |\n",
                route.route, route.js_chunk_count, route.kib
            ));
        }
        text
    }

    fn verify(&self, dir: &Dir) -> io::Result<()> {
        let existing: Self = serde_json::from_slice(&read_local(dir, OsStr::new(JSON))?)?;
        if !valid_timestamp(&existing.generated_at)
            || existing.source != self.source
            || existing.routes != self.routes
            || read_local(dir, OsStr::new(MARKDOWN))? != self.markdown().as_bytes()
        {
            return Err(Error::other("Route report differs from the current build."));
        }
        Ok(())
    }
}

fn run() -> io::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let verify = match args.as_slice() {
        [] => false,
        [arg] if arg == OsStr::new("--verify") => true,
        _ => {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "Usage: yc-route-report [--verify]",
            ));
        }
    };
    let workspace = Dir::open_ambient_dir(".", ambient_authority())?;
    let (source, routes) = routes::collect(&workspace)?;
    let timestamp = Timestamp::now();
    let report = Report {
        generated_at: format!("{timestamp:.3}"),
        source: source.into(),
        routes,
    };
    if !verify
        && let Err(error) = workspace.create_dir("artifacts")
        && error.kind() != ErrorKind::AlreadyExists
    {
        return Err(error);
    }
    let dir = workspace
        .open_dir_nofollow("artifacts")
        .map_err(|_| Error::new(ErrorKind::InvalidInput, "Expected a local report file."))?;
    if verify {
        return report.verify(&dir);
    }
    write_report(&dir, JSON, &serde_json::to_vec_pretty(&report)?)?;
    write_report(&dir, MARKDOWN, report.markdown().as_bytes())?;
    println!(
        "Wrote route build reports for {} routes from {source} to artifacts",
        report.routes.len()
    );
    Ok(())
}

fn main() -> ExitCode {
    if let Err(error) = run() {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
