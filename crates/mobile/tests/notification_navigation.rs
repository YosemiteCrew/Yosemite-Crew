use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use yc_mobile::notification_navigation::*;

type Calls = Rc<RefCell<Vec<&'static str>>>;
struct Fixtures(Calls);
impl Codec for Fixtures {
    fn parse_params(&self, raw: RawParams) -> Result<Json, Failed> {
        self.0.borrow_mut().push("params");
        match raw.0 {
            0 => Ok(Json::Null),
            9 => Err(Failed),
            n => Ok(Json::Value(JsonValue(n))),
        }
    }
    fn serialize(&self, d: Data<'_>) -> Result<Blob, Failed> {
        self.0.borrow_mut().push("serialize");
        if d.record.0 == 9 {
            Err(Failed)
        } else {
            Ok(Blob(d.record.0))
        }
    }
    fn parse_record(&self, stored: Blob) -> Result<Data<'_>, Failed> {
        self.0.borrow_mut().push("decode");
        if stored.0 == 9 {
            Err(Failed)
        } else {
            Ok(Data {
                record: Record(stored.0),
                ..task()
            })
        }
    }
}
#[derive(Default)]
struct Recorder {
    calls: Calls,
    ready: VecDeque<bool>,
    route: Option<RouteName>,
    requests: VecDeque<Request>,
    fail_send: bool,
    fail_navigation: bool,
    warnings: Vec<Warning>,
    targets: Vec<(String, Option<String>, Params)>,
}
impl Host for Recorder {
    fn is_ready(&mut self) -> bool {
        self.calls.borrow_mut().push("ready");
        self.ready.pop_front().unwrap_or(true)
    }
    fn current_route(&mut self) -> Option<RouteName> {
        self.calls.borrow_mut().push("current");
        self.route
    }
    fn request(&mut self, r: Request) -> Result<(), Failed> {
        let kind = match &r {
            Request::Set(..) => "set",
            Request::Get(_) => "get",
            Request::Remove(_) => "remove",
            Request::Cancel(..) => "cancel",
            Request::Link(..) => "link",
            Request::Observe(..) => "observe",
        };
        self.calls.borrow_mut().push(kind);
        if self.fail_send {
            return Err(Failed);
        }
        self.requests.push_back(r);
        Ok(())
    }
    fn navigate(&mut self, d: Destination<'_>) -> Result<(), Failed> {
        self.calls.borrow_mut().push("navigate");
        let target = match d {
            Destination::Root { name } => (name.into(), None, Params::Undefined),
            Destination::Main { screen, params } => match params {
                TabParams::Nested {
                    screen: inner,
                    params,
                } => (screen.into(), Some(inner.into()), params),
                TabParams::Direct(params) => (screen.into(), None, params),
            },
        };
        self.targets.push(target);
        if self.fail_navigation {
            Err(Failed)
        } else {
            Ok(())
        }
    }
    fn warn(&mut self, w: Warning) {
        self.calls.borrow_mut().push("warn");
        self.warnings.push(w);
    }
}
struct Case {
    router: Router,
    binding: Binding,
    host: Recorder,
    codec: Fixtures,
}
impl Case {
    fn new(handler: bool) -> Self {
        let (router, binding) = Router::mount(ActionId(1), handler);
        let host = Recorder::default();
        let codec = Fixtures(host.calls.clone());
        Self {
            router,
            binding,
            host,
            codec,
        }
    }
    fn run(&mut self, e: Event<'_>) -> Result<(), Failed> {
        self.router
            .handle(&self.binding, e, &self.codec, &mut self.host)
    }
    fn next(&mut self) -> Request {
        self.host.requests.pop_front().unwrap()
    }
    fn finish(&mut self, r: Reply, result: Result<(), Failed>) -> Result<(), Failed> {
        self.router.complete(r, result, &self.codec, &mut self.host)
    }
    fn flush(&mut self, result: Result<Option<Text<Blob>>, Failed>) {
        self.run(Event::Flush).unwrap();
        let Request::Get(r) = self.next() else {
            panic!()
        };
        self.router.read(r, result, &mut self.host);
    }
    fn calls(&self) -> Vec<&'static str> {
        self.host.calls.take()
    }
}

