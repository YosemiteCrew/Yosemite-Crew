//! Documentation routes and sidebar for preloaded pages.
use serde::Serialize;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

pub const DOCS_BASE_PATH: &str = "/docs";

#[derive(Default)]
pub struct SourcePage {
    pub file: String,
    pub id: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub sidebar_position: Option<f64>,
    pub slug: Option<String>,
    pub body: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocEntry {
    pub file: String,
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sidebar_position: Option<f64>,
    pub slug: String,
    pub segments: Vec<String>,
    pub href: String,
    pub body: String,
}

fn strip_extension(file: &str) -> &str {
    file.strip_suffix(".md")
        .or_else(|| file.strip_suffix(".mdx"))
        .unwrap_or(file)
}

pub fn derive_slug(file: &str) -> String {
    let stem = strip_extension(file);
    format!("/{}", stem.strip_suffix("/index").unwrap_or(stem))
}

pub fn normalise_slug(raw: &str) -> String {
    // ECMAScript trim includes the byte order mark and excludes NEXT LINE.
    let s = raw.trim_matches(|c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}'));
    if matches!(s, "" | "/") {
        return "/".into();
    }
    let prefix = if s.starts_with('/') { "" } else { "/" };
    format!("{prefix}{}", s.strip_suffix('/').unwrap_or(s))
}

pub fn slug_to_segments(slug: &str) -> Vec<String> {
    if slug == "/" {
        return vec![];
    }
    slug.strip_prefix('/')
        .unwrap_or(slug)
        .split('/')
        .map(String::from)
        .collect()
}

pub fn slug_to_href(slug: &str) -> String {
    if slug == "/" {
        DOCS_BASE_PATH.into()
    } else {
        format!("{DOCS_BASE_PATH}{slug}")
    }
}

pub fn find_by_slug<'a>(corpus: &'a [DocEntry], slug: &str) -> Option<&'a DocEntry> {
    let slug = normalise_slug(slug);
    corpus.iter().find(|e| e.slug == slug)
}

pub fn find_by_segments<'a>(corpus: &'a [DocEntry], segments: &[String]) -> Option<&'a DocEntry> {
    find_by_slug(corpus, &format!("/{}", segments.join("/")))
}

// POSIX paths treat backslashes and percent escapes as literal filename text.
fn normalize(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            ".." if absolute => {}
            _ => parts.push(part),
        }
    }
    let joined = parts.join("/");
    if absolute {
        format!("/{joined}")
    } else if joined.is_empty() {
        ".".into()
    } else {
        joined
    }
}

/// Lexically resolve segments under an absolute POSIX content root.
pub fn contained_path(base: &str, segments: &[&str]) -> Result<String, String> {
    let root = normalize(base);
    let mut path = root.clone();
    for segment in segments {
        if segment.starts_with('/') {
            path.clear();
        } else {
            path.push('/');
        }
        path.push_str(segment);
    }
    let target = normalize(&path);
    let prefix = format!("{}/", root.trim_end_matches('/'));
    if root.starts_with('/')
        && (target == root
            || target
                .strip_prefix(&prefix)
                .is_some_and(|rel| !rel.starts_with("..")))
    {
        Ok(target)
    } else {
        Err(format!(
            "Refusing a path outside the docs content root: \"{}\".",
            segments.join("/")
        ))
    }
}

/// Supply the locale comparison used for filenames. Equal names keep input order.
pub fn build_corpus(
    root: &str,
    mut pages: Vec<SourcePage>,
    mut compare: impl FnMut(&str, &str) -> Ordering,
) -> Result<Vec<DocEntry>, String> {
    pages.sort_by(|a, b| compare(&a.file, &b.file));
    let mut entries = Vec::with_capacity(pages.len());
    for page in pages {
        contained_path(root, &[&page.file])?;
        let stem = strip_extension(&page.file);
        let slug = normalise_slug(&page.slug.unwrap_or_else(|| derive_slug(&page.file)));
        entries.push(DocEntry {
            id: page.id.unwrap_or_else(|| stem.into()),
            title: page.title.unwrap_or_else(|| stem.into()),
            description: page.description,
            sidebar_position: page.sidebar_position,
            file: page.file,
            body: page.body,
            segments: slug_to_segments(&slug),
            href: slug_to_href(&slug),
            slug,
        });
    }
    let mut seen = HashMap::new();
    for entry in &entries {
        if let Some(first) = seen
            .insert(&entry.slug, &entry.file)
            .filter(|file| !file.is_empty())
        {
            return Err(format!(
                "Duplicate docs slug \"{}\" in {} and {first}. Two pages cannot answer the same URL.",
                entry.slug, entry.file
            ));
        }
    }
    Ok(entries)
}

pub fn is_docs_href(href: &str) -> bool {
    href.strip_prefix(DOCS_BASE_PATH)
        .is_some_and(|tail| tail.is_empty() || tail.starts_with('/'))
}

