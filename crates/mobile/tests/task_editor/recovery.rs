use super::{
    Back, Cell, Date, EDIT, Host, Phone, RefCell, Scope, Stop, Value, form, json, ready, row,
};
use std::collections::BTreeSet;
use yc_mobile::task_record::{
    calendar::{Access, Device, Failed, Notice, Removal},
    draft::Dose,
};

pub(super) struct Diary {
    existing: RefCell<BTreeSet<String>>,
    created: RefCell<Vec<String>>,
    busy: Cell<bool>,
}

impl Host for Diary {
    fn now(&self) -> Date {
        Phone::default().now()
    }
    fn local_clock(&self, v: &Date) -> Date {
        v.clone()
    }
    fn local_instant(&self, wall: &str) -> Option<Date> {
        format!("{wall}Z").parse().ok()
    }
    fn observation_id(&self, _: &str) -> Option<String> {
        unreachable!()
    }
    fn attachment_base(&self) -> &str {
        unreachable!()
    }
}
impl Device for Diary {
    fn active(&self) -> bool {
        true
    }
    async fn check(&self) -> Access {
        Access::Authorized
    }
    async fn request(&self) -> Access {
        unreachable!()
    }
    fn notice(&self, n: Notice) {
        panic!("unexpected {n:?}")
    }
    async fn remove(&self, id: &str) -> Result<Removal, Failed> {
        if id == "evening" && self.busy.get() {
            return Removal::try_from(false);
        }
        if !self.existing.borrow().contains(id) {
            return Ok(Removal::AlreadyAbsent);
        }
        Removal::try_from(self.existing.borrow_mut().remove(id))
    }
    async fn save(&self, title: String, options: Value) -> Result<Option<String>, Failed> {
        assert_eq!(options["calendarId"], "local");
        let mut saved = self.created.borrow_mut();
        let mut events = self.existing.borrow_mut();
        if saved.is_empty() {
            assert!(events.is_empty(), "old reminders still present")
        }
        saved.push(title);
        let id = format!("next-{}", saved.len());
        assert!(events.insert(id.clone()));
        Ok(Some(id))
    }
    async fn find_start(&self, _: &str) -> Result<Option<String>, Failed> {
        unreachable!()
    }
    async fn supports(&self, _: &str) -> bool {
        unreachable!()
    }
    async fn open(&self, _: &str) -> bool {
        unreachable!()
    }
}

fn medication() -> (Phone, super::Form) {
    let phone = Phone {
        device: Some(Diary {
            existing: RefCell::new(BTreeSet::from(["morning".into(), "evening".into()])),
            created: RefCell::default(),
            busy: Cell::new(true),
        }),
        ..Phone::default()
    };
    let mut previous = row();
    previous["calendarEventId"] = json!("morning,evening");
    previous["category"] = json!("MEDICATION");
    phone.fetch(json!([previous]));
    let mut input = form(true);
    input.category = Some("health".into());
    input.health_task_type = Some("give-medication".into());
    input.start_date = input.date.clone();
    input.medicine_name = "Sample".into();
    input.medicine_type = Some("Sample".into());
    input.medication_frequency = Some("daily".into());
    input.dosages = ["07:00", "19:00"]
        .map(|time| Dose {
            label: time.into(),
            time: time.into(),
        })
        .into();
    (phone, input)
}

#[test]
fn partial_medication_cleanup_reconciles_every_dose_once_without_rewriting_the_task() {
    let (phone, input) = medication();
    let device = phone.device.as_ref().unwrap();
    let editor = phone.editor();
    let pending = editor.prepare(EDIT, input).unwrap();
    let warning = ready(pending.confirm(Scope::This, None, Back::Pop)).unwrap_err();
    assert!(matches!(
        warning,
        Stop::Alert {
            title: "Task saved",
            saved: true,
            ..
        }
    ));
    assert_eq!(phone.event(), "morning,evening");
    assert_eq!(
        *device.existing.borrow(),
        BTreeSet::from(["evening".into()])
    );
    assert_eq!(ready(editor.retry_reminders()), Err(warning));
    assert!(device.created.borrow().is_empty());
    assert_eq!(phone.log(), "PATCH remove remove");
    device.busy.set(false);
    ready(editor.retry_reminders()).unwrap();
    assert_eq!(ready(editor.retry_reminders()), Err(Stop::Unavailable));
    assert_eq!(phone.log(), "PATCH remove remove remove create link");
    assert_eq!(phone.event(), "next-1,next-2");
    assert_eq!(*device.created.borrow(), ["Entry - 07:00", "Entry - 19:00"]);
    assert_eq!(
        *device.existing.borrow(),
        BTreeSet::from(["next-1".into(), "next-2".into()])
    );
}

#[test]
fn disabling_sync_can_finish_cleanup_without_creating_a_reminder() {
    let phone = Phone::seeded(false, true);
    let editor = phone.editor();
    phone.fault.set("unconfirmed");
    let edit = editor.prepare(EDIT, form(false)).unwrap();
    ready(edit.confirm(Scope::This, None, Back::Home)).unwrap_err();
    phone.fault.set("");
    ready(editor.retry_reminders()).unwrap();
    assert!(phone.event().is_null());
    assert_eq!(phone.log(), "PATCH remove remove");
    assert_eq!(ready(editor.retry_reminders()), Err(Stop::Unavailable));
}

