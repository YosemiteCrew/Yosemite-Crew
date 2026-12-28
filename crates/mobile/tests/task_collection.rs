use serde_json::{Value, json};
use yc_mobile::task_record::Host;
use yc_mobile::task_record::collection::{Action, Collection, Outcome, Refused, Request, Scope};
use yc_shared::companion::Date;

struct Device;
impl Host for Device {
    fn now(&self) -> Date {
        Date::from_unix_ms(1000).unwrap()
    }
    fn local_clock(&self, v: &Date) -> Date {
        v.clone()
    }
    fn local_instant(&self, wall: &str) -> Option<Date> {
        wall.parse().ok()
    }
    fn observation_id(&self, id: &str) -> Option<String> {
        Some(id.into())
    }
    fn attachment_base(&self) -> &str {
        "assets"
    }
}

fn row(id: &str, companion: &str) -> Value {
    json!({"id":id,"patientId":companion,"name":"First","category":"HYGIENE","dueAt":"2026-03-08T01:45:59.124Z"})
}
fn load(store: &mut Collection, id: &str) -> Request {
    store
        .start(Action::Fetch {
            companion: id.into(),
        })
        .unwrap()
}
fn fetched(store: &mut Collection, id: &str, input: &Value) {
    let req = load(store, id);
    assert_eq!(req.path(), "/v1/task/mobile/task");
    assert_eq!(req.body(), Some(&json!({"patientId":id})));
    assert!(matches!(
        store.settle(req, Ok(input), &Device, &mut |_| {}),
        Outcome::Fetched
    ));
}
fn initial() -> Collection {
    let mut store = Collection::default();
    fetched(&mut store, "a", &json!([row("one", "a"), row("two", "a")]));
    fetched(&mut store, "b", &json!([row("three", "b")]));
    store
}

fn edit(scope: Scope, companion: Option<&str>) -> Action {
    Action::Edit {
        task: "one".into(),
        updates: json!({"name":"changed"}),
        scope,
        companion: companion.map(String::from),
    }
}
fn cancel(scope: Scope) -> Action {
    Action::Cancel {
        task: "one".into(),
        scope,
        companion: Some("a".into()),
    }
}

#[test]
fn fetch_replaces_only_the_named_companion_and_preserves_wire_order() {
    let mut store = initial();
    let pending = load(&mut store, "a");
    assert!(store.loading());
    assert!(matches!(
        store.start(Action::Fetch {
            companion: "b".into()
        }),
        Err(Refused::Busy)
    ));
    let mut frames = 0;
    let input = json!([row("five", "a"), row("four", "a")]);
    let result = store.settle(pending, Ok(&input), &Device, &mut |s| {
        frames += 1;
        assert!(!s.loading());
        assert_eq!(
            s.cards()
                .unwrap()
                .iter()
                .map(|t| t.task.id.0)
                .collect::<Vec<_>>(),
            ["three", "five", "four"]
        );
    });
    assert!(matches!(result, Outcome::Fetched));
    assert_eq!(frames, 1);
    let list = store.loads();
    assert_eq!(list.len(), 2);
    assert!(
        list.iter()
            .all(|l| l.hydrated && l.failure.is_none() && l.loaded_at == Some(1000.0))
    );
    fetched(&mut store, "b", &Value::Null);
    assert_eq!(store.items().len(), 2);
    assert!(store.progress()["b"].hydrated);
}

#[test]
fn retry_and_rehydration_distinguish_stale_data_from_an_empty_response() {
    let mut store = initial();
    let req = load(&mut store, "a");
    let result = store.settle(req, Err(""), &Device, &mut |_| {});
    assert!(matches!(result,Outcome::Failed(e) if e.is_empty()));
    assert_eq!(store.error(), Some(""));
    assert_eq!(store.loads()[0].failure, Some("Failed to load"));
    assert!(store.progress()["a"].has_request());
    store.clear_error();
    assert!(store.error().is_none());
    store.rehydrate();
    assert!(store.loads().iter().all(|l| !l.hydrated));
    assert_eq!(store.items().len(), 3);
    assert_eq!(store.loads()[0].failure, Some("Failed to load"));
    let req = load(&mut store, "a");
    assert_eq!(store.loads()[0].failure, None);
    store.settle(req, Ok(&json!([])), &Device, &mut |_| {});
    assert_eq!(store.items().len(), 1);
    assert!(store.progress()["a"].hydrated);
    assert!(!store.progress()["a"].has_request());
}

