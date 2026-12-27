//! Server-side document ordering. The client keeps its own ranking when order is null.
pub mod http;

use crate::{Match, SearchMode, excerpt, rank, ranking::Index};
use serde::Serialize;
use serde_json::{Value, json, value::RawValue};
use std::cmp::Ordering;
use std::collections::VecDeque;
use std::io::Read;
use std::sync::Mutex;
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
    index: Index,
    usage: Mutex<Usage>,
}

#[derive(Default)]
struct Usage {
    cache: VecDeque<Cached>,
    window_start: u64,
    judged: usize,
}

impl Reranker {
    /// Load the same serialized index that is served to the documentation client.
    pub fn from_index(index: &[u8]) -> serde_json::Result<Self> {
        Ok(Self {
            index: Index::parse(index)?,
            usage: Mutex::default(),
        })
    }

    /// The HTTP adapter supplies the length header, body stream, clock, locale and optional scorer.
    pub fn post(
        &self,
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
        let Some(score) = score else {
            return Response::new(200, None);
        };
        let (hits, request) = match self.prepare(&query, now_ms, compare) {
            Ok(jobs) => jobs,
            Err(response) => return response,
        };
        let order = score(request).and_then(|reply| self.finish(query, now_ms, hits, reply));
        Response::new(200, order)
    }

    fn prepare<'a>(
        &'a self,
        query: &'a str,
        now: u64,
        compare: impl Fn(&str, &str) -> Ordering,
    ) -> Result<(Vec<Match>, Request<'a>), Response> {
        let fallback = || Response::new(200, None);
        let hits = rank(&self.index.docs, query, SearchMode::Candidates, compare);
        if hits.is_empty() {
            return Err(fallback());
        }
        {
            let mut usage = self.usage.lock().map_err(|_| fallback())?;
            if let Some(i) = usage.cache.iter().position(|v| v.query == query) {
                if usage.cache[i].expires_at > now {
                    return Err(Response::new(200, Some(usage.cache[i].order.clone())));
                }
                usage.cache.remove(i);
            }
            if !usage.reserve(now, hits.len()) {
                return Err(fallback());
            }
        }
        let candidates = hits
            .iter()
            .map(|hit| {
                let doc = &self.index.docs[hit.index];
                Some(Candidate {
                    title: &doc.title,
                    section: &self.index.links[hit.index].section,
                    text: excerpt(&doc.text, 300).ok()?,
                })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(fallback)?;
        Ok((
            hits,
            Request {
                state: State { query, candidates },
                timeout_ms: 800,
                max_retries: 0,
            },
        ))
    }

    fn finish(
        &self,
        query: String,
        now: u64,
        hits: Vec<Match>,
        reply: Value,
    ) -> Option<Vec<String>> {
        // Retrieval already sorted ties by descending score and localized title.
        let mut direct = Vec::new();
        let mut related = Vec::new();
        for (i, hit) in hits.iter().enumerate() {
            let answer = &reply["answers"][format!("candidate_{i}")];
            match level(&answer["probabilities"])? {
                0 => direct.push(self.index.links[hit.index].href.clone()),
                1 => related.push(self.index.links[hit.index].href.clone()),
                _ => {}
            }
        }
        direct.extend(related);
        let mut usage = self.usage.lock().ok()?;
        if usage.cache.len() == CACHE_SIZE {
            usage.cache.pop_front();
        }
        let entry = Cached {
            query,
            expires_at: now.saturating_add(TTL_MS),
            order: direct.clone(),
        };
        if let Some(prior) = usage.cache.iter_mut().find(|c| c.query == entry.query) {
            *prior = entry;
        } else {
            usage.cache.push_back(entry);
        }
        Some(direct)
    }
}

impl Usage {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Page, build_index};

    #[test]
    fn interrupted_cache_preserves_local_order_before_and_after_scoring() {
        let docs = build_index(vec![Page {
            title: "Appointments".into(),
            href: "/docs/appointments".into(),
            file: "guides/appointments.md".into(),
            body: "Booking a visit".into(),
        }])
        .unwrap();
        let index = Reranker::from_index(&docs).unwrap();
        let input = br#"{"query":"booking"}"#;
        let mut calls = 0;
        let mut score = |_: Request<'_>| {
            calls += 1;
            std::thread::scope(|scope| {
                let writer = scope.spawn(|| {
                    let _cache = index.usage.lock().unwrap();
                    panic!("interrupted cache update");
                });
                assert!(writer.join().is_err());
            });
            Some(json!({"answers":{"candidate_0":{"probabilities":{"0":1,"1":0,"2":0,"3":0}}}}))
        };
        for now in [1, 2] {
            let reply = index.post(None, &input[..], now, str::cmp, Some(&mut score));
            assert_eq!(reply.status, 200);
            assert_eq!(reply.cache_control, "no-store");
            assert_eq!(reply.body, json!({"order":null}));
        }
        assert_eq!(calls, 1);
    }
}
