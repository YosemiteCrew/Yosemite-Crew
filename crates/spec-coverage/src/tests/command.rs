use super::input;
use cap_std::{ambient_authority, fs::Dir};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("spec-coverage-{}-{id}", std::process::id()));
        let mut dir = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
        dir.create(&root).unwrap();
        Self(root)
    }

    fn specs(&self, names: &[&str]) {
        let dir = self.0.join("apps/frontend/e2e");
        fs::create_dir_all(&dir).unwrap();
        for name in names {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, []).unwrap();
        }
    }

    fn document(&self, name: &str, source: &str) {
        let dir = self.0.join(".github/workflows");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(name), source).unwrap();
    }

    fn repo(&self) -> Dir {
        Dir::open_ambient_dir(&self.0, ambient_authority()).unwrap()
    }

    fn failure(&self, code: u8) -> Vec<String> {
        let result = input::check(&self.repo()).unwrap_err();
        assert_eq!(result.code, code);
        result.errors
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn report_combines_documents_and_counts_each_path_once() {
    let fixture = Fixture::new();
    fixture.specs(&[
        "nested/smoke.spec.ts",
        "auth-flow.spec.ts",
        "developer-portal.spec.ts",
        "public-booking-setup.spec.ts",
        "route-sweep.spec.ts",
        "helper.ts",
    ]);
    fixture.document(
        "first.yaml",
        r#"
on: [push, pull_request]
jobs:
  public:
    if: github.event_name != 'pull_request' || other
    steps:
      - run: &cmd "test e2e/nested/smoke.spec.ts"
      - run: *cmd
"#,
    );
    fixture.document(
        "second.yml",
        r#"
on: push
jobs:
  later:
    steps:
      - run: >
          test e2e/route-sweep.spec.ts e2e/auth-flow.spec.ts
          e2e/developer-portal.spec.ts e2e/public-booking-setup.spec.ts
      - run: test e2e/nested/smoke.spec.ts
"#,
    );
    fixture.document("ignored.yml.bak", "not: [valid");
    let lines = input::check(&fixture.repo()).unwrap();
    assert_eq!(
        lines.join("\n"),
        "All 5 specs under apps/frontend/e2e are named by a workflow.\n\
        1 run on a pull request, before a merge.\n\
        post-merge only: e2e/auth-flow.spec.ts (signs in with YC_E2E_*)\n\
        post-merge only: e2e/developer-portal.spec.ts (drives the developer portal behind the session)\n\
        post-merge only: e2e/public-booking-setup.spec.ts (configures booking as a signed-in practice)\n\
        post-merge only: e2e/route-sweep.spec.ts (sweeps the authenticated routes)"
    );
}

#[test]
fn dependent_jobs_cannot_supply_missing_pre_merge_coverage() {
    let fixture = Fixture::new();
    fixture.specs(&["smoke.spec.ts"]);
    fixture.document(
        "check.yml",
        r#"
on: { pull_request: {} }
jobs:
  start:
    if: ${{ github.event_name == 'push' }}
  middle:
    needs: start
  end:
    needs: [other, middle, middle]
    steps:
      - run: test e2e/smoke.spec.ts
"#,
    );
    assert_eq!(
        fixture.failure(2),
        [
            "e2e spec coverage check could not run: no job that names a spec was found to run on \
        a pull_request event, so every spec would read as post-merge-only"
        ]
    );
}

#[test]
fn nested_findings_follow_utf16_order_and_ignore_comments() {
    let fixture = Fixture::new();
    fixture.specs(&[
        "smoke.spec.ts",
        "nested/left.spec.ts",
        "\u{e000}.spec.ts",
        "🪴.spec.ts",
    ]);
    fixture.document(
        "check.yaml",
        r#"
on: pull_request
jobs:
  first:
    steps:
      # run: test e2e/nested/left.spec.ts
      - name: e2e/nested/left.spec.ts
      - run: false
      - run: |
          # e2e/nested/left.spec.ts
          test e2e/smoke.spec.ts
"#,
    );
    let lines = fixture.failure(1);
    assert_eq!(lines.len(), 7);
    for (line, name) in lines.iter().zip(["nested/left", "🪴", "\u{e000}"]) {
        assert_eq!(
            *line,
            format!(
                "apps/frontend/e2e/{name}.spec.ts is named by no workflow, \
            so it never runs in CI. Add it to a Playwright step in .github/workflows/frontend-e2e.yml."
            )
        );
    }
}

#[test]
fn missing_and_empty_inputs_fail_closed() {
    let fixture = Fixture::new();
    assert_eq!(fixture.failure(2).len(), 1);
    fixture.specs(&[]);
    assert_eq!(fixture.failure(2).len(), 1);
    fixture.document("empty.yml", "");
    assert_eq!(
        fixture.failure(2),
        ["e2e spec coverage check could not run: no *.spec.ts under apps/frontend/e2e"]
    );
    fixture.specs(&["one.spec.ts"]);
    fixture.document("blank.yaml", "on: push\n");
    assert_eq!(
        fixture.failure(2),
        ["e2e spec coverage check could not run: no workflow in .github/workflows names any spec"]
    );
}

#[test]
fn invalid_documents_stop_before_reporting_partial_results() {
    let fixture = Fixture::new();
    fixture.specs(&["one.spec.ts"]);
    fixture.document(
        "valid.yml",
        "on: pull_request\njobs: {a: {steps: [{run: e2e/one.spec.ts}]}}\n",
    );
    for invalid in [
        "jobs: [",
        "jobs: {}\njobs: {}",
        "---\non: push\n---\non: pull_request",
        "jobs: []",
        "on: [[pull_request]]",
        "jobs: { [a, b]: {} }",
        "jobs: {a: {steps: {}}}",
        "jobs: {a: {needs: [[b]]}}",
    ] {
        fixture.document("invalid.yml", invalid);
        assert_eq!(
            fixture.failure(2),
            ["e2e spec coverage check could not run: cannot read or parse .github/workflows"]
        );
    }
}

#[cfg(unix)]
#[test]
fn directory_and_file_links_are_never_followed() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new();
    fixture.specs(&["one.spec.ts"]);
    fixture.document(
        "valid.yml",
        "on: pull_request\njobs: {a: {steps: [{run: e2e/one.spec.ts}]}}\n",
    );
    let dir = fixture.0.join("apps/frontend/e2e");
    let link = dir.join("linked.spec.ts");
    symlink("one.spec.ts", &link).unwrap();
    assert_eq!(fixture.failure(2).len(), 1);
    fs::remove_file(link).unwrap();
    let docs = fixture.0.join(".github/workflows");
    symlink("valid.yml", docs.join("linked.yml")).unwrap();
    assert_eq!(fixture.failure(2).len(), 1);
    fs::rename(&dir, dir.with_file_name("original")).unwrap();
    symlink("original", &dir).unwrap();
    assert!(fixture.failure(2)[0].contains("cannot read apps/frontend/e2e"));
}

