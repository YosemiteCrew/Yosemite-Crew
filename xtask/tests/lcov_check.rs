use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "lcov-check-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::create_dir_all(root.join("app/src")).unwrap();
        fs::write(root.join("app/src/a.ts"), "const a = 1;\n").unwrap();
        Self(root)
    }

    #[track_caller]
    fn run(&self, args: &[&str], status: i32) -> (String, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_yc-xtask"))
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap();
        let stdout = String::from_utf8(out.stdout).unwrap();
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(status), "{stdout}{stderr}");
        if status == 0 {
            assert!(stderr.is_empty());
        }
        (stdout, stderr)
    }

    #[track_caller]
    fn check(&self, bytes: impl AsRef<[u8]>, status: i32) -> (String, String) {
        fs::write(self.0.join("report.info"), bytes).unwrap();
        self.run(&["lcov-check", "--resolve", "app", "report.info"], status)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

const GOOD: &str = "SF:src/a.ts\n";
const BAD: &str = "SF:gone\n";

#[test]
fn usage_and_missing_report_are_failures() {
    let f = Fixture::new();
    for args in [
        &["lcov-check"][..],
        &["lcov-check", "--bad", "app", "missing"],
        &["lcov-check", "--resolve", "", "missing"],
        &["lcov-check", "--resolve", "app", ""],
    ] {
        assert_eq!(
            f.run(args, 1),
            (
                "".into(),
                "lcov-check: usage: --resolve <app-dir> <lcov>\n".into()
            )
        );
    }
    for (name, msg) in [
        ("gone", "does not exist"),
        ("no/report", "does not exist"),
        ("app", "is not a regular file"),
    ] {
        assert_eq!(
            f.run(&["lcov-check", "--resolve", "app", name], 1),
            ("".into(), format!("lcov-check: {name} {msg}\n"))
        );
    }
    #[cfg(target_os = "linux")]
    {
        let overlong = "x".repeat(4097);
        let (out, err) = f.run(&["lcov-check", "--resolve", "app", &overlong], 1);
        assert!(out.is_empty() && err.starts_with("lcov-check: cannot read "));
    }
}

#[test]
fn empty_or_unusable_input_never_reports_a_measurement() {
    let f = Fixture::new();
    for (data, msg) in [
        ("", "is empty"),
        ("\u{feff} \r\n\t", "is empty"),
        (
            "TN:name\nDA:1,1\n",
            "records no SF: entries, so it measures nothing",
        ),
        (
            "\u{85}SF:src/a.ts\n",
            "records no SF: entries, so it measures nothing",
        ),
    ] {
        assert_eq!(
            f.check(data, 1),
            ("".into(), format!("lcov-check: report.info {msg}\n"))
        );
    }
    assert_eq!(
        f.check(b"SF:src/a.ts\n\xff", 1),
        (
            "".into(),
            "lcov-check: report.info is not valid UTF-8\n".into()
        )
    );
}

#[test]
fn preserves_samples_duplicates_unicode_and_whitespace() {
    let f = Fixture::new();
    fs::write(f.0.join("app/src/é space.ts"), "x").unwrap();
    let absolute = f.0.canonicalize().unwrap().join("app/src/a.ts");
    let absolute = absolute.to_str().unwrap();
    let report = format!(
        "\u{feff}  SF:src/é space.ts  \r\nSF:{absolute}\r\n\tSF:src/é space.ts\r\nSF: src/a.ts\nSF:src/../src/a.ts"
    );
    assert_eq!(
        f.check(report, 0).0,
        format!(
            "lcov-check: report.info\n  SF entries:     5\n  resolved under: app\n  resolved:       4 (80.0%)\n  sample SF:      src/é space.ts\n                  {absolute}\n                  src/é space.ts\n"
        )
    );
}

#[test]
fn first_three_unresolved_are_independent_of_samples() {
    let f = Fixture::new();
    let (out, err) = f.check(
        format!("{GOOD}SF:first\n{GOOD}SF:second\nSF:third\nSF:fourth\nSF:fifth"),
        1,
    );
    assert!(out.ends_with(
        "  sample SF:      src/a.ts\n                  first\n                  src/a.ts\n"
    ));
    assert_eq!(
        err,
        "lcov-check: only 28.6% of SF: paths resolve under 'app', which means the paths are mis-rooted rather than stale. First unresolved: first, second, third\n"
    );
}

#[test]
fn displayed_half_does_not_change_the_integer_threshold() {
    let f = Fixture::new();
    assert!(f.check(format!("{BAD}{GOOD}"), 0).0.contains("1 (50.0%)"));
    let (out, err) = f.check(GOOD.repeat(1000) + &BAD.repeat(1001), 1);
    assert!(out.contains("1000 (50.0%)"));
    assert!(err.contains("only 50.0%"));
}

#[test]
fn decimal_half_ties_follow_to_fixed() {
    let f = Fixture::new();
    for (hits, expected) in [(1, "6.3"), (5, "31.3"), (9, "56.3"), (13, "81.3")] {
        let (out, _) = f.check(
            GOOD.repeat(hits) + &BAD.repeat(16 - hits),
            i32::from(hits < 8),
        );
        assert!(out.contains(&format!(" {hits} ({expected}%)")));
    }
}

#[test]
fn only_nonempty_regular_files_within_the_app_count() {
    let f = Fixture::new();
    fs::write(f.0.join("app/zero"), "").unwrap();
    fs::create_dir(f.0.join("app-other")).unwrap();
    let outside = f.0.join("app-other/a.ts");
    fs::write(&outside, "x").unwrap();
    let report = format!(
        "SF:\nSF:.\nSF:src\nSF:zero\nSF:../app-other/a.ts\nSF:{}\nSF:src/a.ts/child\n",
        outside.display()
    );
    let (out, err) = f.check(report, 1);
    assert!(out.contains("SF entries:     7\n"));
    assert!(out.contains("resolved:       0 (0.0%)"));
    assert_eq!(
        err,
        "lcov-check: no SF: path resolves under 'app'. Sonar would report 0% coverage for this project and pass its gate without measuring anything.\n"
    );
}

#[cfg(unix)]
#[test]
fn rejects_symlinks_at_every_level() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    symlink("src/a.ts", f.0.join("app/leaf")).unwrap();
    symlink("src", f.0.join("app/link")).unwrap();
    symlink("app", f.0.join("alias")).unwrap();
    assert!(f.check("SF:leaf\nSF:link/a.ts\n", 1).0.contains("0 (0.0%)"));
    f.check(GOOD, 0);
    f.run(&["lcov-check", "--resolve", "alias", "report.info"], 1);
    fs::write(f.0.join("report.info"), "SF:a.ts\n").unwrap();
    f.run(&["lcov-check", "--resolve", "alias/src", "report.info"], 1);
    symlink("report.info", f.0.join("alias.info")).unwrap();
    assert!(
        f.run(&["lcov-check", "--resolve", "app", "alias.info"], 1)
            .1
            .contains("not a regular file")
    );
}

