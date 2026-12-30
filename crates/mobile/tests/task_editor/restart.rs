use super::{
    Back, Cell, Context, DELETE, EDIT, Form, Phone, Poll, Scope, Stop, Waker, form, ready, run,
};
use std::cell::OnceCell;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub(super) struct Profile {
    #[cfg(unix)]
    mounted: Option<io::Result<yc_mobile::task_record::collection::editor::restart::ReminderFile>>,
    file: OnceCell<Rc<Slot>>,
    blocked: Cell<bool>,
    read_only: Cell<bool>,
}

struct Slot(PathBuf);

impl Drop for Slot {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).unwrap();
    }
}
impl Profile {
    fn path(&self) -> &Rc<Slot> {
        self.file.get_or_init(|| {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let seq = NEXT.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("task-check-{}-{seq}", std::process::id()));
            File::create_new(&path).unwrap();
            Rc::new(Slot(path))
        })
    }
    pub(super) fn open(&self) -> io::Result<File> {
        #[cfg(unix)]
        if let Some(directory) = &self.mounted {
            return directory
                .as_ref()
                .map_err(|e| io::Error::from(e.kind()))?
                .open();
        }
        if self.blocked.get() {
            return Err(io::Error::other("offline"));
        }
        OpenOptions::new()
            .read(true)
            .write(!self.read_only.get())
            .open(&self.path().0)
    }
    pub(super) fn relaunch(&self) -> Phone {
        let next = Phone::default();
        assert!(next.profile.file.set(self.path().clone()).is_ok());
        next
    }
    fn bytes(&self) -> Vec<u8> {
        std::fs::read(&self.path().0).unwrap()
    }
}

const MESSAGE: &str = "A previous reminder change could not be confirmed. Check your calendar before changing reminders.";

#[test]
fn a_warning_survives_dismissal_and_cannot_replay_the_edit() {
    let first = Phone::seeded(false, true);
    first.fault.set("unconfirmed");
    assert!(matches!(
        run(&first, EDIT, form(true), Scope::This),
        Err(Stop::Alert { saved: true, .. })
    ));
    assert_eq!(first.log(), "PATCH remove");
    assert_eq!(first.profile.bytes(), [0]);
    let second = first.profile.relaunch();
    drop(first);
    assert!(second.store.borrow().items().is_empty());
    let editor = second.editor();
    assert_eq!(
        editor.reminder_review().unwrap().unwrap().message(),
        MESSAGE
    );
    assert_eq!(ready(editor.retry_reminders()), Err(Stop::Unavailable));
    assert!(second.log().is_empty());
    assert!(
        Phone::default()
            .editor()
            .reminder_review()
            .unwrap()
            .is_none()
    );
    let next = second.profile.relaunch();
    drop(editor);
    drop(second);
    assert_eq!(
        run(&next, super::NEW, form(true), Scope::This),
        Err(Stop::Alert {
            title: "Check your calendar",
            message: MESSAGE.into(),
            saved: false
        })
    );
    assert!(next.log().is_empty());
    let editor = next.editor();
    let pending = editor.reminder_review().unwrap().unwrap();
    assert!(matches!(editor.reminder_review(), Err(Stop::Busy)));
    pending.acknowledge().unwrap();
    assert!(next.profile.bytes().is_empty());
    assert!(editor.reminder_review().unwrap().is_none());
    assert!(next.log().is_empty());
}

#[test]
fn a_previous_account_cannot_acknowledge_unfinished_cleanup() {
    let phone = Phone::seeded(false, true);
    phone.fault.set("remove");
    assert!(matches!(
        run(&phone, DELETE, Form::default(), Scope::This),
        Err(Stop::Alert { saved: true, .. })
    ));
    let next = phone.profile.relaunch();
    let editor = next.editor();
    let warning = editor.reminder_review().unwrap().unwrap();
    next.store.borrow_mut().reset();
    assert_eq!(warning.acknowledge(), Err(Stop::Unavailable));
    assert!(matches!(editor.reminder_review(), Err(Stop::Unavailable)));
    assert_eq!(phone.profile.bytes(), [0]);
    assert!(next.log().is_empty());
}

#[test]
fn a_pending_removal_holds_exclusive_access_and_survives_interruption() {
    let phone = Phone::seeded(false, true);
    phone.fault.set("slow");
    let next = phone.profile.relaunch();
    {
        let editor = phone.editor();
        let pending = editor.prepare(EDIT, form(true)).unwrap();
        let mut task = std::pin::pin!(pending.confirm(Scope::This, None, Back::Pop));
        let mut cx = Context::from_waker(Waker::noop());
        assert_eq!(task.as_mut().poll(&mut cx), Poll::Pending);
        assert_eq!(phone.profile.bytes(), [0]);
        assert!(matches!(next.editor().reminder_review(), Err(Stop::Busy)));
        assert_eq!(
            run(&next, super::NEW, form(true), Scope::This),
            Err(Stop::Busy)
        );
    }
    assert_eq!(phone.log(), "PATCH remove");
    assert!(next.editor().reminder_review().unwrap().is_some());
    assert!(next.log().is_empty());
}