#[test]
fn scalar_job_keys_and_needs_share_the_same_names() {
    let fixture = Fixture::new();
    fixture.specs(&["one.spec.ts"]);
    fixture.document(
        "check.yml",
        r#"
on: [pull_request]
jobs:
  true:
    if: github.event_name == 'push'
  42:
    needs: true
  last:
    needs: [null, 42]
    steps:
      - run: test e2e/one.spec.ts
"#,
    );
    assert!(fixture.failure(2)[0].contains("no job that names a spec"));
}

#[cfg(unix)]
#[test]
fn invalid_text_cannot_silently_hide_an_input() {
    use std::os::unix::ffi::OsStrExt;
    let fixture = Fixture::new();
    fixture.specs(&["one.spec.ts"]);
    fixture.document("check.yml", "");
    fs::write(fixture.0.join(".github/workflows/check.yml"), [0xff]).unwrap();
    assert!(fixture.failure(2)[0].contains("cannot read or parse"));
    let bad = std::ffi::OsStr::from_bytes(b"\xff.spec.ts");
    assert_eq!(
        input::entry_name(bad.to_owned()).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );
    let dir = fixture.0.join("apps/frontend/e2e");
    match fs::write(dir.join(bad), []) {
        Ok(()) => {}
        // Some macOS volumes reject invalid UTF-8 before directory enumeration.
        #[cfg(target_os = "macos")]
        Err(e) if e.raw_os_error() == Some(rustix::io::Errno::ILSEQ.raw_os_error()) => {
            fs::write(dir.join(r"bad\name.spec.ts"), []).unwrap();
        }
        Err(e) => panic!("cannot create test entry: {e}"),
    }
    assert!(fixture.failure(2)[0].contains("cannot read apps/frontend/e2e"));
}

const SPEC_ERROR: &str = "e2e spec coverage check could not run: cannot read apps/frontend/e2e";
const DOCUMENT_ERROR: &str =
    "e2e spec coverage check could not run: cannot read or parse .github/workflows";

fn sample() -> Fixture {
    let fixture = Fixture::new();
    fixture.specs(&["sub/one.spec.ts"]);
    fixture.document(
        "local.yml",
        "on: pull_request\njobs: {a: {steps: [{run: e2e/sub/one.spec.ts}]}}\n",
    );
    fixture
}

#[test]
fn command_distinguishes_unavailable_inputs_from_missing_coverage() {
    use std::process::ExitCode;

    let fixture = sample();
    assert_eq!(super::run(&fixture.0.join("missing")), ExitCode::from(2));
    assert_eq!(super::run(&fixture.0), ExitCode::FAILURE);
    fixture.specs(&[
        "auth-flow.spec.ts",
        "developer-portal.spec.ts",
        "public-booking-setup.spec.ts",
        "route-sweep.spec.ts",
    ]);
    fixture.document(
        "later.yml",
        "on: push\njobs:\n  later:\n    steps:\n      - run: >\n          test e2e/auth-flow.spec.ts e2e/developer-portal.spec.ts\n          e2e/public-booking-setup.spec.ts e2e/route-sweep.spec.ts\n",
    );
    assert_eq!(super::run(&fixture.0), ExitCode::SUCCESS);
}

