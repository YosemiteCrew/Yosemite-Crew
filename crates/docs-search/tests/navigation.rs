use std::cmp::Ordering;
use yc_docs_search::navigation::*;

fn page(file: &str, slug: Option<&str>) -> SourcePage {
    SourcePage {
        file: file.into(),
        slug: slug.map(String::from),
        ..Default::default()
    }
}

fn corpus(pages: Vec<SourcePage>) -> Vec<DocEntry> {
    build_corpus("/content", pages, |_, _| Ordering::Equal).unwrap()
}

#[test]
fn boundaries() {
    for (parts, expected) in [
        (vec![], "/root"),
        (vec!["a", "..", "./b//c/"], "/root/b/c"),
        (vec!["../root", "%2e%2e"], "/root/%2e%2e"),
        (vec!["ignored", "/root/x"], "/root/x"),
    ] {
        assert_eq!(contained_path("/root/", &parts).unwrap(), expected);
    }
    assert_eq!(contained_path("/", &["../../file"]).unwrap(), "/file");
    for path in ["..", "..near", "/rooted/file", "/else", "a/../../file"] {
        assert_eq!(
            contained_path("/root", &[path]).unwrap_err(),
            format!("Refusing a path outside the docs content root: \"{path}\".")
        );
    }
    assert!(build_corpus("/root", vec![page("../file.md", None)], str::cmp).is_err());
}

#[test]
fn routes() {
    assert_eq!(derive_slug("index.md"), "/index");
    assert_eq!(derive_slug("a.MD"), "/a.MD");
    assert_eq!(normalise_slug(" \u{feff}path// "), "/path/");
    assert_eq!(normalise_slug(" \t"), "/");
    assert_eq!(slug_to_segments("//a//b/"), ["", "a", "", "b", ""]);
    let docs = corpus(vec![
        page("start.md", Some("/")),
        page("a/index.mdx", None),
        page("b.md", Some(" /new%20url/ ")),
    ]);
    assert_eq!(find_by_segments(&docs, &[]).unwrap().href, "/docs");
    assert!(docs[0].segments.is_empty());
    assert_eq!(docs[1].id, "a/index");
    assert_eq!(docs[1].title, "a/index");
    assert_eq!(docs[1].slug, "/a");
    assert_eq!(find_by_slug(&docs, " a/ ").unwrap().file, "a/index.mdx");
    assert_eq!(
        find_by_segments(&docs, &docs[2].segments).unwrap().href,
        "/docs/new%20url"
    );
    assert!(find_by_slug(&docs, "new url").is_none());
}

#[test]
fn duplicate_order() {
    let pages = vec![page("a.md", Some("x/")), page("z.md", Some("/x"))];
    assert_eq!(
        build_corpus("/content", pages, |a, b| b.cmp(a)).unwrap_err(),
        "Duplicate docs slug \"/x\" in a.md and z.md. Two pages cannot answer the same URL."
    );
}

#[test]
fn links() {
    let docs = corpus(vec![
        page("start.md", Some("/")),
        page("a/index.md", Some("guide")),
        page("a/x%20y.mdx", Some("alias%20x")),
        page("a.md", Some("other")),
    ]);
    let resolve = |h| resolve_doc_link(h, "a/main.md", &docs);
    for (h, url) in [
        ("../a", "/docs/guide"),
        ("../a/.", "/docs/guide"),
        ("../start", "/docs"),
        ("/", "/docs"),
        ("/guide.mdx#", "/docs/guide#"),
        ("./x%20y.mdx#one#two", "/docs/alias%20x#one#two"),
        ("../a//x%20y.mdx", "/docs/alias%20x"),
        ("x%20y.mdx", "/docs/alias%20x"),
    ] {
        assert_eq!(
            resolve(h),
            LinkResolution {
                href: url.into(),
                broken: false
            }
        );
    }
    for h in [
        "",
        "#a",
        "//guide",
        "https://example.invalid",
        "A+1.-:x",
        "mailto:x",
        "/signup",
        "/guide/",
        "/guide?x",
    ] {
        assert_eq!(
            resolve(h),
            LinkResolution {
                href: h.into(),
                broken: false
            }
        );
    }
    for h in [
        "./",
        "../a/",
        "../../a",
        "x%20y",
        "../start.md?x",
        "./x y.mdx",
        "1:x",
        "a_b:x",
        "missing#x",
        "..\\start.md",
        "../../../a",
    ] {
        assert_eq!(
            resolve(h),
            LinkResolution {
                href: h.into(),
                broken: true
            }
        );
    }
    assert!(resolve_doc_link("./", "start.md", &docs).broken);
    assert_eq!(resolve_doc_link("a", "start.md", &docs).href, "/docs/guide");
    assert!(resolve_doc_link("a", "/start.md", &docs).broken);
    assert!(is_docs_href("/docs") && is_docs_href("/docs/x"));
    assert!(!is_docs_href("/docs#x") && !is_docs_href("/docs2") && !is_docs_href("/other"));
}

