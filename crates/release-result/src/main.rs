//! Verify a tool's reported outcome after the caller has captured its output.
use regex::bytes::Regex;
use std::io::{self, BufRead};
use std::process::ExitCode;

const READ: &str = "::error::The output could not be read, so the result is unknown.";
const FAILED: &str =
    "::error::The command exited 0 but reported an error, so nothing was delivered.";
const MISSING: &str = "::error::The command did not report success, so the result is unknown.";

fn verify(log: impl BufRead, expected: &str) -> Result<(), &'static str> {
    let error = Regex::new(r"(^|[[:space:]])ERROR:|\*\*\* Error").expect("fixed error pattern");
    let success = Regex::new(expected);
    let mut found = expected.is_empty();
    for line in log.split(b'\n') {
        let line = line.map_err(|_| READ)?;
        if error.is_match(&line) {
            return Err(FAILED);
        }
        if success.as_ref().is_ok_and(|re| re.is_match(&line)) {
            found = true;
        }
    }
    success.map_err(|_| READ)?;
    if !found {
        return Err(MISSING);
    }
    Ok(())
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let expected = args.next();
    let (Some(pattern), None) = (expected.as_deref().and_then(|s| s.to_str()), args.next()) else {
        eprintln!("usage: yc-release-result <expected pattern>");
        return ExitCode::from(2);
    };
    match verify(io::stdin().lock(), pattern) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
