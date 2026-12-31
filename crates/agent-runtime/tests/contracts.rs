use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};
use yc_agent_runtime::{Code::*, *};

// Captured by running both original provider scripts and runtime with the
// same appointment, first with both permissions, then with appointment only.
fn fixture() -> Value {
    serde_json::from_str(include_str!("fixture.json")).unwrap()
}
fn ctx() -> Context {
    Context {
        organisation_id: "org-synthetic".into(),
        actor_id: "staff-synthetic".into(),
        permissions: vec!["appointment:read".into(), "patient:read".into()],
    }
}
fn config(name: &str) -> Config {
    Config {
        provider: name.into(),
        base_url: "https://execution.invalid".into(),
        model: "synthetic-model-1".into(),
        required: vec!["tool-calls".into(), "structured-output".into()],
        data_egress_acknowledged: true,
        max_tool_calls: 4,
        max_cost_usd: None,
    }
}
fn input() -> Value {
    json!({"appointmentId":"appt-synthetic-1"})
}
fn document() -> Value {
    fixture()["cases"][0]["records"][0]["result"].clone()
}
fn done() -> Value {
    json!({"completion":{"kind":"final","document":document()}})
}
fn session() -> Value {
    json!({"session_id":"sess-synthetic"})
}
fn ask(name: &str) -> Value {
    json!({"completion":{"kind":"tool_request","tool_id":name,"fields":input()}})
}

#[derive(Default)]
struct Log {
    requests: Vec<Value>,
    replies: VecDeque<Result<Value>>,
    events: Vec<Value>,
    saved: Vec<Checkpoint>,
    reads: Vec<String>,
    credentials: usize,
    expired: bool,
    missing: bool,
    broken: bool,
}
#[derive(Default, Clone)]
struct Host(Arc<Mutex<Log>>);
impl Host {
    fn queue(&self, values: impl IntoIterator<Item = Value>) {
        self.0
            .lock()
            .unwrap()
            .replies
            .extend(values.into_iter().map(Ok))
    }
    fn runtime(&self, c: Config) -> Runtime<Self> {
        Runtime::new(c, self.clone(), self.clone()).unwrap()
    }
}
impl Transport for Host {
    fn credential(&self) -> Result<String> {
        let mut log = self.0.lock().unwrap();
        log.credentials += 1;
        if log.expired {
            return Err(transport_error(Some(401)));
        }
        Ok("a fictional stand-in, not a provider token".into())
    }
    fn send(&self, r: Request) -> Result<Value> {
        let mut log = self.0.lock().unwrap();
        log.requests
            .push(json!({"method":r.method,"path":r.path,"headers":r.headers,"body":r.body}));
        log.replies
            .pop_front()
            .expect("unexpected provider request")
    }
}
impl Product for Host {
    fn now(&self) -> String {
        "2026-09-22T00:00:00.000Z".into()
    }
    fn new_run_id(&self) -> String {
        "run-1".into()
    }
    fn record(&self, e: Value) {
        self.0.lock().unwrap().events.push(e)
    }
    fn save(&self, cp: &Checkpoint, _: &Context) -> Result<()> {
        self.0.lock().unwrap().saved.push(cp.clone());
        Ok(())
    }
    fn load(&self, _: &str, _: &Context) -> Result<Option<Checkpoint>> {
        Ok(self.0.lock().unwrap().saved.last().cloned())
    }
    fn refresh(&self, i: &Value, c: &Context) -> Result<Vec<Source>> {
        assert_eq!(i, &input());
        if c.organisation_id != "org-synthetic" {
            return Err(PermissionDenied.into());
        }
        Ok(vec![Source {
            kind: "appointment".into(),
            id: "appt-synthetic-1".into(),
            version: "v4".into(),
        }])
    }
    fn has_handler(&self, _: &str) -> bool {
        !self.0.lock().unwrap().missing
    }
    fn read(
        &self,
        name: &str,
        i: &Value,
        c: &Context,
    ) -> std::result::Result<ToolResult, ToolError> {
        let mut log = self.0.lock().unwrap();
        log.reads.push(name.into());
        assert_eq!(c.actor_id, "staff-synthetic");
        if log.broken {
            assert_eq!(i, &json!({}));
            return Err(ToolError::Failed);
        }
        assert_eq!(i, &input());
        let f = fixture();
        let (key, index) = match name {
            "appointment.read" => ("appointment", 0),
            "patient.history.read" => ("history", 1),
            _ => panic!("undeclared tool executed"),
        };
        Ok(ToolResult {
            data: f[key].clone(),
            sources: vec![serde_json::from_value(f["sources"][index].clone()).unwrap()],
        })
    }
}

