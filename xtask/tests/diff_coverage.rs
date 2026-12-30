use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const ONE: &str = "+++ b/a\n@@ -0,0 +1 @@\n+x\n";
const NONE: &str = "diff-coverage: no added executable lines to measure, nothing to gate\n";

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "diff-coverage-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    #[track_caller]
    fn invoke(&self, args: &[&str], stdin: &str, status: i32) -> (String, String) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_yc-xtask"))
            .arg("diff-coverage")
            .args(args)
            .current_dir(&self.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        let stdout = String::from_utf8(out.stdout).unwrap();
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(status), "{stdout}{stderr}");
        if status == 0 {
            assert!(stderr.is_empty());
        }
        (stdout, stderr)
    }

    #[track_caller]
    fn run(&self, map: Value, diff: &str, floor: &str, status: i32) -> (String, String) {
        fs::write(self.0.join("map"), map.to_string()).unwrap();
        self.invoke(
            &["--coverage", "map", "--diff", "-", "--floor", floor],
            diff,
            status,
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn entry(hits: &[(u64, u64)]) -> Value {
    let mut entry = json!({"statementMap":{}, "s":{}});
    for (i, &(line, count)) in hits.iter().enumerate() {
        entry["statementMap"][i.to_string()] = json!({"start":{"line":line,"column":0}});
        entry["s"][i.to_string()] = json!(count);
    }
    entry
}

#[test]
fn stdin_uses_postimage_and_consumes_header_like_source() {
    let diff = concat!(
        "diff --git a/old b/new\n--- a/old\n+++ b/new\tdate\n",
        "@@ -7,2 +9,3 @@ heading\n context\n--- removed\n+++ literal\n+one\n",
        "\\ No newline at end of file\n",
        "--- a/old\n+++ /dev/null\n@@ -1 +0,0 @@\n-gone\n"
    );
    let (out, err) = Fixture::new().run(
        json!({"old":entry(&[(1,0)]),"new":entry(&[(9,0),(10,0),(11,2)])}),
        diff,
        "80",
        1,
    );
    assert_eq!(
        out,
        "  MISS new  (1/2)  uncovered: 10\ndiff-coverage: 1/2 added executable lines covered (50%), floor 80%\n"
    );
    assert_eq!(
        err,
        "diff-coverage: added lines are 50% covered, below the 80% floor. Cover the lines marked MISS above, or move the change behind an existing tested path.\n"
    );
}

#[test]
fn counts_unique_starts_combines_hits_and_compresses_ranges() {
    let mut file = entry(&[
        (1, 2),
        (1, 0),
        (2, 0),
        (3, 1),
        (4, 0),
        (6, 0),
        (9, 1),
        (99, 0),
    ]);
    file["s"].as_object_mut().unwrap().remove("3");
    file["branchMap"] = json!({"0":{"type":"if","line":2}});
    file["b"] = json!({"0":[99,0]});
    let diff =
        "+++ b/a\n@@ -0,0 +9 @@\n+x\n@@ -0,0 +1,6 @@\n+a\n+b\n+c\n+d\n+e\n+f\n@@ -0,0 +1 @@\n+a\n";
    let (out, _) = Fixture::new().run(json!({"a":file}), diff, "30", 0);
    assert_eq!(
        out,
        "  MISS a  (2/6)  uncovered: 2-4, 6\ndiff-coverage: 2/6 added executable lines covered (33.33%), floor 30%\n"
    );
}

#[test]
fn file_input_scopes_siblings_and_prefers_direct_paths() {
    let f = Fixture::new();
    let local = f.0.canonicalize().unwrap().join("app/a");
    let map = json!({(local.to_str().unwrap()):entry(&[(1,1)]),"/other/app/a":entry(&[(1,0)]),"/runner/app/b":entry(&[(1,2)]),"app-e2e/c":entry(&[(1,0)])});
    fs::write(f.0.join("map"), map.to_string()).unwrap();
    fs::write(
        f.0.join("patch"),
        ["app/b", "app/a", "app-e2e/c"]
            .map(|file| ONE.replace("b/a", &format!("b/{file}")))
            .concat(),
    )
    .unwrap();
    let (out, _) = f.invoke(
        &[
            "--app-dir",
            "app/",
            "--floor",
            "1e2",
            "--diff",
            "patch",
            "--coverage",
            "map",
        ],
        "",
        0,
    );
    assert_eq!(
        out,
        "  ok   app/a  (1/1)\n  ok   app/b  (1/1)\ndiff-coverage: 2/2 added executable lines covered (100%), floor 100%\n"
    );
}

#[test]
fn display_orders_ascii_punctuation_and_case_ties() {
    let paths = ["A", "a", "a.ts", "_x", "a-b", "a_b", "Z"];
    let mut map = json!({});
    let mut diff = String::new();
    for file in paths {
        map[file] = entry(&[(1, 1)]);
        diff.push_str(&ONE.replace("b/a", &format!("b/{file}")));
    }
    let (out, _) = Fixture::new().run(map, &diff, "100", 0);
    let list: Vec<_> = out
        .lines()
        .filter_map(|s| s.strip_prefix("  ok   "))
        .collect();
    assert_eq!(
        list,
        [
            "_x  (1/1)",
            "a  (1/1)",
            "A  (1/1)",
            "a_b  (1/1)",
            "a-b  (1/1)",
            "a.ts  (1/1)",
            "Z  (1/1)"
        ]
    );
}

#[test]
fn empty_scope_and_uninstrumented_are_distinct_from_uncovered() {
    let f = Fixture::new();
    let map = json!({"a":entry(&[(2,0)])});
    for diff in [
        "",
        ONE,
        "diff --git a/a b/b\nsimilarity index 100%\nrename from a\nrename to b\n",
    ] {
        assert_eq!(f.run(map.clone(), diff, "100", 0).0, NONE);
    }
    assert_eq!(
        f.run(json!({"b":entry(&[])}), ONE, "100", 0).0,
        format!("  not instrumented (excluded from coverage): 1 file(s)\n{NONE}")
    );
    let map = json!({"a":{"statementMap":{"0":{"start":{"line":1}}}}});
    assert_eq!(
        f.run(map, ONE, "0", 0).0,
        "  MISS a  (0/1)  uncovered: 1\ndiff-coverage: 0/1 added executable lines covered (0%), floor 0%\n"
    );
}

#[test]
fn ambiguous_suffix_and_normalized_collisions_are_errors() {
    let f = Fixture::new();
    let map = json!({"/one/a":entry(&[(1,1)]),"/two/a":entry(&[(1,0)])});
    assert_eq!(
        f.run(map, ONE, "100", 1),
        (
            "".into(),
            "diff-coverage: ambiguous coverage path 'a'\n".into()
        )
    );
    let file = f.0.canonicalize().unwrap().join("a");
    let map = json!({"a":entry(&[]),(file.to_str().unwrap()):entry(&[])});
    assert!(
        f.run(map, ONE, "0", 1)
            .1
            .contains("duplicate coverage path")
    );
}

#[test]
fn exact_floor_does_not_pass_on_display_rounding() {
    let f = Fixture::new();
    let diff = "+++ b/a\n@@ -0,0 +1,3 @@\n+a\n+b\n+c\n";
    let map = json!({"a":entry(&[(1,1),(2,1),(3,0)])});
    let (out, err) = f.run(map.clone(), diff, "66.67", 1);
    assert!(out.contains("(66.67%), floor 66.67%"));
    assert!(err.contains("2/3 before rounding"));
    f.run(map, diff, "66.66", 0);
    let half = json!({"a":entry(&[(1,1),(2,0)])});
    assert!(
        f.run(half.clone(), diff, "50.00000000000000001", 1)
            .1
            .contains("50.00000000000000001%")
    );
    f.run(half, diff, "50.00", 0);
    f.run(json!({"a":entry(&[(1,1),(2,0),(3,0)])}), diff, "33.331", 1);
}

#[test]
fn malformed_measurements_never_disappear() {
    let f = Fixture::new();
    for item in [
        json!({"statementMap":{},"s":{"unknown":3}}),
        json!({"statementMap":[]}),
        json!({"statementMap":{},"s":[]}),
        json!({"statementMap":{"x":[]}}),
        json!({"statementMap":{"x":{"start":[]}}}),
        json!({}),
        json!([]),
        json!(null),
        json!({"statementMap":{"x":{"start":{"line":0}}}}),
        json!({"statementMap":{"x":{"start":{"line":"1"}}}}),
        json!({"statementMap":{"x":{"start":{"line":1}}},"s":{"x":-1}}),
        json!({"statementMap":{"x":{"start":{"line":1}}},"s":{"x":"broken"}}),
    ] {
        let (out, err) = f.run(json!({"a":item}), ONE, "0", 1);
        assert!(
            out.is_empty()
                && (err.contains("cannot read coverage") || err.contains("hit without statement"))
        );
    }
    for raw in [
        "[]",
        r#"{"a":{"statementMap":{},"s":{"x":2,"x":1}}}"#,
        r#"{"a":{"statementMap":{"x":{"start":{"line":3}},"x":{"start":{"line":4}}}}}"#,
        r#"{"a":{"statementMap":{}},"a":{"statementMap":{}}}"#,
        "{",
    ] {
        fs::write(f.0.join("map"), raw).unwrap();
        assert!(
            f.invoke(
                &["--coverage", "map", "--diff", "-", "--floor", "0"],
                ONE,
                1
            )
            .1
            .contains("cannot read coverage")
        );
    }
    assert_eq!(
        f.run(json!({}), ONE, "0", 1).1,
        "diff-coverage: coverage map 'map' contains no files\n"
    );
}

#[test]
fn rejects_broken_hunks_and_decodes_git_quoted_paths() {
    let f = Fixture::new();
    let map = json!({"é":entry(&[(1,1)])});
    let diff = "+++ \"b/\\303\\251\"\r\n@@ -0,0 +1 @@\r\n+x\r\n";
    assert!(f.run(map.clone(), diff, "100", 0).0.contains("ok   é"));
    let quoted = "+++ \"b/a\\\"b\"\n@@ -0,0 +1 @@\n+x\n";
    assert!(
        f.run(json!({"a\"b":entry(&[(1,1)])}), quoted, "100", 0)
            .0
            .contains("ok   a\"b")
    );
    for bad in [
        "@@ bad",
        "@@ -1",
        "@@ -1 +1",
        "@@ - +1 @@",
        "@@ -1 +1, @@",
        "@@ -1 +18446744073709551615,2 @@",
        "@@ -1 +18446744073709551616 @@",
        "@@ -1 +1,18446744073709551616 @@",
        "@@ -0,0 +0 @@",
        "@@ -1 +1,x @@",
        "@@ -0,0 +1,2 @@\n+x",
        "@@ -0,0 +1 @@\n bad",
        "+outside",
    ] {
        assert!(
            f.run(map.clone(), &format!("+++ b/a\n{bad}"), "0", 1)
                .1
                .contains("hunk")
        );
    }
    for bad in [
        "+++ \"b/unclosed",
        "+++ \"b/\\\"",
        "+++ \"b/\\0\"",
        "+++ \"b/\\02\"",
        "+++ \"b/\\099\"",
        "+++ \"b/\\377\"",
        "junk",
        "+++ b/",
        "+++ \"b/\\q\"",
        "@@ -0,0 +1 @@\n+x",
    ] {
        assert!(f.run(map.clone(), bad, "0", 1).0.is_empty());
    }
}

#[test]
fn cli_diagnoses_argument_and_file_errors() {
    let f = Fixture::new();
    for (args, message) in [
        (
            &[][..],
            "usage: --coverage <json> --diff <diff|-> --floor <pct> [--app-dir <dir>]",
        ),
        (&["--bogus"], "unknown argument '--bogus'"),
        (&["--diff"], "--diff requires a value"),
        (
            &["--coverage", "map", "--diff", "absent", "--floor", "0"],
            "cannot read diff 'absent': ENOENT: no such file or directory, open 'absent'",
        ),
        (
            &["--coverage", ".", "--diff", "-", "--floor", "0"],
            "cannot read coverage '.': EISDIR: illegal operation on a directory, read",
        ),
    ] {
        assert_eq!(
            f.invoke(args, "", 1),
            ("".into(), format!("diff-coverage: {message}\n"))
        );
    }
    fs::write(f.0.join("bad"), [0xff]).unwrap();
    let (_, err) = f.invoke(
        &["--coverage", "bad", "--diff", "-", "--floor", "0"],
        ONE,
        1,
    );
    assert!(err.starts_with("diff-coverage: cannot read coverage 'bad':"));
    for floor in [
        "-1",
        "NaN",
        "100.001",
        "1e999",
        "1.2.3",
        ".",
        "1e+",
        "1e-200",
        "1e-2147483648",
        "9999999999999999999999999999999999999999",
        "99e38",
    ] {
        assert_eq!(
            f.run(json!({}), "", floor, 1).1,
            format!("diff-coverage: bad floor value '{floor}'\n")
        );
    }
}
