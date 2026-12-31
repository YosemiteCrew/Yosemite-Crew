use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const APP: &str = "frontend";
const DIR: &str = "apps/frontend";
const SOURCE: &str = "apps/frontend/src/item.ts";

fn leg(id: u32, count: u32) -> Value {
    json!({"app_key":APP,"workspace":"frontend","dir":DIR,"uses_jest":true,"coverage":true,
        "shard":id,"shards":count,"needs_prisma":false})
}

fn report(path: &str) -> Value {
    let span = json!({"start":{"line":2,"column":3},"end":{"line":2,"column":6}});
    json!({(path):{
        "path":path,"statementMap":{"1":span},"s":{"1":0},
        "fnMap":{"2":{"loc":span,"name":"run"}},"f":{"2":1},
        "branchMap":{"3":{"loc":span,"locations":[span],"type":"branch"}},"b":{"3":[0]}
    }})
}

struct Fixture {
    root: PathBuf,
    plan: Value,
}

impl Fixture {
    fn new(count: u32) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "coverage-shards-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let legs: Vec<_> = (1..=count).map(|id| leg(id, count)).collect();
        let f = Self {
            root: root.canonicalize().unwrap(),
            plan: json!({"include":legs}),
        };
        for id in (1..=count).rev() {
            let folder = f.shard(id);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("shard.json"), leg(id, count).to_string()).unwrap();
            fs::write(
                folder.join("coverage-final.json"),
                report(SOURCE).to_string(),
            )
            .unwrap();
        }
        f
    }

    fn shard(&self, id: u32) -> PathBuf {
        self.root
            .join(format!("shards/coverage-frontend-shard-{id}"))
    }

    fn flatten(&self) -> PathBuf {
        let root = self.root.join("shards");
        fs::rename(&root, self.root.join("artifacts")).unwrap();
        fs::rename(self.root.join("artifacts/coverage-frontend-shard-1"), &root).unwrap();
        root
    }

    #[track_caller]
    fn run(&self, args: &[&str], input: &[u8], error: Option<&str>) -> String {
        let mut child = Command::new(env!("CARGO_BIN_EXE_yc-xtask"))
            .arg("check-shards")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .current_dir(&self.root)
            .spawn()
            .unwrap();
        if !input.is_empty() {
            child.stdin.take().unwrap().write_all(input).unwrap();
        }
        let out = child.wait_with_output().unwrap();
        let stdout = String::from_utf8(out.stdout).unwrap();
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(
            out.status.code(),
            Some(i32::from(error.is_some())),
            "{stdout} {stderr}"
        );
        if let Some(reason) = error {
            assert!(stdout.is_empty());
            assert!(
                stderr.starts_with("check-shards: ") && stderr.contains(reason),
                "{stderr}"
            );
        } else {
            assert!(stderr.is_empty());
        }
        stdout
    }

    #[track_caller]
    fn check(&self, error: Option<&str>) -> String {
        self.run(&[APP, DIR], self.plan.to_string().as_bytes(), error)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

#[test]
fn three_valid_reports_do_not_satisfy_four_planned_jobs() {
    let f = Fixture::new(4);
    let held = f.root.join("held");
    fs::rename(f.shard(2), &held).unwrap();
    assert_eq!(fs::read_dir(f.root.join("shards")).unwrap().count(), 3);
    for id in [1, 3, 4] {
        assert_eq!(
            fs::read_to_string(f.shard(id).join("coverage-final.json")).unwrap(),
            report(SOURCE).to_string()
        );
    }
    f.check(Some("missing artifacts: [\"coverage-frontend-shard-2\"]"));
    fs::rename(held, f.shard(2)).unwrap();
    assert_eq!(
        f.check(None),
        "Verified 4 planned coverage shards for frontend\n"
    );
}

#[test]
fn another_app_or_index_cannot_substitute_for_a_missing_directory() {
    let f = Fixture::new(4);
    for alias in [
        "coverage-mobile-shard-4",
        "coverage-frontend-shard-5",
        "coverage-frontend-shard-04",
        "coverage-frontend-shard-0",
    ] {
        let other = f.root.join("shards").join(alias);
        fs::rename(f.shard(4), &other).unwrap();
        f.check(Some("unexpected artifact"));
        fs::rename(other, f.shard(4)).unwrap();
    }
    fs::create_dir(f.shard(5)).unwrap();
    f.check(Some("unexpected artifact"));
}

#[test]
fn four_named_directories_cannot_hide_a_duplicate_or_swapped_leg() {
    let f = Fixture::new(4);
    let marker = f.shard(4).join("shard.json");
    fs::copy(f.shard(1).join("shard.json"), &marker).unwrap();
    f.check(Some("identity differs"));
    for (field, v) in [
        ("app_key", json!("mobile")),
        ("dir", json!("apps/desktop")),
        ("workspace", json!("other")),
        ("shards", json!(5)),
        ("coverage", json!(false)),
        ("uses_jest", json!(false)),
    ] {
        let mut wrong = leg(4, 4);
        wrong[field] = v;
        fs::write(&marker, wrong.to_string()).unwrap();
        f.check(Some("identity differs"));
    }
    fs::write(&marker, "[]").unwrap();
    f.check(Some("expected an object"));
    fs::remove_file(marker).unwrap();
    f.check(Some("one shard identity"));
}

#[test]
fn rejects_partial_repeated_or_contradictory_plans_even_with_valid_files() {
    let f = Fixture::new(2);
    for (legs, reason) in [
        (vec![], "no planned"),
        (vec![leg(1, 2)], "inconsistent coverage plan"),
        (vec![leg(1, 2), leg(1, 2)], "duplicate coverage leg"),
        (vec![leg(1, 2), leg(2, 3)], "inconsistent coverage plan"),
        (vec![leg(1, 2), leg(3, 2)], "invalid coverage leg"),
    ] {
        f.run(
            &[APP, DIR],
            json!({"include":legs}).to_string().as_bytes(),
            Some(reason),
        );
    }
    for (field, value) in [
        ("app_key", json!("desktop")),
        ("dir", json!("apps/mobileAppYC")),
        ("coverage", json!(false)),
        ("uses_jest", json!(false)),
        ("workspace", json!(" ")),
    ] {
        let mut plan = f.plan.clone();
        plan["include"][1][field] = value;
        f.run(
            &[APP, DIR],
            plan.to_string().as_bytes(),
            Some("invalid coverage leg"),
        );
    }
    let mut plan = f.plan.clone();
    plan["include"][0]["workspace"] = json!("other");
    f.run(
        &[APP, DIR],
        plan.to_string().as_bytes(),
        Some("inconsistent coverage plan"),
    );
}

#[test]
fn app_selection_uses_the_matrix_not_a_fixed_number_or_global_leg_count() {
    let mut f = Fixture::new(2);
    let mut other = leg(1, 1);
    other["app_key"] = json!("mobile");
    other["workspace"] = json!("mobileAppYC");
    other["dir"] = json!("apps/mobileAppYC");
    f.plan["include"].as_array_mut().unwrap().insert(1, other);
    let abs = f.root.join(SOURCE);
    fs::write(
        f.shard(1).join("coverage-final.json"),
        report(abs.to_str().unwrap()).to_string(),
    )
    .unwrap();
    assert_eq!(
        f.check(None),
        "Verified 2 planned coverage shards for frontend\n"
    );
}

#[test]
fn malformed_counts_paths_and_empty_measurements_cannot_pass_on_file_size() {
    let f = Fixture::new(1);
    let path = f.shard(1).join("coverage-final.json");
    for invalid in ["", "  ", "{", "[]", "null", "{\"file\":{}}"] {
        fs::write(&path, invalid).unwrap();
        f.check(Some("coverage-frontend-shard-1"));
    }
    for value in [json!({}), report("packages/shared/src/item.ts")] {
        fs::write(&path, value.to_string()).unwrap();
        f.check(Some("no measured app statements"));
    }
    for file in [
        "apps/backend/src/item.ts",
        "apps/frontend-copy/src/item.ts",
        "apps/frontend/../backend/item.ts",
        "/unrelated/item.ts",
    ] {
        fs::write(&path, report(file).to_string()).unwrap();
        f.check(Some("inconsistent coverage report"));
    }
    for (field, value) in [
        ("path", json!("different")),
        ("s", json!({"10":0})),
        ("f", json!({"8":1})),
        ("b", json!({"8":[0]})),
        ("b", json!({"3":[]})),
        ("b", json!({"3":[0,0]})),
    ] {
        let mut data = report(SOURCE);
        data[SOURCE][field] = value;
        fs::write(&path, data.to_string()).unwrap();
        f.check(Some("inconsistent coverage report"));
    }
    let mut empty = report(SOURCE);
    empty[SOURCE]["statementMap"] = json!({});
    empty[SOURCE]["s"] = json!({});
    fs::write(&path, empty.to_string()).unwrap();
    f.check(Some("no measured app statements"));
    fs::remove_file(&path).unwrap();
    f.check(Some("one report"));
}

#[test]
fn each_artifact_has_exactly_one_direct_report() {
    let f = Fixture::new(1);
    let extra = f.shard(1).join("copy.json");
    fs::copy(f.shard(1).join("coverage-final.json"), &extra).unwrap();
    f.check(Some("one report"));
    fs::remove_file(extra).unwrap();
    let nested = f.shard(1).join("nested");
    fs::create_dir(&nested).unwrap();
    fs::copy(
        f.shard(1).join("coverage-final.json"),
        nested.join("coverage-final.json"),
    )
    .unwrap();
    f.check(Some("regular report files"));
    fs::rename(f.shard(1), f.root.join("other")).unwrap();
    fs::write(f.shard(1), "not a folder").unwrap();
    f.check(Some("artifact directory"));
    let root = f.root.join("shards");
    fs::rename(&root, f.root.join("saved")).unwrap();
    f.check(Some("check-shards:"));
    fs::write(root, "file").unwrap();
    f.check(Some("direct shard directory"));
}

#[test]
fn invalid_inputs_cannot_select_an_unplanned_scope() {
    let f = Fixture::new(1);
    f.run(&[], &[], Some("usage:"));
    f.run(&[APP, DIR], &[0xff], Some("check-shards:"));
    f.run(&[APP, DIR, "extra"], &[], Some("usage:"));
    for args in [
        ["", DIR],
        ["bad/name", DIR],
        [APP, "outside"],
        [APP, "apps/.."],
        [APP, "apps/"],
    ] {
        f.run(&args, &[], Some("invalid app or directory"));
    }
    for input in ["", "null", "[]", "{\"include\":[[]]}", "{\"include\":{}}"] {
        f.run(&[APP, DIR], input.as_bytes(), Some("check-shards:"));
    }
    for value in [json!(0), json!("1"), json!(1.5), json!(-1)] {
        let mut plan = f.plan.clone();
        plan["include"][0]["shard"] = value;
        f.run(
            &[APP, DIR],
            plan.to_string().as_bytes(),
            Some("check-shards:"),
        );
    }
}

#[cfg(unix)]
#[test]
fn symlinked_directories_or_reports_cannot_stand_in_for_missing_files() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new(1);
    let report = f.shard(1).join("coverage-final.json");
    let other = f.root.join("saved");
    fs::rename(&report, &other).unwrap();
    symlink(&other, &report).unwrap();
    f.check(Some("regular report files"));
    fs::rename(f.shard(1), f.root.join("real")).unwrap();
    symlink(f.root.join("real"), f.shard(1)).unwrap();
    f.check(Some("artifact directory"));
    fs::rename(f.root.join("shards"), f.root.join("held")).unwrap();
    symlink(f.root.join("held"), f.root.join("shards")).unwrap();
    f.check(Some("direct shard directory"));
}

