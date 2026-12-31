use yc_spec_coverage::{
    Evaluation, Inventory, Job, POST_MERGE_ONLY_SPECS, Workflow, evaluate, excludes_pull_request,
    find_unrun_specs, pull_request_jobs, specs_named_by_job, specs_named_in_run,
};

const SMOKE: &str = "e2e/smoke.spec.ts";
const AUTH: &str = "e2e/auth-flow.spec.ts";
const SKIP: &str = "github.event_name != 'pull_request'";

fn job(name: &str, needs: &[&str], runs: &[&str]) -> Job {
    Job {
        name: name.into(),
        needs: needs.iter().map(|s| s.to_string()).collect(),
        runs: runs.iter().map(|s| s.to_string()).collect(),
        condition: None,
    }
}

fn on_pull_request(jobs: Vec<Job>) -> Workflow {
    Workflow {
        triggers: vec!["pull_request".into()],
        jobs,
    }
}

#[test]
fn commands_keep_matches_in_order_and_drop_whole_comment_lines() {
    let run = "\u{feff} \t# e2e/ignored.spec.ts\r\n\
        pnpm exec playwright test 'e2e/smoke.spec.ts' e2e/smoke.spec.ts # e2e/auth-flow.spec.ts\n\
        my-e2e/x.spec.ts ./e2e/x.spec.ts xe2e/x.spec.ts _e2e/x.spec.ts .e2e/x.spec.ts\n\
        ée2e/a_b-2/n.spec.ts.spec.tsx e2e/.spec.ts e2e/foo+bar.spec.ts e2e/b.spec.TS\n\
        \u{85}# e2e/last.spec.ts";
    assert_eq!(
        specs_named_in_run(run),
        [
            SMOKE,
            SMOKE,
            AUTH,
            "e2e/a_b-2/n.spec.ts.spec.ts",
            "e2e/.spec.ts",
            "e2e/last.spec.ts"
        ]
    );
}

#[test]
fn each_alternative_needs_a_recognized_exclusion() {
    for condition in [
        SKIP,
        "other && github.event_name != \"pull_request\"",
        "github.event_name == 'push' || github.event_name=='pull_request_target'",
        "github.event_name == 'pull_request' && github.event_name\u{feff}==\n\"a-b_2\"",
        "prefixgithub.event_name=='-'suffix",
    ] {
        assert!(excludes_pull_request(condition), "{condition}");
    }
    for condition in [
        "",
        "github.event_name",
        "github.event_name == 'pull_request'",
        "github.event_name != 'push'",
        "github.event_name === 'push'",
        "github.event_name = 'push'",
        "github.event_name == 'push\"",
        "github.event_name == 'a.b'",
        "github.event_name == ''",
        "github.event_name != 'pull_request' || other",
        "github.event_name == 'push' ||",
        "github.event_name\u{85}=='push'",
    ] {
        assert!(!excludes_pull_request(condition), "{condition}");
    }
}

#[test]
fn cycles_propagate_exclusions_but_missing_needs_do_not() {
    let mut doc = on_pull_request(vec![
        job("one", &["two"], &[]),
        job("two", &["missing", "one"], &[]),
        job("open", &["missing", "open"], &[]),
    ]);
    assert_eq!(pull_request_jobs(&doc), ["one", "two", "open"]);
    doc.jobs[0].condition = Some(SKIP.into());
    assert_eq!(pull_request_jobs(&doc), ["open"]);
}

#[test]
fn exclusions_reach_the_end_of_a_long_chain() {
    let mut jobs = vec![job("0", &[], &[])];
    for i in 1..20_000 {
        jobs.push(job(&i.to_string(), &[&(i - 1).to_string()], &[]));
    }
    let mut doc = on_pull_request(jobs);
    assert_eq!(pull_request_jobs(&doc).len(), 20_000);
    doc.jobs[0].condition = Some(SKIP.into());
    assert!(pull_request_jobs(&doc).is_empty());
}

