use super::super::{CACHE, DOWNLOAD, HEALTH, MEMBERS, NO_STORE, RELEASES, STATS, USERS};
use super::*;
use http::{Method, header};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{Instant, timeout},
};

const NOW: i64 = 1_787_616_000_000;
const STATUS: &str = "/api/platform-status";
const CLOUD: &str = "admin.yosemitecrew.com/api/cloud-users";
const LATEST: &str = "api.github.com/repos/YosemiteCrew/Yosemite-Crew/releases/latest";
const LIST: &str = "api.github.com/repos/YosemiteCrew/Yosemite-Crew/releases?per_page=100";
const INVITE: &str = "discord.com/api/v10/invites/SwM6mX85KD?with_counts=true&with_expiration=true";
const SECOND: &str =
    "discord.com/api/v10/invites/yosemitecrew?with_counts=true&with_expiration=true";
const REPORT: &str = "api.openstatus.dev/public/status/yosemite-crew";
const SUMMARY: &str = "yosemite-crew.openstatus.dev/api/status/summary.json";
const REPO: &str = "api.github.com/repos/YosemiteCrew/Yosemite-Crew";
const CLONES: &str = "raw.githubusercontent.com/YosemiteCrew/Yosemite-Crew/github-repo-stats/YosemiteCrew/Yosemite-Crew/latest-report/summary.json";
const PEOPLE: &str =
    "api.github.com/repos/YosemiteCrew/Yosemite-Crew/contributors?per_page=100&anon=true";

pub(super) struct Fixture {
    addr: std::net::SocketAddr,
    calls: AtomicUsize,
}

// Check the complete logical destination before substituting only its origin.
// A test without a listener must never reach the network.
pub(super) fn local(fixture: Option<&Fixture>, url: &str) -> String {
    let f = fixture.expect("unexpected outbound request");
    let target = url.strip_prefix("https://").unwrap();
    assert!(matches!(
        target,
        CLOUD | LATEST | LIST | INVITE | SECOND | REPORT | SUMMARY | REPO | CLONES | PEOPLE
    ));
    f.calls.fetch_add(1, Ordering::SeqCst);
    format!("http://{}/{}", f.addr, target.split_once('/').unwrap().1)
}

async fn setup() -> (SiteClient, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fixture = Fixture {
        addr: listener.local_addr().unwrap(),
        calls: AtomicUsize::new(0),
    };
    (
        SiteClient {
            http: builder().build().unwrap(),
            fixture: Some(Arc::new(fixture)),
        },
        listener,
    )
}

fn count(client: &SiteClient) -> usize {
    client
        .fixture
        .as_ref()
        .unwrap()
        .calls
        .load(Ordering::SeqCst)
}

async fn route(client: &SiteClient, method: Method, path: &str) -> Option<Reply> {
    let site = Site {
        revision: None,
        revision_source: None,
        compare: &str::cmp,
    };
    let request = Request::builder()
        .method(method)
        .uri(format!("https://incoming.invalid{path}"))
        .header("x-incoming", "synthetic")
        .header(header::AUTHORIZATION, "")
        .header(header::COOKIE, "")
        .header(header::ACCEPT, "text/plain")
        .header(header::USER_AGENT, "incoming")
        .body(())
        .unwrap();
    client.read(&site, &request, NOW).await
}

async fn receive(stream: &mut TcpStream, targets: &[&str]) -> usize {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") {
        assert!(bytes.len() < 8192);
        bytes.push(stream.read_u8().await.unwrap());
    }
    let raw = String::from_utf8(bytes).unwrap();
    let mut lines = raw.lines();
    let first = lines.next().unwrap();
    let index = targets
        .iter()
        .position(|t| first == format!("GET /{} HTTP/1.1", t.split_once('/').unwrap().1))
        .expect("unexpected upstream path");
    let target = targets[index];
    let github = matches!(target, LATEST | LIST | REPO | CLONES | PEOPLE);
    let agent = match target {
        INVITE | SECOND => Some("DiscordBot (https://www.yosemitecrew.com, 1.0)"),
        _ if github => Some("YosemiteCrew-Web (https://www.yosemitecrew.com, 1.0)"),
        _ => None,
    };
    let mut headers = std::collections::BTreeMap::new();
    for line in lines.take_while(|l| !l.is_empty()) {
        let (k, v) = line.split_once(": ").unwrap();
        assert!(headers.insert(k.to_ascii_lowercase(), v).is_none());
    }
    assert_eq!(
        headers.remove("host").unwrap(),
        stream.local_addr().unwrap().to_string()
    );
    assert_eq!(
        headers.remove("accept"),
        Some(if github {
            "application/vnd.github+json"
        } else {
            "application/json"
        })
    );
    assert_eq!(headers.remove("user-agent"), agent);
    let mut encodings: Vec<_> = headers
        .remove("accept-encoding")
        .unwrap()
        .split(',')
        .map(str::trim)
        .collect();
    encodings.sort();
    assert_eq!(encodings, ["br", "deflate", "gzip"]);
    assert!(headers.is_empty(), "{headers:?}");
    index
}

