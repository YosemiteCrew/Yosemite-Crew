//! Server-side document ordering. The client keeps its own ranking when order is null.
use crate::{SearchDoc, SearchMode, excerpt, rank};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json, value::RawValue};
use std::cmp::Ordering;
use std::collections::VecDeque;
use std::io::Read;
use yc_shared::ecma_whitespace;

const BODY_LIMIT: usize = 4096;
const QUERY_LIMIT: usize = 200;
const CACHE_SIZE: usize = 256;
const TTL_MS: u64 = 300_000;
const MINUTE_MS: u64 = 60_000;
const CANDIDATE_LIMIT: usize = 500;

pub const LEVELS: [&str; 4] = [
    "answers it directly",
    "covers it as part of a larger topic",
    "mentions it in passing",
    "does not cover it",
];

#[derive(Deserialize)]
struct Entry {
    title: String,
    #[serde(deserialize_with = "crate::ranking::index_text")]
    text: String,
    href: String,
    section: String,
}

struct Link {
    href: String,
    section: String,
}

#[derive(Serialize)]
pub struct Candidate<'a> {
    title: &'a str,
    section: &'a str,
    text: Box<RawValue>,
}

#[derive(Serialize)]
pub struct State<'a> {
    pub query: &'a str,
    pub candidates: Vec<Candidate<'a>>,
}

/// The provider adapter must enforce the timeout and return None on failure.
pub struct Request<'a> {
    pub state: State<'a>,
    pub timeout_ms: u64,
    pub max_retries: u8,
}

impl Request<'_> {
    pub fn questions(&self) -> impl Iterator<Item = (String, String, [&'static str; 4])> {
        (0..self.state.candidates.len()).map(|i| (
            format!("candidate_{i}"),
            format!("Does the documentation page in candidates[{i}] answer the search query in query?"),
            LEVELS,
        ))
    }
}

pub type Score<'a> = dyn FnMut(Request<'_>) -> Option<Value> + 'a;

pub struct Response {
    pub status: u16,
    pub cache_control: &'static str,
    pub body: Value,
}

impl Response {
    fn new(status: u16, order: Option<Vec<String>>) -> Self {
        Self {
            status,
            cache_control: "no-store",
            body: json!({"order": order}),
        }
    }
}

fn query(declared: Option<u64>, body: impl Read) -> Result<String, u16> {
    if declared.is_some_and(|size| size > BODY_LIMIT as u64) {
        return Err(413);
    }
    // Request.text removes the leading UTF-8 BOM. One extra byte detects overflow.
    let mut bytes = Vec::new();
    body.take((BODY_LIMIT + 4) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| 400u16)?;
    let raw = String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes));
    if raw.len() > BODY_LIMIT {
        return Err(413);
    }
    let input: Value = serde_json::from_str(&raw).map_err(|_| 400u16)?;
    let fields = input.as_object().filter(|v| v.len() == 1).ok_or(400u16)?;
    let raw = fields.get("query").and_then(Value::as_str).ok_or(400u16)?;
    if raw.encode_utf16().count() > QUERY_LIMIT {
        return Err(400);
    }
    Ok(raw
        .to_lowercase()
        .split(ecma_whitespace)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" "))
}

fn level(probabilities: &Value) -> Option<usize> {
    let fields = probabilities.as_object()?;
    let mut best = 0;
    let mut max = -1.0;
    for i in 0..LEVELS.len() {
        let p = fields.get(&i.to_string())?.as_f64()?;
        if !(0.0..=1.0).contains(&p) {
            return None;
        }
        if p > max {
            best = i;
            max = p;
        }
    }
    Some(best)
}

struct Cached {
    query: String,
    expires_at: u64,
    order: Vec<String>,
}

/// Own the index and its cache together so a replacement index cannot reuse stale links.
pub struct Reranker {
    docs: Vec<SearchDoc>,
    links: Vec<Link>,
    cache: VecDeque<Cached>,
    window_start: u64,
    judged: usize,
}

impl Reranker {
    /// Load the same serialized index that is served to the documentation client.
    pub fn from_index(index: &[u8]) -> serde_json::Result<Self> {
        let entries: Vec<Entry> = serde_json::from_slice(index)?;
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
        Ok(Self {
            docs,
            links,
            cache: VecDeque::new(),
            window_start: 0,
            judged: 0,
        })
    }

    /// The HTTP adapter supplies the length header, body stream, clock, locale and optional scorer.
    pub fn post(
        &mut self,
        declared: Option<u64>,
        body: impl Read,
        now_ms: u64,
        compare: impl Fn(&str, &str) -> Ordering,
        score: Option<&mut Score<'_>>,
    ) -> Response {
        let query = match query(declared, body) {
            Ok(q) => q,
            Err(status) => return Response::new(status, None),
        };
        let order = score.and_then(|score| self.order(query, now_ms, compare, score));
        Response::new(200, order)
    }

    fn reserve(&mut self, now: u64, count: usize) -> bool {
        if now.saturating_sub(self.window_start) >= MINUTE_MS {
            self.window_start = now;
            self.judged = 0;
        }
        if self.judged + count > CANDIDATE_LIMIT {
            return false;
        }
        self.judged += count;
        true
    }

    fn order(
        &mut self,
        query: String,
        now: u64,
        compare: impl Fn(&str, &str) -> Ordering,
        score: &mut Score<'_>,
    ) -> Option<Vec<String>> {
        if let Some(i) = self.cache.iter().position(|v| v.query == query) {
            if self.cache[i].expires_at > now {
                return Some(self.cache[i].order.clone());
            }
            self.cache.remove(i);
        }
        let hits = rank(&self.docs, &query, SearchMode::Candidates, compare);
        if hits.is_empty() || !self.reserve(now, hits.len()) {
            return None;
        }
        let candidates = hits
            .iter()
            .map(|hit| {
                let doc = &self.docs[hit.index];
                Some(Candidate {
                    title: &doc.title,
                    section: &self.links[hit.index].section,
                    text: excerpt(&doc.text, 300).ok()?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let reply = score(Request {
            state: State {
                query: &query,
                candidates,
            },
            timeout_ms: 800,
            max_retries: 0,
        })?;
        // Retrieval already sorted ties by descending score and localized title.
        let mut direct = Vec::new();
        let mut related = Vec::new();
        for (i, hit) in hits.iter().enumerate() {
            let answer = &reply["answers"][format!("candidate_{i}")];
            match level(&answer["probabilities"])? {
                0 => direct.push(self.links[hit.index].href.clone()),
                1 => related.push(self.links[hit.index].href.clone()),
                _ => {}
            }
        }
        direct.extend(related);
        if self.cache.len() == CACHE_SIZE {
            self.cache.pop_front();
        }
        self.cache.push_back(Cached {
            query,
            expires_at: now.saturating_add(TTL_MS),
            order: direct.clone(),
        });
        Some(direct)
    }
}
