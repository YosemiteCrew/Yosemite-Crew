use bytes::Bytes;
use http::{Request, Response, header};
use http_body::{Body, Frame};
use http_body_util::{BodyExt, Full};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    future::Future,
    io,
    pin::Pin,
    sync::atomic::{AtomicUsize, Ordering},
    task::{Context, Poll},
    time::Duration,
};
use tokio::time::{Instant, sleep};
use yc_docs_search::{
    Page, build_index,
    rerank::{
        Request as Judgment,
        http::{Scorer, Search},
    },
};

const INDEX: &str = "/docs/search-index.json";
const ORDER: &str = "/api/docs/rerank";

fn pages() -> Vec<Page> {
    vec![Page {
        title: "Visit".into(),
        href: "/docs/visit".into(),
        file: "guides/visit.md".into(),
        body: "Find a visit.\n~~~\nhidden example\n~~~".into(),
    }]
}

fn post() -> Request<Full<Bytes>> {
    Request::post(ORDER)
        .body(Full::new(Bytes::from_static(br#"{"query":" VISIT "}"#)))
        .unwrap()
}

async fn data(reply: Response<Full<Bytes>>, status: u16) -> Value {
    assert_eq!(reply.status(), status);
    assert_eq!(reply.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(reply.headers()[header::CONTENT_TYPE], "application/json");
    let (meta, body) = reply.into_parts();
    let raw = body.collect().await.unwrap().to_bytes();
    assert_eq!(meta.headers[header::CONTENT_LENGTH], raw.len().to_string());
    serde_json::from_slice(&raw).unwrap()
}

#[tokio::test]
async fn the_static_index_and_head_serve_the_same_filtered_snapshot() {
    let search = Search::new(pages()).unwrap();
    let index = build_index(pages()).unwrap();
    for method in ["GET", "HEAD"] {
        let request = Request::builder()
            .method(method)
            .uri(format!("{INDEX}?v=4"))
            .body(Full::new(Bytes::new()))
            .unwrap();
        let reply = search.route(request, 1, str::cmp, None).await.unwrap();
        assert_eq!(reply.status(), 200);
        assert_eq!(
            reply.headers()[header::CACHE_CONTROL],
            "public, max-age=3600, stale-while-revalidate=86400"
        );
        assert_eq!(
            reply.headers()[header::CONTENT_LENGTH],
            index.len().to_string()
        );
        assert_eq!(reply.headers()[header::CONTENT_TYPE], "application/json");
        let body = reply.into_body().collect().await.unwrap().to_bytes();
        if method == "HEAD" {
            assert!(body.is_empty())
        } else {
            assert_eq!(body, index);
            let records: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(records[0]["text"], "Find a visit.");
        }
    }
    for (method, path) in [
        ("GET", ORDER),
        ("POST", INDEX),
        ("POST", "/api/docs/rerank/next"),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("x-pass", "present")
            .body(Full::new(Bytes::from_static(b"keep")))
            .unwrap();
        let unhandled = search.route(request, 0, str::cmp, None).await.unwrap_err();
        assert_eq!(unhandled.method(), method);
        assert_eq!(unhandled.uri(), path);
        assert_eq!(unhandled.headers()["x-pass"], "present");
        assert_eq!(
            unhandled.into_body().collect().await.unwrap().to_bytes(),
            "keep"
        );
    }
}

#[derive(Debug)]
struct Stream(VecDeque<io::Result<Bytes>>);
impl Body for Stream {
    type Data = Bytes;
    type Error = io::Error;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<io::Result<Frame<Bytes>>>> {
        Poll::Ready(self.0.pop_front().map(|b| b.map(Frame::data)))
    }
}

#[tokio::test]
async fn frames_keep_byte_limits_and_propagate_read_failures() {
    let search = Search::new(pages()).unwrap();
    let mut exact = br#"{"query":"visit"}"#.to_vec();
    exact.resize(4096, b' ');
    let bom = Bytes::from_static(b"\xef\xbb\xbf");
    let payload = Bytes::from(exact);
    for (lengths, frames, status) in [
        (vec![], vec![Ok(bom.clone()), Ok(payload.clone())], 200),
        (vec!["4096"], vec![Ok(payload.clone())], 200),
        (
            vec!["2"],
            vec![Ok(payload.clone()), Ok(Bytes::from_static(b" "))],
            413,
        ),
        (
            vec![],
            vec![Ok(bom), Ok(payload.clone()), Ok(Bytes::from_static(b" "))],
            413,
        ),
        (vec!["4097"], vec![Err(io::Error::other("unread"))], 413),
        (vec![], vec![Err(io::Error::other("closed"))], 400),
        (vec!["4", "4"], vec![Ok(payload.clone())], 400),
        (vec!["+2"], vec![Ok(payload.clone())], 400),
        (vec!["18446744073709551616"], vec![Ok(payload.clone())], 400),
        (vec!["0"], vec![], 400),
    ] {
        let mut req = Request::post(ORDER);
        for n in lengths {
            req = req.header(header::CONTENT_LENGTH, n);
        }
        let reply = search
            .route(req.body(Stream(frames.into())).unwrap(), 0, str::cmp, None)
            .await
            .unwrap();
        assert_eq!(data(reply, status).await, json!({"order":null}));
    }
}

struct Provider {
    calls: AtomicUsize,
    delay: u64,
    level: usize,
}
impl Provider {
    fn new(delay: u64, level: usize) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            delay,
            level,
        }
    }
}
impl Scorer for Provider {
    fn score<'a>(
        &'a self,
        request: Judgment<'a>,
    ) -> Pin<Box<dyn Future<Output = Option<Value>> + Send + 'a>> {
        assert_eq!(request.timeout_ms, 800);
        assert_eq!(request.max_retries, 0);
        assert_eq!(request.state.query, "visit");
        assert_eq!(request.state.candidates.len(), 1);
        assert_eq!(
            serde_json::to_value(request.state).unwrap()["candidates"][0],
            json!({
                "title":"Visit","section":"Guides","text":"Find a visit."
            })
        );
        self.calls.fetch_add(1, Ordering::Relaxed);
        Box::pin(async move {
            sleep(Duration::from_millis(self.delay)).await;
            let mut answer = json!({"0":0,"1":0,"2":0,"3":0});
            answer[self.level.to_string()] = json!(1);
            Some(json!({"answers":{"candidate_0":{"probabilities":answer}}}))
        })
    }
}
async fn order(search: &Search, at: u64, p: Option<&Provider>) -> Value {
    let res = search
        .route(post(), at, str::cmp, p.map(|v| v as &dyn Scorer))
        .await
        .unwrap();
    data(res, 200).await
}

