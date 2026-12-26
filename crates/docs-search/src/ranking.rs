use serde::Deserialize;
use std::cmp::Ordering;
use yc_shared::ecma_whitespace as whitespace;

#[derive(Deserialize)]
pub struct SearchDoc {
    pub title: String,
    pub text: String,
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
