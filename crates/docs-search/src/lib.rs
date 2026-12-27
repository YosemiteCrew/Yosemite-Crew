pub mod combobox;
mod markup;
pub mod navigation;
mod ranking;
pub mod rerank;

pub use ranking::{Match, SearchDoc, SearchMode, rank};
use serde::{Deserialize, Serialize, Serializer, ser::SerializeSeq};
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
    let mut bytes = Vec::new();
    write_index(pages, &mut bytes).map(|()| bytes)
}

/// Write one entry at a time after the caller has validated the full input.
pub fn write_index(pages: Vec<Page>, output: impl std::io::Write) -> serde_json::Result<()> {
    #[derive(Serialize)]
    struct Entry {
        title: String,
        href: String,
        section: &'static str,
        text: Box<RawValue>,
    }
    let mut writer = serde_json::Serializer::new(output);
    let mut entries = writer.serialize_seq(Some(pages.len()))?;
    for doc in pages {
        entries.serialize_element(&Entry {
            title: doc.title,
            href: doc.href,
            section: section(&doc.file),
            text: excerpt(&markup::search_text(&doc.body), 4000)?,
        })?;
    }
    entries.end()
}

#[cfg(test)]
mod tests {
    use super::excerpt;

    #[test]
    fn index_keeps_json_escapes_distinct_from_a_split_pair() {
        for (suffix, padding, wire) in [
            ("\"\u{10000}", 3998, r#"\"\ud800"#),
            ("\\\u{10ffff}", 3998, r#"\\\udbff"#),
            ("\x01🐾", 3998, r#"\u0001\ud83d"#),
            (r"\ud800𠀀", 3993, r#"\\ud800\ud840"#),
        ] {
            let prefix = "界".repeat(padding);
            let text = format!("{prefix}{suffix}tail");
            assert_eq!(
                excerpt(&text, 4000).unwrap().get(),
                format!(r#""{prefix}{wire}""#)
            );
        }
    }

    #[test]
    fn candidate_keeps_a_complete_pair_at_the_limit() {
        let prefix = "界".repeat(298);
        let text = format!("{prefix}🐾\nnext");
        assert_eq!(
            excerpt(&text, 300).unwrap().get(),
            format!(r#""{prefix}🐾""#)
        );
    }
}
