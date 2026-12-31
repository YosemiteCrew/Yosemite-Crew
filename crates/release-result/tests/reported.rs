use std::io::Write;
use std::process::{Command, Output, Stdio};

const PROGRAM: &str = env!("CARGO_BIN_EXE_yc-release-result");
const EXPECT: &str = "^UPLOAD SUCCEEDED";

fn run(args: &[&str], log: &[u8]) -> Output {
    let mut child = Command::new(PROGRAM)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(log).unwrap();
    child.wait_with_output().unwrap()
}

fn check(result: Output, status: i32, expected: &str) {
    assert_eq!(result.status.code(), Some(status));
    assert!(result.stdout.is_empty());
    assert_eq!(
        String::from_utf8(result.stderr).unwrap().trim_end(),
        expected
    );
}

#[test]
fn accepts_a_confirmed_upload_with_warnings() {
    check(
        run(
            &[EXPECT],
            b"Running uploader\r\nUPLOAD SUCCEEDED with no errors, 1 warning\r\nWARN: SDK version",
        ),
        0,
        "",
    );
    check(run(&[""], b""), 0, "");
    check(run(&[""], b"No errors\nTERROR: harmless\n"), 0, "");
    check(run(&["^DONE"], b"\xff\nDONE ok"), 0, "");
}

#[test]
fn an_error_before_or_after_confirmation_takes_precedence() {
    let failed = "::error::The command exited 0 but reported an error, so nothing was delivered.";
    for message in [
        "ERROR: refused",
        "10:00:00 ERROR: request refused",
        "source\tERROR: refused",
        "*** Error: refused",
    ] {
        for log in [
            format!("{message}\nUPLOAD SUCCEEDED"),
            format!("UPLOAD SUCCEEDED\n{message}"),
        ] {
            check(run(&[EXPECT], log.as_bytes()), 1, failed);
        }
    }
    check(run(&["["], b"ERROR: refused"), 1, failed);
}

#[test]
fn quiet_or_unconfirmed_output_fails() {
    for log in [
        "",
        "the UPLOAD SUCCEEDED line is absent",
        "upload succeeded",
    ] {
        check(
            run(&[EXPECT], log.as_bytes()),
            1,
            "::error::The command did not report success, so the result is unknown.",
        );
    }
}

#[test]
fn malformed_pattern_is_an_unknown_result() {
    check(
        run(&["["], b"UPLOAD SUCCEEDED"),
        1,
        "::error::The output could not be read, so the result is unknown.",
    );
}

#[test]
fn accepts_exactly_one_pattern_argument() {
    for args in [&[][..], &[EXPECT, "^DONE"]] {
        check(
            run(args, b""),
            2,
            "usage: yc-release-result <expected pattern>",
        );
    }
}

#[cfg(unix)]
#[test]
fn a_read_failure_rejects_an_otherwise_optional_confirmation() {
    let directory = std::fs::File::open(".").unwrap();
    let result = Command::new(PROGRAM)
        .arg("")
        .stdin(directory)
        .output()
        .unwrap();
    check(
        result,
        1,
        "::error::The output could not be read, so the result is unknown.",
    );
}
