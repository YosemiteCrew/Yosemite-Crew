use http::{Method, Request, Response, header};
use serde_json::{Value, json};
use std::cell::Cell;
use std::future::{poll_fn, ready};
use std::task::Poll;
use yc_backend::public_site::Site;

const NOW: i64 = 1_787_616_000_000;
const CACHE: &str = "public, s-maxage=300, stale-while-revalidate=300, max-age=0, must-revalidate";
const STATS: &str = "/api/community/github-stats";
const RELEASES: &str = "/api/community/github-releases";
const USERS: &str = "/api/community/cloud-users";
const NO_STORE: &str = "no-store";

fn site() -> Site<'static> {
    Site {
        revision: None,
        revision_source: None,
        compare: &str::cmp,
    }
}

async fn get(path: &str, replies: &[(u16, &str)], status: u16, cache: &str) -> Value {
    let calls = Cell::new(0);
    let request = Request::get(path).body(()).unwrap();
    let result = site()
        .read(&request, NOW, |read| {
            assert_eq!(read.method(), Method::GET);
            assert!(read.headers().get(header::AUTHORIZATION).is_none());
            let index = calls.get();
            calls.set(index + 1);
            let Some(&(code, raw)) = replies.get(index) else {
                return ready(Err(()));
            };
            ready(if code == 0 {
                Err(())
            } else {
                Ok(Response::builder()
                    .status(code)
                    .body(raw.as_bytes().to_vec())
                    .unwrap())
            })
        })
        .await
        .unwrap();
    assert_eq!(calls.get(), replies.len(), "lookup count for {path}");
    assert_eq!(result.status(), status, "{path}");
    assert_eq!(result.headers()[header::CONTENT_TYPE], "application/json");
    assert_eq!(result.headers()[header::CACHE_CONTROL], cache, "{path}");
    serde_json::from_slice(result.body()).unwrap()
}

#[tokio::test(flavor = "current_thread")]
async fn routing_preserves_build_metadata_and_head_headers_without_network_reads() {
    let site = Site {
        revision: Some("\u{feff}  abc\t"),
        revision_source: Some(""),
        ..site()
    };
    let no_read = |_| ready(Err(()));
    for (method, path) in [(Method::POST, STATS), (Method::GET, "/api/unknown")] {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .body(())
            .unwrap();
        assert!(site.read(&request, NOW, no_read).await.is_none());
    }
    let request = Request::get("/api/health").body(()).unwrap();
    let result = site.read(&request, NOW, no_read).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(result.body()).unwrap(),
        json!({"status":"ok","buildSha":"abc","buildShaSource":""})
    );
    let head = Request::head("/api/health").body(()).unwrap();
    let empty = site.read(&head, NOW, no_read).await.unwrap();
    assert_eq!(empty.headers(), result.headers());
    assert!(empty.body().is_empty());
    assert_eq!(
        get(
            "/api/health",
            &[],
            200,
            "no-store, no-cache, must-revalidate"
        )
        .await,
        json!({"status":"ok","buildSha":null,"buildShaSource":"unavailable"})
    );
    assert_eq!(
        get(
            "/api/platform-status",
            &[(0, ""), (200, "{}")],
            200,
            NO_STORE
        )
        .await,
        json!({"status":"unknown"})
    );
}

