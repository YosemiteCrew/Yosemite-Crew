use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const SOURCE: &str = "src/é demo.ts";

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "coverage-merge-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }
    fn put(&self, name: &str, bytes: impl AsRef<[u8]>) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    fn shard(&self, id: &str, record: &Value) {
        let key = record["path"].as_str().unwrap();
        self.put(
            &format!("in/{id}/coverage-final.json"),
            json!({(key): record}).to_string(),
        );
    }
    #[track_caller]
    fn run(&self, args: &[&str], ok: bool) -> (String, String) {
        let result = Command::new(env!("CARGO_BIN_EXE_yc-xtask"))
            .arg("merge-coverage")
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap();
        let out = String::from_utf8(result.stdout).unwrap();
        let err = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.code(), Some(i32::from(!ok)), "{out} {err}");
        if ok {
            assert!(err.is_empty());
        } else {
            assert!(err.starts_with("merge-coverage: "), "{err}");
        }
        (out, err)
    }
    #[track_caller]
    fn merge(&self, ok: bool) -> (String, String) {
        self.run(&["--shards", "in", "--out", "out"], ok)
    }
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).unwrap()
    }
    fn json(&self) -> Value {
        serde_json::from_str(&self.read("out/coverage-final.json")).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn range(line: u32, start: u32, end: u32) -> Value {
    json!({"start":{"line":line,"column":start},"end":{"line":line,"column":end}})
}

fn single(path: &str, hits: u64) -> Value {
    json!({"path":path,"statementMap":{"12":range(1,0,9)},"s":{"12":hits},
        "fnMap":{},"f":{},"branchMap":{},"b":{}})
}

fn overlapping() -> Fixture {
    let f = Fixture::new();
    let a = json!({
        "path":SOURCE,"hash":"fixture",
        "statementMap":{"10":range(1,4,8),"2":range(1,0,3),"15":range(3,0,5)},
        "s":{"2":1,"10":0,"15":2},
        "fnMap":{"7":{"name":"first","decl":range(1,0,1),"loc":range(2,0,8),"line":1}},
        "f":{"7":0},
        "branchMap":{"5":{"line":99,"type":"if","loc":range(3,0,9),"locations":[range(3,1,2),range(3,5,6)]}},
        "b":{"5":[1,0]}
    });
    let b = json!({
        "path":SOURCE,"hash":"later",
        "statementMap":{"0":range(1,4,8),"1":range(5,0,3),"8":range(1,0,3)},
        "s":{"0":3,"1":0,"8":2},
        "fnMap":{"4":{"name":"second","loc":range(4,0,8)},"6":{"name":"other","loc":range(2,0,8)}},
        "f":{"4":0,"6":2},
        "branchMap":{"0":{"type":"if","loc":range(3,1,9),"locations":[range(3,1,2),range(3,5,6)]},"1":{"type":"branch","loc":range(5,0,8),"locations":[range(5,4,7)]}},
        "b":{"0":[1,2],"1":[0]}
    });
    f.shard("2", &b);
    f.shard("10/nested", &a);
    f.put("in/other.json", "not a report");
    f
}

#[test]
fn aligns_numeric_ids_by_range_and_preserves_left_metadata() {
    let f = overlapping();
    let (out, _) = f.run(
        &[
            "--shards",
            "in",
            "--out",
            "out",
            "--floor",
            "statements=75,branches=66.66,functions=50,lines=66.66",
        ],
        true,
    );
    assert_eq!(
        out,
        concat!(
            "merge-coverage: merged 2 shard report(s), 1 files\n",
            "  statements      75%  (3/4)\n",
            "  branches     66.66%  (2/3)\n",
            "  functions       50%  (1/2)\n",
            "  lines        66.66%  (2/3)\n"
        )
    );
    let map = f.json();
    let data = &map[SOURCE];
    assert_eq!(data["hash"], "fixture");
    assert_eq!(
        data["statementMap"],
        json!({"0":range(1,0,3),"1":range(1,4,8),"2":range(3,0,5),"3":range(5,0,3)})
    );
    assert_eq!(data["s"], json!({"0":3,"1":3,"2":2,"3":0}));
    assert_eq!(data["f"], json!({"0":2,"1":0}));
    assert_eq!(data["fnMap"]["0"]["line"], 1);
    assert_eq!(data["b"], json!({"0":[2,2],"1":[0]}));
    assert_eq!(data["branchMap"]["0"]["type"], "if");
    assert_eq!(data["branchMap"]["0"]["line"], 99);
    assert_eq!(
        f.read("out/lcov.info"),
        concat!(
            "TN:\nSF:src/é demo.ts\nFN:1,first\nFN:4,second\nFNF:2\nFNH:1\n",
            "FNDA:2,first\nFNDA:0,second\nDA:1,3\nDA:3,2\nDA:5,0\n",
            "LF:3\nLH:2\nBRDA:3,0,0,2\nBRDA:3,0,1,2\nBRDA:5,1,0,0\n",
            "BRF:3\nBRH:2\nend_of_record\n"
        )
    );
    let (_, err) = f.run(
        &[
            "--out",
            "other",
            "--shards",
            "in",
            "--floor",
            "statements=76, branches=66.661,functions=51,lines=67",
        ],
        false,
    );
    assert_eq!(
        err,
        "merge-coverage: merged coverage below floor: statements 75% < 76%, branches 66.66% < 66.661%, functions 50% < 51%, lines 66.66% < 67%\n"
    );
    for name in ["lcov.info", "coverage-final.json"] {
        assert_eq!(
            f.read(&format!("out/{name}")),
            f.read(&format!("other/{name}"))
        );
    }
}

#[test]
fn nested_ranges_inherit_once_from_the_closest_original_container() {
    let f = Fixture::new();
    let mut left = single(SOURCE, 0);
    left["statementMap"] = json!({"0":range(1,0,50),"1":range(1,4,20),"2":range(1,7,9)});
    left["s"] = json!({"0":20,"1":4,"2":1});
    let mut right = single(SOURCE, 2);
    right["statementMap"]["12"] = range(1, 5, 12);
    f.shard("a", &left);
    f.shard("b", &right);
    f.merge(true);
    assert_eq!(f.json()[SOURCE]["s"], json!({"0":20,"1":4,"2":3,"3":6}));
    assert!(f.read("out/lcov.info").contains("DA:1,20\nLF:1\nLH:1\n"));
    left["statementMap"]["1"] = range(1, 0, 20);
    f.shard("a", &left);
    f.run(&["--shards", "in", "--out", "tie"], true);
    let tied: Value = serde_json::from_str(&f.read("tie/coverage-final.json")).unwrap();
    assert_eq!(tied[SOURCE]["s"]["3"], 6);
}

#[test]
fn placeholders_never_replace_measured_files_and_paths_stay_distinct() {
    let f = Fixture::new();
    let abs = f.0.join("apps/z/item.ts").to_string_lossy().to_string();
    let mut fake = single(&abs, 0);
    fake["all"] = json!(true);
    f.shard("01", &fake);
    f.shard("02", &single(&abs, 3));
    f.shard("03", &fake);
    f.shard("04", &single("apps/a/item.ts", 0));
    let (stdout, _) = f.merge(true);
    assert!(stdout.contains("4 shard report(s), 2 files"));
    assert!(stdout.contains("100%  (0/0)"));
    assert!(stdout.contains("50%  (1/2)"));
    assert_eq!(
        f.json(),
        json!({(abs.clone()):single(&abs,3),"apps/a/item.ts":single("apps/a/item.ts",0)})
    );
    let lcov = f.read("out/lcov.info");
    assert!(lcov.starts_with("TN:\nSF:apps/a/item.ts\n"));
    assert!(lcov.ends_with(
        "SF:apps/z/item.ts\nFNF:0\nFNH:0\nDA:1,3\nLF:1\nLH:1\nBRF:0\nBRH:0\nend_of_record\n"
    ));
}

#[test]
fn rejects_missing_malformed_and_ambiguous_measurements() {
    let f = Fixture::new();
    assert!(f.merge(false).1.contains("cannot read shard directory"));
    f.put("in/coverage.json", "{}");
    assert!(f.merge(false).1.contains("no coverage-final.json"));
    for data in ["", "[]", "{}", "{", "null", "{\"x\": {}}"] {
        f.put("in/coverage-final.json", data);
        assert!(f.merge(false).1.contains("cannot merge"));
    }
    let file = single(SOURCE, 1);
    for text in [
        format!(r#"{{"{SOURCE}":{file},"{SOURCE}":{file}}}"#),
        format!(r#"{{"other":{file}}}"#),
        format!(r#"{{"{SOURCE}":{file}}}"#).replace(r#""12":1"#, r#""12":0,"12":1"#),
    ] {
        f.put("in/coverage-final.json", text);
        assert!(f.merge(false).1.contains("cannot merge"));
    }
    assert!(!f.0.join("out").exists());
}

#[test]
fn rejects_inconsistent_positions_ids_counts_and_flags() {
    let f = Fixture::new();
    for (field, replacement) in [
        ("s", json!({"9":1})),
        ("s", json!({"12":-1})),
        ("s", json!({"12":0.1})),
        ("s", json!({"12":9_007_199_254_740_992_u64})),
        ("statementMap", json!({"12":range(0,0,1)})),
        ("statementMap", json!({"12":range(3,4,1)})),
        ("bT", json!({})),
        ("all", json!("false")),
    ] {
        let mut bad = single(SOURCE, 0);
        bad[field] = replacement;
        f.shard("one", &bad);
        assert!(f.merge(false).1.contains("cannot merge"), "{field}");
    }
    for id in ["a", "01", "4294967295"] {
        let mut bad = single(SOURCE, 1);
        bad["s"] = json!({(id):1});
        bad["statementMap"] = json!({(id):range(2,0,1)});
        f.shard("one", &bad);
        assert!(f.merge(false).1.contains("index"));
    }
    let mut bad = single(SOURCE, 1);
    bad["statementMap"]["13"] = range(1, 0, 9);
    bad["s"]["13"] = json!(2);
    f.shard("one", &bad);
    assert!(f.merge(false).1.contains("ambiguous"));
    bad["s"] = json!({});
    bad["statementMap"] = json!({});
    f.shard("one", &bad);
    assert!(f.merge(false).1.contains("no executable statements"));
}

#[test]
fn invalid_source_names_and_aliases_do_not_create_output() {
    let f = Fixture::new();
    for path in [
        "", " a.ts", "a.ts ", "../a", "a//b", "a/./b", "/other/a", "a\nb", "a\\b",
    ] {
        f.shard("one", &single(path, 1));
        assert!(f.merge(false).1.contains("invalid source path"));
    }
    let absolute = f.0.join("src/a.ts");
    f.shard("one", &single("src/a.ts", 1));
    f.shard("two", &single(absolute.to_str().unwrap(), 1));
    assert!(f.merge(false).1.contains("ambiguous coverage path"));
    assert!(!f.0.join("out").exists());
}

#[test]
fn unsafe_addition_and_incompatible_branch_shapes_fail() {
    let f = Fixture::new();
    f.shard("a", &single(SOURCE, 9_007_199_254_740_991));
    f.shard("b", &single(SOURCE, 1));
    assert!(f.merge(false).1.contains("exact integer"));
    let mut a = single(SOURCE, 1);
    a["branchMap"] = json!({"0":{"type":"if","loc":range(3,0,10),"locations":[range(3,0,1)]}});
    a["b"] = json!({"0":[1]});
    f.shard("a", &a);
    let mut b = a.clone();
    b["b"]["0"] = json!([]);
    f.shard("b", &b);
    assert!(f.merge(false).1.contains("invalid metadata"));
    b["branchMap"]["0"]["locations"] = json!([]);
    f.shard("b", &b);
    assert!(f.merge(false).1.contains("invalid metadata"));
    b["branchMap"]["0"]["locations"] = json!([range(3, 0, 1), range(3, 2, 3)]);
    b["b"]["0"] = json!([0, 2]);
    f.shard("b", &b);
    assert!(f.merge(false).1.contains("incompatible ranges"));
    b["branchMap"]["0"]["locations"][0] = range(3, 1, 2);
    b["branchMap"]["0"]["loc"] = range(3, 1, 9);
    f.shard("b", &b);
    assert!(f.merge(false).1.contains("branch widths"));
    // Also reject a narrower child that would silently truncate the outer counts.
    a["branchMap"]["0"]["locations"] = json!([range(3, 0, 1), range(3, 5, 6)]);
    a["b"]["0"] = json!([1, 0]);
    b["branchMap"]["0"]["locations"] = json!([range(3, 1, 2)]);
    b["b"]["0"] = json!([0]);
    f.shard("a", &a);
    f.shard("b", &b);
    assert!(f.merge(false).1.contains("branch widths"));
}

#[test]
fn rejects_incomplete_arguments_and_invalid_floors() {
    let f = Fixture::new();
    for (args, message) in [
        (&[][..], "usage:"),
        (&["--foo", "x"], "unknown argument"),
        (
            &["--floor", "lines=95", "--floor", "lines=1"],
            "duplicate argument",
        ),
        (&["--shards"], "requires a value"),
        (&["--out", ""], "requires a value"),
        (&["--out", "out", "--shards", "../in"], "parent directory"),
    ] {
        assert!(f.run(args, false).1.contains(message));
    }
    for bad in [
        "lines",
        "lines=x",
        "lines=101",
        "lines=-1",
        "other=80",
        "lines=90,lines=1",
    ] {
        assert!(
            f.run(&["--shards", "in", "--out", "out", "--floor", bad], false)
                .1
                .contains(if bad == "lines" {
                    "metric"
                } else if bad == "other=80" {
                    "unknown"
                } else {
                    "floor"
                })
        );
    }
}

#[cfg(unix)]
#[test]
fn links_and_existing_outputs_are_not_followed_or_replaced() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    f.shard("one", &single(SOURCE, 1));
    symlink("in", f.0.join("link")).unwrap();
    assert!(
        f.run(&["--shards", "link", "--out", "out"], false)
            .1
            .contains("direct directory")
    );
    symlink("one", f.0.join("in/alias")).unwrap();
    assert!(f.merge(false).1.contains("link"));
    fs::remove_file(f.0.join("in/alias")).unwrap();
    f.put("file", "existing");
    assert!(
        f.run(&["--shards", "in", "--out", "file/target"], false)
            .1
            .contains("direct directory")
    );
    f.put("out/lcov.info", "saved");
    assert!(f.merge(false).1.contains("cannot write"));
    assert_eq!(f.read("out/lcov.info"), "saved");
}

#[test]
fn failed_second_report_preserves_prior_data_and_removes_new_partial_output() {
    let f = overlapping();
    f.put("out/coverage-final.json", "prior");
    assert!(f.merge(false).1.contains("cannot write merged coverage"));
    assert_eq!(f.read("out/coverage-final.json"), "prior");
    assert!(!f.0.join("out/lcov.info").exists());
    fs::remove_file(f.0.join("out/coverage-final.json")).unwrap();
    f.merge(true);
    assert_eq!(f.json()[SOURCE]["f"], json!({"0":2,"1":0}));
}

#[test]
fn function_metadata_and_addition_must_be_representable_in_both_reports() {
    let f = Fixture::new();
    let mut data = single(SOURCE, 2);
    data["fnMap"] = json!({"0":{"name":"f","decl":range(1,0,1),"loc":range(2,0,8)}});
    data["f"] = json!({"0":9_007_199_254_740_991_u64});
    f.shard("one", &data);
    for (field, value) in [("name", json!("f\nother")), ("decl", range(1, 2, 1))] {
        let mut bad = data.clone();
        bad["fnMap"]["0"][field] = value;
        f.shard("two", &bad);
        assert!(f.merge(false).1.contains("invalid metadata"));
    }
    data["f"]["0"] = json!(1);
    f.shard("two", &data);
    assert!(f.merge(false).1.contains("exact integer"));
    assert!(!f.0.join("out").exists());
}

#[cfg(unix)]
#[test]
fn non_utf8_report_and_argument_fail_before_output() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let f = Fixture::new();
    let invalid = OsString::from_vec(vec![0xff]);
    f.put("in/coverage-final.json", b"{\"\xff.ts\":{}}");
    assert!(f.merge(false).1.contains("cannot merge"));
    f.shard("one", &single(SOURCE, 1));
    fs::remove_file(f.0.join("in/coverage-final.json")).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_yc-xtask"))
        .args(["merge-coverage", "--shards", "in", "--out"])
        .arg(invalid)
        .current_dir(&f.0)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(
        String::from_utf8(result.stderr)
            .unwrap()
            .contains("invalid UTF-8 argument")
    );
    assert!(!f.0.join("out").exists());
}

#[test]
fn implicit_else_counts_survive_without_inventing_a_source_location() {
    let f = Fixture::new();
    let mut a = single(SOURCE, 1);
    let absent = json!({"start":{},"end":{}});
    let measured = range(2, 1, 7);
    a["branchMap"] = json!({"4":{"loc":measured,"type":"if","locations":[measured,absent]}});
    a["b"] = json!({"4":[3,0]});
    f.shard("one", &a);
    a["b"]["4"] = json!([0, 2]);
    f.shard("two", &a);
    f.merge(true);
    let map = f.json();
    assert_eq!(map[SOURCE]["b"], json!({"0":[3,2]}));
    assert_eq!(
        map[SOURCE]["branchMap"]["0"]["locations"],
        json!([measured, absent])
    );
    assert!(
        f.read("out/lcov.info")
            .contains("BRDA:2,0,0,3\nBRDA:2,0,1,2\nBRF:2\nBRH:2\n")
    );
    for (kind, locations) in [
        ("if", json!([absent, measured])),
        ("cond-expr", json!([measured, absent])),
        ("if", json!([measured,{"start":{},"end":{"line":2}}])),
        ("if", json!([measured, range(1, 4, 0)])),
        ("if", json!([measured, absent, measured])),
    ] {
        let n = locations.as_array().unwrap().len();
        a["branchMap"]["4"]["type"] = json!(kind);
        a["branchMap"]["4"]["locations"] = locations;
        a["b"]["4"] = json!(vec![1; n]);
        f.shard("two", &a);
        assert!(
            f.run(&["--shards", "in", "--out", "invalid"], false)
                .1
                .contains("invalid metadata")
        );
    }
    assert!(!f.0.join("invalid").exists());
}

fn mapped_branch(loc: &Value) -> Value {
    json!({"type":"branch","line":loc["start"]["line"],"loc":loc,"locations":[loc]})
}

fn newline_span() -> Value {
    json!({"start":{"line":2,"column":-1},"end":{"line":2,"column":3}})
}

#[test]
fn distinguishes_the_newline_from_column_zero() {
    let f = Fixture::new();
    let newline = newline_span();
    let before = mapped_branch(&newline);
    let at = mapped_branch(&range(2, 0, 3));
    let mut a = single(SOURCE, 1);
    a["fnMap"]["0"] = json!({"name":"boundary","line":2,"decl":newline,"loc":newline});
    a["f"]["0"] = json!(3);
    a["branchMap"] = json!({"0":before,"1":at});
    a["b"] = json!({"0":[3],"1":[2]});
    f.shard("one", &a);
    a["branchMap"] = json!({"0":at,"1":before});
    a["b"] = json!({"0":[5],"1":[1]});
    f.shard("two", &a);
    f.run(
        &[
            "--shards",
            "in",
            "--out",
            "out",
            "--floor",
            "branches=100,functions=100,lines=100",
        ],
        true,
    );
    let map = f.json();
    let file = &map[SOURCE];
    assert_eq!(file["branchMap"], json!({"0":before,"1":at}));
    assert_eq!(file["fnMap"], a["fnMap"]);
    assert_eq!(file["b"], json!({"0":[4],"1":[7]}));
    assert_eq!(file["f"]["0"], 6);
    assert_eq!(
        f.read("out/lcov.info"),
        concat!(
            "TN:\nSF:src/é demo.ts\nFN:2,boundary\nFNF:1\nFNH:1\nFNDA:6,boundary\n",
            "DA:1,2\nLF:1\nLH:1\nBRDA:2,0,0,4\nBRDA:2,1,0,7\nBRF:2\nBRH:2\nend_of_record\n"
        )
    );
}

#[test]
fn rejects_columns_outside_the_mapped_boundary_contract() {
    let f = Fixture::new();
    let loc = newline_span();
    let mut a = single(SOURCE, 1);
    a["b"]["0"] = json!([1]);
    for (field, value) in [
        ("type", json!("if")),
        ("line", json!(1)),
        ("locations", json!([range(2, 0, 3)])),
    ] {
        let mut branch = mapped_branch(&loc);
        branch[field] = value;
        a["branchMap"]["0"] = branch;
        f.shard("one", &a);
        assert!(f.merge(false).1.contains("invalid metadata"), "{field}");
    }
    for (line, start, end) in [(1, -1, 3), (2, -2, 3), (2, -1, -1), (2, 0, 4294967296_i64)] {
        let bad = json!({"start":{"line":line,"column":start},"end":{"line":line,"column":end}});
        a["branchMap"]["0"] = mapped_branch(&bad);
        f.shard("one", &a);
        assert!(f.merge(false).1.contains("invalid metadata"), "{bad}");
    }
    let mut file = single(SOURCE, 1);
    file["statementMap"]["12"] = loc.clone();
    f.shard("one", &file);
    assert!(f.merge(false).1.contains("invalid metadata"));
    for decl in [Value::Null, range(2, 0, 3)] {
        let mut file = single(SOURCE, 1);
        file["fnMap"]["0"] = json!({"name":"f","line":2,"decl":decl,"loc":loc});
        file["f"]["0"] = json!(1);
        f.shard("one", &file);
        assert!(f.merge(false).1.contains("invalid metadata"));
    }
    assert!(!f.0.join("out").exists());
}

#[test]
fn repeated_mapped_branches_keep_raw_counts_until_combined() {
    let f = Fixture::new();
    let outer = mapped_branch(&range(2, 0, 9));
    let beside = mapped_branch(&range(3, 0, 4));
    let inner = mapped_branch(&range(2, 1, 5));
    let mut a = single(SOURCE, 1);
    a["branchMap"] = json!({"2":outer,"5":beside,"10":outer});
    a["b"] = json!({"2":[1],"5":[2],"10":[5]});
    f.shard("a", &a);
    f.merge(true);
    assert_eq!(f.json()[SOURCE], a);
    let mut b = single(SOURCE, 1);
    b["branchMap"] = json!({"0":outer,"1":inner,"2":outer,"3":inner});
    b["b"] = json!({"0":[2],"1":[4],"2":[7],"3":[8]});
    f.shard("b", &b);
    f.run(&["--shards", "in", "--out", "both"], true);
    let map: Value = serde_json::from_str(&f.read("both/coverage-final.json")).unwrap();
    assert_eq!(
        map[SOURCE]["branchMap"],
        json!({"0":outer,"1":beside,"2":inner})
    );
    // Equal ranges take the last hit per side. The inner range inherits from the first tie.
    assert_eq!(map[SOURCE]["b"], json!({"0":[12],"1":[2],"2":[9]}));
    a["branchMap"]["10"]["line"] = json!(3);
    f.shard("a", &a);
    assert!(f.merge(false).1.contains("ambiguous"));
    for id in ["2", "10"] {
        a["branchMap"][id] = json!({"type":"if","loc":range(2,0,9),"locations":[range(2,0,9)]});
    }
    f.shard("a", &a);
    assert!(f.merge(false).1.contains("ambiguous"));
}

#[test]
fn column_ties_only_refine_a_container_on_the_inner_boundary_line() {
    let f = Fixture::new();
    let outer = json!({"start":{"line":17,"column":2},"end":{"line":23,"column":30}});
    let mut later = outer.clone();
    later["start"]["column"] = json!(34);
    let mut earlier = outer.clone();
    earlier["end"]["column"] = json!(4);
    let mut a = single(SOURCE, 1);
    a["branchMap"] =
        json!({"0":mapped_branch(&outer),"1":mapped_branch(&later),"2":mapped_branch(&earlier)});
    a["b"] = json!({"0":[2],"1":[7],"2":[9]});
    let mut b = single(SOURCE, 1);
    b["branchMap"] = json!({
        "0":mapped_branch(&range(20,2,3)),
        "1":mapped_branch(&range(17,35,38)),
        "2":mapped_branch(&range(23,1,3))
    });
    b["b"] = json!({"0":[1],"1":[1],"2":[1]});
    f.shard("one", &a);
    f.shard("two", &b);
    f.merge(true);
    assert_eq!(
        f.json()[SOURCE]["b"],
        json!({"0":[2],"1":[7],"2":[9],"3":[3],"4":[8],"5":[10]})
    );
}

#[test]
fn merged_reports_feed_the_added_line_and_source_checks() {
    let f = Fixture::new();
    f.put(SOURCE, "first();\nsecond();\n");
    let path = f.0.join(SOURCE);
    let mut file = single(path.to_str().unwrap(), 0);
    file["statementMap"]["17"] = range(2, 0, 8);
    file["s"]["17"] = json!(0);
    f.shard("one", &file);
    file["s"]["12"] = json!(3);
    f.shard("two", &file);
    f.merge(true);
    f.put(
        "changed.diff",
        "+++ \"b/src/\\303\\251 demo.ts\"\n@@ -0,0 +1,2 @@\n+first();\n+second();\n",
    );
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_yc-xtask"))
            .args(args)
            .current_dir(&f.0)
            .output()
            .unwrap()
    };
    let diff = run(&[
        "diff-coverage",
        "--json",
        "--coverage",
        "out/coverage-final.json",
        "--diff",
        "changed.diff",
        "--app-dir",
        "src",
        "--floor",
        "95",
    ]);
    assert_eq!(diff.status.code(), Some(1));
    assert_eq!(
        serde_json::from_slice::<Value>(&diff.stdout).unwrap(),
        json!(["95", 1, 2, [[SOURCE, [[1, true], [2, false]]]]])
    );
    let check = ["lcov-check", "--resolve", ".", "out/lcov.info"];
    assert!(run(&check).status.success());
    fs::rename(path, f.0.join("moved.ts")).unwrap();
    assert_eq!(run(&check).status.code(), Some(1));
}
