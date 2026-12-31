use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    task::{Context, Poll, Waker},
};
use yc_mobile::task_record::{
    Host, Record,
    collection::{
        Action, Collection, Outcome, Request, Scope,
        editor::{Back, Destination, Editor, Effects, Prompt, Stop, Target},
    },
    draft::{DraftError, Form},
};
use yc_shared::companion::Date;

#[derive(Default)]
struct Phone {
    task_mount: Option<yc_mobile::application::Mount>,
    profile: restart::Profile,
    transfer: upload::Storage,
    expected_files: Option<Vec<Value>>,
    store: RefCell<Collection>,
    events: RefCell<Vec<String>>,
    fault: Cell<&'static str>,
    changes: Cell<u32>,
    device: Option<recovery::Diary>,
    bodies: RefCell<Vec<Value>>,
}

fn row() -> Value {
    json!({"id":"item","patientId":"pet","name":"Entry","category":"HYGIENE","dueAt":"2026-03-08T12:15:00Z"})
}

impl Phone {
    fn seeded(series: bool, calendar: bool) -> Self {
        let phone = Self::default();
        let mut existing = row();
        if series {
            existing["recurrence"] = json!({"type":"WEEKLY"});
        }
        if calendar {
            existing["calendarEventId"] = json!("old");
        }
        existing["observationToolId"] = json!("tool");
        phone.fetch(json!([existing]));
        phone
    }
    fn fetch(&self, rows: Value) {
        let mut state = self.store.borrow_mut();
        let req = state
            .start(Action::Fetch {
                companion: "pet".into(),
            })
            .unwrap();
        assert!(matches!(
            state.settle(req, Ok(&rows), self, &mut |_| {}),
            Outcome::Fetched
        ));
    }
    fn editor(&self) -> Editor<'_, Self> {
        Editor::new(&self.store, self)
    }
    fn record(&self, step: &str) {
        self.events.borrow_mut().push(step.to_owned());
    }
    fn log(&self) -> String {
        self.events.borrow().join(" ")
    }
    fn event(&self) -> Value {
        self.store.borrow().items()[0].fields()["calendarEventId"].clone()
    }
}

impl Host for Phone {
    fn now(&self) -> Date {
        "2026-03-08T01:45:59.124Z".parse().unwrap()
    }
    fn local_clock(&self, v: &Date) -> Date {
        v.clone()
    }
    fn local_instant(&self, wall: &str) -> Option<Date> {
        if self.fault.get() == "date" {
            return None;
        }
        wall.parse().ok()
    }
    fn observation_id(&self, id: &str) -> Option<String> {
        Some(id.into())
    }
    fn attachment_base(&self) -> &str {
        "asset:/"
    }
}

impl yc_mobile::task_record::collection::editor::upload::Transport for Phone {
    async fn authorize(&self, pet: &str, files: &[Value]) -> Result<(), &'static str> {
        assert_eq!(pet, "pet");
        if let Some(expected) = &self.expected_files {
            assert_eq!(files, expected);
        } else {
            assert_eq!(
                files,
                vec![
                    json!({"uri":"file:///report","name":"report.pdf","type":"application/pdf","size":100,"status":"ready"})
                ]
            );
        }
        self.record("upload");
        match self.fault.get() {
            "upload" => return Err("offline"),
            "switch" => self.store.borrow_mut().reset(),
            _ => {}
        }
        Ok(())
    }
    async fn request(&self, path: &str, body: Value) -> Result<Value, ()> {
        self.transfer.request(&self.store, path, body)
    }
    async fn selected(&self, uri: &str, limit: u64) -> Result<Vec<u8>, ()> {
        self.transfer.selected(&self.store, uri, limit)
    }
    async fn reserve(&self, file: upload::Selection<'_>) -> Result<upload::Placement, ()> {
        self.transfer.reserve(&self.store, file)
    }
    async fn put(
        &self,
        key: &str,
        url: &str,
        mime: &str,
        bytes: Vec<u8>,
    ) -> Result<upload::Uploaded, ()> {
        self.transfer.put(&self.store, key, url, mime, bytes).await
    }
    fn progress(&self, percent: u8) {
        self.transfer.progress(percent)
    }
}