#[test]
fn the_open_root_survives_replacement_of_its_path() {
    let fixture = sample();
    let repo = fixture.repo();
    let moved = Fixture::new();
    let target = moved.0.join("original");
    fs::rename(&fixture.0, &target).unwrap();
    fs::create_dir(&fixture.0).unwrap();
    fixture.specs(&["replacement.spec.ts"]);
    let result = input::check(&repo).unwrap_err();
    assert_eq!(result.code, 1);
    assert_eq!(result.errors.len(), 4);
    assert!(result.errors.iter().all(|e| e.contains("no longer exists")));
}

#[test]
fn nested_specs_count_but_nested_documents_do_not() {
    let fixture = sample();
    fixture.specs(&["sub/deeper/two.spec.ts"]);
    let docs = fixture.0.join(".github/workflows");
    fs::create_dir(docs.join("nested")).unwrap();
    fs::write(
        docs.join("nested/extra.yaml"),
        "on: pull_request\njobs: {a: {steps: [{run: e2e/sub/deeper/two.spec.ts}]}}\n",
    )
    .unwrap();
    let errors = fixture.failure(1);
    assert_eq!(errors.len(), 5);
    assert!(
        errors[0].starts_with("apps/frontend/e2e/sub/deeper/two.spec.ts is named by no workflow")
    );
}

#[test]
fn intermediate_links_cannot_redirect_either_tree() {
    use std::os::unix::fs::symlink;
    let outside = sample();
    for (part, error) in [
        ("apps", SPEC_ERROR),
        ("apps/frontend", SPEC_ERROR),
        ("apps/frontend/e2e", SPEC_ERROR),
        (".github", DOCUMENT_ERROR),
        (".github/workflows", DOCUMENT_ERROR),
    ] {
        let fixture = sample();
        let path = fixture.0.join(part);
        fs::rename(&path, fixture.0.join("saved")).unwrap();
        symlink(outside.0.join(part), path).unwrap();
        assert_eq!(fixture.failure(2), [error]);
    }
}

#[test]
fn links_to_outside_inputs_fail_before_classification() {
    use std::os::unix::fs::symlink;
    let outside = Fixture::new();
    let marker = outside.0.join("sentinel");
    fs::write(&marker, "jobs: {}\n").unwrap();
    for (part, target, error) in [
        ("apps/frontend/e2e/sub/extra.spec.ts", &marker, SPEC_ERROR),
        ("apps/frontend/e2e/sub/child", &outside.0, SPEC_ERROR),
        (".github/workflows/extra.yaml", &marker, DOCUMENT_ERROR),
        (".github/workflows/ignored.txt", &marker, DOCUMENT_ERROR),
    ] {
        let fixture = sample();
        symlink(target, fixture.0.join(part)).unwrap();
        assert_eq!(fixture.failure(2), [error]);
    }
}

#[test]
fn ambiguous_components_are_rejected_in_both_trees() {
    let fixture = sample();
    fixture.document("other:stream.yaml", "jobs: {}");
    assert_eq!(fixture.failure(2), [DOCUMENT_ERROR]);
    fixture.specs(&[r"sub/bad\name.spec.ts"]);
    assert_eq!(fixture.failure(2), [SPEC_ERROR]);
}

#[test]
fn named_pipes_and_directories_cannot_act_as_input_files() {
    use rustix::fs::{Mode, mkfifoat};
    for (part, error) in [
        ("apps/frontend/e2e/sub/special.spec.ts", SPEC_ERROR),
        (".github/workflows/special.yml", DOCUMENT_ERROR),
    ] {
        let fixture = sample();
        mkfifoat(fixture.repo(), part, Mode::RUSR).unwrap();
        assert_eq!(fixture.failure(2), [error]);
        let path = fixture.0.join(part);
        fs::remove_file(&path).unwrap();
        fs::create_dir(path).unwrap();
        assert_eq!(fixture.failure(2), [error]);
    }
}

#[test]
fn the_opened_document_must_match_the_enumerated_file() {
    use std::io::ErrorKind;
    let fixture = Fixture::new();
    let dir = fixture.repo();
    dir.write("first.yml", "jobs: {}").unwrap();
    let expected = dir.symlink_metadata("first.yml").unwrap();
    dir.rename("first.yml", &dir, "saved.yml").unwrap();
    dir.write("first.yml", "on: push").unwrap();
    assert_eq!(
        input::read_workflow(&dir, "first.yml", &expected)
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidData
    );
    dir.symlink("saved.yml", "alias.yml").unwrap();
    assert!(input::read_workflow(&dir, "alias.yml", &expected).is_err());
    for name in ["", ".", "..", "sub/file.yml", "/absolute.yml"] {
        assert_eq!(
            input::read_workflow(&dir, name, &expected)
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidInput
        );
    }
}
