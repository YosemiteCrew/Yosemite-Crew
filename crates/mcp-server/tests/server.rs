use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(8);

fn command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_yc-mcp"));
    command
        .env_remove("YC_API_KEY")
        .env_remove("YC_API_BASE_URL")
        .env("NO_PROXY", "127.0.0.1")
        .env("no_proxy", "127.0.0.1");
    command
}

struct Session {
    child: Child,
    replies: Receiver<Value>,
    listener: TcpListener,
    info: Value,
}

impl Session {
    fn open() -> Self {
        Self::with_version("2025-11-25")
    }

    fn with_version(version: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}/practice/", listener.local_addr().unwrap());
        let mut child = command()
            .env("YC_API_KEY", "synthetic")
            .env("YC_API_BASE_URL", base)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (sender, replies) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let message = serde_json::from_str(&line.unwrap()).unwrap();
                if sender.send(message).is_err() {
                    break;
                }
            }
        });
        let mut session = Self {
            child,
            replies,
            listener,
            info: Value::Null,
        };
        session.send(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":version,"capabilities":{},"clientInfo":{"name":"fixture","version":"1"}
        }}));
        session.info = session.receive(1);
        session.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
        session
    }

    fn send(&mut self, message: Value) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{message}").unwrap();
    }

    fn receive(&self, id: u32) -> Value {
        let message = self.replies.recv_timeout(WAIT).unwrap();
        assert_eq!(message["jsonrpc"], "2.0");
        assert_eq!(message["id"], id);
        assert!(message.get("error").is_none(), "{message}");
        message["result"].clone()
    }

    fn call(&mut self, name: &str, arguments: Value) {
        self.send(json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":name,"arguments":arguments}}));
    }

    fn answer(&self, status: u16, body: &str) -> String {
        let start = Instant::now();
        let mut stream = loop {
            match self.listener.accept() {
                Ok((stream, _)) => break stream,
                Err(err)
                    if err.kind() == std::io::ErrorKind::WouldBlock && start.elapsed() < WAIT =>
                {
                    thread::sleep(Duration::from_millis(5))
                }
                Err(err) => panic!("missing request: {err} {:?}", self.replies.try_recv()),
            }
        };
        stream.set_read_timeout(Some(WAIT)).unwrap();
        let request = BufReader::new(&stream)
            .lines()
            .map(Result::unwrap)
            .take_while(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(request.contains("\nauthorization: Bearer synthetic\n"));
        assert!(request.contains("content-type: application/json"));
        write!(stream, "HTTP/1.1 {status} Synthetic\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
        request
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.child.stdin.take();
        let start = Instant::now();
        while start.elapsed() < WAIT {
            if let Ok(Some(status)) = self.child.try_wait() {
                if !thread::panicking() {
                    assert!(status.success(), "MCP server exited with {status}");
                }
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        if !thread::panicking() {
            panic!("MCP server did not stop after the input stream closed");
        }
    }
}

fn message(result: &Value) -> &str {
    assert_eq!(result["isError"], true, "{result}");
    result["content"][0]["text"].as_str().unwrap()
}

#[test]
fn older_clients_keep_their_protocol_and_unknown_dates_get_the_latest_handshake() {
    for version in ["2024-10-07", "2024-11-05", "2025-03-26", "2025-06-18"] {
        let session = Session::with_version(version);
        assert_eq!(session.info["protocolVersion"], version);
    }
    let unknown = Session::with_version("2099-01-01");
    assert_eq!(unknown.info["protocolVersion"], "2025-11-25");
}

#[test]
fn discovery_preserves_the_protocol_and_complete_tool_schemas() {
    let mut session = Session::open();
    assert_eq!(
        session.info["serverInfo"],
        json!({"name":"yosemite-crew","version":"0.1.0"})
    );
    assert_eq!(
        session.info["capabilities"],
        json!({"tools":{"listChanged":true}})
    );
    assert_eq!(session.info["protocolVersion"], "2025-11-25");
    session.send(json!({"jsonrpc":"2.0","method":"tools/list","id":3,"params":{}}));
    let tools: Value = serde_json::from_str(include_str!("../tools.json")).unwrap();
    assert_eq!(session.receive(3), json!({"tools":tools}));
    session.send(json!({"jsonrpc":"2.0","id":4,"method":"ping"}));
    assert_eq!(session.receive(4), json!({}));
}

#[test]
fn practice_list_and_usage_are_independent_of_the_selected_practice() {
    let mut session = Session::open();
    for (name, path, body, text) in [
        (
            "list_organizations",
            "organizations",
            r#"{"data":[{"id":"test"}],"next":null}"#,
            "{\n  \"data\": [\n    {\n      \"id\": \"test\"\n    }\n  ],\n  \"next\": null\n}",
        ),
        (
            "get_usage",
            "usage",
            r#"{"used":0.0,"12":1,"1":1e-7,"extra":[]}"#,
            "{\n  \"1\": 1e-7,\n  \"12\": 1,\n  \"used\": 0,\n  \"extra\": []\n}",
        ),
        ("get_usage", "usage", "null", "null"),
        ("get_usage", "usage", "plain", "\"plain\""),
    ] {
        session.call(name, json!({"organisationId":"test","unused":true}));
        let request = session.answer(200, body);
        assert!(request.starts_with(&format!("GET /practice/v1/developer/{path} HTTP/1.1\n")));
        assert!(!request.contains("x-org-id"));
        assert_eq!(
            session.receive(2),
            json!({"content":[{"type":"text","text":text}]})
        );
    }
}

#[test]
fn listing_passes_only_supplied_filters_in_order_and_keeps_scope_per_call() {
    let mut session = Session::open();
    session.call(
        "list_appointments",
        json!({
            "organisationId":"practice-a","cursor":"a+b=c /","limit":100,"status":"NO_SHOW",
            "from":"2026-10-01","to":"2026-10-10","unexpected":"unrelated"
        }),
    );
    let request = session.answer(200, "[1,2]");
    assert!(request.starts_with("GET /practice/v1/developer/appointments?from=2026-10-01&to=2026-10-10&status=NO_SHOW&limit=100&cursor=a%2Bb%3Dc+%2F HTTP/1.1\n"),"{request}");
    assert!(request.contains("x-org-id: practice-a"));
    assert_eq!(session.receive(2)["content"][0]["text"], "[\n  1,\n  2\n]");
    session.call("list_appointments", json!({"organisationId":"practice-b"}));
    let request = session.answer(200, "[]");
    assert!(request.starts_with("GET /practice/v1/developer/appointments HTTP/1.1\n"));
    assert!(request.contains("x-org-id: practice-b"));
    assert!(!request.contains("practice-a"));
    assert_eq!(session.receive(2)["content"][0]["text"], "[]");
}

#[test]
fn appointment_query_keeps_iso_offsets_and_opaque_cursors() {
    let mut session = Session::open();
    session.call(
        "list_appointments",
        json!({
            "organisationId":"practice",
            "from":"2026-03-01T00:00:00.000Z",
            "to":"2026-03-10T00:00:00+05:45",
            "limit":20,
            "cursor":"a+b=? /:,$@~()*![]☀&limit=1#%20"
        }),
    );
    let request = session.answer(200, "[]");
    assert_eq!(
        request.lines().next().unwrap(),
        concat!(
            "GET /practice/v1/developer/appointments?",
            "from=2026-03-01T00:00:00.000Z&to=2026-03-10T00:00:00%2B05:45&limit=20",
            "&cursor=a%2Bb%3D%3F+%2F:,$%40~()*!%5B%5D%E2%98%80%26limit%3D1%23%2520 HTTP/1.1"
        )
    );
    assert_eq!(session.receive(2)["content"][0]["text"], "[]");
}

#[test]
fn response_decoding_removes_one_leading_byte_order_mark_before_reading_the_envelope() {
    let mut session = Session::open();
    for (body, expected) in [
        (
            "\u{feff}{\"appointments\":1}",
            "{\n  \"appointments\": 1\n}",
        ),
        ("\u{feff}plain", "\"plain\""),
        ("\u{feff}\u{feff}plain", "\"\u{feff}plain\""),
        ("prefix\u{feff}text", "\"prefix\u{feff}text\""),
    ] {
        session.call("get_usage", json!({}));
        session.answer(200, body);
        assert_eq!(session.receive(2)["content"][0]["text"], expected);
    }
    session.call("get_usage", json!({}));
    session.answer(404, "\u{feff}{\"message\":\"missing visit\"}");
    assert!(message(&session.receive(2)).starts_with("missing visit Not found."));
}

#[test]
fn appointment_ids_stay_in_one_segment_and_bad_identifiers_do_not_reach_the_api() {
    let mut session = Session::open();
    session.call(
        "get_appointment",
        json!({"organisationId":"practice","appointmentId":"../visit?x=☀#%"}),
    );
    let request = session.answer(200, "{}");
    assert!(
        request.starts_with(
            "GET /practice/v1/developer/appointments/..%2Fvisit%3Fx%3D%E2%98%80%23%25 HTTP/1.1\n"
        ),
        "{request}"
    );
    assert!(request.contains("x-org-id: practice"));
    assert_eq!(session.receive(2)["content"][0]["text"], "{}");
    for id in ["..", "."] {
        session.call(
            "get_appointment",
            json!({"organisationId":"practice","appointmentId":id}),
        );
        assert_eq!(message(&session.receive(2)), "Invalid appointment id.");
    }
    session.call(
        "get_appointment",
        json!({"organisationId":"org\r\nother","appointmentId":"a"}),
    );
    assert_eq!(message(&session.receive(2)), "Invalid organisation id.");
    assert!(session.listener.accept().is_err());
}

#[test]
fn validation_collects_issues_in_schema_order_without_sending_a_request() {
    let mut session = Session::open();
    session.call("get_appointment", json!({}));
    assert_eq!(
        message(&session.receive(2)),
        "MCP error -32602: Input validation error: Invalid arguments for tool get_appointment: Invalid input: expected string, received undefined at organisationId\nInvalid input: expected string, received undefined at appointmentId"
    );
    session.call(
        "list_appointments",
        json!({"organisationId":false,"from":null,"to":{},"cursor":[],"status":"OTHER","limit":0}),
    );
    let error = session.receive(2);
    let lines = message(&error).lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 7);
    assert!(lines[0].ends_with("received boolean at organisationId"));
    assert_eq!(
        lines[1],
        "Invalid input: expected string, received null at from"
    );
    assert!(lines[2].ends_with("received object at to"));
    assert!(lines[3].contains("\"REQUESTED\"|\"UPCOMING\""));
    assert!(lines[4].ends_with(">=1 at limit"));
    assert!(lines[5].ends_with("received array at cursor"));
    assert!(lines[6].ends_with(">=1 items at cursor"));
    for (limit, detail) in [
        (json!(1.5), "expected int, received number"),
        (json!("1"), "received string"),
        (json!(101), "<=100"),
    ] {
        session.call(
            "list_appointments",
            json!({"organisationId":"","limit":limit,"cursor":1}),
        );
        let result = session.receive(2);
        let text = message(&result);
        assert!(
            text.contains(">=1 characters at organisationId")
                && text.contains(detail)
                && text.ends_with("received number at cursor"),
            "{text}"
        );
    }
    session.call("unknown", json!({}));
    assert_eq!(
        message(&session.receive(2)),
        "MCP error -32602: Tool unknown not found"
    );
    assert!(session.listener.accept().is_err());
}

#[test]
fn status_and_envelope_determine_actionable_errors_without_aborting_the_session() {
    let mut session = Session::open();
    for (status, detail) in [
        (401, "YC_API_KEY"),
        (403, "not an active member"),
        (404, "does not distinguish"),
        (429, "monthly quota"),
        (418, "unavailable"),
    ] {
        session.call("get_usage", json!({}));
        session.answer(status, r#"{"message":"unavailable"}"#);
        let result = session.receive(2);
        let text = message(&result);
        assert!(
            text.starts_with("unavailable")
                && text.contains(detail)
                && !text.contains("appointments:read")
        );
    }
    session.call("list_appointments", json!({"organisationId":"practice"}));
    session.answer(403, r#"{"code":"denied","message":"Unavailable"}"#);
    let result = session.receive(2);
    assert!(message(&result).ends_with("This tool needs the \"appointments:read\" scope."));
    session.call("get_usage", json!({}));
    session.answer(500, "not JSON");
    assert_eq!(
        message(&session.receive(2)),
        "Request failed with HTTP 500."
    );
    session.call("get_usage", json!({}));
    session.answer(200, "true");
    assert_eq!(session.receive(2)["content"][0]["text"], "true");
}

#[test]
fn remote_practices_require_https_and_local_development_still_starts() {
    for (url, expected) in [
        ("http://example.invalid", "Use an HTTPS address"),
        (
            "https://example.invalid",
            "Unable to initialize the MCP connection",
        ),
        (
            "http://localhost",
            "Unable to initialize the MCP connection",
        ),
        ("http://[::1]", "Unable to initialize the MCP connection"),
        ("file:///practice", "Check YC_API_BASE_URL"),
    ] {
        let result = command()
            .env("YC_API_KEY", "synthetic")
            .env("YC_API_BASE_URL", url)
            .output()
            .unwrap();
        assert!(!result.status.success());
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(error.contains(expected), "{url}: {error}");
        assert!(!error.contains("synthetic"));
    }
}

#[test]
fn configuration_and_transport_failures_are_reported_without_echoing_credentials() {
    let closed = command().env("YC_API_KEY", "synthetic").output().unwrap();
    assert!(!closed.status.success());
    assert!(
        String::from_utf8_lossy(&closed.stderr).contains("Unable to initialize the MCP connection")
    );
    for key in [None, Some(""), Some("synthetic\ninvalid")] {
        let mut cmd = command();
        if let Some(key) = key {
            cmd.env("YC_API_KEY", key);
        }
        let result = cmd.output().unwrap();
        assert!(!result.status.success());
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            error.contains("YC_API_KEY environment variable is required")
                && !error.contains("synthetic")
        );
    }
    for url in [
        "invalid",
        "http://example.invalid",
        "https://example.invalid/?extra",
    ] {
        let result = command()
            .env("YC_API_KEY", "synthetic")
            .env("YC_API_BASE_URL", url)
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("YC_API_BASE_URL"));
    }
    let mut session = Session::open();
    session.call("list_organizations", json!({}));
    let start = Instant::now();
    loop {
        if let Ok((stream, _)) = session.listener.accept() {
            drop(stream);
            break;
        }
        assert!(start.elapsed() < WAIT);
        thread::sleep(Duration::from_millis(5));
    }
    let result = session.receive(2);
    assert!(
        message(&result).contains("Could not reach") && !message(&result).contains("synthetic")
    );
}