#[test]
fn only_the_saved_record_in_the_original_session_can_resume() {
    for change in [
        "reset",
        "replacement",
        "duplicate",
        "gone",
        "reset on remove",
        "reset on create",
        "other link",
    ] {
        let phone = Phone::seeded(false, true);
        let editor = phone.editor();
        phone.fault.set(if change == "other link" {
            change
        } else {
            "unconfirmed"
        });
        let edit = editor.prepare(EDIT, form(true)).unwrap();
        ready(edit.confirm(Scope::This, None, Back::Home)).unwrap_err();
        match change {
            "reset" => phone.store.borrow_mut().reset(),
            "replacement" => phone
                .store
                .borrow_mut()
                .set_calendar_event("item", Some("different")),
            "duplicate" => {
                let mut same = row();
                same["calendarEventId"] = json!("old");
                phone.fetch(json!([same, same]));
            }
            "gone" => phone.fetch(json!([])),
            "other link" => assert_eq!(phone.event(), "different"),
            _ => phone.fault.set(change),
        }
        assert_eq!(ready(editor.retry_reminders()), Err(Stop::Unavailable));
        assert_eq!(
            phone.log(),
            match change {
                "reset on remove" => "PATCH remove remove",
                "reset on create" => "PATCH remove remove create",
                _ => "PATCH remove",
            }
        );
    }
}

#[test]
fn a_failed_create_or_link_cannot_trigger_another_replacement() {
    for fault in ["empty", "create", "link", "missing link"] {
        let phone = Phone::seeded(true, true);
        let editor = phone.editor();
        phone.fault.set("remove");
        let edit = editor.prepare(EDIT, form(true)).unwrap();
        ready(edit.confirm(Scope::All, None, Back::Tasks)).unwrap_err();
        phone.fault.set(fault);
        assert_eq!(
            ready(editor.retry_reminders()),
            Err(Stop::Alert {
                title: "Task saved",
                message: "The reminder update could not be confirmed. Check your calendar.".into(),
                saved: true
            })
        );
        assert_eq!(ready(editor.retry_reminders()), Err(Stop::Unavailable));
        assert!(matches!(
            editor.prepare(EDIT, form(true)),
            Err(Stop::Unavailable)
        ));
        if matches!(fault, "link" | "missing link") {
            assert_eq!(phone.event(), "new");
            assert_eq!(phone.log(), "PATCH refresh remove remove create link");
        } else {
            assert_eq!(phone.log(), "PATCH refresh remove remove create");
        }
    }
}

#[test]
fn a_second_tap_cannot_replay_an_in_flight_cleanup() {
    use std::task::{Context, Poll, Waker};
    let phone = Phone::seeded(false, true);
    let editor = phone.editor();
    phone.fault.set("unconfirmed");
    let edit = editor.prepare(EDIT, form(true)).unwrap();
    ready(edit.confirm(Scope::This, None, Back::Pop)).unwrap_err();
    phone.fault.set("slow");
    let mut first = std::pin::pin!(editor.retry_reminders());
    let mut cx = Context::from_waker(Waker::noop());
    assert_eq!(first.as_mut().poll(&mut cx), Poll::Pending);
    assert_eq!(ready(editor.retry_reminders()), Err(Stop::Unavailable));
    assert_eq!(phone.log(), "PATCH remove remove");
    assert_eq!(first.as_mut().poll(&mut cx), Poll::Ready(Ok(())));
    assert_eq!(phone.log(), "PATCH remove remove create link");
    assert_eq!(phone.event(), "new");
}

#[test]
fn restarting_after_one_dose_was_removed_requires_manual_review_without_replay() {
    let (phone, input) = medication();
    let device = phone.device.as_ref().unwrap();
    let editor = phone.editor();
    let edit = editor.prepare(EDIT, input).unwrap();
    assert!(matches!(
        ready(edit.confirm(Scope::This, None, Back::Pop)),
        Err(Stop::Alert { saved: true, .. })
    ));
    assert_eq!(
        *device.existing.borrow(),
        BTreeSet::from(["evening".into()])
    );
    assert!(matches!(phone.editor().reminder_review(), Err(Stop::Busy)));
    drop(editor);
    device.busy.set(false);
    let next = phone.profile.relaunch();
    let mounted = next.editor();
    let warning = mounted.reminder_review().unwrap().unwrap();
    assert!(warning.message().contains("Check your calendar"));
    assert_eq!(ready(mounted.retry_reminders()), Err(Stop::Unavailable));
    warning.acknowledge().unwrap();
    assert!(mounted.reminder_review().unwrap().is_none());
    assert_eq!(phone.log(), "PATCH remove");
    assert!(next.log().is_empty());
    assert!(device.created.borrow().is_empty());
    assert_eq!(
        *device.existing.borrow(),
        BTreeSet::from(["evening".into()])
    );
}
