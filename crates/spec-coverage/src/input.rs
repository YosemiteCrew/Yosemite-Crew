use cap_std::fs::{Dir, File, Metadata, MetadataExt};
use rustix::fs::{Mode, OFlags, openat};
use std::io::{self, Read};
use yaml_rust2::{Yaml, YamlLoader};
use yc_spec_coverage::{
    Evaluation, Job, POST_MERGE_ONLY_SPECS, Workflow, evaluate, find_unrun_specs,
};

// The order follows POST_MERGE_ONLY_SPECS.
const REASONS: [&str; POST_MERGE_ONLY_SPECS.len()] = [
    "signs in with YC_E2E_*",
    "drives the developer portal behind the session",
    "configures booking as a signed-in practice",
    "sweeps the authenticated routes",
];

fn validate(name: &str) -> io::Result<()> {
    if matches!(name, "" | "." | "..") || name.contains(['/', '\\', ':', '\0']) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(())
}

// Each lookup consumes one component relative to an open directory.
// NOFOLLOW applies to the final component, so never pass a multi-part path.
fn open_child(parent: &Dir, name: &str, flags: OFlags) -> io::Result<File> {
    validate(name)?;
    let flags = flags
        | OFlags::RDONLY
        | OFlags::CLOEXEC
        | OFlags::NOFOLLOW
        | OFlags::NONBLOCK
        | OFlags::NOCTTY;
    openat(parent, name, flags, Mode::empty())
        .map(|fd| File::from_std(fd.into()))
        .map_err(Into::into)
}

fn directory(parent: &Dir, name: &str) -> io::Result<Dir> {
    open_child(parent, name, OFlags::DIRECTORY).map(|file| Dir::from_std_file(file.into_std()))
}

pub(super) fn entry_name(raw: std::ffi::OsString) -> io::Result<String> {
    let name = raw.into_string().map_err(|_| io::ErrorKind::InvalidData)?;
    validate(&name)?;
    Ok(name)
}

fn entries(dir: &Dir) -> io::Result<Vec<(String, Metadata)>> {
    dir.entries()?
        .map(|entry| {
            let name = entry_name(entry?.file_name())?;
            let metadata = dir.symlink_metadata(&name)?;
            if !metadata.is_file() && !metadata.is_dir() {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            Ok((name, metadata))
        })
        .collect()
}

fn list_specs(root: &Dir) -> io::Result<Vec<String>> {
    let apps = directory(root, "apps")?;
    let frontend = directory(&apps, "frontend")?;
    let base = directory(&frontend, "e2e")?;
    let mut pending = vec![(base, String::from("e2e"))];
    let mut specs = Vec::new();
    while let Some((dir, prefix)) = pending.pop() {
        for (name, metadata) in entries(&dir)? {
            if metadata.is_dir() {
                if name.ends_with(".spec.ts") {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                pending.push((directory(&dir, &name)?, format!("{prefix}/{name}")));
            } else if name.ends_with(".spec.ts") {
                specs.push(format!("{prefix}/{name}"));
            }
        }
    }
    specs.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    Ok(specs)
}

fn name(value: &Yaml) -> io::Result<String> {
    match value {
        Yaml::String(s) => Ok(s.clone()),
        Yaml::Integer(n) => Ok(n.to_string()),
        Yaml::Boolean(b) => Ok(b.to_string()),
        Yaml::Null => Ok("null".into()),
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

fn names(value: &Yaml) -> io::Result<Vec<String>> {
    let values = match value {
        Yaml::BadValue | Yaml::Null => return Ok(Vec::new()),
        Yaml::Array(items) => items.as_slice(),
        item => std::slice::from_ref(item),
    };
    values.iter().map(name).collect()
}

fn parse(source: &str) -> io::Result<Workflow> {
    let docs = YamlLoader::load_from_str(source).map_err(|_| io::ErrorKind::InvalidData)?;
    let doc = match docs.as_slice() {
        [] => return Ok(Workflow::default()),
        [doc] => doc,
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    let triggers = match &doc["on"] {
        Yaml::Hash(events) => events
            .keys()
            .filter_map(Yaml::as_str)
            .map(str::to_owned)
            .collect(),
        other => names(other)?,
    };
    let mut jobs = Vec::new();
    let entries = match &doc["jobs"] {
        Yaml::Hash(entries) => entries,
        Yaml::Null | Yaml::BadValue => return Ok(Workflow { triggers, jobs }),
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    for (key, job) in entries {
        let steps = match &job["steps"] {
            Yaml::Array(steps) => steps.as_slice(),
            Yaml::BadValue | Yaml::Null => &[],
            _ => return Err(io::ErrorKind::InvalidData.into()),
        };
        jobs.push(Job {
            name: name(key)?,
            needs: names(&job["needs"])?,
            condition: job["if"].as_str().map(str::to_owned),
            runs: steps
                .iter()
                .filter_map(|step| step["run"].as_str())
                .map(str::to_owned)
                .collect(),
        });
    }
    Ok(Workflow { triggers, jobs })
}

pub(super) fn read_workflow(dir: &Dir, name: &str, expected: &Metadata) -> io::Result<Workflow> {
    if !expected.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut file = open_child(dir, name, OFlags::empty())?;
    let actual = file.metadata()?;
    if !actual.is_file() || (actual.dev(), actual.ino()) != (expected.dev(), expected.ino()) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut source = String::new();
    file.read_to_string(&mut source)?;
    parse(&source)
}

fn workflows(root: &Dir) -> io::Result<Vec<Workflow>> {
    let github = directory(root, ".github")?;
    let dir = directory(&github, "workflows")?;
    let mut docs = Vec::new();
    for (name, metadata) in entries(&dir)? {
        if name.ends_with(".yml") || name.ends_with(".yaml") {
            docs.push(read_workflow(&dir, &name, &metadata)?);
        }
    }
    Ok(docs)
}

pub(super) fn unavailable(reason: &str) -> Evaluation {
    Evaluation {
        code: 2,
        errors: vec![format!("e2e spec coverage check could not run: {reason}")],
    }
}

pub(super) fn check(root: &Dir) -> Result<Vec<String>, Evaluation> {
    let paths = list_specs(root).map_err(|_| unavailable("cannot read apps/frontend/e2e"))?;
    let docs =
        workflows(root).map_err(|_| unavailable("cannot read or parse .github/workflows"))?;
    let found = find_unrun_specs(paths.iter().map(String::as_str).collect(), &docs);
    let result = evaluate(&found, POST_MERGE_ONLY_SPECS);
    if result.code != 0 {
        return Err(result);
    }

    let post: Vec<_> = found
        .specs
        .iter()
        .filter(|s| !found.pre_merge.contains(s))
        .collect();
    let count = found.specs.len();
    let mut lines = vec![
        format!("All {count} specs under apps/frontend/e2e are named by a workflow."),
        format!(
            "{} run on a pull request, before a merge.",
            count - post.len()
        ),
    ];
    for spec in post {
        let index = POST_MERGE_ONLY_SPECS
            .iter()
            .position(|s| s == spec)
            .expect("evaluation rejected unrecorded paths");
        lines.push(format!("post-merge only: {spec} ({})", REASONS[index]));
    }
    Ok(lines)
}