impl Effects for Phone {
    fn reminder_file(&self) -> std::io::Result<std::fs::File> {
        let file = self.profile.open()?;
        if self.fault.get() == "reset on open" {
            self.store.borrow_mut().reset();
        }
        Ok(file)
    }
    async fn send(&self, r: &Request) -> Result<Value, String> {
        let refresh = r.path() == "/v1/task/mobile/task";
        let link = r.body().and_then(|v| v.get("calendarEventId"));
        let step = if refresh {
            "refresh"
        } else if link.is_some() {
            "link"
        } else {
            r.method()
        };
        self.record(step);
        let fail = self.fault.get();
        if fail == step {
            return Err("not saved".into());
        }
        if fail == "reset on send" {
            self.store.borrow_mut().reset();
        }
        if refresh {
            let mut item = row();
            if fail == "rescheduled series" {
                item["calendarEventId"] = json!("rescheduled");
            }
            return Ok(json!([item]));
        }
        if r.method() == "DELETE" {
            return Ok(Value::Null);
        }
        let body = r.body().unwrap();
        self.bodies.borrow_mut().push(body.clone());
        if let Some(event) = link {
            if self.device.is_some() {
                assert_eq!(event, "next-1,next-2");
            } else {
                assert_eq!(event, "new");
            }
            assert!(matches!(r.scope(), Some(Scope::This)));
            assert_eq!(self.event(), *event);
        } else {
            assert_eq!(body["patientId"], "pet");
            if !body["attachments"].as_array().unwrap().is_empty() {
                assert_eq!(body["attachments"][0]["key"], "folder/ready.pdf");
            }
            if body["category"] == "OBSERVATION_TOOL" {
                assert_eq!(body["observationToolId"], "tool");
            }
        }
        let mut saved = row();
        if let Some(id) = link {
            saved["calendarEventId"] = id.clone()
        }
        if body["category"] == "MEDICATION" {
            saved["category"] = body["category"].clone();
            saved["medication"] = body["medication"].clone();
        }
        match fail {
            "wrong item" => saved["id"] = json!("moved"),
            "wrong companion" => saved["patientId"] = json!("other"),
            "missing id" => saved["id"] = Value::Null,
            "newer response" if link.is_none() => saved["calendarEventId"] = json!("rescheduled"),
            "other link" => saved["calendarEventId"] = json!("different"),
            "missing link" => saved["calendarEventId"] = Value::Null,
            _ => {}
        }
        Ok(saved)
    }
    async fn remove(&self, old: &str) -> Result<bool, String> {
        self.record("remove");
        if let Some(device) = &self.device {
            return Ok(yc_mobile::task_record::calendar::remove(device, Some(old)).await);
        }
        assert_eq!(old, "old");
        match self.fault.get() {
            "remove" => Err("calendar".into()),
            "other link" => Ok(false),
            "slow" => {
                let mut first = true;
                std::future::poll_fn(|cx| {
                    if std::mem::take(&mut first) {
                        cx.waker().wake_by_ref();
                        Poll::Pending
                    } else {
                        Poll::Ready(Ok(true))
                    }
                })
                .await
            }
            "reset on remove" => {
                self.store.borrow_mut().reset();
                Ok(true)
            }
            _ => Ok(self.fault.get() != "unconfirmed"),
        }
    }
    async fn create(
        &self,
        saved: &Record,
        provider: Option<&str>,
    ) -> Result<Option<String>, String> {
        assert_eq!(saved.fields()["id"], "item");
        assert_eq!(provider, Some("local"));
        self.record("create");
        if let Some(device) = &self.device {
            let event = yc_mobile::task_record::calendar::Event {
                task: saved.fields(),
                provider,
                companion: None,
                assigned_to: None,
            };
            return Ok(event.create(device).await);
        }
        match self.fault.get() {
            "create" => Err("calendar".into()),
            "refresh on create" => {
                let mut newer = row();
                newer["calendarEventId"] = json!("rescheduled");
                self.fetch(json!([newer]));
                Ok(Some("new".into()))
            }
            "empty" => Ok(None),
            "reset on create" => {
                self.store.borrow_mut().reset();
                Ok(Some("unused".into()))
            }
            _ => Ok(Some("new".into())),
        }
    }
    fn changed(&self, _: &Collection) {
        self.changes.set(self.changes.get() + 1);
    }
    fn navigate(&self, exit: Destination) {
        self.record(&format!("{exit:?}"))
    }
}

