use super::{NOW, Session, Store, instant, monday};
use bytes::Bytes;
use http::{Request, Response, header};
use http_body_util::{BodyExt, Full};
use serde_json::{Value, json};
use yc_backend::availability_api::{self, transport::serve};

fn request(method: &str, path: &str, bytes: impl Into<Bytes>) -> Request<Full<Bytes>> {
    Request::builder()
        .method(method)
        .uri(format!("/fhir/v1/availability/clinic/{path}"))
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .body(Full::new(bytes.into()))
        .unwrap()
}

async fn send(db: &mut Store, input: Request<Full<Bytes>>) -> Response<Full<Bytes>> {
    serve(input, instant(NOW), |_| Ok(Session("both")), db).await
}

async fn decode(response: Response<Full<Bytes>>, status: u16) -> Value {
    assert_eq!(response.status(), status);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/json; charset=utf-8"
    );
    let (parts, stream) = response.into_parts();
    let bytes = stream.collect().await.unwrap().to_bytes();
    assert_eq!(
        parts.headers[header::CONTENT_LENGTH],
        bytes.len().to_string()
    );
    serde_json::from_slice(&bytes).unwrap()
}

pub(super) async fn replay(
    db: &mut Store,
    method: &str,
    path: &str,
    input: &Value,
    status: u16,
) -> Value {
    let req = if method == "POST" {
        request(method, path, input.to_string())
    } else {
        let mut form = form_urlencoded::Serializer::new(String::new());
        for (key, value) in input.as_object().unwrap() {
            form.append_pair(key, value.as_str().unwrap());
        }
        let query = form.finish();
        request(method, &format!("{path}?{query}"), "")
    };
    decode(send(db, req).await, status).await
}

#[tokio::test]
async fn decoded_practitioner_and_head_use_the_same_listing() {
    let mut db = Store::default();
    let data = json!({"availabilities":[monday()]});
    let post = request("POST", "sta%66f/base", format!("\u{feff}{data}"));
    let saved = decode(send(&mut db, post).await, 201).await;
    assert_eq!(saved["data"], data["availabilities"]);
    let get = send(&mut db, request("GET", "base/all", "")).await;
    let length = get.headers()[header::CONTENT_LENGTH].clone();
    assert_eq!(decode(get, 200).await["data"][0]["userId"], "staff");
    let head = send(&mut db, request("HEAD", "base/all", "")).await;
    assert_eq!(head.status(), 200);
    assert_eq!(head.headers()[header::CONTENT_LENGTH], length);
    assert!(
        head.into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .is_empty()
    );
}

#[tokio::test]
async fn malformed_paths_and_repeated_filters_do_not_select_a_schedule() {
    let mut db = Store::default();
    for path in [
        "staff%2Fbase",
        "staff%2fbase",
        "%5c/base",
        "%00/base",
        "%/base",
        "%a/base",
        "%ZZ/base",
        "%ff/base",
        "base%",
    ] {
        let req = request("POST", path, r#"{"availabilities":[]}"#);
        assert_eq!(
            decode(send(&mut db, req).await, 400).await["message"],
            "Invalid path"
        );
    }
    let req = request(
        "DELETE",
        "weekly?weekStartDate=2026-01-05&weekStart%44ate=2026-01-05",
        "",
    );
    assert_eq!(
        decode(send(&mut db, req).await, 400).await["message"],
        "Missing or invalid params"
    );
    assert_eq!(db.writes, 0);
}

#[tokio::test]
async fn refused_session_preserves_provider_response_and_schedule() {
    let mut db = Store::default();
    let mut req = request("POST", "base", r#"{"availabilities":[]}"#);
    req.headers_mut()
        .insert(header::ACCEPT, "application/json".parse().unwrap());
    let refused = serve(
        req,
        instant(NOW),
        |headers| {
            assert_eq!(headers[header::ACCEPT], "application/json");
            Err::<Session, _>(availability_api::Response {
                status: 401,
                body: json!({"message":"Unavailable session"}),
            })
        },
        &mut db,
    )
    .await;
    assert_eq!(decode(refused, 401).await["message"], "Unavailable session");
    assert_eq!(db.writes, 0);
}

#[tokio::test]
async fn only_complete_json_requests_within_the_limit_can_write() {
    let mut db = Store::default();
    let text = r#"{"availabilities":[]}"#;
    let padded = text.to_owned() + &" ".repeat(100 * 1024 - text.len());
    let accepted = request("POST", "base", padded.clone());
    decode(send(&mut db, accepted).await, 201).await;
    let mut duplicate = request("POST", "base", text);
    duplicate
        .headers_mut()
        .append(header::CONTENT_TYPE, "application/json".parse().unwrap());
    let mut charset = request("POST", "base", text);
    charset.headers_mut().insert(
        header::CONTENT_TYPE,
        "application/json; charset=utf-16".parse().unwrap(),
    );
    let mut encoded = request("POST", "base", text);
    encoded
        .headers_mut()
        .insert(header::CONTENT_ENCODING, "unknown".parse().unwrap());
    for req in [
        duplicate,
        charset,
        encoded,
        request("POST", "base", "{"),
        request("POST", "base", "false"),
        request("POST", "base", padded + " "),
    ] {
        assert_eq!(
            decode(send(&mut db, req).await, 500).await,
            json!({"message":"Internal server error."})
        );
    }
    let mut other = request("POST", "base", text);
    other.headers_mut().remove(header::CONTENT_TYPE);
    decode(send(&mut db, other).await, 400).await;
    assert_eq!(db.writes, 1);
}
