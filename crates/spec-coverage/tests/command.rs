use std::process::Command;

#[test]
fn repository_command_reports_the_checked_inventory() {
    let output = Command::new(env!("CARGO_BIN_EXE_yc-spec-coverage"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(output.status.success(), "inventory check failed");
    assert!(output.stderr.is_empty());
    let report = String::from_utf8(output.stdout).unwrap();
    let mut lines = report.lines();
    let total = lines
        .next()
        .unwrap()
        .strip_prefix("All ")
        .unwrap()
        .strip_suffix(" specs under apps/frontend/e2e are named by a workflow.")
        .unwrap()
        .parse::<usize>()
        .unwrap();
    let before = lines
        .next()
        .unwrap()
        .strip_suffix(" run on a pull request, before a merge.")
        .unwrap()
        .parse::<usize>()
        .unwrap();
    assert!(before > 0);
    let later: Vec<_> = lines.collect();
    assert_eq!(before + later.len(), total);
    assert_eq!(later.len(), yc_spec_coverage::POST_MERGE_ONLY_SPECS.len());
    for name in yc_spec_coverage::POST_MERGE_ONLY_SPECS {
        assert!(
            later
                .iter()
                .any(|line| line.starts_with(&format!("post-merge only: {name} (")))
        );
    }
}
