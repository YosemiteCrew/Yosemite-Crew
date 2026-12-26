//! The public search index and optional document ordering share one snapshot.
use super::{BODY_LIMIT, Request as Judgment, Reranker, Response as Order, query};
use crate::{Page, build_index};
use ::http::{Method, Request, Response, header};
use bytes::Bytes;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use serde_json::Value;
use std::{cmp::Ordering, error::Error, future::Future, pin::Pin, time::Duration};

pub trait Scorer: Sync {
    fn score<'a>(
        &'a self,
        request: Judgment<'a>,
    ) -> Pin<Box<dyn Future<Output = Option<Value>> + Send + 'a>>;
}

pub struct Search {
    index: Bytes,
    ranker: Reranker,
}

type Reply = Response<Full<Bytes>>;

fn json(status: u16, cache: &'static str, bytes: Bytes, head: bool) -> Reply {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, cache)
        .header(header::CONTENT_LENGTH, bytes.len())
        .body(Full::new(if head { Bytes::new() } else { bytes }))
        .expect("valid documentation response")
}

async fn read<B>(request: Request<B>) -> Result<String, u16>
where
    B: BodyExt,
    B::Error: Into<Box<dyn Error + Send + Sync>>,
{
    let mut lengths = request.headers().get_all(header::CONTENT_LENGTH).iter();
    let declared = lengths
        .next()
        .map(|value| {
            let text = value.to_str().map_err(|_| 400u16)?;
            if !text.bytes().all(|b| b.is_ascii_digit()) {
                return Err(400);
            }
            text.parse::<u64>().map_err(|_| 400u16)
        })
        .transpose()?;
    if lengths.next().is_some() {
        return Err(400);
    }
    if declared.is_some_and(|size| size > BODY_LIMIT as u64) {
        return Err(413);
    }
    let bytes = Limited::new(request.into_body(), BODY_LIMIT + 3)
        .collect()
        .await
        .map_err(|e| {
            if e.is::<LengthLimitError>() {
                413u16
            } else {
                400u16
            }
        })?
        .to_bytes();
    query(declared, &bytes[..])
}

impl Search {
    pub fn new(pages: Vec<Page>) -> serde_json::Result<Self> {
        let index = Bytes::from(build_index(pages)?);
        let ranker = Reranker::from_index(&index)?;
        Ok(Self { index, ranker })
    }

    /// Pass unrelated requests back to the application without consuming their bodies.
    pub async fn route<B>(
        &self,
        request: Request<B>,
        now_ms: u64,
        compare: impl Fn(&str, &str) -> Ordering,
        scorer: Option<&dyn Scorer>,
    ) -> Result<Reply, Box<Request<B>>>
    where
        B: BodyExt,
        B::Error: Into<Box<dyn Error + Send + Sync>>,
    {
        match (request.method(), request.uri().path()) {
            (&Method::GET | &Method::HEAD, "/docs/search-index.json") => Ok(json(
                200,
                "public, max-age=3600, stale-while-revalidate=86400",
                self.index.clone(),
                request.method() == Method::HEAD,
            )),
            (&Method::POST, "/api/docs/rerank") => {
                let reply = match read(request).await {
                    Err(status) => Order::new(status, None),
                    Ok(q) => self.order(q, now_ms, compare, scorer).await,
                };
                Ok(json(
                    reply.status,
                    reply.cache_control,
                    Bytes::from(reply.body.to_string()),
                    false,
                ))
            }
            _ => Err(Box::new(request)),
        }
    }

    async fn order(
        &self,
        query: String,
        now: u64,
        compare: impl Fn(&str, &str) -> Ordering,
        scorer: Option<&dyn Scorer>,
    ) -> Order {
        let Some(scorer) = scorer else {
            return Order::new(200, None);
        };
        let (hits, job) = match self.ranker.prepare(&query, now, compare) {
            Ok(work) => work,
            Err(response) => return response,
        };
        let deadline = tokio::time::Instant::now() + Duration::from_millis(job.timeout_ms);
        let reply = tokio::time::timeout_at(deadline, scorer.score(job))
            .await
            .ok()
            .flatten()
            // A delayed poll can find both the score and the timer ready.
            .filter(|_| tokio::time::Instant::now() < deadline);
        Order::new(
            200,
            reply.and_then(|reply| self.ranker.finish(query, now, hits, reply)),
        )
    }
}