async fn send(stream: &mut TcpStream, status: &str, headers: &str, body: &[u8]) {
    stream
        .write_all(
            format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\n{headers}\r\n",
                body.len()
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    stream.write_all(body).await.unwrap();
}

async fn exchange(
    client: &SiteClient,
    listener: &TcpListener,
    method: Method,
    path: &str,
    rows: &[(&str, &str)],
) -> Reply {
    let before = count(client);
    let serve = async {
        let mut pending = Vec::new();
        let targets: Vec<_> = rows.iter().map(|r| r.0).collect();
        // Withhold all replies until every parallel request has arrived.
        for _ in rows {
            let (mut stream, _) = listener.accept().await.unwrap();
            let index = receive(&mut stream, &targets).await;
            pending.push((index, stream));
        }
        pending.sort_by_key(|r| r.0);
        for (i, (index, mut stream)) in pending.into_iter().enumerate() {
            assert_eq!(index, i);
            send(
                &mut stream,
                "200 OK",
                "Connection: close\r\n",
                rows[i].1.as_bytes(),
            )
            .await;
        }
    };
    let (response, ()) = timeout(Duration::from_secs(4), async {
        tokio::join!(route(client, method, path), serve)
    })
    .await
    .unwrap();
    assert_eq!(count(client) - before, rows.len());
    response.unwrap()
}

fn check(reply: &Reply, policy: &str, body: Value, head: bool) {
    assert_eq!(reply.status(), 200);
    assert_eq!(reply.headers()[header::CACHE_CONTROL], policy);
    assert_eq!(reply.headers()[header::CONTENT_TYPE], "application/json");
    if head {
        assert!(reply.body().is_empty());
    } else {
        assert_eq!(reply.body(), &serde_json::to_vec(&body).unwrap());
    }
}

#[tokio::test]
async fn local_routes_and_rejections_never_fetch() {
    let c = SiteClient::new().unwrap();
    for method in [Method::GET, Method::HEAD] {
        let head = method == Method::HEAD;
        check(
            &route(&c, method.clone(), HEALTH).await.unwrap(),
            "no-store, no-cache, must-revalidate",
            json!({"status":"ok","buildSha":null,"buildShaSource":"unavailable"}),
            head,
        );
        for path in [USERS, RELEASES, STATS, DOWNLOAD] {
            let r = route(&c, method.clone(), &format!("{path}?list=1&list=1"))
                .await
                .unwrap();
            assert_eq!(r.status(), 400);
            assert_eq!(r.headers()[header::CACHE_CONTROL], NO_STORE);
            assert_eq!(r.body().is_empty(), head);
        }
        assert!(route(&c, method, "/other").await.is_none());
    }
    for path in [HEALTH, STATUS, USERS, MEMBERS, RELEASES, DOWNLOAD, STATS] {
        assert!(route(&c, Method::POST, path).await.is_none());
    }
}

#[tokio::test]
async fn pool_reuses_connection_but_refreshes_decoded_users() {
    let (c, l) = setup().await;
    let serve = async {
        let (mut s, _) = l.accept().await.unwrap();
        receive(&mut s, &[CLOUD]).await;
        // gzip of {"totalUsers":7}
        send(
            &mut s,
            "200 OK",
            "Content-Encoding: gzip\r\n",
            &[
                31, 139, 8, 0, 0, 0, 0, 0, 2, 3, 171, 86, 42, 201, 47, 73, 204, 9, 45, 78, 45, 42,
                86, 178, 50, 175, 5, 0, 221, 21, 176, 72, 16, 0, 0, 0,
            ],
        )
        .await;
        for n in [8, 9] {
            receive(&mut s, &[CLOUD]).await;
            send(
                &mut s,
                "200 OK",
                "",
                &serde_json::to_vec(&json!({"totalUsers":n})).unwrap(),
            )
            .await;
        }
    };
    let reads = async {
        for (method, n) in [(Method::GET, "7"), (Method::HEAD, "8"), (Method::GET, "9")] {
            check(
                &route(&c, method.clone(), USERS).await.unwrap(),
                CACHE,
                json!({"totalUsers":n,"latestSignupAt":null}),
                method == Method::HEAD,
            );
        }
    };
    timeout(Duration::from_secs(4), async { tokio::join!(reads, serve) })
        .await
        .unwrap();
    assert_eq!(count(&c), 3);
}

#[tokio::test]
async fn parallel_groups_wait_for_every_upstream() {
    let (c, l) = setup().await;
    for method in [Method::GET, Method::HEAD] {
        let head = method == Method::HEAD;
        let stats = exchange(
            &c,
            &l,
            method.clone(),
            STATS,
            &[
                (REPO, r#"{"stargazers_count":999}"#),
                (
                    CLONES,
                    r#"{"generated_at_utc":"2026-08-25 00:00 UTC","clones":{"total":42}}"#,
                ),
                (PEOPLE, r#"[{"type":"Bot"},{}]"#),
            ],
        )
        .await;
        check(
            &stats,
            CACHE,
            json!({"stars":"999","starsFull":"999","repositoryClones":"42","contributors":"1"}),
            head,
        );
        let status = exchange(
            &c,
            &l,
            method,
            STATUS,
            &[
                (REPORT, r#"{"status":"operational"}"#),
                (SUMMARY, r#"{"components":[{}]}"#),
            ],
        )
        .await;
        check(
            &status,
            "public, max-age=60, stale-while-revalidate=60",
            json!({"status":"operational"}),
            head,
        );
    }
}

#[tokio::test]
async fn release_selection_and_invite_retry_preserve_answers() {
    let (c, l) = setup().await;
    let url = "https://github.com/YosemiteCrew/Yosemite-Crew/releases/tag/v1.2.3";
    let rows=json!([{"tag_name":"v1.2.3","html_url":url,"published_at":"2026-08-25T00:00:00Z","assets":[{"name":"a.exe","state":"uploaded"},{"name":"a.dmg","state":"uploaded"}]}]).to_string();
    for method in [Method::GET, Method::HEAD] {
        let head = method == Method::HEAD;
        for (path, target, body, expected) in [
            (
                RELEASES.to_owned(),
                LATEST,
                r#"{"tag_name":"v1"}"#,
                json!({"tag_name":"v1"}),
            ),
            (
                format!("{RELEASES}?list=1"),
                LIST,
                r#"[{"tag_name":"v2"}]"#,
                json!([{"tag_name":"v2"}]),
            ),
        ] {
            check(
                &exchange(&c, &l, method.clone(), &path, &[(target, body)]).await,
                CACHE,
                expected,
                head,
            );
        }
        let r = exchange(&c, &l, method.clone(), DOWNLOAD, &[(LIST, &rows)]).await;
        assert_eq!(r.status(), 302);
        assert_eq!(r.headers()[header::LOCATION], url);
        assert_eq!(r.headers()[header::CACHE_CONTROL], CACHE);
        assert!(r.body().is_empty());
        let serve = async {
            for (target, body) in [
                (INVITE, "{}"),
                (SECOND, r#"{"approximate_member_count":15}"#),
            ] {
                let (mut s, _) = l.accept().await.unwrap();
                receive(&mut s, &[target]).await;
                send(&mut s, "200 OK", "Connection: close\r\n", body.as_bytes()).await;
            }
        };
        let (response, ()) = timeout(Duration::from_secs(4), async {
            tokio::join!(route(&c, method, MEMBERS), serve)
        })
        .await
        .unwrap();
        check(
            &response.unwrap(),
            "public, max-age=300, stale-while-revalidate=300",
            json!({"discordMembers":"15"}),
            head,
        );
    }
    assert_eq!(count(&c), 10);
}

#[tokio::test]
async fn unusable_responses_are_never_cached() {
    let (c, l) = setup().await;
    let location = format!(
        "Location: http://{}/unexpected\r\n",
        l.local_addr().unwrap()
    );
    for case in [
        "status",
        "redirect",
        "partial",
        "malformed",
        "absent",
        "disconnected",
        "expanded",
        "oversize",
        "limit",
    ] {
        let serve = async {
            let (mut s, _) = l.accept().await.unwrap();
            receive(&mut s, &[CLOUD]).await;
            let valid = br#"{"totalUsers":7}"#;
            match case {
                "disconnected" => (),
                "expanded" => {
                    // gzip of the valid JSON padded with spaces to 2 MiB + 1.
                    let mut gzip = vec![
                        31, 139, 8, 0, 0, 0, 0, 0, 2, 3, 237, 193, 193, 9, 0, 16, 0, 0, 192, 85,
                        100, 9, 101, 15, 3, 120, 248, 41, 133, 159, 236, 110, 11, 175, 187, 59,
                        113, 143, 93, 123, 89, 109, 174, 152, 211, 13,
                    ];
                    gzip.resize(2078, 0);
                    gzip.extend_from_slice(&[191, 61, 142, 132, 253, 71, 1, 0, 32, 0]);
                    send(&mut s, "200 OK", "Content-Encoding: gzip\r\n", &gzip).await;
                }
                "status" => send(&mut s, "503 Unavailable", "", valid).await,
                "redirect" => send(&mut s, "302 Found", &location, valid).await,
                "partial" => {
                    s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 99\r\n\r\n")
                        .await
                        .unwrap();
                    s.write_all(valid).await.unwrap();
                }
                "malformed" => send(&mut s, "200 OK", "", b"{").await,
                "absent" => send(&mut s, "204 No Content", "", b"").await,
                _ => {
                    let mut padded = valid.to_vec();
                    padded.resize(2 * 1024 * 1024 + usize::from(case == "oversize"), b' ');
                    send(&mut s, "200 OK", "", &padded).await;
                }
            }
        };
        let (response, ()) = timeout(Duration::from_secs(4), async {
            tokio::join!(route(&c, Method::GET, USERS), serve)
        })
        .await
        .unwrap();
        let ok = case == "limit";
        check(
            &response.unwrap(),
            if ok { CACHE } else { NO_STORE },
            json!({"totalUsers":ok.then_some("7"),"latestSignupAt":null}),
            false,
        );
        assert!(
            timeout(Duration::from_millis(30), l.accept())
                .await
                .is_err()
        );
    }
    assert_eq!(count(&c), 9);
}

#[tokio::test]
async fn stalled_bodies_cancel_on_route_and_transport_deadlines() {
    let (c, l) = setup().await;
    for (path, target, secs) in [(DOWNLOAD, LIST, 3), (USERS, CLOUD, 6)] {
        let serve = async {
            let (mut s, _) = l.accept().await.unwrap();
            receive(&mut s, &[target]).await;
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n{")
                .await
                .unwrap();
            let mut buf = [0; 1];
            assert_eq!(s.read(&mut buf).await.unwrap(), 0);
        };
        let start = Instant::now();
        let (response, ()) = timeout(Duration::from_secs(secs + 2), async {
            tokio::join!(route(&c, Method::GET, path), serve)
        })
        .await
        .unwrap();
        assert!(start.elapsed() >= Duration::from_secs(secs));
        let r = response.unwrap();
        assert_eq!(r.headers()[header::CACHE_CONTROL], NO_STORE);
        if path == DOWNLOAD {
            assert_eq!(r.status(), 302);
            assert_eq!(
                r.headers()[header::LOCATION],
                "https://github.com/YosemiteCrew/Yosemite-Crew/releases"
            );
        } else {
            check(
                &r,
                NO_STORE,
                json!({"totalUsers":null,"latestSignupAt":null}),
                false,
            );
        }
    }
    assert_eq!(count(&c), 2);
}
