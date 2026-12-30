use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const SOURCE: &str = "src/café.ts";
const OTHER: &str = "src/other.ts";

fn span(line: u32, column: u32) -> Value {
    json!({"start":{"line":line,"column":column},"end":{"line":line,"column":column+2}})
}

fn report(path: &str) -> Value {
    json!({
        "path":path,
        "statementMap":{"1":span(4,1),"2":span(4,5),"3":span(5,1)},
        "s":{"1":7,"2":3,"3":2},
        "fnMap":{"0":{"name":"run,now","loc":span(4,1),"decl":span(3,1)},
                 "1":{"name":"run,now","loc":span(5,1)}},
        "f":{"0":6,"1":2},
        "branchMap":{"3":{"loc":span(2,1),"locations":[span(4,1),span(5,1)],"type":"if"}},
        "b":{"3":[8,0]}
    })
}

fn record(path: &str) -> String {
    format!(
        "TN:\nSF:{path}\nFN:3,run,now\nFN:5,run,now\nFNF:2\nFNH:2\nFNDA:6,run,now\nFNDA:2,run,now\nDA:4,7\nDA:5,2\nLF:2\nLH:2\nBRDA:2,3,0,8\nBRDA:2,3,1,0\nBRF:2\nBRH:1\nend_of_record\n"
    )
}

struct Pair(PathBuf);