#[test]
fn parity_and_refresh() {
    for case in fixture()["cases"].as_array().unwrap() {
        let h = Host::default();
        let wire = case["wire"].as_array().unwrap();
        h.queue(wire.iter().map(|v| v[1].clone()));
        let rt = h.runtime(config(case["name"].as_str().unwrap()));
        let first = rt.start(input(), &ctx()).unwrap();
        let mut narrower = ctx();
        narrower.permissions.pop();
        let second = rt.resume("run-1", &narrower).unwrap();
        let l = h.0.lock().unwrap();
        assert_eq!(json!([first, second]), case["records"]);
        assert_eq!(json!(l.events), case["events"]);
        assert_eq!(json!([l.saved[0], l.saved[2]]), case["checkpoints"]);
        assert_eq!(l.saved[1].sources.len(), 1);
        assert_eq!(l.saved[1].sources[0].version, "v4");
        assert_eq!(
            l.reads,
            [
                "appointment.read",
                "patient.history.read",
                "appointment.read"
            ]
        );
        assert_eq!(
            l.requests,
            wire.iter().map(|v| v[0].clone()).collect::<Vec<_>>()
        );
        assert_eq!(l.credentials, wire.len());
        assert!(l.replies.is_empty());
    }
}

#[test]
fn selection_and_consent() {
    let h = Host::default();
    let invalid = |c| {
        assert_eq!(
            Runtime::new(c, h.clone(), h.clone()).err().unwrap().code,
            ConfigurationInvalid
        )
    };
    for name in [" ", "unsupported"] {
        invalid(config(name))
    }
    for url in [
        "not a url",
        "http://example.invalid",
        "http://localhost.example",
        "http://127.0.0.1",
    ] {
        invalid(Config {
            base_url: url.into(),
            ..config(MODEL)
        })
    }
    invalid(Config {
        model: " ".into(),
        ..config(MODEL)
    });
    invalid(Config {
        data_egress_acknowledged: false,
        ..config(MODEL)
    });
    invalid(Config {
        max_tool_calls: 0,
        ..config(MODEL)
    });
    let require = |name| Config {
        base_url: "http://localhost:9000".into(),
        required: vec!["provider-resume".into()],
        ..config(name)
    };
    assert_eq!(
        Runtime::new(require(MODEL), h.clone(), h.clone())
            .err()
            .unwrap()
            .code,
        CapabilityUnsupported
    );
    h.runtime(require(MANAGED));
    assert_eq!(h.0.lock().unwrap().credentials, 0)
}

#[test]
fn clinical_contract() {
    for bad in [
        json!("none"),
        json!([]),
        json!({}),
        json!({"appointmentId":"x","sections":[]}),
    ] {
        assert_eq!(validate(bad).unwrap_err().code, MalformedOutput);
    }
    let mut doc = document();
    doc["appointmentId"] = json!(" ");
    assert!(validate(doc).is_err());
    for (key, val) in [
        ("heading", json!("  ")),
        ("body", json!(42)),
        ("state", json!("maybe")),
        ("sources", json!([])),
        ("sources", json!([{}])),
        ("sources", json!([["a", "b", "c"]])),
        ("sources", json!(null)),
    ] {
        let mut doc = document();
        doc["sections"][0][key] = val;
        assert_eq!(validate(doc).unwrap_err().code, MalformedOutput)
    }
    let mut doc = document();
    doc["sections"][0].as_object_mut().unwrap().remove("body");
    assert!(validate(doc).is_err());
    for state in ["unknown", "unavailable", "not-applicable"] {
        let mut doc = document();
        doc["sections"][0] = json!({"heading":"Gap","body":null,"state":state,"sources":[]});
        assert_eq!(json!(validate(doc.clone()).unwrap()), doc)
    }
}