fn task() -> Data<'static> {
    Data {
        record: Record(3),
        navigation_id: Some("task_detail"),
        params: Some(Text::Value(RawParams(2))),
        ..Data::default()
    }
}
fn tap(kind: Tap, data: Option<Data<'_>>) -> Event<'_> {
    Event::Tap {
        kind,
        notification: Some(Notification(4)),
        data,
    }
}

#[test]
fn six_exact_mappings_and_unknown_ids() {
    let c = Case::new(true);
    for (id, tab, screen) in [
        ("tasks", "Tasks", "TasksMain"),
        ("task_detail", "Tasks", "TaskView"),
        ("documents", "Documents", "DocumentsMain"),
        ("home", "HomeStack", "Home"),
        ("appointments", "Appointments", "MyAppointments"),
        ("notifications", "HomeStack", "Notifications"),
    ] {
        let intent = build(
            Data {
                navigation_id: Some(id),
                ..Data::default()
            },
            &c.codec,
        )
        .unwrap();
        assert_eq!(intent.root.as_deref(), Some("Main"));
        assert_eq!(intent.tab.as_deref(), Some(tab));
        assert_eq!(intent.stack_screen.as_deref(), Some(screen));
    }
    for id in ["", "TASKS", "tasks ", "x"] {
        assert!(
            build(
                Data {
                    navigation_id: Some(id),
                    root: Some("Auth"),
                    ..Data::default()
                },
                &c.codec
            )
            .is_none()
        );
    }
}

#[test]
fn empty_values_override_inference_independently() {
    let c = Case::new(true);
    let intent = build(
        Data {
            root: Some(""),
            screen: Some(""),
            ..task()
        },
        &c.codec,
    )
    .unwrap();
    assert_eq!(intent.root.as_deref(), Some(""));
    assert_eq!(intent.stack_screen.as_deref(), Some(""));
    assert_eq!(intent.tab.as_deref(), Some("Tasks"));
    let intent = build(
        Data {
            tab: Some(""),
            ..task()
        },
        &c.codec,
    )
    .unwrap();
    assert_eq!(intent.tab.as_deref(), Some(""));
    assert_eq!(intent.stack_screen.as_deref(), Some("TaskView"));
    assert!(
        build(
            Data {
                tab: Some(""),
                screen: Some(""),
                ..task()
            },
            &c.codec
        )
        .is_none()
    );
    let explicit = build(
        Data {
            tab: Some("Documents"),
            ..Data::default()
        },
        &c.codec,
    )
    .unwrap();
    assert_eq!(explicit.stack_screen.as_deref(), Some("Home"));
}

#[test]
fn params_keep_json_null_malformed_wrapper_and_absence_distinct() {
    let c = Case::new(true);
    for (input, params) in [
        (None, Params::Undefined),
        (Some(Text::Empty), Params::Undefined),
        (Some(Text::Value(RawParams(0))), Params::Parsed(Json::Null)),
        (
            Some(Text::Value(RawParams(3))),
            Params::Parsed(Json::Value(JsonValue(3))),
        ),
        (
            Some(Text::Value(RawParams(9))),
            Params::Wrapped {
                value: RawParams(9),
            },
        ),
    ] {
        assert!(
            build(
                Data {
                    params: input,
                    ..task()
                },
                &c.codec
            )
            .unwrap()
            .params
                == params
        );
    }
    assert!(
        build(
            Data {
                navigation_id: None,
                ..task()
            },
            &c.codec
        )
        .is_none()
    );
    assert_eq!(c.calls(), ["params"; 4]);
}

#[test]
fn link_priority_does_not_skip_an_empty_first_field() {
    let mut c = Case::new(true);
    let data = Data {
        deep_link: Some(Text::Empty),
        deeplink: Some(Text::Value(Link(2))),
        url: Some(Text::Value(Link(3))),
        ..task()
    };
    assert!(build(data, &c.codec).unwrap().deep_link.is_none());
    for (d, expected) in [
        (
            Data {
                deep_link: Some(Text::Value(Link(1))),
                ..data
            },
            1,
        ),
        (
            Data {
                deep_link: None,
                ..data
            },
            2,
        ),
        (
            Data {
                deep_link: None,
                deeplink: None,
                ..data
            },
            3,
        ),
    ] {
        let intent = build(d, &c.codec).unwrap();
        assert!(intent.root.is_none() && intent.tab.is_none() && intent.stack_screen.is_none());
        assert!(intent.params == Params::Parsed(Json::Value(JsonValue(2))));
        c.run(Event::Navigate(intent)).unwrap();
        let Request::Link(id, r) = c.next() else {
            panic!()
        };
        assert!(id == Link(expected));
        c.finish(r, Err(Failed)).unwrap();
    }
    assert!(c.host.targets.is_empty());
    assert_eq!(c.host.warnings, [Warning::Link; 3]);
}

#[test]
fn root_tab_direct_and_nested_calls_preserve_shapes() {
    let mut c = Case::new(true);
    let p = Params::Parsed(Json::Null);
    c.run(Event::Process(Data {
        root: Some("Auth"),
        ..task()
    }))
    .unwrap();
    c.run(Event::Navigate(Intent {
        tab: Some("Tasks".into()),
        params: p,
        ..Default::default()
    }))
    .unwrap();
    c.run(Event::Process(Data {
        screen: Some(""),
        ..task()
    }))
    .unwrap();
    c.run(Event::Process(Data {
        screen: Some("Notifications"),
        ..Data::default()
    }))
    .unwrap();
    c.run(Event::Navigate(Intent::default())).unwrap();
    assert!(
        c.host.targets
            == [
                ("Auth".into(), None, Params::Undefined),
                ("Tasks".into(), None, p),
                (
                    "Tasks".into(),
                    Some("".into()),
                    Params::Parsed(Json::Value(JsonValue(2)))
                ),
                (
                    "HomeStack".into(),
                    Some("Notifications".into()),
                    Params::Undefined
                )
            ]
    );
}

#[test]
fn press_routes_before_cancellation_and_propagates_cancel_failure() {
    let mut c = Case::new(true);
    c.run(tap(Tap::Press, Some(task()))).unwrap();
    assert_eq!(
        c.calls(),
        ["params", "ready", "ready", "navigate", "cancel"]
    );
    let Request::Cancel(id, r) = c.next() else {
        panic!()
    };
    assert!(id == Notification(4));
    assert_eq!(c.finish(r, Err(Failed)), Err(Failed));
    c.run(tap(Tap::Press, None)).unwrap();
    assert_eq!(c.calls(), ["cancel"]);
    c.host.fail_navigation = true;
    assert_eq!(c.run(tap(Tap::Press, Some(task()))), Err(Failed));
    assert_eq!(c.calls(), ["params", "ready", "ready", "navigate"]);
}

#[test]
fn dismiss_only_cancels_and_only_the_mapped_action_routes() {
    let mut c = Case::new(true);
    c.run(tap(Tap::Dismissed, Some(task()))).unwrap();
    let Request::Cancel(_, r) = c.next() else {
        panic!()
    };
    c.finish(r, Ok(())).unwrap();
    assert_eq!(c.calls(), ["cancel"]);
    for kind in [
        Tap::Other,
        Tap::ActionPress(None),
        Tap::ActionPress(Some(ActionId(5))),
    ] {
        c.run(tap(kind, Some(task()))).unwrap();
    }
    c.run(Event::Tap {
        kind: Tap::Dismissed,
        notification: None,
        data: None,
    })
    .unwrap();
    c.run(tap(Tap::ActionPress(Some(ActionId(1))), None))
        .unwrap();
    assert!(c.calls().is_empty());
    c.run(tap(Tap::ActionPress(Some(ActionId(1))), Some(task())))
        .unwrap();
    assert_eq!(c.calls(), ["params", "ready", "ready", "navigate"]);
}

#[test]
fn disconnected_press_serializes_even_unroutable_data_without_awaiting_set() {
    let mut c = Case::new(false);
    c.run(tap(
        Tap::Press,
        Some(Data {
            navigation_id: None,
            ..task()
        }),
    ))
    .unwrap();
    assert_eq!(c.calls(), ["serialize", "set", "cancel"]);
    let Request::Set(blob, r) = c.next() else {
        panic!()
    };
    assert!(blob == Blob(3));
    let Request::Cancel(_, cancel) = c.next() else {
        panic!()
    };
    c.finish(cancel, Ok(())).unwrap();
    c.finish(r, Err(Failed)).unwrap();
    assert_eq!(c.calls(), ["warn"]);
    assert_eq!(c.host.warnings, [Warning::Persist]);
    assert!(c.router.pending().is_none());
}

#[test]
fn codec_and_synchronous_set_failures_are_contained() {
    let mut c = Case::new(true);
    c.run(Event::Store(Data {
        record: Record(9),
        ..task()
    }))
    .unwrap();
    assert_eq!(c.calls(), ["serialize", "warn"]);
    c.host.fail_send = true;
    c.run(Event::Store(task())).unwrap();
    assert_eq!(c.calls(), ["serialize", "set", "warn"]);
    assert_eq!(c.host.warnings, [Warning::Persist; 2]);
}

#[test]
fn flush_waits_for_removal_then_uses_current_handler() {
    let mut c = Case::new(false);
    c.flush(Ok(Some(Text::Value(Blob(3)))));
    assert_eq!(c.calls(), ["get", "remove"]);
    c.run(Event::Handler(true)).unwrap();
    c.host.ready.push_back(false);
    let Request::Remove(r) = c.next() else {
        panic!()
    };
    c.finish(r, Ok(())).unwrap();
    assert_eq!(c.calls(), ["decode", "params", "ready"]);
    assert!(c.router.pending().is_some());
    c.run(Event::Ready).unwrap();
    assert_eq!(c.calls(), ["ready", "ready", "navigate", "current"]);
    assert!(c.router.pending().is_none());
}

#[test]
fn disconnected_flush_requeues_only_after_decode() {
    let mut c = Case::new(true);
    c.flush(Ok(Some(Text::Value(Blob(4)))));
    let Request::Remove(r) = c.next() else {
        panic!()
    };
    c.run(Event::Handler(false)).unwrap();
    c.finish(r, Ok(())).unwrap();
    assert_eq!(c.calls(), ["get", "remove", "decode", "serialize", "set"]);
    let Request::Set(blob, r) = c.next() else {
        panic!()
    };
    assert!(blob == Blob(4));
    c.finish(r, Ok(())).unwrap();
    assert!(c.calls().is_empty());
}

#[test]
fn empty_reads_and_failed_flush_stages_stop_without_retry() {
    let mut c = Case::new(true);
    for value in [None, Some(Text::Empty)] {
        c.flush(Ok(value));
        assert_eq!(c.calls(), ["get"]);
    }
    c.flush(Err(Failed));
    assert_eq!(c.calls(), ["get", "warn"]);
    c.flush(Ok(Some(Text::Value(Blob(9)))));
    let Request::Remove(r) = c.next() else {
        panic!()
    };
    c.finish(r, Err(Failed)).unwrap();
    assert_eq!(c.calls(), ["get", "remove", "warn"]);
    c.flush(Ok(Some(Text::Value(Blob(9)))));
    let Request::Remove(r) = c.next() else {
        panic!()
    };
    c.finish(r, Ok(())).unwrap();
    assert_eq!(c.calls(), ["get", "remove", "decode", "warn"]);
    c.host.fail_navigation = true;
    c.flush(Ok(Some(Text::Value(Blob(1)))));
    let Request::Remove(r) = c.next() else {
        panic!()
    };
    c.finish(r, Ok(())).unwrap();
    assert_eq!(
        c.calls(),
        [
            "get", "remove", "decode", "params", "ready", "ready", "navigate", "warn"
        ]
    );
    c.host.fail_send = true;
    c.run(Event::Flush).unwrap();
    assert_eq!(c.calls(), ["get", "warn"]);
    assert_eq!(c.host.warnings, [Warning::Flush; 5]);
}

#[test]
fn latest_waiting_intent_wins_but_immediate_dispatch_leaves_it_alone() {
    let mut c = Case::new(true);
    c.host.ready.extend([false, false]);
    for id in ["home", "tasks", "documents"] {
        c.run(Event::Process(Data {
            navigation_id: Some(id),
            ..Data::default()
        }))
        .unwrap();
    }
    assert_eq!(c.router.pending().unwrap().tab.as_deref(), Some("Tasks"));
    assert_eq!(c.host.targets[0].0, "Documents");
    c.calls();
    c.host.route = Some(RouteName(1));
    c.run(Event::Ready).unwrap();
    assert_eq!(
        c.calls(),
        ["ready", "ready", "navigate", "current", "observe"]
    );
    assert_eq!(c.host.targets[1].0, "Tasks");
    c.run(Event::Ready).unwrap();
    assert_eq!(c.calls(), ["current"]);
}

#[test]
fn readiness_race_rechecks_and_consumes_only_after_the_outer_gate() {
    let mut c = Case::new(true);
    c.host
        .ready
        .extend([false, false, true, false, true, false]);
    c.run(Event::Process(task())).unwrap();
    c.run(Event::Ready).unwrap();
    assert!(c.router.pending().is_some());
    c.run(Event::Ready).unwrap();
    assert!(c.router.pending().is_none());
    c.run(Event::Process(task())).unwrap();
    assert!(c.router.pending().is_none());
    assert_eq!(
        c.calls(),
        [
            "params", "ready", "ready", "current", "ready", "ready", "current", "params", "ready",
            "ready"
        ]
    );
}

#[test]
fn thrown_dispatch_keeps_waiting_intent_and_skips_observation() {
    let mut c = Case::new(true);
    c.host.ready.push_back(false);
    c.run(Event::Process(task())).unwrap();
    c.host.fail_navigation = true;
    assert_eq!(c.run(Event::Ready), Err(Failed));
    assert_eq!(c.calls(), ["params", "ready", "ready", "ready", "navigate"]);
    assert!(c.router.pending().is_some());
    c.host.fail_navigation = false;
    c.run(Event::StateChange).unwrap();
    assert_eq!(c.calls(), ["current"]);
    assert!(c.router.pending().is_some());
}

#[test]
fn route_dedup_is_shared_and_survives_observation_failures() {
    let mut c = Case::new(true);
    for (name, event, warning) in [
        (1, Event::Ready, Warning::ReadyObservation),
        (2, Event::StateChange, Warning::ChangeObservation),
    ] {
        c.host.route = Some(RouteName(name));
        c.run(event).unwrap();
        let Request::Observe(id, r) = c.next() else {
            panic!()
        };
        assert!(id == RouteName(name));
        c.finish(r, Err(Failed)).unwrap();
        assert_eq!(c.host.warnings.last(), Some(&warning));
        c.host.route = None;
        c.run(Event::StateChange).unwrap();
        c.host.route = Some(RouteName(name));
        c.run(Event::Ready).unwrap();
        c.run(Event::StateChange).unwrap();
        assert_eq!(
            c.calls(),
            [
                "current", "observe", "warn", "current", "current", "current"
            ]
        );
    }
}

#[test]
fn replacing_owner_invalidates_reads_removals_and_old_inputs() {
    let mut c = Case::new(true);
    c.flush(Ok(Some(Text::Value(Blob(1)))));
    let Request::Remove(remove) = c.next() else {
        panic!()
    };
    c.run(Event::Flush).unwrap();
    let Request::Get(read) = c.next() else {
        panic!()
    };
    assert!(read.binding().is_live() && remove.binding().is_live());
    let old = c.binding.clone();
    (c.router, c.binding) = Router::mount(ActionId(1), true);
    assert!(!read.binding().is_live() && !remove.binding().is_live());
    c.calls();
    c.router
        .read(read, Ok(Some(Text::Value(Blob(2)))), &mut c.host);
    c.finish(remove, Ok(())).unwrap();
    c.router
        .handle(&old, Event::Process(task()), &c.codec, &mut c.host)
        .unwrap();
    assert!(c.calls().is_empty());
    assert!(c.binding.is_live());
}

#[test]
fn disposal_retires_deferred_root_and_failure_callbacks() {
    let mut c = Case::new(true);
    c.run(Event::Store(task())).unwrap();
    let Request::Set(_, r) = c.next() else {
        panic!()
    };
    c.host.ready.push_back(false);
    c.run(Event::Process(task())).unwrap();
    assert!(c.router.pending().is_some());
    c.calls();
    c.router.dispose();
    c.router.dispose();
    assert!(!c.binding.is_live() && !r.binding().is_live());
    assert!(c.router.pending().is_none());
    c.finish(r, Err(Failed)).unwrap();
    c.run(Event::Ready).unwrap();
    assert!(c.calls().is_empty());
}

#[test]
fn synchronous_throws_propagate_without_new_actions() {
    let mut c = Case::new(true);
    c.run(Event::Process(Data::default())).unwrap();
    assert!(c.calls().is_empty());
    c.host.fail_send = true;
    let data = Data {
        deep_link: Some(Text::Value(Link(1))),
        ..Data::default()
    };
    assert_eq!(c.run(Event::Process(data)), Err(Failed));
    assert_eq!(
        c.run(Event::Navigate(build(data, &c.codec).unwrap())),
        Err(Failed)
    );
    assert_eq!(c.run(tap(Tap::Dismissed, None)), Err(Failed));
    assert_eq!(
        c.calls(),
        ["ready", "ready", "link", "ready", "ready", "link", "cancel"]
    );
    c.host.route = Some(RouteName(1));
    assert_eq!(c.run(Event::Ready), Err(Failed));
    c.run(Event::StateChange).unwrap();
    c.host.route = Some(RouteName(2));
    assert_eq!(c.run(Event::StateChange), Err(Failed));
    c.run(Event::Ready).unwrap();
    assert_eq!(
        c.calls(),
        [
            "current", "observe", "current", "current", "observe", "current"
        ]
    );
    assert!(c.host.requests.is_empty());
}
