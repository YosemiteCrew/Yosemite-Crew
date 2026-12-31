use http::{Method, Request, Response, StatusCode, header};
use serde::Deserialize;
use std::cell::Cell;
use std::future::{poll_fn, ready};
use std::pin::pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};
use yc_backend::platform_status::{PATH, get};

type Input = (u16, String);

#[derive(Deserialize)]
struct Cases {
    reports: Vec<Input>,
    summaries: Vec<Input>,
    outputs: Vec<(String, String)>,
    expected: Vec<Vec<usize>>,
}

fn reply((code, body): &Input) -> Result<Response<Vec<u8>>, ()> {
    if *code == 0 {
        return Err(());
    }
    Ok(Response::builder()
        .status(*code)
        .body(body.as_bytes().to_vec())
        .unwrap())
}

#[tokio::test(flavor = "current_thread")]
async fn monitoring_and_cache_policy_match_the_status_route() {
    let cases: Cases = serde_json::from_str(include_str!("fixtures/platform_status.json")).unwrap();
    assert_eq!(PATH, "/api/platform-status");
    assert_eq!(cases.reports.len() * cases.summaries.len(), 308);
    for (i, report) in cases.reports.iter().enumerate() {
        for (j, summary) in cases.summaries.iter().enumerate() {
            let reads = Cell::new([0, 0]);
            let result = get(|request| {
                assert_eq!(request.method(), Method::GET);
                assert_eq!(request.headers()[header::ACCEPT], "application/json");
                let (index, input) = match request.uri().to_string().as_str() {
                    "https://api.openstatus.dev/public/status/yosemite-crew" => (0, report),
                    "https://yosemite-crew.openstatus.dev/api/status/summary.json" => (1, summary),
                    other => panic!("unexpected status request {other}"),
                };
                let mut seen = reads.get();
                seen[index] += 1;
                reads.set(seen);
                ready(reply(input))
            })
            .await;
            assert_eq!(reads.get(), [1, 1]);
            assert_eq!(result.status(), StatusCode::OK);
            assert_eq!(result.headers()[header::CONTENT_TYPE], "application/json");
            let (body, policy) = &cases.outputs[cases.expected[i][j]];
            assert_eq!(result.body().as_slice(), body.as_bytes(), "{i}, {j}");
            assert_eq!(
                result.headers()[header::CACHE_CONTROL],
                policy.as_str(),
                "{i}, {j}"
            );
        }
    }
}

#[test]
fn both_reads_start_together_and_end_with_the_request() {
    let polls = Rc::new(Cell::new(0));
    let fetch = |_: Request<()>| {
        let polls = Rc::clone(&polls);
        poll_fn(move |_| {
            polls.set(polls.get() + 1);
            Poll::<Result<Response<Vec<u8>>, ()>>::Pending
        })
    };
    {
        let mut future = pin!(get(fetch));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(future.as_mut().poll(&mut cx).is_pending());
        assert_eq!(polls.get(), 2);
        assert_eq!(Rc::strong_count(&polls), 3);
    }
    assert_eq!(Rc::strong_count(&polls), 1);
}
