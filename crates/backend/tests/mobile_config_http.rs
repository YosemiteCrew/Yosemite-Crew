use http::{Method, Request, header};
use yc_backend::mobile_configuration::{Settings, Unavailable, transport::serve};

const PATH: &str = "/v1/mobile-config";
const TAG: &str = r#"W/"4e-YzSZ0agD3V19Zvyh2K3x8VE+cgM""#;
const CACHE: &str = "public, max-age=60, stale-while-revalidate=30";

#[test]
fn routes_only_the_mobile_settings_resource() {
    for (method, path) in [
        ("POST", PATH),
        ("GET", "/v1/mobile-config///"),
        ("HEAD", "/v1/mobile-config/details"),
        ("GET", "/v1/mobile%2dconfig"),
        ("OPTIONS", "/v1/mobile-config-x"),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .body(())
            .unwrap();
        assert!(serve(&request, || panic!("unexpected load"), |_| panic!()).is_none());
    }
    let request = Request::builder()
        .method(Method::OPTIONS)
        .uri(PATH)
        .header(header::IF_NONE_MATCH, "*")
        .body(())
        .unwrap();
    let reply = serve(&request, || panic!("unexpected load"), |_| panic!()).unwrap();
    assert_eq!(reply.status(), 200);
    assert_eq!(reply.headers()[header::ALLOW], "GET,HEAD");
    assert_eq!(reply.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        reply.headers()[header::CONTENT_TYPE],
        "text/html; charset=utf-8"
    );
    assert_eq!(reply.headers()[header::CONTENT_LENGTH], "8");
    assert_eq!(
        reply.headers()[header::ETAG],
        r#"W/"8-ZRAf8oNBS3Bjb/SU2GYZCmbtmXg""#
    );
    assert_eq!(reply.body(), "GET,HEAD");
}