fn failure(c: Config, values: Vec<Value>, code: Code) -> Host {
    let h = Host::default();
    h.queue(values);
    let r = h.runtime(c).start(input(), &ctx()).unwrap();
    assert_eq!(r.error_code, Some(code));
    assert!(r.result.is_none());
    let l = h.0.lock().unwrap();
    assert_eq!(l.saved.len(), 1);
    assert_eq!(l.events.last().unwrap()["code"], json!(code));
    drop(l);
    h
}

#[test]
fn malformed_and_outages() {
    failure(config(MANAGED), vec![json!({})], MalformedOutput);
    for bad in [
        json!({}),
        json!({"status":"bogus"}),
        json!({"status":"requires_action"}),
        json!({"status":"requires_action","required_actions":[{"tool":"appointment.read","call_id":"1","arguments":input()},{"call_id":"2"}]}),
    ] {
        let h = failure(config(MANAGED), vec![session(), bad], MalformedOutput);
        assert!(h.0.lock().unwrap().reads.is_empty())
    }
    for bad in [
        json!({}),
        json!({"completion":{"kind":"unknown"}}),
        json!({"completion":{"kind":"tool_request"}}),
        json!({"completion":{"kind":"final","document":[]}}),
    ] {
        failure(config(MODEL), vec![bad], MalformedOutput);
    }
    for (wire, expected) in [
        ("expired_token", CredentialExpired),
        ("revoked_token", CredentialRevoked),
        ("other", ProviderUnavailable),
    ] {
        let h = failure(
            config(MANAGED),
            vec![
                session(),
                json!({"status":"failed","error":{"code":wire,"message":"private diagnostic"}}),
            ],
            expected,
        );
        assert!(
            !json!(h.0.lock().unwrap().events)
                .to_string()
                .contains("private diagnostic")
        );
    }
    failure(
        config(MODEL),
        vec![json!({"completion":{"kind":"refusal"}})],
        ProviderUnavailable,
    );
    for (status, code) in [
        (Some(401), CredentialExpired),
        (Some(403), CredentialRevoked),
        (None, ProviderUnavailable),
        (Some(503), ProviderUnavailable),
    ] {
        let err = transport_error(status);
        assert_eq!(err.retryable, code == ProviderUnavailable);
        for name in [MODEL, MANAGED] {
            let h = Host::default();
            h.0.lock().unwrap().replies.push_back(Err(err));
            assert_eq!(
                h.runtime(config(name))
                    .start(input(), &ctx())
                    .unwrap()
                    .error_code,
                Some(code)
            );
        }
    }
    let h = Host::default();
    h.0.lock().unwrap().expired = true;
    assert_eq!(
        h.runtime(config(MODEL))
            .start(input(), &ctx())
            .unwrap()
            .error_code,
        Some(CredentialExpired)
    );
    assert!(h.0.lock().unwrap().requests.is_empty())
}

