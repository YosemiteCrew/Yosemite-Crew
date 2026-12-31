use super::*;
use std::io::{Cursor, Error, ErrorKind};

fn coverage() -> Coverage {
    let span = serde_json::json!({"start":{"line":2,"column":3},"end":{"line":2,"column":7}});
    let input: Input = serde_json::from_str(
        &serde_json::json!({
            "path":"a.ts","hash":"preserve",
            "statementMap":{"3":span},"s":{"3":1},
            "fnMap":{"0":{"name":"read","loc":span}},"f":{"0":1},
            "branchMap":{"0":{"loc":span,"locations":[span]}},"b":{"0":[0]}
        })
        .to_string(),
    )
    .unwrap();
    Coverage::from([("a.ts".to_owned(), File::parse(input).unwrap())])
}

#[test]
fn every_short_output_fails_instead_of_reporting_success() {
    let data = coverage();
    let (mut text, mut json) = (Vec::new(), Vec::new());
    emit(&data, &mut text, &mut json).unwrap();
    assert!(text.ends_with(b"BRH:0\nend_of_record\n"));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&json).unwrap()["a.ts"]["hash"],
        "preserve"
    );
    for (is_json, expected) in [(false, &text), (true, &json)] {
        for size in 0..expected.len() {
            let mut buf = vec![0; size];
            let mut short = Cursor::new(buf.as_mut_slice());
            let result = if is_json {
                emit(&data, &mut std::io::sink(), &mut short)
            } else {
                emit(&data, &mut short, &mut std::io::sink())
            };
            assert_eq!(result.err().unwrap().kind(), ErrorKind::WriteZero);
            assert_eq!(buf, &expected[..size]);
        }
    }
}

struct FlushFailure;
impl Write for FlushFailure {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Err(ErrorKind::BrokenPipe.into())
    }
}

#[test]
fn failure_flushing_either_stream_invalidates_the_pair() {
    let data = coverage();
    let mut sink = std::io::sink();
    for result in [
        emit(&data, &mut FlushFailure, &mut sink),
        emit(&data, &mut sink, &mut FlushFailure),
    ] {
        assert_eq!(result.err().unwrap().kind(), ErrorKind::BrokenPipe);
    }
    let path = std::env::temp_dir().join(format!("coverage-partial-{}", std::process::id()));
    let failure = create_report(&path, |file| {
        file.write_all(b"partial report")?;
        Err(Error::from(ErrorKind::BrokenPipe))
    });
    assert_eq!(failure.err().unwrap().kind(), ErrorKind::BrokenPipe);
    assert!(!path.exists());
}

#[test]
fn a_disappearing_shard_cannot_be_treated_as_an_empty_directory_or_report() {
    let absent = std::env::temp_dir().join(format!("coverage-absent-{}", std::process::id()));
    assert!(
        reports(&absent)
            .unwrap_err()
            .contains("cannot read shard directory")
    );
    let mut data = coverage();
    assert!(read_shard(&absent, Path::new("."), &mut data).is_err());
    assert_eq!(data["a.ts"].statements[0].hits, 1);
}

#[test]
fn matching_reports_must_also_match_the_merged_hits() {
    let dir = std::env::temp_dir().join(format!("coverage-readback-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut expected = coverage();
    let cwd = std::env::current_dir().unwrap();
    write_reports(&dir, &expected).unwrap();
    compare::verify_output(&expected, &dir, &cwd).unwrap();

    // A second hit changes neither the covered lines nor the percentage.
    expected.get_mut("a.ts").unwrap().statements[0].hits = 2;
    let error = compare::verify_output(&expected, &dir, &cwd).unwrap_err();
    assert_eq!(
        error.to_string(),
        "coverage counters or locations differ: a.ts"
    );
    fs::remove_dir_all(dir).unwrap();
}
