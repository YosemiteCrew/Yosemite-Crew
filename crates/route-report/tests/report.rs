use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Build(PathBuf);

impl Build {
    fn new() -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let id = ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("route-test-{}-{id}", std::process::id()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn put(&self, file: &str, bytes: impl AsRef<[u8]>) {
        let path = self.0.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    fn manifest(&self, pages: Value) {
        self.put(
            ".next/app-build-manifest.json",
            json!({"pages":pages}).to_string(),
        );
    }
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_yc-route-report"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap()
    }
    fn report(&self) -> Value {
        let result = self.run(&[]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(
            String::from_utf8_lossy(&result.stdout).starts_with("Wrote route build reports for ")
        );
        serde_json::from_slice(&fs::read(self.0.join("artifacts/build-route-report.json")).unwrap())
            .unwrap()
    }
    fn fails(&self, args: &[&str], message: &str) {
        let result = self.run(args);
        assert_eq!(result.status.code(), Some(1));
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(error.contains(message), "expected {message}, got {error}");
    }
}

impl Drop for Build {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn manifest_takes_precedence_and_equal_size_routes_keep_their_order() {
    let build = Build::new();
    build.put(".next/static/app.js", [0; 256]);
    build.put(".next/server/app/index.html", "unused");
    build.manifest(json!({
        "app/z/page":["/static/app.js","skip.css"],
        "/a/page":["static/./app.js"],
        "/page":["static/app.js","static/app.js"],
        "/layout":["missing.js"]
    }));
    let report = build.report();
    assert_eq!(report["source"], "app-build-manifest");
    assert_eq!(
        report["routes"],
        json!([
            {"route":"/","jsChunkCount":2,"totalBytes":512,"totalKiB":0.5},
            {"route":"/z","jsChunkCount":1,"totalBytes":256,"totalKiB":0.3},
            {"route":"/a","jsChunkCount":1,"totalBytes":256,"totalKiB":0.3}
        ])
    );
    assert!(report["generatedAt"].as_str().unwrap().ends_with('Z'));
}

#[test]
fn prerendered_pages_decode_asset_names_and_count_each_script_once_per_route() {
    let build = Build::new();
    build.manifest(json!({"/_app":[]}));
    build.put(
        ".next/server/app/index.html",
        "<script src=\"/_next/a.js\"></script>",
    );
    build.put(
        ".next/server/app/settings/index.html",
        r#"
        <SCRIPT async SRC="/_next/a.js"></SCRIPT>
        <script src="/_next/b%5Bslug%5D.js"></script>
        <script src="/_next/a.js"></script>
        <script src="elsewhere.js"></script>
        <script src="/_next/no.css"></script>
    "#,
    );
    build.put(".next/server/app/settings/other.txt", "ignored");
    build.put(".next/a.js", [0; 1024]);
    build.put(".next/b[slug].js", [0; 2048]);
    let report = build.report();
    assert_eq!(report["source"], "prerendered-documents");
    assert_eq!(
        report["routes"],
        json!([
            {"route":"/settings","jsChunkCount":2,"totalBytes":3072,"totalKiB":3.0},
            {"route":"/","jsChunkCount":1,"totalBytes":1024,"totalKiB":1.0}
        ])
    );
    let markdown = fs::read_to_string(build.0.join("artifacts/build-route-report.md")).unwrap();
    assert_eq!(
        markdown,
        "# Frontend Build Route Report\n\nSource: `prerendered-documents` (2 routes)\n\n| Route | JS chunks | Total JS |\n| --- | ---: | ---: |\n| `/settings` | 2 | 3.0 KiB |\n| `/` | 1 | 1.0 KiB |\n"
    );
}

#[test]
fn comparison_rejects_changes_to_either_report_without_rewriting_it() {
    let build = Build::new();
    build.put(".next/server/app/help.html", "<html></html>");
    let mut report = build.report();
    report["generatedAt"] = json!("2026-01-01T00:00:00.000Z");
    build.put("artifacts/build-route-report.json", report.to_string());
    assert!(build.run(&["--verify"]).status.success());
    report["routes"][0]["totalBytes"] = json!(4096);
    build.put("artifacts/build-route-report.json", report.to_string());
    build.fails(&["--verify"], "differs");
    build.report();
    build.put("artifacts/build-route-report.md", "changed");
    build.fails(&["--verify"], "differs");
    assert_eq!(
        fs::read_to_string(build.0.join("artifacts/build-route-report.md")).unwrap(),
        "changed"
    );
}

#[test]
fn verification_requires_the_complete_format_and_never_guesses_arguments() {
    let build = Build::new();
    build.manifest(json!({"/page":[]}));
    let mut report = build.report();
    report["source"] = json!("other");
    build.put("artifacts/build-route-report.json", report.to_string());
    build.fails(&["--verify"], "differs");
    report["source"] = json!("app-build-manifest");
    report["generatedAt"] = json!("unknown");
    build.put("artifacts/build-route-report.json", report.to_string());
    build.fails(&["--verify"], "differs");
    report["generatedAt"] = json!("2026-01-01T00:00:00.000Z");
    report["routes"][0]["unexpected"] = json!(true);
    build.put("artifacts/build-route-report.json", report.to_string());
    build.fails(&["--verify"], "unknown field");
    build.fails(&["--verify", "extra"], "Usage");
    build.fails(&["--verfy"], "Usage");
    assert_eq!(
        fs::read_to_string(build.0.join("artifacts/build-route-report.json")).unwrap(),
        report.to_string()
    );
}

#[test]
fn broken_manifests_do_not_fall_back_to_a_partial_document_report() {
    let build = Build::new();
    build.put(".next/server/app/index.html", "<main>Home</main>");
    build.put(".next/app-build-manifest.json", "{");
    build.fails(&[], "EOF while parsing");
    build.manifest(json!({"/home/page": [false]}));
    build.fails(&[], "invalid type");
    build.manifest(json!({"/home/page": ["omitted.js"]}));
    assert_eq!(build.run(&[]).status.code(), Some(1));
    assert!(!build.0.join("artifacts").exists());
    build.manifest(Value::Null);
    assert_eq!(build.report()["routes"][0]["route"], "/");
}

#[test]
fn nested_documents_reject_invalid_utf8_before_writing_a_report() {
    let build = Build::new();
    build.put(".next/server/app/index.html", "<main>Home</main>");
    build.put(
        ".next/server/app/team/index.html",
        r#"<script src="/_next/%FF.js"></script>"#,
    );
    build.fails(&[], "utf-8");
    assert!(!build.0.join("artifacts").exists());
}

#[test]
fn absent_inputs_invalid_assets_and_directories_cannot_produce_a_report() {
    let build = Build::new();
    build.fails(&[], "No route source found");
    build.put(".next/build-manifest.json", "{}");
    build.fails(&[], "do not repoint this at build-manifest.json");
    build.put(".next/server", "unexpected");
    assert!(!build.run(&[]).status.success());
    fs::remove_file(build.0.join(".next/server")).unwrap();
    build.put(
        ".next/server/app/index.html",
        r#"<script src="/_next/bad%ZZ.js"></script>"#,
    );
    build.fails(&[], "URI malformed");
    build.manifest(json!({"/x/page":["dir.js"]}));
    build.put(".next/dir.js/test", "text");
    build.fails(&[], "Expected a JavaScript file");
    fs::remove_file(build.0.join(".next/app-build-manifest.json")).unwrap();
    fs::create_dir(build.0.join(".next/app-build-manifest.json")).unwrap();
    assert!(!build.run(&[]).status.success());
    assert!(!build.0.join("artifacts").exists());
}

#[test]
fn out_of_tree_paths_are_rejected_from_both_sources() {
    let build = Build::new();
    build.put(".nextrogue/x.js", "outside");
    build.put(
        ".next/server/app/index.html",
        r#"<script src="/_next/%2E%2E/.nextrogue/x.js"></script>"#,
    );
    build.fails(&[], "which is outside");
    build.manifest(json!({"/x/page":["../.nextrogue/x.js"]}));
    build.fails(&[], "which is outside");
    build.manifest(json!({"/x/page":["//other/x.js"]}));
    build.fails(&[], "which is outside");
    build.put(".next/x.js", [0; 32]);
    build.manifest(json!({"/x/page":["static/../x.js"]}));
    assert_eq!(build.report()["routes"][0]["totalBytes"], 32);
}

#[cfg(unix)]
#[test]
fn links_cannot_redirect_reads_or_writes() {
    use std::os::unix::fs::symlink;
    let build = Build::new();
    build.put("outside/x.js", "outside");
    let file = build.0.join("outside/x.js");
    symlink(build.0.join("outside"), build.0.join(".next")).unwrap();
    build.fails(&[], "Expected a local build directory");
    fs::remove_file(build.0.join(".next")).unwrap();
    build.manifest(json!({"/x/page":["x.js"]}));
    symlink(&file, build.0.join(".next/x.js")).unwrap();
    build.fails(&[], "which is outside");
    build.manifest(json!({"/x/page":["nested/x.js"]}));
    symlink(build.0.join("outside"), build.0.join(".next/nested")).unwrap();
    assert!(!build.run(&[]).status.success());
    build.manifest(json!({"/x/page":[]}));
    symlink(build.0.join("outside"), build.0.join("artifacts")).unwrap();
    build.fails(&[], "Expected a local report file");
    fs::remove_file(build.0.join("artifacts")).unwrap();
    fs::create_dir(build.0.join("artifacts")).unwrap();
    symlink(&file, build.0.join("artifacts/build-route-report.json")).unwrap();
    assert!(!build.run(&[]).status.success());
    assert!(!build.run(&["--verify"]).status.success());
    assert_eq!(fs::read_to_string(file).unwrap(), "outside");
}