impl Pair {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "coverage-pair-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let pair = Self(root);
        for side in ["first", "second"] {
            fs::create_dir(pair.0.join(side)).unwrap();
            pair.write(side, &json!({(SOURCE):report(SOURCE)}), &record(SOURCE));
        }
        pair
    }

    fn write(&self, side: &str, json: &Value, lcov: &str) {
        let path = self.0.join(side);
        fs::write(path.join("coverage-final.json"), json.to_string()).unwrap();
        fs::write(path.join("lcov.info"), lcov).unwrap();
    }

    #[track_caller]
    fn run(&self, args: &[&str], error: Option<&str>) {
        let out = Command::new(env!("CARGO_BIN_EXE_yc-xtask"))
            .arg("compare-coverage")
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap();
        let stdout = String::from_utf8(out.stdout).unwrap();
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(
            out.status.code(),
            Some(i32::from(error.is_some())),
            "{stdout} {stderr}"
        );
        if let Some(reason) = error {
            assert!(stdout.is_empty());
            assert!(stderr.contains(reason), "{stderr}");
        } else {
            assert_eq!(stdout, "compare-coverage: matched 2 files\n");
            assert!(stderr.is_empty());
        }
    }

    #[track_caller]
    fn rejects(&self, file: Value, lcov: &str, reason: &str) {
        self.write("second", &json!({(SOURCE): file}), lcov);
        self.run(&["first", "second"], Some(reason));
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn pairs_files_and_counters_by_source_location() {
    let pair = Pair::new();
    let mut files = json!({(SOURCE):report(SOURCE),(OTHER):report(OTHER)});
    pair.write("first", &files, &(record(SOURCE) + &record(OTHER)));
    for (field, id) in [
        ("s", "1"),
        ("statementMap", "1"),
        ("fnMap", "1"),
        ("f", "1"),
        ("branchMap", "3"),
        ("b", "3"),
    ] {
        let map = files[SOURCE][field].as_object_mut().unwrap();
        let value = map.remove(id).unwrap();
        map.insert("13".into(), value);
    }
    let reordered = record(SOURCE)
        .replace("BRDA:2,3,", "BRDA:2,13,")
        .replace("DA:4,7\nDA:5,2", "DA:5,2\nDA:4,7");
    pair.write(
        "second",
        &files,
        &(record(OTHER) + &reordered).replace('\n', "\r\n"),
    );
    pair.run(&["first", "second"], None);
}

#[test]
fn catches_statement_changes_hidden_by_maximum_line_hits() {
    let pair = Pair::new();
    let mut file = report(SOURCE);
    file["s"]["2"] = json!(4);
    pair.rejects(file, &record(SOURCE), "coverage counters");
    let mut moved = report(SOURCE);
    moved["statementMap"]["2"] = span(4, 6);
    pair.rejects(moved, &record(SOURCE), "coverage counters");
}

#[test]
fn catches_reassigned_function_counts_and_locations() {
    let pair = Pair::new();
    let mut file = report(SOURCE);
    file["f"] = json!({"0":2,"1":6});
    let swapped = record(SOURCE).replace("FNDA:6,run,now\nFNDA:2", "FNDA:2,run,now\nFNDA:6");
    pair.rejects(file, &swapped, "coverage counters");
    let mut file = report(SOURCE);
    file["fnMap"]["0"]["decl"] = span(3, 4);
    pair.rejects(file, &record(SOURCE), "coverage counters");
}

#[test]
fn detects_reassigned_branch_arms_with_equal_totals() {
    let pair = Pair::new();
    let mut file = report(SOURCE);
    file["b"]["3"] = json!([0, 8]);
    let swapped = record(SOURCE)
        .replace("BRDA:2,3,0,8", "BRDA:2,3,0,0")
        .replace("BRDA:2,3,1,0", "BRDA:2,3,1,8");
    pair.rejects(file, &swapped, "coverage counters");
    let mut file = report(SOURCE);
    file["branchMap"]["3"]["locations"][1] = span(5, 4);
    pair.rejects(file, &record(SOURCE), "coverage counters");
}

#[test]
fn checks_each_lcov_against_its_json_even_if_both_outputs_agree() {
    let pair = Pair::new();
    for (from, to) in [
        ("DA:4,7\nDA:5,2", "DA:4,2\nDA:5,7"),
        ("FNDA:6,run,now\nFNDA:2", "FNDA:2,run,now\nFNDA:6"),
        ("FN:3,", "FN:4,"),
        ("BRDA:2,3,0,8\nBRDA:2,3,1,0", "BRDA:2,3,0,0\nBRDA:2,3,1,8"),
        ("BRDA:2,3,1,0", "BRDA:2,3,0,8"),
        ("DA:5,2", "DA:4,7"),
        ("BRH:1", "BRH:2"),
        ("FNF:2", ""),
        ("LF:2", "LF:3"),
        ("FNH:2", "FNH:2\nFNH:2"),
        ("LH:2", "LH:2\nunexpected"),
    ] {
        let bad = record(SOURCE).replace(from, to);
        assert_ne!(bad, record(SOURCE));
        pair.rejects(report(SOURCE), &bad, "LCOV counters");
        pair.write("first", &json!({(SOURCE):report(SOURCE)}), &bad);
        pair.run(&["first", "second"], Some("LCOV counters"));
        pair.write("first", &json!({(SOURCE):report(SOURCE)}), &record(SOURCE));
    }
}

#[test]
fn rejects_partial_extra_and_repeated_source_records() {
    let pair = Pair::new();
    let ok = record(SOURCE);
    for (lcov, reason) in [
        (String::new(), "incomplete"),
        (String::from("TN:\n"), "missing source"),
        (ok.replace("end_of_record\n", ""), "incomplete"),
        (record(OTHER), "unknown LCOV"),
        (ok.clone() + &ok, "repeated"),
        (ok.replace("TN:", "other"), "invalid"),
    ] {
        pair.rejects(report(SOURCE), &lcov, reason);
    }
    pair.write("second", &json!({(OTHER):report(OTHER)}), &record(OTHER));
    pair.run(&["first", "second"], Some("coverage sources differ"));
    pair.write(
        "second",
        &json!({(OTHER):report(OTHER),(SOURCE):report(SOURCE)}),
        &ok,
    );
    pair.run(&["first", "second"], Some("incomplete"));
}

#[test]
fn requires_distinct_complete_readable_reports() {
    let pair = Pair::new();
    pair.run(&["first"], Some("expected two"));
    pair.run(&["first", "./first"], Some("distinct"));
    pair.run(&["missing", "first"], Some("cannot read shard directory"));
    let mut file = report(SOURCE);
    file["statementMap"] = json!({});
    file["s"] = json!({});
    pair.rejects(file, &record(SOURCE), "no executable");
    pair.write("second", &json!({}), &record(SOURCE));
    pair.run(&["first", "second"], Some("empty shard"));
    pair.write("second", &json!({(SOURCE):report(SOURCE)}), &record(SOURCE));
    for name in ["lcov.info", "coverage-final.json"] {
        let path = pair.0.join("second").join(name);
        fs::remove_file(&path).unwrap();
        pair.run(&["first", "second"], Some("compare-coverage:"));
        fs::create_dir(&path).unwrap();
        pair.run(&["first", "second"], Some("regular reports"));
        fs::remove_dir(&path).unwrap();
        fs::write(&path, [0xff]).unwrap();
        pair.run(&["first", "second"], Some("compare-coverage:"));
        pair.write("second", &json!({(SOURCE):report(SOURCE)}), &record(SOURCE));
    }
}

#[test]
fn checks_every_occurrence_of_a_repeated_branch() {
    let pair = Pair::new();
    let mut file = report(SOURCE);
    let loc = span(2, 1);
    let branch = json!({"type":"branch","line":2,"loc":loc,"locations":[loc]});
    file["branchMap"] = json!({"3":branch,"4":branch});
    file["b"] = json!({"3":[8],"4":[0]});
    let lcov = record(SOURCE).replace("BRDA:2,3,1,0", "BRDA:2,4,0,0");
    pair.write("first", &json!({(SOURCE):file}), &lcov);
    file["b"]["3"] = json!([9]);
    pair.rejects(file, &lcov.replace(",0,8\n", ",0,9\n"), "coverage counters");
}
