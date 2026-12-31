use serde::{Deserialize, Deserializer, de::Error};
use serde_json::value::RawValue;
use std::cmp::Ordering;
use yc_shared::ecma_whitespace as whitespace;

#[derive(Deserialize)]
pub struct SearchDoc {
    pub title: String,
    #[serde(deserialize_with = "index_text")]
    pub text: String,
}

pub(crate) struct Link {
    pub href: String,
    pub section: String,
}

/// Both sides of the search request use the same text and link order.
#[derive(Default)]
pub(crate) struct Index {
    pub docs: Vec<SearchDoc>,
    pub links: Vec<Link>,
}

impl Index {
    pub fn parse(bytes: &[u8]) -> serde_json::Result<Self> {
        #[derive(Deserialize)]
        struct Entry {
            title: String,
            #[serde(deserialize_with = "index_text")]
            text: String,
            href: String,
            section: String,
        }
        let entries: Vec<Entry> = serde_json::from_slice(bytes)?;
        let (docs, links) = entries
            .into_iter()
            .map(|e| {
                (
                    SearchDoc {
                        title: e.title,
                        text: e.text,
                    },
                    Link {
                        href: e.href,
                        section: e.section,
                    },
                )
            })
            .unzip();
        Ok(Self { docs, links })
    }
}

// Keep the legacy slice on the wire. A split final surrogate cannot match a
// Unicode query, so search only the complete characters before that boundary.
pub(crate) fn index_text<'de, D: Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    let raw = Box::<RawValue>::deserialize(input)?;
    let json = raw.get();
    serde_json::from_str(json).or_else(|error| {
        if let Some((prefix, hex)) = json.strip_suffix('"').and_then(|s| s.rsplit_once("\\u"))
            && hex.len() == 4
            && matches!(u16::from_str_radix(hex, 16), Ok(0xd800..=0xdbff))
            && let Ok(text) = serde_json::from_str::<String>(&format!("{prefix}\""))
            && text.encode_utf16().count() == 3999
        {
            return Ok(text);
        }
        Err(D::Error::custom(error))
    })
}

#[derive(Clone, Copy, PartialEq)]
pub enum SearchMode {
    Strict,
    Candidates,
}

#[derive(Debug, PartialEq)]
pub struct Match {
    pub index: usize,
    pub score: usize,
}

/// The caller supplies the title comparator for the reader's locale.
pub fn rank(
    docs: &[SearchDoc],
    query: &str,
    mode: SearchMode,
    compare: impl Fn(&str, &str) -> Ordering,
) -> Vec<Match> {
    let query = query.to_lowercase();
    let terms: Vec<_> = query.split(whitespace).filter(|t| !t.is_empty()).collect();
    if terms.is_empty() {
        return Vec::new();
    }
    let mut strict = Vec::new();
    let mut partial = Vec::new();
    for (index, doc) in docs.iter().enumerate() {
        let title = doc.title.to_lowercase();
        let text = doc.text.to_lowercase();
        let mut score = 0;
        let mut complete = true;
        for term in &terms {
            if title.contains(term) {
                score += 10;
            } else if text.contains(term) {
                score += 1;
            } else {
                complete = false;
            }
        }
        let hit = Match { index, score };
        if complete {
            strict.push(hit);
        } else if score > 0 && mode == SearchMode::Candidates {
            partial.push(hit);
        }
    }
    if mode == SearchMode::Candidates && strict.len() < 3 {
        strict.extend(partial);
    }
    strict.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| compare(&docs[a.index].title, &docs[b.index].title))
            .then_with(|| a.index.cmp(&b.index))
    });
    if mode == SearchMode::Candidates {
        strict.truncate(25);
    }
    strict
}