const NEW: Target<'static> = Target::New {
    companion: Some("pet"),
    selected: true,
};
const EDIT: Target<'static> = Target::Edit {
    task: "item",
    companion: "pet",
};
const DELETE: Target<'static> = Target::Delete {
    task: "item",
    companion: "pet",
};

fn form(sync: bool) -> Form {
    Form {
        title: "Entry".into(),
        category: Some("hygiene".into()),
        date: Some(row()["dueAt"].as_str().unwrap().parse().unwrap()),
        assigned_to: Some("parent".into()),
        frequency: Some("once".into()),
        calendar_provider: Some("local".into()),
        sync_with_calendar: sync,
        ..Form::default()
    }
}

fn ready<F: Future>(future: F) -> F::Output {
    let Poll::Ready(value) = std::pin::pin!(future)
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("in-memory effect did not finish")
    };
    value
}

fn run(phone: &Phone, target: Target<'_>, form: Form, scope: Scope) -> Result<(), Stop> {
    let editor = phone.editor();
    let pending = editor.prepare(target, form)?;
    ready(pending.confirm(scope, Some("UTC"), Back::Home))
}

#[test]
fn create_uploads_first_links_the_calendar_then_returns_to_the_created_day() {
    let phone = Phone::default();
    let mut input = form(true);
    input.attachments.push(json!({"uri":"file:///report","name":"report.pdf","type":"application/pdf","size":100,"status":"ready"}));
    run(&phone, NEW, input, Scope::This).unwrap();
    assert_eq!(
        phone.log(),
        "upload POST create link Created(\"2026-03-08\")"
    );
    assert_eq!(phone.event(), "new");
    assert_eq!(phone.changes.get(), 5);
}

#[test]
fn duplicate_save_is_ignored_until_the_prepared_form_is_dropped() {
    let phone = Phone::default();
    let editor = phone.editor();
    let action = editor.prepare(NEW, form(false)).unwrap();
    assert_eq!(action.prompt(), Prompt::None);
    assert!(matches!(editor.prepare(NEW, form(false)), Err(Stop::Busy)));
    drop(action);
    let next = editor.prepare(NEW, form(false)).unwrap();
    ready(next.confirm(Scope::This, None, Back::Pop)).unwrap();
    assert_eq!(phone.log(), "POST Created(\"2026-03-08\")");
}

#[test]
fn validation_and_missing_companion_stop_before_any_upload() {
    let phone = Phone::default();
    let missing = Target::New {
        companion: None,
        selected: true,
    };
    assert!(
        matches!(run(&phone,NEW,Form::default(),Scope::This),Err(Stop::Fields(fields)) if fields["title"]=="Task name is required")
    );
    assert_eq!(
        run(&phone, missing, form(false), Scope::This),
        Err(Stop::MissingCompanion)
    );
    phone.fault.set("date");
    assert_eq!(
        run(&phone, NEW, form(false), Scope::This),
        Err(Stop::Draft(DraftError::InvalidDueTime))
    );
    assert!(phone.log().is_empty());
}

#[test]
fn upload_failure_and_owner_change_never_reach_the_task_service() {
    for fault in ["upload", "switch"] {
        let phone = Phone::default();
        phone.fault.set(fault);
        let mut input = form(false);
        input.attachments.push(json!({"uri":"file:///report","name":"report.pdf","type":"application/pdf","size":100,"status":"ready"}));
        let err = run(&phone, NEW, input, Scope::This).unwrap_err();
        if fault == "switch" {
            assert_eq!(err, Stop::Unavailable)
        } else {
            assert_eq!(
                err,
                Stop::Alert {
                    title: "Unable to add task",
                    message: "offline".into(),
                    saved: false
                }
            )
        }
        assert_eq!(phone.log(), "upload");
    }
}

