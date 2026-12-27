use std::collections::{HashMap, HashSet};

const SPEC_DIR: &str = "apps/frontend/e2e";
const WORKFLOW_DIR: &str = ".github/workflows";
const SCRIPT_PATH: &str = "scripts/ci/check-e2e-spec-coverage.mjs";

pub const POST_MERGE_ONLY_SPECS: &[&str] = &[
    "e2e/auth-flow.spec.ts",
    "e2e/developer-portal.spec.ts",
    "e2e/public-booking-setup.spec.ts",
    "e2e/route-sweep.spec.ts",
];

#[derive(Debug, Default)]
pub struct Job {
    pub name: String,
    pub condition: Option<String>,
    pub needs: Vec<String>,
    pub runs: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Workflow {
    pub triggers: Vec<String>,
    pub jobs: Vec<Job>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Inventory<'a> {
    pub specs: Vec<&'a str>,
    pub named: Vec<&'a str>,
    pub pre_merge: Vec<&'a str>,
    pub unrun: Vec<&'a str>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Evaluation {
    pub code: u8,
    pub errors: Vec<String>,
}

fn js_space(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

fn path_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '-')
}

/// Keep repeated arguments and match through the last suffix in each token.
pub fn specs_named_in_run(run: &str) -> Vec<&str> {
    const SUFFIX: &str = ".spec.ts";
    run.split('\n')
        .filter(|line| !line.trim_start_matches(js_space).starts_with('#'))
        .flat_map(|line| line.split(|c| !path_char(c)))
        .filter_map(|token| {
            let end = token.rfind(SUFFIX)? + SUFFIX.len();
            token.starts_with("e2e/").then_some(&token[..end])
        })
        .collect()
}

fn unique<'a>(items: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let mut seen = HashSet::new();
    items.into_iter().filter(|s| seen.insert(*s)).collect()
}

pub fn specs_named_by_job(workflow: &Workflow) -> Vec<(&str, Vec<&str>)> {
    workflow
        .jobs
        .iter()
        .map(|job| {
            let paths = job.runs.iter().flat_map(|run| specs_named_in_run(run));
            (job.name.as_str(), unique(paths))
        })
        .collect()
}

fn excludes_event(tail: &str) -> bool {
    let tail = tail.trim_start_matches(js_space);
    let Some((op, rest)) = tail.split_at_checked(2) else {
        return false;
    };
    let mut rest = rest.trim_start_matches(js_space).chars();
    let Some(quote @ ('\'' | '"')) = rest.next() else {
        return false;
    };
    let Some((event, _)) = rest.as_str().split_once(quote) else {
        return false;
    };
    match op {
        "!=" => event == "pull_request",
        "==" => {
            event != "pull_request"
                && !event.is_empty()
                && event
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        }
        _ => false,
    }
}

pub fn excludes_pull_request(condition: &str) -> bool {
    const EVENT: &str = "github.event_name";
    condition.split("||").all(|alternative| {
        alternative
            .match_indices(EVENT)
            .any(|(start, _)| excludes_event(&alternative[start + EVENT.len()..]))
    })
}

pub fn pull_request_jobs(workflow: &Workflow) -> Vec<&str> {
    if !workflow.triggers.iter().any(|t| t == "pull_request") {
        return Vec::new();
    }

    // Propagate each exclusion to its dependents once, even in a cycle.
    let mut dependents: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut pending = Vec::new();
    for job in &workflow.jobs {
        let name = job.name.as_str();
        if job.condition.as_deref().is_some_and(excludes_pull_request) {
            pending.push(name);
        }
        for need in &job.needs {
            dependents.entry(need).or_default().push(name);
        }
    }
    let mut excluded = HashSet::new();
    while let Some(name) = pending.pop() {
        if excluded.insert(name)
            && let Some(next) = dependents.remove(name)
        {
            pending.extend(next);
        }
    }
    workflow
        .jobs
        .iter()
        .map(|job| job.name.as_str())
        .filter(|name| !excluded.contains(name))
        .collect()
}

/// Preserve the supplied inventory order, including repeated paths.
pub fn find_unrun_specs<'a>(specs: Vec<&'a str>, workflows: &'a [Workflow]) -> Inventory<'a> {
    let mut named = Vec::new();
    let mut pre_merge = Vec::new();
    for workflow in workflows {
        let reachable: HashSet<_> = pull_request_jobs(workflow).into_iter().collect();
        for (job, paths) in specs_named_by_job(workflow) {
            if reachable.contains(job) {
                pre_merge.extend_from_slice(&paths);
            }
            named.extend(paths);
        }
    }
    let mut seen = HashSet::new();
    named.retain(|path| seen.insert(*path));
    let unrun = specs
        .iter()
        .copied()
        .filter(|s| !seen.contains(s))
        .collect();
    Inventory {
        specs,
        named,
        pre_merge: unique(pre_merge),
        unrun,
    }
}

fn full_path(spec: &str) -> String {
    let relative = spec.encode_utf16().skip("e2e/".len()).collect::<Vec<_>>();
    format!("{SPEC_DIR}/{}", String::from_utf16_lossy(&relative))
}

pub fn evaluate(found: &Inventory<'_>, post_merge_only: &[&str]) -> Evaluation {
    let unavailable = if found.specs.is_empty() {
        Some(format!("no *.spec.ts under {SPEC_DIR}"))
    } else if found.named.is_empty() {
        Some(format!("no workflow in {WORKFLOW_DIR} names any spec"))
    } else if found.pre_merge.is_empty() {
        Some(
            "no job that names a spec was found to run on a pull_request event, \
             so every spec would read as post-merge-only"
                .to_owned(),
        )
    } else {
        None
    };
    if let Some(reason) = unavailable {
        return Evaluation {
            code: 2,
            errors: vec![format!("e2e spec coverage check could not run: {reason}")],
        };
    }

    let mut errors = Vec::new();
    for spec in &found.unrun {
        errors.push(format!(
            "{} is named by no workflow, so it never runs in CI. \
             Add it to a Playwright step in {WORKFLOW_DIR}/frontend-e2e.yml.",
            full_path(spec)
        ));
    }
    let named: HashSet<_> = found.named.iter().copied().collect();
    let pre_merge: HashSet<_> = found.pre_merge.iter().copied().collect();
    for spec in &found.specs {
        if named.contains(spec) && !pre_merge.contains(spec) && !post_merge_only.contains(spec) {
            errors.push(format!(
                "{} is named only by jobs that do not run on a pull_request, so it never \
                 runs before a merge. Either name it in a job that does, or record it in \
                 POST_MERGE_ONLY_SPECS in {SCRIPT_PATH} with the reason it cannot.",
                full_path(spec)
            ));
        }
    }
    let acknowledged = unique(post_merge_only.iter().copied());
    for spec in &acknowledged {
        if !found.specs.contains(spec) {
            errors.push(format!(
                "{} is recorded in POST_MERGE_ONLY_SPECS in {SCRIPT_PATH} but no longer \
                 exists. Remove the entry.",
                full_path(spec)
            ));
        }
    }
    for spec in &acknowledged {
        if found.specs.contains(spec) && pre_merge.contains(spec) {
            errors.push(format!(
                "{} is recorded in POST_MERGE_ONLY_SPECS in {SCRIPT_PATH} but now runs on \
                 a pull_request. Remove the entry so the list keeps describing the tree.",
                full_path(spec)
            ));
        }
    }
    Evaluation {
        code: u8::from(!errors.is_empty()),
        errors,
    }
}