#[test]
fn late_completion_cannot_repopulate_a_reset_account() {
    let mut store = initial();
    let pending = load(&mut store, "a");
    let older = store.start(cancel(Scope::All)).unwrap();
    let Outcome::Refresh(refresh) =
        store.settle(older, Ok(&Value::Null), &Device, &mut |_| panic!())
    else {
        panic!()
    };
    store.reset();
    let current = load(&mut store, "b");
    for req in [pending, refresh] {
        assert!(matches!(
            store.settle(
                req,
                Ok(&json!([row("one", "a")])),
                &Device,
                &mut |_| panic!()
            ),
            Outcome::Discarded
        ));
    }
    assert!(store.items().is_empty());
    assert!(store.loading());
    store.settle(current, Ok(&json!([])), &Device, &mut |_| {});
    assert!(store.progress()["b"].hydrated);
}

#[test]
fn an_older_success_does_not_clear_a_newer_pending_failure() {
    let mut store = initial();
    let previous = load(&mut store, "a");
    let change = store.start(edit(Scope::This, None)).unwrap();
    store.settle(change, Ok(&row("one", "a")), &Device, &mut |_| {});
    let current = load(&mut store, "a");
    store.settle(
        previous,
        Ok(&json!([row("new", "a")])),
        &Device,
        &mut |_| {},
    );
    assert!(store.progress()["a"].has_request());
    store.settle(current, Err("offline"), &Device, &mut |_| {});
    assert_eq!(store.loads()[0].failure, Some("offline"));
    let stale = load(&mut store, "a");
    let change = store.start(cancel(Scope::This)).unwrap();
    store.settle(change, Ok(&Value::Null), &Device, &mut |_| {});
    fetched(&mut store, "a", &json!([]));
    store.settle(stale, Err("old"), &Device, &mut |_| {});
    assert_eq!(store.loads()[0].failure, None);
}

#[test]
fn edit_keeps_the_single_result_after_a_failed_series_refresh() {
    let mut store = initial();
    let req = store.start(edit(Scope::All, Some("a"))).unwrap();
    assert_eq!(req.method(), "PATCH");
    assert_eq!(req.path(), "/v1/task/mobile/one");
    assert_eq!(req.body(), Some(&json!({"name":"changed"})));
    assert_eq!(req.scope().unwrap().as_str(), "ALL");
    let mut response = row("one", "a");
    response["name"] = json!("changed");
    let Outcome::Refresh(fetch) = store.settle(req, Ok(&response), &Device, &mut |_| panic!())
    else {
        panic!()
    };
    assert_eq!(fetch.method(), "POST");
    assert_eq!(fetch.path(), "/v1/task/mobile/task");
    assert_eq!(fetch.body(), Some(&json!({"patientId":"a"})));
    assert!(fetch.scope().is_none());
    let mut frames = 0;
    let outcome = store.settle(fetch, Err("offline"), &Device, &mut |s| {
        assert!(!s.loading());
        assert!(s.error().is_none());
        frames += 1;
    });
    assert!(matches!(outcome,Outcome::Saved(Some(m)) if m.fields()["title"]=="changed"));
    assert_eq!(frames, 1);
    assert_eq!(store.items()[0].fields()["title"], "First");
}

#[test]
fn cancelling_a_series_refreshes_once_without_applying_a_single_row_patch() {
    let mut store = initial();
    let req = store.start(cancel(Scope::ThisAndFollowing)).unwrap();
    assert_eq!(req.method(), "DELETE");
    assert_eq!(req.path(), "/v1/task/mobile/one");
    assert_eq!(req.scope().unwrap().as_str(), "THIS_AND_FOLLOWING");
    assert!(req.body().is_none());
    let Outcome::Refresh(fetch) = store.settle(req, Ok(&Value::Null), &Device, &mut |_| panic!())
    else {
        panic!()
    };
    let mut frames = 0;
    let result = store.settle(fetch, Ok(&json!([row("one", "a")])), &Device, &mut |s| {
        frames += 1;
        assert!(!s.loading());
        assert_eq!(s.items().len(), 2);
        assert_eq!(s.items()[1].fields()["status"], "PENDING");
    });
    assert!(matches!(result, Outcome::Saved(None)));
    assert_eq!(frames, 2);
}

#[test]
fn local_cancellation_retains_the_event_and_sibling_occurrences() {
    let mut store = initial();
    store.set_calendar_event("one", Some("local"));
    store.set_calendar_event("unknown", None);
    let req = store.start(cancel(Scope::default())).unwrap();
    assert_eq!(req.scope().unwrap().as_str(), "THIS");
    assert!(matches!(
        store.settle(req, Ok(&Value::Null), &Device, &mut |_| {}),
        Outcome::Saved(None)
    ));
    assert_eq!(store.items()[0].fields()["status"], "CANCELLED");
    assert_eq!(store.items()[1].fields()["status"], "PENDING");
    assert_eq!(store.items()[0].fields()["calendarEventId"], "local");
    store.set_calendar_event("one", None);
    assert!(store.items()[0].fields()["calendarEventId"].is_null());
}

