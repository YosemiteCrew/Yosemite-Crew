//! Synthetic consumer. The store is a private temporary file. The transport
//! exchanges newline-delimited JSON with a single fixed loopback listener.
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use yc_agent_runtime::{Code::*, *};

const LIMIT: Duration = Duration::from_secs(5);
const ID: &str = "private/part?x#☀%2F\\end";
const SEGMENT: &str = "private%2Fpart%3Fx%23%E2%98%80%252F%5Cend";
fn input() -> Value {
    json!({"appointmentId":"visit"})
}
fn context() -> Context {
    Context {
        organisation_id: "practice".into(),
        actor_id: "staff".into(),
        permissions: vec!["appointment:read".into()],
    }
}
fn complete(known: bool) -> Value {
    let section = if known {
        json!({"heading":"Visit","state":"known","body":"routine","sources":[source("1")]})
    } else {
        json!({"heading":"Visit","state":"unavailable","body":null,"sources":[]})
    };
    json!({"status":"completed","output":{"appointmentId":"visit","sections":[section]}})
}
fn source(version: &str) -> Source {
    Source {
        kind: "appointment".into(),
        id: "visit".into(),
        version: version.into(),
    }
}
fn action() -> Value {
    json!({"status":"requires_action","required_actions":[{"tool":"appointment.read","call_id":"a","arguments":input()}]})
}
fn config(addr: SocketAddr) -> Config {
    Config {
        provider: MANAGED.into(),
        base_url: format!("http://localhost:{}/api/", addr.port()),
        model: "synthetic".into(),
        required: vec!["provider-resume".into()],
        data_egress_acknowledged: true,
        max_tool_calls: 2,
        max_cost_usd: None,
    }
}

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "yc-brief-{}-{:?}",
            std::process::id(),
            thread::current().id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn file(&self) -> PathBuf {
        self.0.join("checkpoint.json")
    }
    fn read(&self) -> Value {
        serde_json::from_slice(&fs::read(self.file()).unwrap()).unwrap()
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_file(self.file()).ok();
        fs::remove_dir(&self.0).unwrap()
    }
}

#[derive(Default)]
struct Trace {
    events: Vec<Value>,
    reads: usize,
    writes: usize,
    fail_writes: usize,
    fail_refresh: bool,
}
struct Practice {
    file: PathBuf,
    trace: Arc<Mutex<Trace>>,
}
impl Product for Practice {
    fn new_run_id(&self) -> String {
        "run".into()
    }
    fn now(&self) -> String {
        "2026-09-22T00:00:00.000Z".into()
    }
    fn record(&self, e: Value) {
        self.trace.lock().unwrap().events.push(e)
    }
    fn save(&self, cp: &Checkpoint, ctx: &Context) -> Result<()> {
        let mut t = self.trace.lock().unwrap();
        t.writes += 1;
        if t.writes <= t.fail_writes {
            return Err(ProviderUnavailable.into());
        }
        let scoped = json!({"practice":ctx.organisation_id,"actor":ctx.actor_id,"checkpoint":cp});
        fs::write(&self.file, scoped.to_string()).map_err(|_| ProviderUnavailable.into())
    }
    fn load(&self, _: &str, ctx: &Context) -> Result<Option<Checkpoint>> {
        let bytes = fs::read(&self.file).map_err(|_| ProviderUnavailable)?;
        let mut stored: Value = serde_json::from_slice(&bytes).map_err(|_| ProviderUnavailable)?;
        if stored["practice"] != ctx.organisation_id || stored["actor"] != ctx.actor_id {
            return Err(PermissionDenied.into());
        }
        Ok(Some(
            serde_json::from_value(stored["checkpoint"].take()).map_err(|_| ProviderUnavailable)?,
        ))
    }
    fn refresh(&self, i: &Value, ctx: &Context) -> Result<Vec<Source>> {
        assert_eq!(i, &input());
        assert!(ctx.permissions.is_empty());
        if self.trace.lock().unwrap().fail_refresh {
            return Err(ProviderUnavailable.into());
        }
        Ok(vec![source("2")])
    }
    fn has_handler(&self, name: &str) -> bool {
        name == "appointment.read"
    }
    fn read(
        &self,
        _: &str,
        i: &Value,
        ctx: &Context,
    ) -> std::result::Result<ToolResult, ToolError> {
        assert_eq!(i, &input());
        assert_eq!(ctx.organisation_id, "practice");
        self.trace.lock().unwrap().reads += 1;
        Ok(ToolResult {
            data: json!("routine"),
            sources: vec![source("1")],
        })
    }
}