#[tokio::test(start_paused = true)]
async fn timeouts_drop_pending_work_without_remembering_a_failed_order() {
    let search = Search::new(pages()).unwrap();
    let slow = Provider::new(801, 0);
    let start = Instant::now();
    assert_eq!(order(&search, 0, Some(&slow)).await, json!({"order":null}));
    assert_eq!(start.elapsed(), Duration::from_millis(800));
    assert_eq!(slow.calls.load(Ordering::Relaxed), 1);
    let fast = Provider::new(7, 0);
    assert_eq!(
        order(&search, 810, Some(&fast)).await,
        json!({"order":["/docs/visit"]})
    );
    assert_eq!(fast.calls.load(Ordering::Relaxed), 1);
    assert_eq!(order(&search, 811, None).await, json!({"order":null}));
}

#[tokio::test(start_paused = true)]
async fn overlapping_queries_do_not_lock_each_other_or_duplicate_cached_entries() {
    let search = Search::new(pages()).unwrap();
    let direct = Provider::new(80, 0);
    let unrelated = Provider::new(10, 3);
    let start = Instant::now();
    let (a, b) = tokio::join!(
        order(&search, 20, Some(&direct)),
        order(&search, 21, Some(&unrelated))
    );
    assert!(start.elapsed() < Duration::from_millis(90));
    assert_eq!(a, json!({"order":["/docs/visit"]}));
    assert_eq!(b, json!({"order":[]}));
    assert_eq!(order(&search, 300019, Some(&unrelated)).await, a);
    assert_eq!(order(&search, 300020, Some(&unrelated)).await, b);
    assert_eq!(unrelated.calls.load(Ordering::Relaxed), 2);
    assert_eq!(direct.calls.load(Ordering::Relaxed), 1);
}

#[tokio::test(start_paused = true)]
async fn invalid_input_and_empty_candidates_never_reach_the_provider() {
    let search = Search::new(pages()).unwrap();
    let provider = Provider::new(0, 0);
    for (body, status) in [
        (json!({"query":"zzzzzzzzzz"}), 200),
        (json!({"query":" "}), 200),
        (json!({"query":"visit","extra":0}), 400),
        (json!({"query":"🦊".repeat(101)}), 400),
    ] {
        let req = Request::post(ORDER)
            .body(Full::new(Bytes::from(body.to_string())))
            .unwrap();
        let reply = search
            .route(req, 0, str::cmp, Some(&provider))
            .await
            .unwrap();
        assert_eq!(data(reply, status).await, json!({"order":null}));
    }
    assert_eq!(provider.calls.load(Ordering::Relaxed), 0);
}