#[test]
fn successful_create_appends_and_failed_create_keeps_existing_cards() {
    let mut store = Collection::default();
    let add = || Action::Add {
        draft: json!({"name":"new"}),
    };
    let req = store.start(add()).unwrap();
    assert_eq!(req.method(), "POST");
    assert_eq!(req.path(), "/v1/task/mobile/");
    assert_eq!(req.body(), Some(&json!({"name":"new"})));
    let result = store.settle(req, Ok(&row("new", "a")), &Device, &mut |_| {});
    assert!(matches!(result,Outcome::Saved(Some(record)) if record.fields()["id"]=="new"));
    assert!(store.progress()["a"].hydrated);
    assert_eq!(store.loads()[0].loaded_at, None);
    let req = store.start(add()).unwrap();
    store.settle(req, Err("not saved"), &Device, &mut |_| {});
    assert_eq!(store.items().len(), 1);
    assert_eq!(store.error(), Some("not saved"));
    let unassigned = store.start(add()).unwrap();
    let result = store.settle(
        unassigned,
        Ok(&json!({"id":"personal","patientId":null})),
        &Device,
        &mut |_| {},
    );
    assert!(matches!(result, Outcome::Saved(Some(_))));
    assert_eq!(store.items().len(), 2);
    assert_eq!(store.progress().len(), 1);
    assert!(store.progress()["a"].hydrated);
}

#[test]
fn status_aliases_converge_and_both_return_envelopes_update_the_cache() {
    let mut store = initial();
    for (input, status) in [
        ("in_progress", "IN_PROGRESS"),
        ("inprogress", "IN_PROGRESS"),
        ("completed", "COMPLETED"),
        ("complete", "COMPLETED"),
        ("CANCELLED", "CANCELLED"),
        ("canceled", "CANCELLED"),
        ("unknown", "PENDING"),
    ] {
        for wrapped in [true, false] {
            let completion = if wrapped {
                json!({"note":"done"})
            } else {
                Value::Null
            };
            let req = store
                .start(Action::Mark {
                    task: "one".into(),
                    status: input.into(),
                    completion: completion.clone(),
                })
                .unwrap();
            assert_eq!(req.path(), "/v1/task/mobile/one/status");
            assert_eq!(req.method(), "POST");
            let body = req.body().unwrap();
            assert_eq!(body["status"], status);
            assert_eq!(body.get("completion"), wrapped.then_some(&completion));
            let mut item = row("one", "a");
            item["status"] = json!(status);
            let wire = if wrapped { json!({"task":item}) } else { item };
            store.settle(req, Ok(&wire), &Device, &mut |_| {});
            assert_eq!(store.cards().unwrap()[0].task.status, status);
        }
    }
}

#[test]
fn only_a_matching_response_can_replace_the_current_record() {
    let mut store = initial();
    for (id, animal, scope) in [
        ("other", "a", Scope::This),
        ("one", "b", Scope::This),
        ("one", "a", Scope::All),
        ("one", "a", Scope::This),
    ] {
        let req = store.start(edit(scope, None)).unwrap();
        let mut wire = row(id, animal);
        wire["name"] = json!("changed");
        assert!(matches!(
            store.settle(req, Ok(&wire), &Device, &mut |_| {}),
            Outcome::Saved(_)
        ));
        let expected = if id == "one" && animal == "a" && scope == Scope::This {
            "changed"
        } else {
            "First"
        };
        assert_eq!(store.items()[0].fields()["title"], expected);
    }
}

#[test]
fn a_mixed_companion_response_cannot_partially_replace_the_previous_list() {
    let mut store = initial();
    for invalid in [row("new", "b"), json!({"id":{},"patientId":"a"})] {
        let req = load(&mut store, "a");
        let bad = json!([row("changed", "a"), invalid]);
        assert!(matches!(
            store.settle(req, Ok(&bad), &Device, &mut |_| {}),
            Outcome::Failed(_)
        ));
        assert_eq!(store.items()[0].fields()["id"], "one");
        assert_eq!(store.items().len(), 3);
    }
}

#[test]
fn absent_companions_and_invalid_ids_never_enter_a_pending_state() {
    let mut store = Collection::default();
    for id in ["", "constructor", "prototype", "__proto__"] {
        assert!(
            store
                .start(Action::Fetch {
                    companion: id.into()
                })
                .is_err()
        );
    }
    assert!(matches!(
        store.start(edit(Scope::All, Some("prototype"))),
        Err(Refused::InvalidIdentity)
    ));
    for id in ["", ".", "..", "not/one"] {
        let op = Action::Cancel {
            task: id.into(),
            scope: Scope::This,
            companion: None,
        };
        assert!(matches!(store.start(op), Err(Refused::InvalidIdentity)));
    }
    assert!(store.progress().is_empty());
    assert!(!store.loading());
}
