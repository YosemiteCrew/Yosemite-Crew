use serde_json::{Value, json};
use std::io::{self, Read};
use yc_docs_search::rerank::{LEVELS, Request, Reranker, Response, Score};
use yc_docs_search::{Page, build_index};

fn pages(count: usize) -> Reranker {
    let docs = (0..count)
        .map(|n| Page {
            title: format!("Visit {n:02}"),
            href: format!("/docs/{n}"),
            file: format!("guides/visit{n}.md"),
            body: format!("Booking **guide** {}", "a".repeat(420)),
        })
        .collect();
    Reranker::from_index(&build_index(docs).unwrap()).unwrap()
}

fn answers(levels: &[usize]) -> Value {
    let mut result = json!({"answers":{}});
    for (i, &level) in levels.iter().enumerate() {
        let mut probabilities = json!({"0":0.05,"1":0.05,"2":0.05,"3":0.05});
        probabilities[level.to_string()] = json!(0.85);
        result["answers"][format!("candidate_{i}")] = json!({"probabilities":probabilities});
    }
    result
}

fn submit(index: &mut Reranker, query: &str, now: u64, score: &mut Score<'_>) -> Value {
    let payload = json!({"query":query}).to_string();
    let result = index.post(None, payload.as_bytes(), now, str::cmp, Some(score));
    assert_eq!(result.status, 200);
    assert_eq!(result.cache_control, "no-store");
    result.body
}

struct Unreadable;
impl Read for Unreadable {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("unavailable"))
    }
}

#[test]
fn http_limits_apply_to_both_the_length_header_and_actual_stream() {
    fn rejected(r: Response, status: u16) {
        assert_eq!(r.status, status);
        assert_eq!(r.cache_control, "no-store");
        assert_eq!(r.body, json!({"order":null}));
    }
    let mut index = pages(1);
    rejected(index.post(Some(4097), Unreadable, 0, str::cmp, None), 413);
    rejected(index.post(None, Unreadable, 0, str::cmp, None), 400);
    let mut body = json!({"query":"visit"}).to_string();
    body.push_str(&" ".repeat(4096 - body.len()));
    let response = index.post(Some(4096), body.as_bytes(), 0, str::cmp, None);
    assert_eq!(response.status, 200);
    assert_eq!(response.body, json!({"order":null}));
    for raw in [format!("{body} "), "é".repeat(2049)] {
        rejected(index.post(Some(10), raw.as_bytes(), 0, str::cmp, None), 413);
    }
    for raw in [
        "{",
        "null",
        "[]",
        "{}",
        r#"{"query":7}"#,
        r#"{"query":"a","x":1}"#,
        r#"{"q":"x"}"#,
    ] {
        rejected(index.post(None, raw.as_bytes(), 0, str::cmp, None), 400);
    }
    for (n, status) in [(100, 200), (101, 400)] {
        let raw = format!("\u{feff}{}", json!({"query":"🐕".repeat(n)}));
        assert_eq!(
            index.post(None, raw.as_bytes(), 0, str::cmp, None).status,
            status
        );
    }
}

#[test]
fn candidate_payload_is_bounded_and_only_contains_public_search_fields() {
    let mut index = pages(30);
    let result = submit(&mut index, "\u{feff} VISIT \t GUIDE ", 0, &mut |request| {
        assert_eq!(request.timeout_ms, 800);
        assert_eq!(request.max_retries, 0);
        let questions = request.questions().collect::<Vec<_>>();
        assert_eq!(questions.len(), 25);
        assert_eq!(questions[19].0, "candidate_19");
        assert!(questions[19].1.contains("candidates[19]"));
        assert_eq!(questions[19].2, LEVELS);
        let value = serde_json::to_value(&request.state).unwrap();
        assert_eq!(value.as_object().unwrap().len(), 2);
        assert_eq!(value["query"], "visit guide");
        let candidates = value["candidates"].as_array().unwrap();
        assert_eq!(candidates.len(), 25);
        for candidate in candidates {
            let item = candidate.as_object().unwrap();
            assert_eq!(item.len(), 3);
            assert_eq!(item["section"], "Guides");
            assert!(item["title"].as_str().unwrap().starts_with("Visit"));
            assert_eq!(item["text"].as_str().unwrap().encode_utf16().count(), 300);
        }
        Some(answers(&[3; 25]))
    });
    assert_eq!(result, json!({"order":[]}));
}