#[test]
fn limits_and_turns() {
    for name in [MODEL, MANAGED] {
        let managed = name == MANAGED;
        let mut responses = if managed { vec![session()] } else { vec![] };
        let request = if managed {
            json!({"status":"requires_action","required_actions":[{"call_id":"1","tool":"appointment.read","arguments":input()}]})
        } else {
            ask("appointment.read")
        };
        responses.extend([request.clone(), request]);
        let h = failure(
            Config {
                max_tool_calls: 1,
                ..config(name)
            },
            responses,
            BudgetExceeded,
        );
        assert_eq!(h.0.lock().unwrap().reads.len(), 1);
        let looping = if managed {
            let mut v = vec![session()];
            v.extend(vec![json!({"status":"in_progress"}); 12]);
            v
        } else {
            vec![ask("unknown"); 12]
        };
        let h = failure(config(name), looping, ProviderUnavailable);
        assert_eq!(
            h.0.lock().unwrap().requests.len(),
            if managed { 13 } else { 12 }
        );
        let paid = if managed {
            vec![
                session(),
                json!({"status":"completed","output":document(),"usage":{"cost_usd":1}}),
            ]
        } else {
            vec![json!({"completion":{"kind":"final","document":document()},"spend":{"usd":1}})]
        };
        failure(
            Config {
                max_cost_usd: Some(0.99),
                ..config(name)
            },
            paid.clone(),
            BudgetExceeded,
        );
        let h = Host::default();
        h.queue(paid);
        assert_eq!(
            h.runtime(Config {
                max_cost_usd: Some(1.),
                ..config(name)
            })
            .start(input(), &ctx())
            .unwrap()
            .status,
            "completed"
        );
    }
}

#[test]
fn refusals_and_stale_state() {
    let h = Host::default();
    let rt = h.runtime(config(MODEL));
    assert_eq!(rt.cancel("missing").unwrap_err().code, UnknownRun);
    assert_eq!(rt.resume("missing", &ctx()).unwrap_err().code, UnknownRun);
    h.0.lock().unwrap().missing = true;
    h.queue([ask("appointment.read"), ask("private.read"), done()]);
    rt.start(input(), &ctx()).unwrap();
    assert_eq!(
        rt.start(input(), &ctx()).unwrap_err().code,
        ConfigurationInvalid
    );
    assert_eq!(rt.resume("other", &ctx()).unwrap_err().code, UnknownRun);
    assert_eq!(
        rt.resume(
            "run-1",
            &Context {
                organisation_id: "other".into(),
                ..ctx()
            }
        )
        .unwrap_err()
        .code,
        PermissionDenied
    );
    {
        let mut l = h.0.lock().unwrap();
        assert!(l.reads.is_empty());
        assert_eq!(
            l.requests[2]["body"]["transcript"][0]["text"],
            "appointment.read!permission-denied"
        );
        assert_eq!(
            l.requests[2]["body"]["transcript"][1]["text"],
            "private.read!permission-denied"
        );
        l.missing = false;
        l.broken = true;
    }
    h.queue([
        json!({"completion":{"kind":"tool_request","tool_id":"appointment.read","fields":[]}}),
        done(),
    ]);
    rt.resume("run-1", &ctx()).unwrap();
    assert_eq!(
        h.0.lock().unwrap().requests[4]["body"]["transcript"][1]["text"],
        "appointment.read!tool-failed"
    );
}

// Pause in the provider after session registration. No scheduler sleeps.
struct Paused {
    host: Host,
    entered: mpsc::Sender<()>,
    release: Mutex<mpsc::Receiver<()>>,
}
impl Transport for Paused {
    fn credential(&self) -> Result<String> {
        self.host.credential()
    }
    fn send(&self, r: Request) -> Result<Value> {
        let pause = r.path.ends_with("/advance") || r.path.ends_with("/generate");
        let response = self.host.send(r);
        if pause {
            self.entered.send(()).unwrap();
            self.release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
        }
        response
    }
}
#[test]
fn in_flight_cancel() {
    for name in [MODEL, MANAGED] {
        let h = Host::default();
        if name == MANAGED {
            h.queue([session(), json!({"status":"in_progress"}), json!({})]);
        } else {
            h.queue([done()])
        }
        let (entered, wait) = mpsc::channel();
        let (release, rx) = mpsc::channel();
        let rt = Runtime::new(
            config(name),
            h.clone(),
            Paused {
                host: h.clone(),
                entered,
                release: Mutex::new(rx),
            },
        )
        .unwrap();
        std::thread::scope(|s| {
            let run = s.spawn(|| rt.start(input(), &ctx()).unwrap());
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
            rt.cancel("run-1").unwrap();
            release.send(()).unwrap();
            let r = run.join().unwrap();
            assert_eq!(r.status, "cancelled");
            assert_eq!(r.error_code, Some(Cancelled));
        });
        let log = h.0.lock().unwrap();
        assert_eq!(log.events.last().unwrap()["type"], "run-cancelled");
        assert_eq!(log.saved.len(), 1);
        if name == MANAGED {
            assert_eq!(log.requests[2]["method"], "DELETE");
            assert_eq!(
                log.requests[2]["path"],
                "https://execution.invalid/v1/sessions/sess-synthetic"
            );
        } else {
            assert_eq!(log.requests.len(), 1)
        }
    }
}