#[test]
fn editing_a_series_refreshes_once_and_navigates_before_the_calendar_link() {
    let phone = Phone::seeded(true, true);
    let editor = phone.editor();
    let mut input = form(true);
    input.health_task_type = Some("take-observational-tool".into());
    input.observational_tool = Some("fallback".into());
    let job = editor.prepare(EDIT, input).unwrap();
    assert_eq!(job.prompt(), Prompt::SaveSeries);
    ready(job.confirm(Scope::All, None, Back::Tasks)).unwrap();
    assert_eq!(
        phone.log(),
        "PATCH refresh remove create Return(Tasks) link"
    );
    assert_eq!(phone.event(), "new");
}

#[test]
fn disabling_sync_removes_the_preceding_event_and_clears_the_local_link() {
    let phone = Phone::seeded(false, true);
    run(&phone, EDIT, form(false), Scope::This).unwrap();
    assert_eq!(phone.log(), "PATCH remove Return(Home)");
    assert!(phone.event().is_null());
    assert_eq!(phone.changes.get(), 3);
}

#[test]
fn calendar_failure_after_a_write_reports_that_the_task_is_already_saved() {
    for fault in ["remove", "create", "empty", "link"] {
        let phone = Phone::seeded(false, true);
        phone.fault.set(fault);
        let result = run(&phone, EDIT, form(true), Scope::This);
        match fault {
            "remove" => {
                assert!(matches!(
                    result,
                    Err(Stop::Alert {
                        title: "Task saved",
                        saved: true,
                        ..
                    })
                ));
                assert_eq!(phone.log(), "PATCH remove");
            }
            "create" => assert_eq!(
                result,
                Err(Stop::Alert {
                    title: "Unable to update task",
                    message: "calendar".into(),
                    saved: true
                })
            ),
            "empty" => {
                result.unwrap();
                assert_eq!(phone.log(), "PATCH remove create Return(Home)");
            }
            _ => {
                result.unwrap();
                assert_eq!(phone.store.borrow().error(), Some("not saved"));
                assert_eq!(phone.event(), "new");
            }
        }
        assert_eq!(phone.log().matches("PATCH").count(), 1);
    }
}

#[test]
fn a_failed_series_refresh_does_not_repeat_the_primary_edit() {
    let phone = Phone::seeded(true, false);
    phone.fault.set("refresh");
    run(&phone, EDIT, form(false), Scope::All).unwrap();
    assert_eq!(phone.log(), "PATCH refresh Return(Home)");
    assert_eq!(phone.changes.get(), 2);
}

#[test]
fn cancellation_confirmations_precede_removal_and_scoped_delete() {
    for series in [false, true] {
        let phone = Phone::seeded(series, true);
        let editor = phone.editor();
        let job = editor.prepare(DELETE, Form::default()).unwrap();
        assert_eq!(
            job.prompt(),
            if series {
                Prompt::DeleteSeries
            } else {
                Prompt::ConfirmDelete
            }
        );
        let scope = if series { Scope::All } else { Scope::This };
        ready(job.confirm(scope, None, Back::Pop)).unwrap();
        assert_eq!(
            phone.log(),
            if series {
                "DELETE refresh remove Return(Pop)"
            } else {
                "DELETE remove Return(Pop)"
            }
        );
    }
}

#[test]
fn cancellation_errors_identify_a_single_occurrence_and_prevent_navigation() {
    for (series, scope, title) in [
        (false, Scope::This, "Unable to delete task"),
        (true, Scope::All, "Unable to delete task"),
        (true, Scope::This, "Unable to delete task for this day"),
    ] {
        let phone = Phone::seeded(series, false);
        phone.fault.set("DELETE");
        let result = run(&phone, DELETE, Form::default(), scope);
        assert_eq!(
            result,
            Err(Stop::Alert {
                title,
                message: "Please try again.".into(),
                saved: false
            })
        );
        assert_eq!(phone.log(), "DELETE");
    }
}

#[test]
fn the_editor_cannot_expand_a_single_occurrence_or_choose_an_unlisted_scope() {
    let phone = Phone::seeded(false, false);
    assert_eq!(
        run(&phone, EDIT, form(false), Scope::All),
        Err(Stop::InvalidChoice)
    );
    let series = Phone::seeded(true, true);
    assert_eq!(
        run(&series, DELETE, Form::default(), Scope::ThisAndFollowing),
        Err(Stop::InvalidChoice)
    );
    assert!(phone.log().is_empty() && series.log().is_empty());
}