fn external(href: &str) -> bool {
    href.starts_with("//")
        || href.split_once(':').is_some_and(|(scheme, _)| {
            scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"+.-".contains(&c))
        })
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct LinkResolution {
    pub href: String,
    pub broken: bool,
}

fn relative_file(from: &str, target: &str) -> String {
    let absolute = from.starts_with('/');
    let from = from.trim_end_matches('/');
    let dir = match from.rsplit_once('/') {
        Some(("", _)) => "/",
        Some((dir, _)) => dir,
        None if absolute => "/",
        None => ".",
    };
    let mut file = normalize(&format!("{dir}/{target}"));
    if target.ends_with('/') && file != "/" {
        if file == "." {
            file.clear()
        } else {
            file.push('/')
        }
    }
    file
}

pub fn resolve_doc_link(href: &str, from_file: &str, corpus: &[DocEntry]) -> LinkResolution {
    if href.is_empty() || href.starts_with('#') || external(href) {
        return LinkResolution {
            href: href.into(),
            broken: false,
        };
    }
    let (target, hash) = href.split_at(href.find('#').unwrap_or(href.len()));
    let absolute = target.starts_with('/');
    let entry = if absolute {
        let slug = strip_extension(target);
        corpus.iter().find(|e| e.slug == slug)
    } else {
        let file = relative_file(from_file, target);
        let markdown = format!("{file}.md");
        let index = format!("{file}/index.md");
        corpus
            .iter()
            .find(|e| e.file == file || e.file == markdown || e.file == index)
    };
    LinkResolution {
        href: entry.map_or_else(|| href.into(), |e| format!("{}{hash}", e.href)),
        broken: !absolute && entry.is_none(),
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename = "link")]
pub struct NavLink<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub href: &'a str,
}

fn link(entry: &DocEntry) -> NavLink<'_> {
    NavLink {
        id: &entry.id,
        title: &entry.title,
        href: &entry.href,
    }
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum NavNode<'a> {
    Link(NavLink<'a>),
    Section(NavSection<'a>),
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename = "section")]
pub struct NavSection<'a> {
    pub label: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collapsed: Option<bool>,
    pub items: Vec<NavLink<'a>>,
}

const SECTIONS: &[(&str, &[&str])] = &[
    (
        "Guides",
        &["notification-setup-guide", "backend-chat-implementation"],
    ),
    (
        "Apps",
        &["frontend-app", "backend-app", "openapi", "mobile-app"],
    ),
    ("Backend API", &["backend-index"]),
    (
        "UI System",
        &[
            "ui-system/overview",
            "ui-system/design-tokens",
            "ui-system/component-taxonomy",
            "ui-system/contribution-guide",
            "ui-system/validation-matrix",
        ],
    ),
    ("Policies", &["contributing", "code-of-conduct", "security"]),
];

/// Supply the locale comparison for router titles. Ties preserve corpus order.
pub fn build_docs_nav(
    corpus: &[DocEntry],
    mut compare: impl FnMut(&str, &str) -> Ordering,
) -> Result<Vec<NavNode<'_>>, String> {
    let by_id: HashMap<_, _> = corpus.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut routers: Vec<_> = corpus
        .iter()
        .filter(|e| e.file.starts_with("apps/backend/routers/"))
        .collect();
    routers.sort_by(|a, b| compare(&a.title, &b.title));
    let mut used: HashSet<_> = routers.iter().map(|e| e.id.as_str()).collect();
    let mut take = |id: &str| {
        let entry = by_id.get(id).ok_or_else(|| {
            format!(
                "Docs nav references id \"{id}\", which no page in content/docs declares. \
                 Either the page was renamed and the nav was not, or the id is a typo."
            )
        })?;
        used.insert(entry.id.as_str());
        Ok::<_, String>(link(entry))
    };
    let mut nodes = vec![NavNode::Link(take("overview")?)];
    for &(label, ids) in SECTIONS {
        let mut items = ids
            .iter()
            .map(|id| take(id))
            .collect::<Result<Vec<_>, _>>()?;
        let backend = label == "Backend API";
        if backend {
            items.extend(routers.iter().map(|page| link(page)))
        }
        nodes.push(NavNode::Section(NavSection {
            label,
            collapsed: backend.then_some(true),
            items,
        }));
    }
    let orphans: Vec<_> = corpus
        .iter()
        .filter(|e| !used.contains(e.id.as_str()))
        .map(|e| e.file.as_str())
        .collect();
    if !orphans.is_empty() {
        return Err(format!(
            "{} docs page(s) are not in the sidebar and would be unreachable: {}",
            orphans.len(),
            orphans.join(", ")
        ));
    }
    Ok(nodes)
}

pub fn flatten_nav<'a>(nodes: &'a [NavNode<'_>]) -> Vec<&'a NavLink<'a>> {
    nodes
        .iter()
        .flat_map(|node| match node {
            NavNode::Link(link) => std::slice::from_ref(link),
            NavNode::Section(section) => section.items.as_slice(),
        })
        .collect()
}