#[cfg(unix)]
#[test]
fn invalid_argument_bytes_are_not_replaced_by_a_different_app_name() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let f = Fixture::new(1);
    let output = Command::new(env!("CARGO_BIN_EXE_yc-xtask"))
        .arg("check-shards")
        .arg(OsString::from_vec(vec![0xff]))
        .arg(DIR)
        .current_dir(&f.root)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stderr, b"check-shards: invalid argument encoding\n");
    assert!(output.stdout.is_empty());
}

#[test]
fn accepts_a_flat_singleton_selected_from_a_multi_app_plan() {
    let mut f = Fixture::new(1);
    let mut other = leg(1, 1);
    other["app_key"] = json!("desktop");
    other["workspace"] = json!("desktop");
    other["dir"] = json!("apps/desktop");
    f.plan["include"].as_array_mut().unwrap().insert(0, other);
    let expected = "Verified 1 planned coverage shards for frontend\n";
    assert_eq!(f.check(None), expected);
    let root = f.flatten();
    assert_eq!(f.check(None), expected);
    assert_eq!(
        fs::read_to_string(root.join("coverage-final.json")).unwrap(),
        report(SOURCE).to_string()
    );
}

#[test]
fn flat_files_cannot_replace_multiple_planned_shards() {
    let f = Fixture::new(4);
    let root = f.flatten();
    f.check(Some("single planned shard"));
    fs::write(root.join("shard.json"), leg(1, 1).to_string()).unwrap();
    f.check(Some("single planned shard"));
}