const IDS: &[&str] = &[
    "overview",
    "notification-setup-guide",
    "backend-chat-implementation",
    "frontend-app",
    "backend-app",
    "openapi",
    "mobile-app",
    "backend-index",
    "ui-system/overview",
    "ui-system/design-tokens",
    "ui-system/component-taxonomy",
    "ui-system/contribution-guide",
    "ui-system/validation-matrix",
    "contributing",
    "code-of-conduct",
    "security",
];

fn sidebar() -> Vec<DocEntry> {
    corpus(
        IDS.iter()
            .rev()
            .map(|id| page(&format!("{id}.md"), None))
            .collect(),
    )
}

#[test]
fn sidebar_order() {
    let mut docs = sidebar();
    for (id, title) in [("z", "Z"), ("b", "A"), ("a", "A")] {
        let mut router = page(&format!("apps/backend/routers/{id}.md"), None);
        router.id = Some(id.into());
        router.title = Some(title.into());
        docs.extend(corpus(vec![router]));
    }
    let nav = build_docs_nav(&docs, |a, b| {
        assert!(matches!(a, "A" | "Z"));
        a.cmp(b)
    })
    .unwrap();
    let json = serde_json::to_value(&nav).unwrap();
    assert_eq!(
        json[0],
        serde_json::json!({"kind":"link","title":"overview","id":"overview","href":"/docs/overview"})
    );
    assert_eq!(nav.len(), 6);
    for (i, (label, count)) in [
        ("Guides", 2),
        ("Apps", 4),
        ("Backend API", 4),
        ("UI System", 5),
        ("Policies", 3),
    ]
    .into_iter()
    .enumerate()
    {
        let section = &json[i + 1];
        assert_eq!(section["kind"], "section");
        assert_eq!(section["label"], label);
        assert_eq!(section["items"].as_array().unwrap().len(), count);
        assert_eq!(
            section.get("collapsed"),
            (i == 2).then_some(&serde_json::Value::Bool(true))
        );
    }
    let mut expected = IDS.to_vec();
    expected.splice(8..8, ["b", "a", "z"]);
    assert_eq!(
        flatten_nav(&nav)
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        expected
    );
    let reversed = build_docs_nav(&docs, |a, b| b.cmp(a)).unwrap();
    assert_eq!(flatten_nav(&reversed)[8].id, "z");
}

#[test]
fn sidebar_errors() {
    let mut docs = sidebar();
    docs.extend(corpus(vec![
        page("apps/backend/routers2/x.md", None),
        page("extra.md", None),
    ]));
    assert_eq!(
        build_docs_nav(&docs, str::cmp).unwrap_err(),
        "2 docs page(s) are not in the sidebar and would be unreachable: apps/backend/routers2/x.md, extra.md"
    );
    docs.remove(0);
    assert_eq!(
        build_docs_nav(&docs, str::cmp).unwrap_err(),
        "Docs nav references id \"security\", which no page in content/docs declares. Either the page was renamed and the nav was not, or the id is a typo."
    );
}