#[tokio::test(flavor = "current_thread")]
async fn invalid_query_keys_and_noncanonical_list_requests_make_no_calls() {
    for (query, message) in [
        ("list=%31", "Unsupported query string"),
        ("list=1&&", "Unsupported query string"),
        ("list=1&list=1", "Unsupported query parameter: list"),
        ("list=0", "Unsupported query parameter: list"),
        ("z=1&list=1&a=1&z=2", "Unsupported query parameter: a, z"),
        ("__proto__=x", "Unsupported query parameter: __proto__"),
    ] {
        assert_eq!(
            get(&format!("{RELEASES}?{query}"), &[], 400, NO_STORE).await,
            json!({"error":message})
        );
    }
    for path in [STATS, USERS] {
        assert_eq!(
            get(&format!("{path}?list=1"), &[], 400, NO_STORE).await,
            json!({"error":"Unsupported query parameter: list"})
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn releases_share_the_same_fields_but_have_distinct_empty_results() {
    let list = format!("{RELEASES}?list=1");
    let row = r#"{"tag_name":"v3","name":null,"html_url":"link","published_at":"date","extra":3}"#;
    let projected = json!({"tag_name":"v3","name":null,"html_url":"link","published_at":"date"});
    assert_eq!(get(RELEASES, &[(200, row)], 200, CACHE).await, projected);
    assert_eq!(
        get(&list, &[(200, &format!("[{row},{{}}]"))], 200, CACHE).await,
        json!([projected, {}])
    );
    for raw in [
        "{}",
        "null",
        r#"{"tag_name":false}"#,
        r#"{"tag_name":0}"#,
        r#"{"tag_name":""}"#,
    ] {
        assert_eq!(
            get(RELEASES, &[(200, raw)], 200, NO_STORE).await,
            Value::Null
        );
    }
    for raw in ["[]", "[null]", "{}", "!"] {
        assert_eq!(get(&list, &[(200, raw)], 200, NO_STORE).await, json!([]));
    }
}

#[tokio::test(flavor = "current_thread")]
async fn counts_retry_the_second_invite_and_cache_only_numeric_answers() {
    let chat = "/api/community/discord-members";
    let chat_cache = "public, max-age=300, stale-while-revalidate=300";
    let known = (200, r#"{"approximate_member_count":0}"#);
    for attempts in [&[known][..], &[(0, ""), known], &[(503, ""), known]] {
        assert_eq!(
            get(chat, attempts, 200, chat_cache).await,
            json!({"discordMembers":"0"})
        );
    }
    assert_eq!(
        get(chat, &[(200, "{}"), (500, "")], 200, NO_STORE).await,
        json!({"discordMembers":null})
    );
    for (n, expected) in [
        ("1.0005", "1.001"),
        ("12.9995", "13"),
        ("0.00005", "0"),
        ("0.0005", "0.001"),
        ("-32.065", "-32.065"),
        ("10000.23", "10,000.23"),
    ] {
        let raw = format!(r#"{{"totalUsers":{n},"latestSignupAt":"time"}}"#);
        assert_eq!(
            get(USERS, &[(200, &raw)], 200, CACHE).await,
            json!({"totalUsers":expected,"latestSignupAt":"time"})
        );
    }
    assert_eq!(
        get(
            USERS,
            &[(200, r#"{"totalUsers":"3","latestSignupAt":"time"}"#)],
            200,
            NO_STORE
        )
        .await,
        json!({"totalUsers":null,"latestSignupAt":"time"})
    );
}

#[tokio::test(flavor = "current_thread")]
async fn partial_statistics_keep_available_counts_and_exclude_bots() {
    let empty = json!({"stars":null,"starsFull":null,"repositoryClones":null,"contributors":null});
    assert_eq!(
        get(
            STATS,
            &[(0, ""), (500, "!"), (200, "[null]")],
            200,
            NO_STORE
        )
        .await,
        empty
    );
    for (n, short, full) in [
        ("0", "0", "0"),
        ("999", "999", "999"),
        ("1000", "1k", "1,000"),
        ("1250", "1.3k", "1,250"),
        ("1150", "1.1k", "1,150"),
        ("1e-7", "1e-7", "0"),
        ("1e25", "1e+22k", "10,000,000,000,000,000,000,000,000"),
    ] {
        let stars = format!(r#"{{"stargazers_count":{n}}}"#);
        let people = r#"[{"type":"Bot"},{"type":"User"},{}]"#;
        assert_eq!(
            get(STATS, &[(200, &stars), (0, ""), (200, people)], 200, CACHE).await,
            json!({"stars":short,"starsFull":full,"repositoryClones":null,"contributors":"2"})
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn reports_require_calendar_dates_and_a_bounded_age() {
    for (stamp, ok) in [
        ("2026-08-25 00:05 UTC", true),
        ("2026-08-25T00:05:01Z", false),
        ("2026-08-22 00:00 UTC", false),
        ("2026-08-22 00:00:01 UTC", true),
        ("2026-08-25T00:00:00\u{feff}Z", true),
        ("0099-01-01 10:00 UTC", false),
        ("2026-08-24 24:00Z", false),
        ("2026-08-24X10:00Z", false),
        ("2026-08-24 10:00", false),
        ("2026-08-24 10:10:60Z", false),
        ("2026-08-25T00:00:00.000Z", false),
        ("月Z", false),
    ] {
        let raw = json!({"generated_at_utc":stamp,"clones":{"total":12400}}).to_string();
        let result = get(
            STATS,
            &[(0, ""), (200, &raw), (0, "")],
            200,
            if ok { CACHE } else { NO_STORE },
        )
        .await;
        assert_eq!(
            result["repositoryClones"],
            json!(ok.then_some("12,400")),
            "{stamp}"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn the_first_chart_series_uses_numeric_keys_before_insertion_order() {
    for (datasets, expected) in [
        (
            r#"{"z":[{"clones_total":10},{},{"clones_total":20}],"a":[]}"#,
            Some("30"),
        ),
        (
            r#"{"z":[],"5":[{"clones_total":57}],"2":[{"clones_total":4}]}"#,
            Some("4"),
        ),
        (r#"[[{"clones_total":5}],[]]"#, Some("5")),
        (r#"{"z":[null]}"#, None),
        (r#"{"a":"wrong"}"#, None),
        ("false", None),
        ("{}", None),
        ("[]", None),
    ] {
        let raw = format!(
            r##"{{"generated_at_utc":"2026-08-25 00:00 UTC","charts":{{"#clones_total":{{"datasets":{datasets}}}}}}}"##
        );
        let result = get(
            STATS,
            &[(0, ""), (200, &raw), (0, "")],
            200,
            if expected.is_some() { CACHE } else { NO_STORE },
        )
        .await;
        assert_eq!(result["repositoryClones"], json!(expected), "{datasets}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn all_three_statistics_requests_start_before_any_response_is_required() {
    let calls = Cell::new(0);
    let request = Request::get(STATS).body(()).unwrap();
    let response = site()
        .read(&request, NOW, |request| {
            assert_eq!(
                request.headers()[header::ACCEPT],
                "application/vnd.github+json"
            );
            assert!(
                request.headers()[header::USER_AGENT]
                    .to_str()
                    .unwrap()
                    .starts_with("YosemiteCrew-Web")
            );
            calls.set(calls.get() + 1);
            let mut polled = false;
            let count = &calls;
            poll_fn(move |cx| {
                if count.get() == 3 {
                    return Poll::Ready(Err(()));
                }
                assert!(!polled, "requests are being serialized");
                polled = true;
                cx.waker().wake_by_ref();
                Poll::Pending
            })
        })
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], NO_STORE);
    assert_eq!(calls.get(), 3);
}

const DOWNLOAD: &str = "/api/community/desktop-download";
const RELEASE_LIST: &str = "https://github.com/YosemiteCrew/Yosemite-Crew/releases";

fn build(tag: &str, date: &str) -> Value {
    json!({
        "tag_name": tag,
        "html_url": format!("{RELEASE_LIST}/tag/{tag}"),
        "published_at": date,
        "assets": [
            {"name":"desktop.exe","state":"uploaded"},
            {"name":"desktop.dmg","state":"uploaded"}
        ]
    })
}

fn check_redirect(response: Response<Vec<u8>>, target: Option<&str>) {
    assert_eq!(response.status(), 302);
    assert_eq!(
        response.headers()[header::LOCATION],
        target.unwrap_or(RELEASE_LIST)
    );
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        if target.is_some() { CACHE } else { NO_STORE }
    );
    assert!(response.body().is_empty());
}

async fn download(method: Method, data: Value, target: Option<&str>) {
    let calls = Cell::new(0);
    let response = site()
        .read(
            &Request::builder()
                .method(method)
                .uri(DOWNLOAD)
                .body(())
                .unwrap(),
            NOW,
            |read| {
                assert_eq!(read.method(), Method::GET);
                assert_eq!(
                    read.uri(),
                    "https://api.github.com/repos/YosemiteCrew/Yosemite-Crew/releases?per_page=100"
                );
                assert_eq!(
                    read.headers()[header::ACCEPT],
                    "application/vnd.github+json"
                );
                assert_eq!(
                    read.headers()[header::USER_AGENT],
                    "YosemiteCrew-Web (https://www.yosemitecrew.com, 1.0)"
                );
                assert!(!read.headers().contains_key(header::AUTHORIZATION));
                calls.set(calls.get() + 1);
                ready(Ok::<_, ()>(Response::new(
                    serde_json::to_vec(&data).unwrap(),
                )))
            },
        )
        .await
        .unwrap();
    assert_eq!(calls.get(), 1);
    check_redirect(response, target);
}

#[tokio::test]
async fn desktop_download_uses_published_time_and_keeps_the_first_equal_release() {
    let mut current = build("v0.1.0-beta.8", "2026-12-27T08:00:00Z");
    current["prerelease"] = json!(true);
    let target = current["html_url"].as_str();
    let tied = build("v1.0.0", "2026-12-27T10:00:00+02:00");
    let older = build("v2.23.1", "2026-12-27T07:59:59.999Z");
    for method in [Method::GET, Method::HEAD] {
        download(method, json!([older, current, tied]), target).await;
    }
    let fresh = build("v1.22.345+2", "2026-12-27T08:00:00.001Z");
    for list in [json!([fresh, current]), json!([current, fresh])] {
        download(Method::GET, list, fresh["html_url"].as_str()).await;
    }
}

#[tokio::test]
async fn desktop_download_requires_both_uploaded_installers_in_the_same_release() {
    let old = build("v1.0.0", "2026-12-27T08:00:00Z");
    let mut next = build("v1.1.0", "2026-12-30T00:00:00Z");
    let exe = next["assets"][0].clone();
    let dmg = next["assets"][1].clone();
    for assets in [
        json!(null),
        json!([]),
        json!([exe]),
        json!([dmg]),
        json!([exe, {"name":"app.dmg","state":"starter"}]),
        json!([dmg, {"name":"app.exe","state":"starter"}]),
        json!([dmg, {"name":"app.exe.blockmap","state":"uploaded"}]),
        json!([exe,null,{"name":1,"state":"uploaded"},{"name":"app.DMG","state":"uploaded"}]),
    ] {
        next["assets"] = assets;
        download(Method::GET, json!([next, old]), old["html_url"].as_str()).await;
    }
    let mut first = next.clone();
    first["assets"] = json!([dmg]);
    download(Method::HEAD, json!([first, next]), None).await;
}

#[tokio::test]
async fn desktop_download_skips_other_products_drafts_and_invalid_release_links() {
    let stamp = "2026-12-27T08:00:00Z";
    let good = build("v1.0.0", stamp);
    let mut bad = vec![Value::Null, json!(3)];
    for tag in [
        "V1.0.0",
        "mobile-v1.2.3",
        "v1",
        "v.2.3",
        "v1a.1.3",
        "v1..3",
        "v1.2.",
        "v1.2.x",
        "v1.2.3\n",
    ] {
        bad.push(build(tag, stamp));
    }
    for (key, value) in [
        ("draft", json!(true)),
        ("published_at", json!("invalid")),
        ("published_at", json!(1)),
        ("html_url", json!(null)),
        (
            "html_url",
            json!("https://example.invalid/releases/tag/v1.0.0"),
        ),
        ("html_url", json!(format!("{RELEASE_LIST}/tag/v1.0.1"))),
    ] {
        let mut row = good.clone();
        row[key] = value;
        bad.push(row);
    }
    download(Method::GET, json!(bad), None).await;
    bad.push(good.clone());
    download(Method::GET, Value::Array(bad), good["html_url"].as_str()).await;
    download(Method::GET, json!({"message":"unavailable"}), None).await;
}

#[tokio::test]
async fn desktop_download_rejects_queries_before_lookup_and_never_caches_failures() {
    for (query, reason) in [
        ("list=1", "parameter: list"),
        ("b&b", "parameter: b"),
        ("b=1&a=1", "parameter: a, b"),
        ("&", "string"),
        ("%61=1", "parameter: a"),
        ("=%2F", "parameter: "),
    ] {
        let path = format!("{DOWNLOAD}?{query}");
        assert_eq!(
            get(&path, &[], 400, NO_STORE).await,
            json!({"error":format!("Unsupported query {reason}")})
        );
    }
    for status in [0u16, 200, 503] {
        let response = site()
            .read(&Request::get(DOWNLOAD).body(()).unwrap(), NOW, |_| {
                ready(if status == 0 {
                    Err(())
                } else {
                    let body = if status == 200 {
                        vec![b'{']
                    } else {
                        serde_json::to_vec(&[build("v1.1.0", "2026-12-27T08:00:00Z")]).unwrap()
                    };
                    Ok(Response::builder().status(status).body(body).unwrap())
                })
            })
            .await
            .unwrap();
        check_redirect(response, None);
    }
}

#[tokio::test]
async fn desktop_download_cancels_a_stalled_lookup_after_three_seconds() {
    use std::time::{Duration, Instant};
    let start = Instant::now();
    let site = site();
    let request = Request::get(DOWNLOAD).body(()).unwrap();
    let lookup = site.read(&request, NOW, |_| std::future::pending::<Result<_, ()>>());
    let response = tokio::time::timeout(Duration::from_secs(6), lookup)
        .await
        .unwrap()
        .unwrap();
    assert!(start.elapsed() >= Duration::from_secs(3));
    check_redirect(response, None);
}