#[test]
fn flat_reports_require_the_planned_identity_and_app_counters() {
    let f = Fixture::new(1);
    let root = f.flatten();
    let marker = root.join("shard.json");
    for (field, value) in [
        ("app_key", json!("backend")),
        ("dir", json!("apps/desktop")),
        ("shard", json!(2)),
        ("shards", json!(2)),
        ("workspace", json!("other")),
        ("coverage", json!(false)),
        ("uses_jest", json!(false)),
    ] {
        let mut other = leg(1, 1);
        other[field] = value;
        fs::write(&marker, other.to_string()).unwrap();
        f.check(Some("identity differs"));
    }
    fs::write(&marker, leg(1, 1).to_string()).unwrap();
    let path = root.join("coverage-final.json");
    fs::write(&path, report("apps/backend/src/item.ts").to_string()).unwrap();
    f.check(Some("inconsistent coverage report"));
    fs::write(&path, "{}").unwrap();
    f.check(Some("no measured app statements"));
    fs::write(&path, "").unwrap();
    f.check(Some("check-shards:"));
}

#[test]
fn flat_download_is_exact_and_cannot_mix_layouts() {
    let f = Fixture::new(1);
    let root = f.flatten();
    let marker = root.join("shard.json");
    let report = root.join("coverage-final.json");
    fs::remove_file(&marker).unwrap();
    f.check(Some("one shard identity"));
    fs::write(&marker, leg(1, 1).to_string()).unwrap();
    let extra = root.join("extra.json");
    fs::copy(&report, &extra).unwrap();
    f.check(Some("one report"));
    fs::remove_file(extra).unwrap();
    fs::create_dir(f.shard(1)).unwrap();
    for file in ["shard.json", "coverage-final.json"] {
        fs::copy(root.join(file), f.shard(1).join(file)).unwrap();
    }
    f.check(Some("regular report files"));
    fs::rename(f.shard(1), f.root.join("held")).unwrap();
    fs::remove_file(report).unwrap();
    f.check(Some("unexpected artifact"));
}

#[cfg(unix)]
#[test]
fn flat_download_rejects_linked_payloads() {
    let f = Fixture::new(1);
    let root = f.flatten();
    for name in ["shard.json", "coverage-final.json"] {
        let file = root.join(name);
        let saved = f.root.join(name);
        fs::rename(&file, &saved).unwrap();
        std::os::unix::fs::symlink(&saved, &file).unwrap();
        f.check(Some("regular report files"));
        fs::remove_file(&file).unwrap();
        fs::rename(saved, file).unwrap();
    }
}