#[test]
fn inventory_unions_preserve_first_names_and_repeated_missing_paths() {
    let push = Workflow {
        triggers: vec!["push".into(), "pull_request_target".into()],
        jobs: vec![job("first", &[], &[AUTH, SMOKE])],
    };
    let mut pr = on_pull_request(vec![
        job("first", &[], &[SMOKE, SMOKE, "e2e/extra.spec.ts"]),
        job("second", &[], &[SMOKE]),
        job("gated", &[], &[AUTH]),
        job("empty", &[], &[]),
    ]);
    pr.jobs[2].condition = Some(SKIP.into());
    let extra = "e2e/extra.spec.ts";
    assert_eq!(
        specs_named_by_job(&pr),
        [
            ("first", vec![SMOKE, extra]),
            ("second", vec![SMOKE]),
            ("gated", vec![AUTH]),
            ("empty", vec![]),
        ]
    );
    let docs = [push, pr];
    let missing = "e2e/nested/missing.spec.ts";
    let paths = vec![missing, SMOKE, missing, AUTH];
    let found = find_unrun_specs(paths.clone(), &docs);
    assert_eq!(found.specs, paths);
    assert_eq!(found.named, [AUTH, SMOKE, extra]);
    assert_eq!(found.pre_merge, [SMOKE, extra]);
    assert_eq!(found.unrun, [missing, missing]);
}

#[test]
fn empty_inputs_stop_at_the_first_missing_inventory() {
    for (specs, named, reason) in [
        (vec![], vec![], "no *.spec.ts under apps/frontend/e2e"),
        (
            vec![SMOKE],
            vec![],
            "no workflow in .github/workflows names any spec",
        ),
        (
            vec![SMOKE],
            vec![SMOKE],
            "no job that names a spec was found to run on a pull_request event, \
         so every spec would read as post-merge-only",
        ),
    ] {
        let found = Inventory {
            specs,
            named,
            ..Inventory::default()
        };
        assert_eq!(
            evaluate(&found, POST_MERGE_ONLY_SPECS),
            Evaluation {
                code: 2,
                errors: vec![format!("e2e spec coverage check could not run: {reason}")]
            }
        );
    }
}

#[test]
fn findings_group_missing_unrecorded_deleted_and_reachable_specs() {
    let missing = "e2e/nested/missing.spec.ts";
    let deleted = "e2e/deleted.spec.ts";
    let found = Inventory {
        specs: vec![AUTH, SMOKE, missing, AUTH],
        named: vec![AUTH, SMOKE, deleted],
        pre_merge: vec![SMOKE, deleted],
        unrun: vec![missing],
    };
    let result = evaluate(&found, &[SMOKE, deleted, SMOKE, missing]);
    let unrecorded = "apps/frontend/e2e/auth-flow.spec.ts is named only by jobs that do not run on a pull_request, \
        so it never runs before a merge. Either name it in a job that does, or record it in \
        POST_MERGE_ONLY_SPECS in scripts/ci/check-e2e-spec-coverage.mjs with the reason it cannot.";
    assert_eq!(result.code, 1);
    assert_eq!(
        result.errors,
        [
            "apps/frontend/e2e/nested/missing.spec.ts is named by no workflow, so it never runs in CI. \
         Add it to a Playwright step in .github/workflows/frontend-e2e.yml.",
            unrecorded,
            unrecorded,
            "apps/frontend/e2e/deleted.spec.ts is recorded in POST_MERGE_ONLY_SPECS in \
         scripts/ci/check-e2e-spec-coverage.mjs but no longer exists. Remove the entry.",
            "apps/frontend/e2e/smoke.spec.ts is recorded in POST_MERGE_ONLY_SPECS in \
         scripts/ci/check-e2e-spec-coverage.mjs but now runs on a pull_request. \
         Remove the entry so the list keeps describing the tree.",
        ]
    );
}

#[test]
fn only_the_recorded_paths_can_run_exclusively_after_merge() {
    let paths = vec![
        SMOKE,
        AUTH,
        "e2e/developer-portal.spec.ts",
        "e2e/public-booking-setup.spec.ts",
        "e2e/route-sweep.spec.ts",
    ];
    let found = Inventory {
        named: paths.clone(),
        specs: paths,
        pre_merge: vec![SMOKE],
        unrun: vec![],
    };
    assert_eq!(
        evaluate(&found, POST_MERGE_ONLY_SPECS),
        Evaluation {
            code: 0,
            errors: vec![]
        }
    );
    assert_eq!(evaluate(&found, &[]).errors.len(), 4);
}