#[test]
fn a_missing_or_read_only_checkpoint_prevents_any_reminder_write() {
    let phone = Phone::seeded(false, true);
    phone.profile.blocked.set(true);
    assert!(matches!(
        phone.editor().reminder_review(),
        Err(Stop::Unavailable)
    ));
    assert_eq!(
        run(&phone, EDIT, form(true), Scope::This),
        Err(Stop::Unavailable)
    );
    phone.profile.blocked.set(false);
    phone.profile.read_only.set(true);
    assert_eq!(
        run(&phone, EDIT, form(true), Scope::This),
        Err(Stop::Unavailable)
    );
    assert!(phone.log().is_empty());
    assert!(phone.profile.bytes().is_empty());
    let other = Phone::seeded(false, false);
    other.profile.blocked.set(true);
    run(&other, EDIT, form(false), Scope::This).unwrap();
    assert_eq!(other.log(), "PATCH Return(Home)");
}

#[test]
fn confirmed_updates_and_rejected_writes_leave_no_relaunch_warning() {
    for sync in [false, true] {
        for fail in ["", "PATCH", "unconfirmed"] {
            let phone = Phone::seeded(false, true);
            phone.fault.set(fail);
            let editor = phone.editor();
            let pending = editor.prepare(EDIT, form(sync)).unwrap();
            let result = ready(pending.confirm(Scope::This, None, Back::Home));
            if fail == "unconfirmed" {
                result.unwrap_err();
                assert_eq!(phone.profile.bytes(), [0]);
                phone.fault.set("");
                ready(editor.retry_reminders()).unwrap();
            } else {
                assert_eq!(result.is_err(), fail == "PATCH");
            }
            assert_eq!(phone.log().matches("PATCH").count(), 1);
            assert!(phone.profile.bytes().is_empty());
            assert!(
                phone
                    .profile
                    .relaunch()
                    .editor()
                    .reminder_review()
                    .unwrap()
                    .is_none()
            );
        }
    }
    for fail in ["", "DELETE"] {
        let phone = Phone::seeded(false, true);
        phone.fault.set(fail);
        assert_eq!(
            run(&phone, DELETE, Form::default(), Scope::This).is_err(),
            fail == "DELETE"
        );
        assert!(phone.profile.bytes().is_empty());
    }
}

#[test]
fn incomplete_replacements_do_not_clear_the_warning() {
    for fail in ["link", "missing link", "empty", "create"] {
        let phone = Phone::seeded(false, true);
        phone.fault.set(fail);
        let outcome = run(&phone, EDIT, form(true), Scope::This);
        assert_eq!(outcome.is_err(), fail == "create");
        assert_eq!(phone.log().matches("PATCH").count(), 1);
        let next = phone.profile.relaunch();
        let editor = next.editor();
        let warning = editor.reminder_review().unwrap().unwrap();
        next.profile.read_only.set(true);
        drop(warning);
        assert_eq!(
            editor.reminder_review().unwrap().unwrap().acknowledge(),
            Err(Stop::Unavailable)
        );
        assert_eq!(phone.profile.bytes(), [0]);
        assert!(next.log().is_empty());
    }
}