#[test]
fn get_and_head_share_the_same_utf8_representation() {
    let settings = Settings {
        node_env: Some("staging".into()),
        mobile_api_base_url: Some("https://fixture.invalid/api".into()),
        mobile_app_update_json: Some(r#"{"title":"新しい版 🗺","latestBuildNumber":"0x1000000000000081","enabled":true,"message":"Line 1\nLine 2","ios":{"appStoreId":"1234"}}"#.into()),
        ..Settings::default()
    };
    let expected = r#"{"env":"staging","apiBaseUrl":"https://fixture.invalid/api","enableReviewLogin":false,"enablePayments":false,"appUpdate":{"enabled":true,"title":"新しい版 🗺","message":"Line 1\nLine 2","latestBuildNumber":1152921504606847200,"ios":{"appStoreId":"1234"}}}"#;
    for (method, path, body) in [
        ("GET", "/V1/MOBILE-CONFIG//", expected),
        ("HEAD", "/v1/mobile-config/?v=1", ""),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .body(())
            .unwrap();
        let reply = serve(&request, || Ok(&settings), |_| panic!()).unwrap();
        assert_eq!(reply.status(), 200);
        assert_eq!(reply.headers()[header::CACHE_CONTROL], CACHE);
        assert_eq!(
            reply.headers()[header::CONTENT_TYPE],
            "application/json; charset=utf-8"
        );
        assert_eq!(
            reply.headers()[header::CONTENT_LENGTH],
            expected.len().to_string()
        );
        assert_eq!(
            reply.headers()[header::ETAG],
            r#"W/"105-GtB3HXsQo7QoH8Ww1AI4sqEtbRo""#
        );
        assert_eq!(reply.body().as_ref(), body.as_bytes());
    }
}

#[test]
fn refresh_across_a_build_change_and_temporary_outage() {
    let first = Settings::default();
    let newer = Settings {
        node_env: Some("production".into()),
        mobile_app_update_json: Some("{".into()),
        ..Settings::default()
    };
    let mut snapshots = [Ok(&first), Ok(&newer), Err(Unavailable), Ok(&newer)].into_iter();
    let mut reports = Vec::new();
    let mut request = |method: Method, path: &str, previous: &str| {
        let query = Request::builder()
            .method(method)
            .uri(path)
            .header(header::IF_NONE_MATCH, previous)
            .body(())
            .unwrap();
        serve(
            &query,
            || snapshots.next().expect("unexpected settings read"),
            |issues| reports.push(issues.to_vec()),
        )
    };

    let first_reply = request(Method::GET, PATH, "").unwrap();
    let prior = first_reply.headers()[header::ETAG].to_str().unwrap();
    assert_eq!(prior, TAG);
    assert!(request(Method::GET, "/v1/mobile-config/history", prior).is_none());
    assert_eq!(
        request(Method::OPTIONS, PATH, prior).unwrap().headers()[header::ALLOW],
        "GET,HEAD"
    );
    assert!(request(Method::POST, PATH, prior).is_none());

    let refresh = request(Method::HEAD, PATH, prior).unwrap();
    assert_eq!(refresh.status(), 200);
    assert!(refresh.body().is_empty());
    let latest = refresh.headers()[header::ETAG].to_str().unwrap();
    assert_ne!(prior, latest);

    let outage = request(Method::GET, PATH, latest).unwrap();
    assert_eq!(outage.status(), 500);
    assert_eq!(outage.headers()[header::CACHE_CONTROL], "no-store");
    let recovered = request(Method::GET, PATH, latest).unwrap();
    assert_eq!(recovered.status(), 304);
    assert_eq!(recovered.headers()[header::ETAG], latest);
    assert_eq!(recovered.headers()[header::CACHE_CONTROL], CACHE);
    assert_eq!(snapshots.len(), 0);
    assert_eq!(
        reports,
        vec![vec!["mobile-config appUpdate JSON parse failed"]; 2]
    );
}

#[test]
fn validators_require_a_fresh_representation() {
    let settings = Settings::default();
    let other = r#""previous""#;
    for (tags, policy, since, status) in [
        (vec![TAG], "", "", 304),
        (vec![&TAG[2..]], "", "", 304),
        (vec![other, TAG], "NO-CACHE", "", 304),
        (vec!["*"], "no-store", "", 304),
        (vec![other, "*"], "", "", 200),
        (vec![TAG], "private,\tno-cache, max-age=0", "", 200),
        (vec![TAG], "", "Thu, 01 Jan 1970 00:00:00 GMT", 200),
        (vec![other], "", "", 200),
    ] {
        let mut query = Request::get(PATH);
        for tag in tags {
            query = query.header(header::IF_NONE_MATCH, tag);
        }
        let request = query
            .header(header::CACHE_CONTROL, policy)
            .header(header::IF_MODIFIED_SINCE, since)
            .body(())
            .unwrap();
        let reply = serve(&request, || Ok(&settings), |_| panic!()).unwrap();
        assert_eq!(reply.status(), status);
        assert_eq!(reply.headers()[header::ETAG], TAG);
        assert_eq!(reply.headers()[header::CACHE_CONTROL], CACHE);
        assert_eq!(reply.body().is_empty(), status == 304);
        for field in [header::CONTENT_TYPE, header::CONTENT_LENGTH] {
            assert_eq!(reply.headers().contains_key(field), status == 200);
        }
    }
}

#[test]
fn invalid_update_uses_default_settings_and_reports_once_before_revalidation() {
    let settings = Settings {
        mobile_app_update_json: Some("{".into()),
        ..Settings::default()
    };
    let request = Request::head(PATH)
        .header(header::IF_NONE_MATCH, TAG)
        .body(())
        .unwrap();
    let mut issues = Vec::new();
    let reply = serve(
        &request,
        || Ok(&settings),
        |messages| issues.extend_from_slice(messages),
    )
    .unwrap();
    assert_eq!(issues, ["mobile-config appUpdate JSON parse failed"]);
    assert_eq!(reply.status(), 304);
    assert_eq!(reply.headers().len(), 2);
    assert!(reply.body().is_empty());
}

#[test]
fn unavailable_settings_never_use_the_cached_success() {
    for method in [Method::HEAD, Method::GET] {
        let request = Request::builder()
            .uri(PATH)
            .method(&method)
            .header(header::IF_NONE_MATCH, "*")
            .body(())
            .unwrap();
        let reply = serve(&request, || Err(Unavailable), |_| panic!()).unwrap();
        assert_eq!(reply.status(), 500);
        assert_eq!(reply.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(reply.headers()[header::CONTENT_LENGTH], "42");
        assert_eq!(
            reply.headers()[header::ETAG],
            r#"W/"2a-IJsm5R/Axl5MMkkjvtCEr2GXB8Y""#
        );
        let body = if method == Method::HEAD {
            ""
        } else {
            r#"{"message":"Unable to load mobile config"}"#
        };
        assert_eq!(reply.body().as_ref(), body.as_bytes());
    }
}