struct Local {
    addr: SocketAddr,
    timeout: Duration,
}
fn unavailable(_: std::io::Error) -> Error {
    transport_error(None)
}
impl Transport for Local {
    fn credential(&self) -> Result<String> {
        Ok("synthetic".into())
    }
    fn send(&self, r: Request) -> Result<Value> {
        let url = url::Url::parse(&r.path).unwrap();
        assert_eq!(
            url.origin().ascii_serialization(),
            format!("http://localhost:{}", self.addr.port())
        );
        assert!(url.query().is_none() && url.fragment().is_none());
        let mut stream = TcpStream::connect_timeout(&self.addr, LIMIT).map_err(unavailable)?;
        stream.set_write_timeout(Some(LIMIT)).unwrap();
        stream.set_read_timeout(Some(self.timeout)).unwrap();
        writeln!(stream, "{}", json!([r.method, url.path(), r.body])).map_err(unavailable)?;
        let mut reply = String::new();
        BufReader::new(stream)
            .read_line(&mut reply)
            .map_err(unavailable)?;
        serde_json::from_str(&reply).map_err(|_| transport_error(None))
    }
}

struct Server(TcpListener);
impl Server {
    fn new() -> Self {
        let s = TcpListener::bind("127.0.0.1:0").unwrap();
        s.set_nonblocking(true).unwrap();
        Self(s)
    }
    fn runtime(
        &self,
        store: &Scratch,
        t: &Arc<Mutex<Trace>>,
        timeout: Duration,
    ) -> Runtime<Practice> {
        let addr = self.0.local_addr().unwrap();
        Runtime::new(
            config(addr),
            Practice {
                file: store.file(),
                trace: t.clone(),
            },
            Local { addr, timeout },
        )
        .unwrap()
    }
    fn receive(&self, method: &str, path: &str) -> (TcpStream, Value) {
        let until = Instant::now() + LIMIT;
        let mut stream = loop {
            match self.0.accept() {
                Ok((stream, _)) => break stream,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < until => {
                    thread::sleep(Duration::from_millis(1))
                }
                Err(e) => panic!("expected {method} {path}: {e}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        stream.set_read_timeout(Some(LIMIT)).unwrap();
        stream.set_write_timeout(Some(LIMIT)).unwrap();
        let mut line = String::new();
        BufReader::new(&mut stream).read_line(&mut line).unwrap();
        let req: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(req[0], method);
        assert_eq!(req[1], path);
        (stream, req[2].clone())
    }
    fn open(&self) {
        let (s, body) = self.receive("POST", "/api/v1/sessions");
        assert_eq!(body["workflow"], WORKFLOW);
        reply(s, json!({"session_id":ID}));
    }
    fn turn(&self) -> (TcpStream, Value) {
        self.receive("POST", &format!("/api/v1/sessions/{SEGMENT}/advance"))
    }
}
fn reply(mut s: TcpStream, v: Value) {
    writeln!(s, "{v}").unwrap()
}

#[test]
fn restart_reloads_only_scoped_state_and_rechecks_grants() {
    let store = Scratch::new();
    let server = Server::new();
    for restart in [false, true] {
        let trace = Arc::new(Mutex::new(Trace::default()));
        let rt = server.runtime(&store, &trace, LIMIT);
        let mut ctx = context();
        if restart {
            ctx.permissions.clear();
            for other in [
                Context {
                    actor_id: "other".into(),
                    ..context()
                },
                Context {
                    organisation_id: "other".into(),
                    ..context()
                },
            ] {
                assert_eq!(rt.resume("run", &other).unwrap_err().code, PermissionDenied);
            }
            assert!(trace.lock().unwrap().events.is_empty());
        }
        let record = thread::scope(|s| {
            let job = s.spawn(|| {
                if restart {
                    rt.resume("run", &ctx)
                } else {
                    rt.start(input(), &ctx)
                }
            });
            server.open();
            let (socket, body) = server.turn();
            assert_eq!(body, json!({"input":input()}));
            if restart {
                assert_eq!(store.read()["checkpoint"]["sources"], json!([source("2")]));
            }
            reply(socket, action());
            let (socket, body) = server.turn();
            let expected = if restart {
                json!({"call_id":"a","error":"permission-denied"})
            } else {
                json!({"call_id":"a","output":"routine"})
            };
            assert_eq!(body["tool_results"], json!([expected]));
            reply(socket, complete(!restart));
            job.join().unwrap().unwrap()
        });
        let t = trace.lock().unwrap();
        assert_eq!(t.reads, usize::from(!restart));
        assert_eq!(
            t.events[2]["decision"],
            if restart { "denied" } else { "allowed" }
        );
        assert_eq!(t.events.last().unwrap()["type"], "run-completed");
        assert!(t.events.iter().all(|e| e["runId"] == "run"));
        let stored = store.read();
        assert_eq!(
            stored["checkpoint"]["sources"],
            json!([source(if restart { "2" } else { "1" })])
        );
        assert_eq!(
            json!(record)["result"]["sections"][0]["state"],
            if restart { "unavailable" } else { "known" }
        );
        let public = json!([record, t.events, stored]).to_string();
        assert!(!public.contains("private") && !public.contains("synthetic"));
    }
}

#[test]
fn remote_cancel_precedes_late_completion() {
    let store = Scratch::new();
    let server = Server::new();
    let trace = Arc::new(Mutex::new(Trace::default()));
    let rt = server.runtime(&store, &trace, LIMIT);
    thread::scope(|s| {
        let job = s.spawn(|| rt.start(input(), &context()));
        server.open();
        let (pending, _) = server.turn();
        let cancel = s.spawn(|| rt.cancel("run"));
        let (delete, body) = server.receive("DELETE", &format!("/api/v1/sessions/{SEGMENT}"));
        assert!(body.is_null());
        reply(delete, json!({}));
        cancel.join().unwrap().unwrap();
        reply(pending, complete(false));
        let record = job.join().unwrap().unwrap();
        assert_eq!(record.error_code, Some(Cancelled));
        assert!(record.result.is_none());
    });
    let t = trace.lock().unwrap();
    assert_eq!(t.events.len(), 2);
    assert_eq!(t.events[1]["type"], "run-cancelled");
    assert_eq!(store.read()["checkpoint"]["runId"], "run");
}

#[test]
fn stalled_turn_fails_without_disclosing_provider_state() {
    let store = Scratch::new();
    let server = Server::new();
    let trace = Arc::new(Mutex::new(Trace::default()));
    let rt = server.runtime(&store, &trace, Duration::from_millis(300));
    thread::scope(|s| {
        let job = s.spawn(|| rt.start(input(), &context()));
        server.open();
        let (_pending, _) = server.turn();
        let record = job.join().unwrap().unwrap();
        assert_eq!(record.error_code, Some(ProviderUnavailable));
        assert_eq!(record.status, "failed");
        assert!(
            !json!([record, store.read()])
                .to_string()
                .contains("private")
        );
    });
    assert_eq!(
        trace.lock().unwrap().events[1]["code"],
        "provider-unavailable"
    );
}

#[test]
fn failed_completion_save_retries_as_failure_and_resume_fails_closed() {
    let store = Scratch::new();
    let server = Server::new();
    let trace = Arc::new(Mutex::new(Trace {
        fail_writes: 1,
        ..Trace::default()
    }));
    let rt = server.runtime(&store, &trace, LIMIT);
    thread::scope(|s| {
        let job = s.spawn(|| rt.start(input(), &context()));
        server.open();
        reply(server.turn().0, complete(false));
        let r = job.join().unwrap().unwrap();
        assert_eq!(r.error_code, Some(ProviderUnavailable));
        assert!(r.result.is_none());
    });
    let mut ctx = context();
    ctx.permissions.clear();
    {
        let mut t = trace.lock().unwrap();
        assert_eq!(t.writes, 2);
        assert_eq!(t.events[1]["type"], "run-failed");
        t.fail_refresh = true;
    }
    assert_eq!(
        rt.resume("run", &ctx).unwrap_err().code,
        ProviderUnavailable
    );
    {
        let mut t = trace.lock().unwrap();
        assert_eq!(t.writes, 2);
        t.fail_refresh = false;
        t.fail_writes = 3;
    }
    assert_eq!(
        rt.resume("run", &ctx).unwrap_err().code,
        ProviderUnavailable
    );
    fs::write(store.file(), b"invalid checkpoint").unwrap();
    assert_eq!(
        rt.resume("run", &ctx).unwrap_err().code,
        ProviderUnavailable
    );
    let t = trace.lock().unwrap();
    assert_eq!((t.writes, t.events.len()), (3, 2));
    assert!(server.0.accept().is_err());
}