#[test]
fn confirmation_stops_when_the_selected_record_disappears_or_changes() {
    let phone = Phone::seeded(false, true);
    let editor = phone.editor();
    let job = editor.prepare(DELETE, Form::default()).unwrap();
    phone
        .store
        .borrow_mut()
        .set_calendar_event("item", Some("new"));
    assert_eq!(
        ready(job.confirm(Scope::This, None, Back::Home)),
        Err(Stop::Unavailable)
    );
    phone.fetch(json!([]));
    assert_eq!(
        run(&phone, EDIT, form(false), Scope::This),
        Err(Stop::Unavailable)
    );
    phone.fetch(json!([row(), row()]));
    assert_eq!(
        run(&phone, DELETE, Form::default(), Scope::This),
        Err(Stop::Unavailable)
    );
    assert!(phone.log().is_empty());
}

#[test]
fn another_companions_task_cannot_supply_the_edit_target() {
    let phone = Phone::seeded(false, false);
    let target = Target::Edit {
        task: "item",
        companion: "other",
    };
    assert_eq!(
        run(&phone, target, form(false), Scope::This),
        Err(Stop::Unavailable)
    );
    assert!(phone.log().is_empty());
}

#[test]
fn mismatched_write_results_cannot_change_the_calendar_or_open_a_task() {
    for (target, fault) in [
        (NEW, "missing id"),
        (NEW, "wrong companion"),
        (EDIT, "wrong item"),
        (EDIT, "PATCH"),
    ] {
        let phone = Phone::seeded(false, true);
        phone.fault.set(fault);
        assert!(matches!(
            run(&phone, target, form(true), Scope::This),
            Err(Stop::Alert { saved: false, .. })
        ));
        assert_eq!(phone.event(), "old");
        assert_eq!(phone.store.borrow().items().len(), 1);
        assert_eq!(phone.log().split_whitespace().count(), 1);
    }
}

#[test]
fn switching_accounts_mid_effect_discards_remaining_work() {
    for (target, fault, trace) in [
        (DELETE, "reset on remove", "DELETE remove"),
        (NEW, "reset on send", "POST"),
        (EDIT, "reset on create", "PATCH remove create"),
    ] {
        let phone = Phone::seeded(false, true);
        phone.fault.set(fault);
        assert_eq!(
            run(&phone, target, form(true), Scope::This),
            Err(Stop::Unavailable)
        );
        assert!(phone.store.borrow().items().is_empty());
        assert_eq!(phone.log(), trace);
    }
}

#[test]
fn rejected_cancellation_never_removes_the_linked_reminder() {
    for (series, scope) in [
        (false, Scope::This),
        (true, Scope::This),
        (true, Scope::All),
    ] {
        let phone = Phone::seeded(series, true);
        phone.fault.set("DELETE");
        let editor = phone.editor();
        let pending = editor.prepare(DELETE, Form::default()).unwrap();
        assert!(matches!(
            ready(pending.confirm(scope, None, Back::Pop)),
            Err(Stop::Alert { saved: false, .. })
        ));
        assert_eq!(phone.log(), "DELETE");
        assert_eq!(phone.event(), "old");
        assert_eq!(
            phone.store.borrow().items()[0].fields()["status"],
            "PENDING"
        );
        phone.fault.set("");
        let next = editor.prepare(DELETE, Form::default()).unwrap();
        ready(next.confirm(scope, None, Back::Pop)).unwrap();
        assert_eq!(
            phone.log(),
            if scope == Scope::All {
                "DELETE DELETE refresh remove Return(Pop)"
            } else {
                "DELETE DELETE remove Return(Pop)"
            }
        );
    }
}

