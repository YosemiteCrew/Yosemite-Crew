mod routes;

use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::ambient_authority;
use cap_std::fs::{Dir, OpenOptions};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::io::{self, Error, ErrorKind, Read, Write};
use std::process::ExitCode;
use std::time::SystemTime;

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
        if DateTime::parse_from_rfc3339(&existing.generated_at).is_err()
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
    let timestamp: DateTime<Utc> = SystemTime::now().into();
    let report = Report {
        generated_at: timestamp.to_rfc3339_opts(SecondsFormat::Millis, true),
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
