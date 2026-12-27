use crate::read_local;
use cap_fs_ext::DirExt;
use cap_std::fs::Dir;
use percent_encoding::percent_decode_str;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io::{self, Error, ErrorKind};

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Route {
    pub route: String,
    pub js_chunk_count: usize,
    total_bytes: u64,
    #[serde(rename = "totalKiB")]
    pub kib: f64,
}

fn chunk_size(root: &Dir, asset: &str) -> io::Result<u64> {
    let outside = || Error::other("Asset resolves to a path which is outside .next.");
    let relative = asset.strip_prefix('/').unwrap_or(asset);
    if relative.starts_with(std::path::is_separator) {
        return Err(outside());
    }
    let mut parts = Vec::new();
    for segment in relative.split(std::path::is_separator) {
        match segment {
            "." | "" => continue,
            ".." => {
                parts.pop().ok_or_else(outside)?;
            }
            part => parts.push(part),
        }
    }
    let name = parts.pop().ok_or_else(outside)?;
    let mut parent = None;
    for part in parts {
        let dir = parent.as_ref().unwrap_or(root);
        parent = Some(dir.open_dir_nofollow(part)?);
    }
    let metadata = parent.as_ref().unwrap_or(root).symlink_metadata(name)?;
    if metadata.is_symlink() {
        return Err(outside());
    }
    if !metadata.is_file() {
        return Err(Error::other("Expected a JavaScript file."));
    }
    Ok(metadata.len())
}

fn add_bytes(bytes: u64, next: u64) -> io::Result<u64> {
    bytes
        .checked_add(next)
        .ok_or_else(|| Error::other("Route size overflow"))
}

fn row<'a>(root: &Dir, route: &str, chunks: impl Iterator<Item = &'a str>) -> io::Result<Route> {
    let mut count = 0;
    let mut bytes = 0u64;
    for chunk in chunks.filter(|s| s.ends_with(".js")) {
        count += 1;
        bytes = add_bytes(bytes, chunk_size(root, chunk)?)?;
    }
    let route = route
        .strip_prefix("app/")
        .map_or_else(|| route.to_owned(), |rest| format!("/{rest}"));
    let route = route.strip_suffix("/page").unwrap_or(&route);
    Ok(Route {
        route: if route.is_empty() {
            "/".to_owned()
        } else {
            route.to_owned()
        },
        js_chunk_count: count,
        total_bytes: bytes,
        kib: (bytes as f64 * 10.0 / 1024.0).round() / 10.0,
    })
}

fn manifest(root: &Dir) -> io::Result<Vec<Route>> {
    let bytes = match read_local(root, OsStr::new("app-build-manifest.json")) {
        Ok(data) => data,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let data: Value = serde_json::from_slice(&bytes)?;
    let mut routes = Vec::new();
    if let Some(pages) = data["pages"].as_object() {
        for (name, value) in pages.iter().filter(|(name, _)| name.ends_with("/page")) {
            let paths: Vec<&str> = Deserialize::deserialize(value)?;
            routes.push(row(root, name, paths.into_iter())?);
        }
    }
    Ok(routes)
}

fn html_files(
    root: &Dir,
    dir: &Dir,
    prefix: &str,
    pattern: &Regex,
    output: &mut Vec<Route>,
) -> io::Result<()> {
    let mut entries = dir.entries()?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let kind = entry.file_type()?;
        let name = entry.file_name();
        let label = name.to_string_lossy();
        if kind.is_dir() {
            let child = dir.open_dir_nofollow(&name)?;
            html_files(root, &child, &format!("{prefix}/{label}"), pattern, output)?;
        } else if kind.is_file()
            && let Some(stem) = label.strip_suffix(".html")
        {
            let contents = read_local(dir, &name)?;
            let chunks = document_chunks(pattern, &String::from_utf8_lossy(&contents))?;
            let route = format!("{prefix}/{stem}");
            let route = route.strip_suffix("/index").unwrap_or(&route);
            output.push(row(root, route, chunks.iter().map(String::as_str))?);
        }
    }
    Ok(())
}

fn document_chunks(pattern: &Regex, html: &str) -> io::Result<BTreeSet<String>> {
    let mut paths = BTreeSet::new();
    for capture in pattern.captures_iter(html) {
        if let Some(asset) = capture[1].split("/_next/").nth(1) {
            if asset.match_indices('%').any(|(i, _)| {
                !asset
                    .as_bytes()
                    .get(i + 1..i + 3)
                    .is_some_and(|pair| pair.iter().all(u8::is_ascii_hexdigit))
            }) {
                return Err(Error::other("URI malformed"));
            }
            let path = percent_decode_str(asset)
                .decode_utf8()
                .map_err(Error::other)?;
            paths.insert(path.into_owned());
        }
    }
    Ok(paths)
}

fn documents(root: &Dir) -> io::Result<Vec<Route>> {
    let dir = match root
        .open_dir_nofollow("server")
        .and_then(|d| d.open_dir_nofollow("app"))
    {
        Ok(dir) => dir,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let pattern = Regex::new(r#"(?i)<script[^>]*\ssrc="([^"]+)""#).map_err(Error::other)?;
    let mut routes = Vec::new();
    html_files(root, &dir, "", &pattern, &mut routes)?;
    Ok(routes)
}

const NO_SOURCE: &str = "No route source found. Looked for .next/app-build-manifest.json (removed in Next 16) and prerendered documents under .next/server/app. Run a production build first; do not repoint this at build-manifest.json, which is pages-router only and would report zero routes as a success.";

pub fn collect(workspace: &Dir) -> io::Result<(&'static str, Vec<Route>)> {
    let root = match workspace.open_dir_nofollow(".next") {
        Ok(dir) => dir,
        Err(error) if error.kind() == ErrorKind::NotFound => return Err(Error::other(NO_SOURCE)),
        Err(_) => return Err(Error::other("Expected a local build directory.")),
    };
    let mut source = "app-build-manifest";
    let mut routes = manifest(&root)?;
    if routes.is_empty() {
        source = "prerendered-documents";
        routes = documents(&root)?;
    }
    if routes.is_empty() {
        return Err(Error::other(NO_SOURCE));
    }
    routes.sort_by_key(|route| Reverse(route.total_bytes));
    Ok((source, routes))
}

#[test]
fn route_totals_reject_overflow_instead_of_wrapping() {
    assert_eq!(add_bytes(u64::MAX - 1, 1).unwrap(), u64::MAX);
    assert_eq!(
        add_bytes(u64::MAX, 1).unwrap_err().to_string(),
        "Route size overflow"
    );
}