#[test]
fn after_a_confirmed_cancellation_calendar_failure_offers_manual_recovery_without_resubmitting() {
    for (series, scope) in [
        (false, Scope::This),
        (true, Scope::This),
        (true, Scope::All),
    ] {
        let phone = Phone::seeded(series, true);
        phone.fault.set("remove");
        let editor = phone.editor();
        let pending = editor.prepare(DELETE, Form::default()).unwrap();
        assert_eq!(
            ready(pending.confirm(scope, None, Back::Tasks)),
            Err(Stop::Alert {
                title: "Task cancelled",
                message: "A reminder may still appear. Remove it in your calendar.".into(),
                saved: true
            })
        );
        assert!(matches!(
            editor.prepare(DELETE, Form::default()),
            Err(Stop::Unavailable)
        ));
        assert_eq!(
            phone.log(),
            if scope == Scope::All {
                "DELETE refresh remove Return(Tasks)"
            } else {
                "DELETE remove Return(Tasks)"
            }
        );
        if scope == Scope::This {
            assert_eq!(
                phone.store.borrow().items()[0].fields()["status"],
                "CANCELLED"
            );
        }
    }
}

#[test]
fn a_failed_series_refresh_cannot_repeat_cancellation_or_suppress_calendar_cleanup() {
    let phone = Phone::seeded(true, true);
    phone.fault.set("refresh");
    let editor = phone.editor();
    let pending = editor.prepare(DELETE, Form::default()).unwrap();
    ready(pending.confirm(Scope::All, None, Back::Home)).unwrap();
    assert!(matches!(
        editor.prepare(DELETE, Form::default()),
        Err(Stop::Unavailable)
    ));
    assert_eq!(phone.log(), "DELETE refresh remove Return(Home)");
}

#[test]
fn a_session_change_while_waiting_for_cancellation_keeps_calendar_and_navigation_untouched() {
    let phone = Phone::seeded(true, true);
    phone.fault.set("reset on send");
    assert_eq!(
        run(&phone, DELETE, Form::default(), Scope::All),
        Err(Stop::Unavailable)
    );
    assert_eq!(phone.log(), "DELETE");
    assert!(phone.store.borrow().items().is_empty());
}

#[test]
fn confirmed_removal_allows_replacement_and_unconfirmed_cancellation_warns() {
    let phone = Phone::seeded(false, true);
    run(&phone, EDIT, form(true), Scope::This).unwrap();
    assert_eq!(phone.log(), "PATCH remove create Return(Home) link");
    assert_eq!(phone.event(), "new");

    let phone = Phone::seeded(false, true);
    phone.fault.set("unconfirmed");
    assert_eq!(
        run(&phone, DELETE, Form::default(), Scope::This),
        Err(Stop::Alert {
            title: "Task cancelled",
            message: "A reminder may still appear. Remove it in your calendar.".into(),
            saved: true,
        })
    );
    assert_eq!(phone.log(), "DELETE remove Return(Home)");
}

#[path = "task_editor/screen.rs"]
mod screen;

#[test]
fn an_unconfirmed_edit_keeps_the_old_link_and_creates_no_replacement() {
    for sync in [true, false] {
        let phone = Phone::seeded(false, true);
        let editor = phone.editor();
        phone.fault.set("unconfirmed");
        let pending = editor.prepare(EDIT, form(sync)).unwrap();
        assert_eq!(
            ready(pending.confirm(Scope::This, None, Back::Home)),
            Err(Stop::Alert {
                title: "Task saved",
                message: "Some previous reminders may still appear. No new reminders were added. Check your calendar.".into(),
                saved: true,
            })
        );
        assert_eq!(phone.log(), "PATCH remove");
        assert_eq!(phone.event(), "old");
        assert!(matches!(
            editor.prepare(EDIT, form(sync)),
            Err(Stop::Unavailable)
        ));
    }
}

#[test]
fn a_calendar_error_after_an_edit_does_not_repeat_the_task_write() {
    let phone = Phone::seeded(true, true);
    let editor = phone.editor();
    phone.fault.set("remove");
    let pending = editor.prepare(EDIT, form(true)).unwrap();
    let result = ready(pending.confirm(Scope::All, None, Back::Tasks));
    assert!(matches!(result, Err(Stop::Alert { saved: true, .. })));
    assert_eq!(phone.log(), "PATCH refresh remove");
    assert_eq!(phone.event(), "old");
    assert!(matches!(
        editor.prepare(EDIT, form(true)),
        Err(Stop::Unavailable)
    ));
}

#[path = "task_editor/recovery.rs"]
mod recovery;

#[path = "task_editor/upload.rs"]
mod upload;

#[path = "task_editor/account.rs"]
mod account;

#[path = "task_editor/restart.rs"]
mod restart;