#[tokio::test(start_paused = true)]
async fn late_poll_cannot_publish_an_expired_score() {
    let search = Search::new(pages()).unwrap();
    let late = Provider::new(801, 0);
    let mut request = std::pin::pin!(order(&search, 0, Some(&late)));
    assert!(
        std::future::poll_fn(|cx| Poll::Ready(request.as_mut().poll(cx)))
            .await
            .is_pending()
    );
    // Simulate an executor that cannot poll either timer until both are ready.
    tokio::time::advance(Duration::from_millis(810)).await;
    assert_eq!(request.await, json!({"order":null}));
    assert_eq!(late.calls.load(Ordering::Relaxed), 1);
    let fresh = Provider::new(799, 3);
    assert_eq!(order(&search, 810, Some(&fresh)).await, json!({"order":[]}));
    assert_eq!(fresh.calls.load(Ordering::Relaxed), 1);
}

#[tokio::test(start_paused = true)]
async fn cancellation_drops_work_and_preserves_the_snapshot_budget() {
    struct Pending(AtomicUsize);
    struct Guard<'a>(&'a AtomicUsize);
    impl Drop for Guard<'_> {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
    impl Scorer for Pending {
        fn score<'a>(
            &'a self,
            job: Judgment<'a>,
        ) -> Pin<Box<dyn Future<Output = Option<Value>> + Send + 'a>> {
            assert_eq!(job.state.candidates.len(), 25);
            Box::pin(async move {
                let _guard = Guard(&self.0);
                std::future::pending().await
            })
        }
    }
    let snapshot = || {
        Search::new(
            (0..25)
                .map(|n| Page {
                    title: format!("Visit {n}"),
                    file: format!("guides/{n}.md"),
                    href: format!("/docs/{n}"),
                    body: String::new(),
                })
                .collect(),
        )
        .unwrap()
    };
    let search = snapshot();
    let other = snapshot();
    let pending = Pending(AtomicUsize::new(0));
    for i in 1..=22 {
        let (index, at) = match i {
            21 => (&other, 59999),
            22 => (&search, 60000),
            _ => (&search, 0),
        };
        {
            let mut request = std::pin::pin!(index.route(post(), at, str::cmp, Some(&pending)));
            assert!(
                std::future::poll_fn(|cx| Poll::Ready(request.as_mut().poll(cx)))
                    .await
                    .is_pending()
            );
        }
        assert_eq!(pending.0.load(Ordering::Relaxed), i);
        if i == 20 {
            let reply = search
                .route(post(), 59999, str::cmp, Some(&pending))
                .await
                .unwrap();
            assert_eq!(data(reply, 200).await, json!({"order":null}));
            assert_eq!(pending.0.load(Ordering::Relaxed), 20);
        }
    }
}

#[tokio::test]
async fn malformed_utf8_counts_replacement_bytes_before_parsing() {
    let search = Search::new(pages()).unwrap();
    let mut payload = b"{\"query\":\"\xff\"}".to_vec();
    payload.resize(4094, b' ');
    for status in [200, 413] {
        let req = Request::post(ORDER)
            .body(Full::new(Bytes::copy_from_slice(&payload)))
            .unwrap();
        let reply = search.route(req, 0, str::cmp, None).await.unwrap();
        assert_eq!(data(reply, status).await, json!({"order":null}));
        payload.push(b' ');
    }
}

#[tokio::test]
async fn split_surrogates_are_preserved_in_index_and_scoring_excerpt() {
    struct Inspect;
    impl Scorer for Inspect {
        fn score<'a>(
            &'a self,
            job: Judgment<'a>,
        ) -> Pin<Box<dyn Future<Output = Option<Value>> + Send + 'a>> {
            let wire = serde_json::to_string(&job.state).unwrap();
            assert!(wire.contains(&format!(r#""text":"{}\ud83d""#, "a".repeat(299))));
            Box::pin(async {
                Some(json!({"answers":{"candidate_0":{"probabilities":{"0":1,"1":0,"2":0,"3":0}}}}))
            })
        }
    }
    let mut docs = pages();
    docs[0].body = format!("{}🐾{}🐾", "a".repeat(299), "b".repeat(3698));
    let search = Search::new(docs).unwrap();
    let get = Request::get(INDEX).body(Full::new(Bytes::new())).unwrap();
    let raw = search
        .route(get, 0, str::cmp, None)
        .await
        .unwrap()
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    assert!(raw.ends_with(br#"b\ud83d"}]"#));
    let res = search
        .route(post(), 0, str::cmp, Some(&Inspect))
        .await
        .unwrap();
    assert_eq!(data(res, 200).await, json!({"order":["/docs/visit"]}));
}
