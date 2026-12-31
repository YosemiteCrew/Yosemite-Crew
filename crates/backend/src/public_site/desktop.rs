//! Select the latest published desktop build available for both platforms.
use super::{CACHE, NO_STORE, RELEASE_PAGE, Reply, decode, repository};
use http::{Request, Response, header};
use serde_json::Value;
use std::time::Duration;
use yc_shared::companion::Date;

const RELEASES: &str = "https://github.com/YosemiteCrew/Yosemite-Crew/releases";

fn desktop_tag(tag: &str) -> bool {
    let mut parts = tag.strip_prefix('v').unwrap_or_default().splitn(3, '.');
    for _ in 0..2 {
        let n = parts.next().unwrap_or_default();
        if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    parts
        .next()
        .is_some_and(|patch| patch.starts_with(|c: char| c.is_ascii_digit()))
}

fn installer(assets: &[Value], extension: &str) -> bool {
    assets.iter().any(|asset| {
        asset["state"] == "uploaded"
            && asset["name"]
                .as_str()
                .is_some_and(|s| s.ends_with(extension))
    })
}

fn candidate(release: &Value) -> Option<(i64, &str)> {
    let tag = release["tag_name"].as_str()?;
    let url = release["html_url"].as_str()?;
    let assets = release["assets"].as_array()?;
    if release["draft"] == true
        || !desktop_tag(tag)
        || url != format!("{RELEASES}/tag/{tag}")
        || !tag.bytes().all(|b| b.is_ascii_graphic())
        || !installer(assets, ".dmg")
        || !installer(assets, ".exe")
    {
        return None;
    }
    let published = release["published_at"].as_str()?.parse::<Date>().ok()?;
    Some((published.unix_ms(), url))
}

pub(super) async fn redirect<F, E>(fetch: impl FnOnce(Request<()>) -> F) -> Reply
where
    F: Future<Output = Result<Reply, E>>,
{
    let request = repository(RELEASE_PAGE);
    let list = tokio::time::timeout(Duration::from_secs(3), fetch(request))
        .await
        .map(decode)
        .unwrap_or_default();
    // max_by_key takes the last equal item. Keep the first published entry on a tie.
    let newest = list
        .as_array()
        .and_then(|items| items.iter().rev().filter_map(candidate).max_by_key(|r| r.0));
    let (url, cache) = match newest {
        Some((_, url)) => (url, CACHE),
        None => (RELEASES, NO_STORE),
    };
    Response::builder()
        .status(302)
        .header(header::LOCATION, url)
        .header(header::CACHE_CONTROL, cache)
        .body(Vec::new())
        .expect("desktop release URL has a fixed prefix and visible ASCII tag")
}
