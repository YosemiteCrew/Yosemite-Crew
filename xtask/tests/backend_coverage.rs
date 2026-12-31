use std::collections::BTreeSet;
use std::process::Command;

fn setting(name: &str) -> &'static str {
    let mut values = include_str!("../../apps/backend/sonar-project.properties")
        .lines()
        .filter_map(|line| line.trim().split_once('='))
        .filter_map(|(key, value)| (key.trim() == name).then_some(value.trim()));
    let value = values.next().unwrap_or_else(|| panic!("missing {name}"));
    assert!(values.next().is_none(), "duplicate {name}");
    value
}

// The checked-in patterns use only path segments, * and **. Expand them
// against the tracked tree so a misspelled fixture cannot pass as excluded.
fn files(patterns: &str) -> BTreeSet<String> {
    let output = Command::new("git")
        .args(["ls-files", "-z", "--full-name", "--"])
        .args(
            patterns
                .split(',')
                .map(|pattern| format!(":(top,glob)apps/backend/{}", pattern.trim())),
        )
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout)
        .unwrap()
        .split_terminator('\0')
        .map(|path| path.strip_prefix("apps/backend/").unwrap().to_owned())
        .collect()
}

#[test]
fn covered_backend_modules_are_in_the_source_and_coverage_scopes() {
    assert_eq!(setting("sonar.sources"), "src");
    assert_eq!(
        setting("sonar.javascript.lcov.reportPaths"),
        "coverage/lcov.info"
    );
    let sources = files("src/**");
    let excluded = files(setting("sonar.exclusions"));
    let uncovered = files(setting("sonar.coverage.exclusions"));
    for path in [
        "src/models/role-permission.ts",
        "src/scripts/backfill-atc-codes.ts",
        "src/scripts/backfill-breed-codes.ts",
        "src/scripts/backfill-superadmin-contact-forwards.ts",
        "src/scripts/dedupe-breed-codes.ts",
        "src/scripts/dedupe-notification-twins.ts",
        "src/scripts/import-atcvet-index.ts",
        "src/scripts/import-venom-designations.ts",
        "src/scripts/import-venom-hierarchy.ts",
        "src/scripts/regulatory-authority-seed.data.ts",
        "src/scripts/template-library-seed.data.ts",
    ] {
        assert!(sources.contains(path), "missing {path}");
        assert!(!excluded.contains(path), "excluded from analysis: {path}");
        assert!(!uncovered.contains(path), "excluded from coverage: {path}");
    }
}

#[test]
fn tooling_and_standalone_seed_commands_remain_outside_the_source_scope() {
    let sources = files("src/**");
    let excluded = files(setting("sonar.exclusions"));
    for path in [
        "src/scripts/build.js",
        "src/scripts/check-wallet-config.ts",
        "src/scripts/seed-inventory-catalog.ts",
        "src/scripts/seed-regulatory-authorities.ts",
        "src/scripts/seed-template-library.ts",
    ] {
        assert!(sources.contains(path), "missing {path}");
        assert!(excluded.contains(path), "unexpectedly included {path}");
    }
}