#[test]
fn leaving_during_a_save_keeps_the_warning_only_if_a_task_request_was_sent() {
    for (target, method) in [(super::NEW, "POST"), (EDIT, "PATCH"), (DELETE, "DELETE")] {
        let phone = Phone::seeded(false, true);
        phone.fault.set("reset on send");
        assert_eq!(
            run(&phone, target, form(true), Scope::This),
            Err(Stop::Unavailable)
        );
        assert_eq!(phone.log(), method);
        let back = phone.profile.relaunch();
        assert_eq!(
            back.editor().reminder_review().unwrap().unwrap().message(),
            MESSAGE
        );
        assert!(back.log().is_empty());
    }
    let phone = Phone::default();
    phone.fault.set("switch");
    let mut input = form(true);
    input.attachments.push(super::json!({"uri":"file:///report","name":"report.pdf","type":"application/pdf","size":100,"status":"ready"}));
    assert_eq!(
        run(&phone, super::NEW, input, Scope::This),
        Err(Stop::Unavailable)
    );
    assert!(!phone.log().contains("POST"));
    assert!(
        phone
            .profile
            .relaunch()
            .editor()
            .reminder_review()
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_saved_form_cannot_be_submitted_again_after_calendar_failure_or_navigation() {
    for fault in ["create", "link", ""] {
        let phone = Phone::default();
        phone.fault.set(fault);
        let editor = phone.editor();
        let pending = editor.prepare(super::NEW, form(true)).unwrap();
        let result = ready(pending.confirm(Scope::This, None, Back::Home));
        if fault == "create" {
            assert!(matches!(result, Err(Stop::Alert { saved: true, .. })));
        } else {
            result.unwrap();
        }
        assert!(matches!(
            editor.prepare(super::NEW, form(false)),
            Err(Stop::Unavailable)
        ));
        assert_eq!(phone.log().matches("POST").count(), 1);
    }
}

#[test]
fn a_newer_series_link_prevents_the_old_calendar_edit() {
    for (linked, sync) in [(true, false), (true, true), (false, true)] {
        let phone = Phone::seeded(true, linked);
        phone.fault.set("rescheduled series");
        let editor = phone.editor();
        let pending = editor.prepare(EDIT, form(sync)).unwrap();
        let result = ready(pending.confirm(Scope::All, None, Back::Tasks));
        assert!(matches!(result, Err(Stop::Alert { saved: true, .. })));
        assert_eq!(phone.event(), "rescheduled");
        assert_eq!(phone.log(), "PATCH refresh");
        assert_eq!(ready(editor.retry_reminders()), Err(Stop::Unavailable));
        assert_eq!(phone.profile.bytes(), [0]);
    }
}

#[test]
fn a_new_link_on_the_saved_task_survives_confirmation_of_the_old_removal() {
    for (linked, sync, steps) in [
        (true, false, "PATCH remove"),
        (true, true, "PATCH remove"),
        (false, true, "PATCH"),
    ] {
        let phone = Phone::seeded(false, linked);
        phone.fault.set("newer response");
        let editor = phone.editor();
        let pending = editor.prepare(EDIT, form(sync)).unwrap();
        let result = ready(pending.confirm(Scope::This, None, Back::Tasks));
        assert_eq!(phone.event(), "rescheduled");
        assert!(matches!(result, Err(Stop::Alert { saved: true, .. })));
        assert_eq!(phone.log(), steps);
        assert_eq!(ready(editor.retry_reminders()), Err(Stop::Unavailable));
        assert_eq!(phone.profile.bytes(), [0]);
    }
}

#[test]
fn an_old_removal_cannot_clear_or_replace_the_refreshed_reminder() {
    for series in [false, true] {
        for sync in [false, true] {
            let phone = Phone::seeded(series, true);
            phone.fault.set("slow");
            let editor = phone.editor();
            let pending = editor.prepare(EDIT, form(sync)).unwrap();
            let scope = if series { Scope::All } else { Scope::This };
            let mut save = std::pin::pin!(pending.confirm(scope, None, Back::Tasks));
            let mut cx = Context::from_waker(Waker::noop());
            assert!(save.as_mut().poll(&mut cx).is_pending());
            let mut newer = super::row();
            newer["calendarEventId"] = super::json!("rescheduled");
            phone.fetch(super::json!([newer]));
            let outcome = save.as_mut().poll(&mut cx);
            assert_eq!(phone.event(), "rescheduled");
            assert_eq!(outcome, Poll::Ready(Err(Stop::Unavailable)));
            let expected = if series {
                "PATCH refresh remove"
            } else {
                "PATCH remove"
            };
            assert_eq!(phone.log(), expected);
            assert_eq!(ready(editor.retry_reminders()), Err(Stop::Unavailable));
            assert_eq!(phone.profile.bytes(), [0]);
        }
    }
}

#[test]
fn an_older_calendar_reply_cannot_relink_a_rescheduled_task() {
    let phone = Phone::seeded(false, false);
    phone.fault.set("refresh on create");
    let result = run(&phone, EDIT, form(true), Scope::This);
    assert_eq!(phone.event(), "rescheduled");
    assert_eq!(result, Err(Stop::Unavailable));
    assert_eq!(phone.log(), "PATCH create");
    let next = phone.profile.relaunch();
    let editor = next.editor();
    assert_eq!(
        editor.reminder_review().unwrap().unwrap().message(),
        MESSAGE
    );
    assert_eq!(ready(editor.retry_reminders()), Err(Stop::Unavailable));
    assert!(next.log().is_empty());
}

#[cfg(unix)]
#[path = "restart/directory.rs"]
mod directory;
