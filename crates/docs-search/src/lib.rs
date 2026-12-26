mod markup;
pub mod navigation;
mod ranking;
pub mod rerank;

pub use ranking::{Match, SearchDoc, SearchMode, rank};
use serde::{Deserialize, Serialize};
use serde_json::value::{RawValue, to_raw_value};

#[derive(Deserialize)]
pub struct Page {
    pub title: String,
    pub href: String,
    pub file: String,
    pub body: String,
}

fn section(file: &str) -> &'static str {
    [
        ("apps/backend/routers/", "Backend API"),
        ("apps/", "Apps"),
        ("guides/", "Guides"),
        ("ui-system/", "UI System"),
        ("policies/", "Policies"),
    ]
    .into_iter()
    .find(|(prefix, _)| file.starts_with(prefix))
    .map_or("Overview", |(_, label)| label)
}

// String.slice counts UTF-16 code units. A split pair has to be escaped on the wire.
fn excerpt(text: &str, mut remaining: usize) -> serde_json::Result<Box<RawValue>> {
    for (offset, ch) in text.char_indices() {
        if remaining == 0 {
            return to_raw_value(&text[..offset]);
        }
        if ch.len_utf16() > remaining {
            let mut quoted = serde_json::to_string(&text[..offset])?;
            quoted.pop();
            let high = ch.encode_utf16(&mut [0; 2])[0];
            return RawValue::from_string(format!("{quoted}\\u{high:04x}\""));
        }
        remaining -= ch.len_utf16();
    }
    to_raw_value(text)
}

pub fn build_index(pages: Vec<Page>) -> serde_json::Result<Vec<u8>> {
    #[derive(Serialize)]
    struct Entry {
        title: String,
        href: String,
        section: &'static str,
        text: Box<RawValue>,
    }
    let entries = pages
        .into_iter()
        .map(|doc| {
            Ok(Entry {
                title: doc.title,
                href: doc.href,
                section: section(&doc.file),
                text: excerpt(&markup::search_text(&doc.body), 4000)?,
            })
        })
        .collect::<serde_json::Result<Vec<_>>>()?;
    serde_json::to_vec(&entries)
}