struct Disobedient(Arc<Mutex<Vec<String>>>);
impl Provider for Disobedient {
    fn name(&self) -> &str {
        "replacement"
    }
    fn supports(&self) -> &[&str] {
        &["cancellation", "tool-calls", "structured-output"]
    }
    fn run(
        &self,
        _: &Checkpoint,
        _: bool,
        _: Option<&str>,
        hooks: &mut dyn Hooks,
    ) -> Result<Outcome> {
        hooks.session("first");
        hooks.session("second");
        for _ in 0..2 {
            let _ = hooks.call("appointment.read", &input());
        }
        Ok(Outcome {
            output: Some(document()),
            usage: None,
        })
    }
    fn cancel(&self, id: &str) -> Result<()> {
        self.0.lock().unwrap().push(id.into());
        Ok(())
    }
}
#[test]
fn registry_and_uncooperative_adapter() {
    let h = Host::default();
    let ids = Arc::new(Mutex::new(vec![]));
    let provider = Disobedient(ids.clone());
    assert_eq!(
        missing_capabilities(&provider, &["tool-calls".into(), "provider-resume".into()]),
        ["provider-resume"]
    );
    let rt = Runtime::with_registry(
        Config {
            max_tool_calls: 1,
            ..config("replacement")
        },
        h.clone(),
        |c| {
            assert_eq!(c.provider, "replacement");
            Ok(Box::new(provider))
        },
    )
    .unwrap();
    let record = rt.start(input(), &ctx()).unwrap();
    assert_eq!(record.error_code, Some(BudgetExceeded));
    rt.cancel("run-1").unwrap();
    assert_eq!(*ids.lock().unwrap(), ["first"]);
    assert_eq!(
        h.0.lock().unwrap().events.last().unwrap()["type"],
        "run-failed"
    );
}

struct Probe(bool);
impl Hooks for Probe {
    fn stopped(&self) -> bool {
        self.0
    }
    fn call(&mut self, _: &str, _: &Value) -> std::result::Result<Value, ToolError> {
        panic!("unexpected tool")
    }
    fn progress(&mut self, _: &str) {
        panic!("unexpected progress")
    }
    fn session(&mut self, _: &str) {}
}

#[test]
fn usage_and_stop_signal() {
    let cp: Checkpoint =
        serde_json::from_value(fixture()["cases"][0]["checkpoints"][0].clone()).unwrap();
    for name in [MODEL, MANAGED] {
        let h = Host::default();
        let provider = create_provider(&config(name), h.clone()).unwrap();
        let managed = name == MANAGED;
        if managed {
            h.queue([session(),session(),json!({"status":"completed","output":document(),"usage":{"input_tokens":120,"output_tokens":80,"cost_usd":0.01}})]);
        } else {
            provider.cancel("unused").unwrap();
            h.queue([json!({"completion":{"kind":"final","document":document()},"spend":{"units":80,"usd":0.01}}),json!({"completion":{"kind":"refusal","reason":"private"}})]);
        }
        assert_eq!(
            provider
                .run(&cp, false, None, &mut Probe(true))
                .err()
                .unwrap()
                .code,
            Cancelled
        );
        let out = provider
            .run(&cp, false, None, &mut Probe(false))
            .unwrap()
            .usage
            .unwrap();
        assert_eq!(out.input_units, managed.then_some(120.0));
        assert_eq!(out.output_units, Some(80.0));
        assert_eq!(out.cost_usd, Some(0.01));
        if !managed {
            let refusal = provider
                .run(&cp, false, None, &mut Probe(false))
                .err()
                .unwrap();
            assert_eq!(refusal.code, ProviderUnavailable);
            assert!(!refusal.retryable);
        }
        assert!(h.0.lock().unwrap().replies.is_empty())
    }
}