#[test]
fn ordering_uses_relevance_then_score_then_the_callers_locale() {
    let mut index = pages(5);
    let response = index.post(
        None,
        br#"{"query":"Visit"}"#.as_slice(),
        1,
        |a, b| b.cmp(a),
        Some(&mut |_| Some(answers(&[1, 0, 0, 2, 3]))),
    );
    assert_eq!(
        response.body,
        json!({"order":["/docs/3","/docs/2","/docs/4"]})
    );
    let mut score = |_: Request<'_>| Some(answers(&[0, 0, 0, 0, 0]));
    let order = submit(&mut index, "visit 04", 2, &mut score);
    assert_eq!(
        order,
        json!({"order":["/docs/4","/docs/0","/docs/1","/docs/2","/docs/3"]})
    );
}

#[test]
fn missing_or_malformed_scores_leave_the_deterministic_order_alone() {
    assert!(Reranker::from_index(b"not an index").is_err());
    let mut index = pages(2);
    let fallback = json!({"order":null});
    for q in [" ", "unmatched"] {
        assert_eq!(
            submit(&mut index, q, 0, &mut |_| panic!("no candidates")),
            fallback
        );
    }
    for reply in [None, Some(json!({})), Some(answers(&[0]))] {
        assert_eq!(
            submit(&mut index, "visit", 1, &mut |_| reply.clone()),
            fallback
        );
    }
    for bad in [
        json!([]),
        json!({"0":1}),
        json!("0"),
        json!(-0.2),
        json!(1.1),
        Value::Null,
    ] {
        let mut reply = answers(&[0, 1]);
        if bad.is_object() || bad.is_array() {
            reply["answers"]["candidate_1"]["probabilities"] = bad;
        } else {
            reply["answers"]["candidate_1"]["probabilities"]["2"] = bad;
        }
        assert_eq!(
            submit(&mut index, "visit", 3, &mut |_| Some(reply.clone())),
            fallback
        );
    }
    let mut tied = answers(&[3, 1]);
    tied["answers"]["candidate_0"]["probabilities"]["0"] = json!(0.85);
    assert_eq!(
        submit(&mut index, "visit", 4, &mut |_| Some(tied.clone())),
        json!({"order":["/docs/0","/docs/1"]})
    );
}

#[test]
fn cache_hits_expire_at_five_minutes_and_never_cross_indexes() {
    let mut index = pages(1);
    let mut direct = |_: Request<'_>| Some(answers(&[0]));
    let mut irrelevant = |_: Request<'_>| Some(answers(&[3]));
    let first = submit(&mut index, "Visit guide", 10, &mut direct);
    assert_eq!(first, json!({"order":["/docs/0"]}));
    assert_eq!(
        submit(&mut index, "  visit \n GUIDE  ", 300009, &mut |_| panic!(
            "cached"
        )),
        first
    );
    assert_eq!(
        submit(&mut index, "visit guide", 300010, &mut irrelevant),
        json!({"order":[]})
    );
    assert_eq!(
        submit(&mut pages(1), "visit guide", 300011, &mut direct),
        first
    );
}

#[test]
fn capacity_evicts_the_oldest_insertion_without_refreshing_on_reads() {
    let mut index = pages(1);
    let mut direct = |_: Request<'_>| Some(answers(&[0]));
    for i in 0..256 {
        submit(&mut index, &format!("visit number{i}"), 1, &mut direct);
    }
    submit(&mut index, "visit number0", 1, &mut |_| {
        panic!("still cached")
    });
    submit(&mut index, "visit new", 1, &mut direct);
    assert_eq!(
        submit(&mut index, "visit number0", 1, &mut |_| None),
        json!({"order":null})
    );
    assert_eq!(
        submit(&mut index, "visit number1", 1, &mut |_| panic!(
            "still cached"
        )),
        json!({"order":["/docs/0"]})
    );
}

#[test]
fn the_candidate_budget_counts_failed_calls_but_not_cache_hits() {
    let mut index = pages(25);
    let mut score = |_: Request<'_>| Some(answers(&[3; 25]));
    submit(&mut index, "visit", 0, &mut score);
    for _ in 0..19 {
        submit(&mut index, "visit retry", 1, &mut |_| None);
    }
    assert_eq!(
        submit(&mut index, "visit", 59_999, &mut |_| panic!("cached")),
        json!({"order":[]})
    );
    assert_eq!(
        submit(&mut index, "visit next", 59_999, &mut |_| panic!(
            "over budget"
        )),
        json!({"order":null})
    );
    assert_eq!(
        submit(&mut index, "visit next", 60_000, &mut score),
        json!({"order":[]})
    );
}