#[test]
fn a_long_line_cannot_hide_a_late_failure() {
    let f = Fixture::new();
    let exact = "x".repeat(65536);
    for ending in ["", "\n", "\r\n"] {
        assert!(
            f.check(format!("{GOOD}{exact}{ending}"), 0)
                .0
                .contains("1 (100.0%)")
        );
        assert_eq!(
            f.check(format!("{GOOD}{exact}x{ending}"), 1),
            (
                "".into(),
                "lcov-check: report.info contains a line longer than 65536 bytes\n".into()
            )
        );
    }
}

#[test]
fn resolved_paths_do_not_prove_added_line_hits() {
    let f = Fixture::new();
    let (out, _) = f.check("SF:src/a.ts\nDA:1,0\nend_of_record\n", 0);
    assert!(out.contains("resolved:       1 (100.0%)"));
    fs::write(
        f.0.join("change"),
        "+++ b/app/src/a.ts\n@@ -0,0 +1 @@\n+const a = 1;\n",
    )
    .unwrap();
    let args = [
        "diff-coverage",
        "--coverage",
        "map",
        "--diff",
        "change",
        "--floor",
        "100",
    ];
    for (s, status) in [("{}", 1), (r#"{"0":0}"#, 1), (r#"{"0":1}"#, 0)] {
        let map = r#"{"app/src/a.ts":{"statementMap":{"0":{"start":{"line":1}}},"s":HITS}}"#;
        fs::write(f.0.join("map"), map.replace("HITS", s)).unwrap();
        let (out, _) = f.run(&args, status);
        if status == 1 {
            assert!(out.contains("MISS app/src/a.ts  (0/1)  uncovered: 1"));
        } else {
            assert!(out.contains("1/1 added executable lines covered"));
        }
    }
    fs::write(f.0.join("map"), r#"{"app/src/a.ts":{"statementMap":{}}}"#).unwrap();
    assert_eq!(
        f.run(&args, 0).0,
        "diff-coverage: no added executable lines to measure, nothing to gate\n"
    );
}

#[test]
fn downloaded_reports_resolve_only_against_the_receiving_app() {
    let f = Fixture::new();
    let reports = [
        ("apps/frontend", "src/app/error.tsx"),
        ("apps/mobileAppYC", "src/app/hooks.ts"),
        ("apps/backend", "src/models/role-permission.ts"),
        ("apps/desktop", "src/boot/setup.ts"),
    ];
    for (app, source) in reports {
        let path = f.0.join(app).join(source);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "export const example = 1;\n").unwrap();
    }
    for (i, (app, source)) in reports.iter().enumerate() {
        let report = format!("{app}/coverage/lcov.info");
        let path = f.0.join(&report);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let args = ["lcov-check", "--resolve", app, &report];
        f.run(&args, 1);
        fs::write(&path, "").unwrap();
        f.run(&args, 1);
        let data = format!("SF:{source}\nDA:1,1\nend_of_record\n");
        fs::write(&path, &data).unwrap();
        let (out, _) = f.run(&args, 0);
        assert!(out.starts_with(&format!("lcov-check: {report}\n")));
        assert!(out.contains(&format!(
            "resolved under: {app}\n  resolved:       1 (100.0%)\n"
        )));
        assert_eq!(fs::read_to_string(&path).unwrap(), data);
        let other = reports[(i + 1) % reports.len()].0;
        f.run(&["lcov-check", "--resolve", other, &report], 1);
    }
}

#[test]
fn an_unchanged_report_is_rechecked_against_the_current_sources() {
    let f = Fixture::new();
    let dir = f.0.join("app/coverage");
    fs::create_dir(&dir).unwrap();
    let second = f.0.join("app/src/b.ts");
    fs::write(&second, "export const b = 2;\n").unwrap();
    let data = concat!(
        "SF:src/a.ts\nDA:1,1\nend_of_record\n",
        "SF:src/b.ts\nDA:1,0\nend_of_record\n",
        "SF:src/gone.ts\nDA:1,1\nend_of_record\n",
    );
    let original = f.0.join("merged.info");
    fs::write(&original, data).unwrap();
    let (out, _) = f.run(&["lcov-check", "--resolve", "app", "merged.info"], 0);
    assert!(out.contains("resolved:       2 (66.7%)"));

    let report = dir.join("lcov.info");
    fs::copy(&original, &report).unwrap();
    fs::remove_file(second).unwrap();
    let (out, err) = f.run(
        &["lcov-check", "--resolve", "app", "app/coverage/lcov.info"],
        1,
    );
    assert!(out.contains("resolved:       1 (33.3%)"));
    assert!(err.contains("First unresolved: src/b.ts, src/gone.ts"));
    assert_eq!(fs::read_to_string(report).unwrap(), data);
}