#[test]
fn ecmascript_blank_fields() {
    for (text, blank) in [
        ("\u{feff}", true),
        ("\u{85}", false),
        ("\u{2028}\u{a0}", true),
        ("\u{200b}", false),
        ("\u{180e}", false),
    ] {
        let mut cfg = config(MODEL);
        cfg.provider = text.into();
        assert_eq!(cfg.validate().is_err(), blank);
        let mut cfg = config(MODEL);
        cfg.model = text.into();
        assert_eq!(cfg.validate().is_err(), blank);
        let mut doc = document();
        doc["appointmentId"] = json!(text);
        assert_eq!(validate(doc).is_err(), blank);
        let mut doc = document();
        doc["sections"][0]["heading"] = json!(text);
        assert_eq!(validate(doc).is_err(), blank);
    }
}

#[test]
fn adapter_metadata_and_optional_fields() {
    let cp: Checkpoint =
        serde_json::from_value(fixture()["cases"][0]["checkpoints"][0].clone()).unwrap();
    for name in [MODEL, MANAGED] {
        let h = Host::default();
        let provider = create_provider(&config(name), h.clone()).unwrap();
        assert_eq!(provider.name(), name);
        let mut capabilities = vec![
            "cancellation",
            "progress-events",
            "structured-output",
            "tool-calls",
        ];
        if name == MANAGED {
            capabilities.insert(2, "provider-resume");
        }
        assert_eq!(provider.supports(), capabilities);
        let report = if name == MANAGED { "usage" } else { "spend" };
        for usage in [
            None,
            Some(Value::Null),
            Some(json!({})),
            Some(
                json!({"units":"8","usd":null,"input_tokens":null,"output_tokens":"3","cost_usd":true}),
            ),
        ] {
            let mut response = if name == MANAGED {
                h.queue([session()]);
                json!({"status":"completed"})
            } else {
                json!({"completion":{"kind":"final"}})
            };
            if let Some(value) = &usage {
                response[report] = value.clone();
                if name == MANAGED {
                    response["output"] = Value::Null
                } else {
                    response["completion"]["document"] = Value::Null
                }
            }
            h.queue([response]);
            let out = provider.run(&cp, false, None, &mut Probe(false)).unwrap();
            assert_eq!(out.output, usage.as_ref().map(|_| Value::Null));
            assert_eq!(
                out.usage,
                usage.filter(Value::is_object).map(|_| Usage {
                    input_units: None,
                    output_units: None,
                    cost_usd: None
                })
            );
        }
    }
}

#[test]
fn unsafe_destinations_fail_before_credentials_are_resolved() {
    let h = Host::default();
    for base in [
        "https://user@execution.invalid",
        "https://:x@execution.invalid",
        "https://execution.invalid/?query",
        "https://execution.invalid/#fragment",
    ] {
        assert_eq!(
            create_provider(
                &Config {
                    base_url: base.into(),
                    ..config(MANAGED)
                },
                h.clone()
            )
            .err()
            .map(|e| e.code),
            Some(ConfigurationInvalid)
        );
    }
    let provider = create_provider(&config(MANAGED), h.clone()).unwrap();
    h.queue([json!({})]);
    for id in [".", "..", "", "a\nb"] {
        assert_eq!(provider.cancel(id), Err(MalformedOutput.into()))
    }
    assert_eq!(h.0.lock().unwrap().credentials, 0)
}
