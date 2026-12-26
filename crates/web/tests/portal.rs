use std::{cell::Cell, rc::Rc};
use yc_web::{Playground, Request, Response};
const ROUTE: &str = "/developers/playground";
const ORIGIN: &str = "https://example.invalid";
fn page() -> Playground {
    Playground::mount(
        ROUTE,
        || true,
        ORIGIN,
        "https://EXAMPLE.invalid:443/base///?ignore#fragment",
        &[],
        &[],
    )
    .unwrap()
}
fn placeholder() -> String {
    ["synthetic", "placeholder"].join("-")
}
fn ready() -> Playground {
    let mut p = page();
    p.key_changed(&format!(" {} ", placeholder()));
    p
}
fn none(_: Request<'_>) -> Box<dyn FnOnce()> {
    panic!("unexpected transport")
}
fn begin(p: &mut Playground) -> u64 {
    let mut id = 0;
    p.run(false, 1., |r| {
        id = r.id;
        Box::new(|| {})
    });
    assert_ne!(id, 0);
    id
}
fn answer(p: &mut Playground, status: u16, text: &str) {
    let id = begin(p);
    p.complete(
        id,
        3.7,
        Some(Response {
            status,
            text,
            headers: &[],
        }),
    )
}
#[test]
fn guarded_route() {
    assert!(Playground::mount(ROUTE, || false, ORIGIN, ORIGIN, &[], &[]).is_none());
    assert!(Playground::mount("/developers/mcp", || true, ORIGIN, ORIGIN, &[], &[]).is_none());
    let p = Playground::mount(
        ROUTE,
        || true,
        ORIGIN,
        ORIGIN,
        &["getUsage", "getUsage"],
        &["mcp", "mcp"],
    )
    .unwrap();
    let h = p.render(0.);
    for text in [
        "List practices - GET",
        "Read usage and quota - GET",
        "List appointments - GET",
        "Get one appointment - GET",
        "aria-labelledby=\"pg-tab-curl\"",
        "tabindex=\"0\"",
        "type=\"password\"",
        "aria-live=\"polite\"",
        "disabled><span>Clear result</span>",
        "None required",
    ] {
        assert!(h.contains(text), "{text}")
    }
    assert_eq!(h.matches("role=\"tab\"").count(), 5);
    for attr in [
        "for",
        "aria-describedby",
        "aria-labelledby",
        "aria-controls",
    ] {
        for v in h.split(&format!("{attr}=\"")).skip(1) {
            for id in v.split('"').next().unwrap().split_whitespace() {
                assert_eq!(h.matches(&format!("id=\"{id}\"")).count(), 1)
            }
        }
    }
    let p = Playground::mount(ROUTE, || true, ORIGIN, ORIGIN, &["getUsage"], &["mcp"]).unwrap();
    assert!(p.example().unwrap().contains("get_usage"));
    assert!(p.render(0.).contains("MCP client config"));
}
#[test]
fn result_actions_keep_their_keyboard_and_pointer_states() {
    let mut p = ready();
    let idle = p.render(0.);
    assert!(idle.contains(r#"type="submit" aria-disabled="false""#));
    assert!(idle.contains(r#"data-action="clear" aria-disabled="true""#));
    assert!(idle.contains("pointer-events-none opacity-60"));
    assert!(idle.contains("yc-primary-button"));
    assert!(idle.contains(r#"height="18" width="18""#));
    assert!(idle.contains(r#"aria-hidden="true" height="12" width="12""#));
    begin(&mut p);
    let busy = p.render(2.);
    assert!(busy.contains(r#"type="submit" aria-disabled="true""#));
    assert!(busy.contains("disabled><span>Running...</span>"));
    assert!(busy.contains(r#"data-action="cancel" aria-disabled="false""#));
    assert!(!busy.contains(r#"data-action="clear""#));
    p.cancel();
    let cancelled = p.render(3.);
    assert!(cancelled.contains(r#"data-action="clear" aria-disabled="false""#));
    assert!(cancelled.contains("<span>Run</span>"));
    assert!(!cancelled.contains("pointer-events-none"));
    p.clear();
    assert_eq!(p.render(4.), idle);
}

#[test]
fn pinned_origin() {
    for u in [
        "",
        "file:///tmp",
        "https://else.invalid",
        "https://name@example.invalid",
        "//evil.invalid",
    ] {
        let mut p = Playground::mount(ROUTE, || true, ORIGIN, u, &[], &[]).unwrap();
        p.key_changed(&placeholder());
        p.run(false, 0., none);
        assert!(p.copy().is_none());
        assert!(p.render(0.).contains("no API address configured"))
    }
    let mut p = ready();
    p.select("getAppointment");
    p.edit("appointmentId", " //雪?#' ");
    p.edit("x-org-id", " demo ");
    p.run(false, 0., |r| {
        assert_eq!(
            r.url,
            "https://example.invalid/base/v1/developer/appointments/%2F%2F%E9%9B%AA%3F%23'"
        );
        assert_eq!(r.organisation, Some("demo"));
        assert_eq!(r.method, "GET");
        assert!(r.authorization == format!("Bearer {}", placeholder()));
        assert_eq!(
            (r.credentials, r.redirect, r.cache, r.referrer_policy),
            ("omit", "error", "no-store", "no-referrer")
        );
        Box::new(|| {})
    });
    assert!(p.render(0.).contains("Running..."))
}
#[test]
fn validation_and_drafts() {
    let mut p = page();
    p.select("listAppointments");
    p.edit("from", "bad");
    p.edit("status", "OTHER");
    p.edit("limit", "0");
    p.run(false, 0., none);
    let h = p.render(0.);
    for s in [
        "pg-key-hint pg-key-error",
        "pg-x-org-id-hint pg-x-org-id-error",
        "Practice (x-org-id) is required.",
        "Use an ISO",
        "Choose one of: REQUESTED",
        "from 1 to 100",
        "inputmode=\"numeric\"",
    ] {
        assert!(h.contains(s), "{s}")
    }
    p.key_changed(&placeholder());
    p.edit("x-org-id", "test");
    p.edit("status", "COMPLETED");
    p.edit("limit", "100");
    for d in [
        "2026-02-01T24:01",
        "2024-02-01T25:00",
        "2024-00-01T00:00",
        "2025-12-01T00:00+99:00",
        "2025-12-01T00:00+1",
        "2025-12-01T00:00:60Z",
        "2025-12-01T00:00:00.XZ",
    ] {
        p.edit("from", d);
        p.run(false, 0., none);
        assert!(p.render(0.).contains("Use an ISO"))
    }
    p.edit("from", "2026-01-01T24:00Z");
    p.edit("to", "2026-01-02T00:01:01.2+01:00");
    p.select("getAppointment");
    p.edit("appointmentId", "..");
    p.edit("x-org-id", "a\nb");
    p.run(false, 0., none);
    assert!(p.render(0.).contains("Invalid practice"));
    p.select("listAppointments");
    p.edit("unknown", "ignored");
    p.select("unknown");
    assert!(p.render(0.).contains("selected>COMPLETED"));
    begin(&mut p);
}
#[test]
fn clipboard_and_examples() {
    let mut p = ready();
    p.select("listAppointments");
    p.edit("x-org-id", "O'Neil <\">");
    p.edit("cursor", " A+B ~ ");
    p.edit("limit", "0x10");
    for (tab, needle) in [
        ("curl", r"O'\''Neil"),
        ("typescript", "process.env.YC_API_KEY"),
        ("python", "os.environ.get"),
        ("fixture", "Bearer <YC_API_KEY>"),
        ("mcp", "\"limit\": 16"),
    ] {
        p.tab(tab);
        let (id, text) = p.copy().unwrap();
        assert!(text.contains(needle));
        assert!(!text.contains(&placeholder()));
        if tab != "mcp" {
            assert!(text.contains("cursor=A%2BB+%7E"))
        }
        p.copied(id, false, 0.);
        assert!(!p.render(0.).contains(">Copied"));
        p.copied(id, true, 20.);
        assert!(p.render(1519.).contains(">Copied"));
        assert!(!p.render(1520.).contains(">Copied"));
        p.edit("limit", "16");
        p.copied(id, true, 30.);
        assert!(!p.render(31.).contains(">Copied"));
    }
    p.edit("limit", "bad");
    assert!(p.example().unwrap().contains("\"limit\": null"));
    p.tab("missing");
    p.edit("limit", "2.5");
    assert!(p.example().unwrap().contains("2.5"));
}
#[test]
fn abort_and_stale() {
    let calls = Rc::new(Cell::new(0));
    let mut p = ready();
    for i in 1..=3 {
        let c = calls.clone();
        p.run(false, 0., |r| {
            assert_eq!(r.id, i);
            Box::new(move || c.set(c.get() + 1))
        });
        p.run(false, 0., none);
        p.clear();
        assert!(p.render(1.).contains("Waiting for the API"));
        if i == 1 {
            p.cancel();
            assert!(p.render(1.).contains("Request cancelled"));
            assert_eq!(calls.get(), 1)
        }
        if i == 2 {
            p.complete(1, 1., None);
            assert!(p.render(2.).contains("Waiting for the API"));
            p.complete(2, 2., None);
            assert!(p.render(3.).contains("No response"));
            p.clear();
            assert!(!p.render(4.).contains("No response"))
        }
    }
    drop(p);
    assert_eq!(calls.get(), 2)
}
#[test]
fn discovery_and_page() {
    let mut p = ready();
    let id = begin(&mut p);
    p.select("listAppointments");
    p.complete(
        id,
        4.,
        Some(Response {
            status: 200,
            text: r#"{"data":[null,{},{"id":"org","name":"<practice>"},{"id":"fallback"}]}"#,
            headers: &[],
        }),
    );
    let h = p.render(4.);
    assert!(h.contains("list=\"pg-practices\""));
    assert!(h.contains("&lt;practice&gt;"));
    assert!(h.contains(">fallback</option>"));
    p.edit("x-org-id", "org");
    answer(&mut p, 200, r#"{"pagination":{"nextCursor":"a? b"}}"#);
    assert!(p.render(4.).contains("Load next page"));
    p.select("getUsage");
    p.run(true, 4., none);
    assert!(!p.render(4.).contains("Load next page"));
    p.select("listAppointments");
    p.run(true, 5., |r| {
        assert!(r.url.ends_with("?cursor=a%3F+b"));
        Box::new(|| {})
    });
    assert!(p.render(6.).contains("value=\"a? b\""));
}
#[test]
fn response_safety() {
    let mut p = ready();
    let id = begin(&mut p);
    let raw = format!(
        r#"{{"message":"{}","nested":[1,"<img>"]}}"#,
        placeholder().replace('-', r"\u002d")
    );
    p.select("getAppointment");
    p.key_changed("another-placeholder");
    p.edit("appointmentId", &placeholder());
    assert!(!p.example().unwrap().contains(&placeholder()));
    p.complete(
        id,
        2.6,
        Some(Response {
            status: 403,
            text: &raw,
            headers: &[
                ("x-amzn-requestid", "third"),
                ("x-correlation-id", "second"),
                ("X-Request-Id", "<first>"),
            ],
        }),
    );
    let h = p.render(4.);
    assert!(h.contains("&lt;first&gt;"));
    assert!(!h.contains("second"));
    assert!(h.contains("2 ms"));
    assert!(!h.contains(&placeholder()));
    assert!(h.contains("[redacted]"));
    p.edit("ignored", "hello");
    p.select("getAppointment");
    p.edit("appointmentId", "\"><script>");
    p.edit("x-org-id", "another-placeholder");
    assert!(!p.render(0.).contains("<script>"));
    assert!(!p.example().unwrap().contains("another-placeholder"));
    p.key_changed("<script>");
    assert!(!p.render(0.).contains("&lt;script&gt;"));
}
#[test]
fn errors_and_large_bodies() {
    let mut p = ready();
    for (code, s) in [
        (400, "rejected the inputs"),
        (401, "invalid, revoked"),
        (403, "membership"),
        (404, "Nothing with"),
        (429, "quota for"),
        (503, "(503)"),
        (418, "answered 418"),
    ] {
        answer(&mut p, code, r#"{"message":"<bad>"}"#);
        let h = p.render(4.);
        assert!(h.contains(s));
        assert!(h.contains("&lt;bad&gt;"));
        assert!(!h.contains("<bad>"))
    }
    let id = begin(&mut p);
    p.key_changed("");
    p.complete(
        id,
        4.,
        Some(Response {
            status: 401,
            headers: &[],
            text: &placeholder(),
        }),
    );
    assert!(!p.render(4.).contains(&placeholder()));
    p.key_changed(&placeholder());
    answer(&mut p, 204, "");
    assert!(!p.render(4.).contains("Response body"));
    answer(&mut p, 200, r#"{"z":true,"a":1}"#);
    assert!(
        p.render(4.)
            .contains("{\n  &quot;z&quot;: true,\n  &quot;a&quot;: 1\n}")
    );
    answer(&mut p, 200, &format!("{}finish", "💡".repeat(50000)));
    let h = p.render(4.);
    assert!(h.contains("100,000 of 100,006"));
    assert!(!h.contains("finish"));
    assert!(h.contains("💡</pre>"));
    assert_eq!(h.matches('💡').count(), 50000);
    answer(&mut p, 200, &format!("[{}1]", " ".repeat(400000)));
    assert!(p.render(4.).contains("400,003"));
}
