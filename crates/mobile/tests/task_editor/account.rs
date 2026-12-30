use super::{
    Action, Back, Context, EDIT, NEW, Outcome, Phone, Poll, Scope, Stop, Waker, form, json, ready,
    row,
};
use std::rc::Rc;
use yc_mobile::{
    application::{Application, Mount, TaskWorker, Tasks},
    navigator::{Alias, Auth, Handle, User},
    onboarding::{Accessibility, Reply, Storage, Store},
};

impl yc_mobile::application::MountedEffects for Phone {
    fn task_mount(&self) -> Option<&Mount> {
        self.task_mount.as_ref()
    }
}

fn device(mount: &Mount) -> Phone {
    Phone {
        task_mount: Some(mount.clone()),
        ..Phone::default()
    }
}

pub(super) struct Shell;
impl Storage for Shell {
    type Error = ();

    fn get_item(&self, _: &'static str, reply: Reply<Option<String>, ()>) {
        reply(Ok(Some("true".into())));
    }

    fn set_item(&self, _: &'static str, _: &'static str, _: Reply<(), ()>) {
        panic!("no onboarding write expected")
    }

    fn report_write_error(&self, _: ()) {
        panic!("no onboarding write expected")
    }
}
impl Accessibility for Shell {
    type Error = ();

    fn is_reduce_motion_enabled(&self, _: Reply<bool, ()>) {
        panic!("no onboarding view expected")
    }

    fn on_reduce_motion_changed(&self, _: Box<dyn Fn(bool)>) -> Option<Box<dyn FnOnce()>> {
        panic!("no onboarding view expected")
    }
}

pub(super) fn profile(n: u32) -> Auth {
    Auth {
        loading: false,
        signed_in: true,
        user: Some(User {
            key: Alias(n),
            linked: true,
            instance: Handle::default(),
        }),
    }
}

pub(super) type App = Application<Shell, Shell>;

fn mounted() -> (App, Mount, TaskWorker, Rc<Tasks>) {
    mounted_as(1)
}

pub(super) fn mounted_as(id: u32) -> (App, Mount, TaskWorker, Rc<Tasks>) {
    let mut app = App::mount(Store::new(Shell), profile(id), Shell, |_| {});
    let view = app.render().unwrap();
    let mut worker = TaskWorker::default();
    let tasks = worker.bind(app.task_binding(&view.mount).unwrap()).unwrap();
    (app, view.mount, worker, tasks)
}

pub(super) fn seed(tasks: &Tasks, phone: &Phone) {
    tasks
        .update(|store| {
            let request = store
                .start(Action::Fetch {
                    companion: "pet".into(),
                })
                .unwrap();
            let mut existing = row();
            existing["calendarEventId"] = json!("old");
            assert!(matches!(
                store.settle(request, Ok(&json!([existing])), phone, &mut |_| {}),
                Outcome::Fetched
            ));
        })
        .unwrap();
}

#[test]
fn redraw_preserves_the_list_but_account_replacement_retires_old_callbacks() {
    let (mut app, mount, mut worker, first) = mounted();
    let phone = device(&mount);
    seed(&first, &phone);
    let retired = app.task_binding(&mount).unwrap();
    let redraw = app.update(profile(1)).unwrap();
    assert_eq!(mount, redraw.mount);
    assert!(Rc::ptr_eq(
        &first,
        &worker
            .bind(app.task_binding(&redraw.mount).unwrap())
            .unwrap()
    ));
    assert_eq!(first.update(|s| s.items().len()), Some(1));
    let editor = first.editor(&phone).unwrap();
    let pending = editor.prepare(NEW, form(false)).unwrap();

    let other = app.update(profile(2)).unwrap();
    assert!(!mount.is_live());
    assert!(worker.bind(retired).is_none());
    assert!(app.task_binding(&mount).is_none());
    assert!(first.update(|_| panic!("stale read")).is_none());
    assert!(first.editor(&phone).is_none());
    assert_eq!(
        ready(pending.confirm(Scope::This, None, Back::Home)),
        Err(Stop::Unavailable)
    );
    assert!(phone.log().is_empty());
    let second = worker
        .bind(app.task_binding(&other.mount).unwrap())
        .unwrap();
    assert_eq!(second.update(|s| s.items().len()), Some(0));
    seed(&second, &device(&other.mount));
    let next = app.update(profile(3)).unwrap();
    let third = worker.bind(app.task_binding(&next.mount).unwrap()).unwrap();
    assert_eq!(second.update(|s| s.items().len()), None);
    assert_eq!(third.update(|s| s.items().len()), Some(0));
    let signed_out = app.update(Auth::default()).unwrap();
    assert!(app.task_binding(&signed_out.mount).is_none());
    let again = app.update(profile(1)).unwrap();
    assert!(app.task_binding(&again.mount).is_some());
    assert!(editor.prepare(NEW, form(false)).is_err());
}

#[test]
fn a_new_mount_cannot_complete_a_previous_calendar_edit() {
    let (mut app, mount, mut worker, first) = mounted();
    let phone = device(&mount);
    phone.fault.set("slow");
    seed(&first, &phone);
    let editor = first.editor(&phone).unwrap();
    {
        let pending = editor.prepare(EDIT, form(true)).unwrap();
        let mut save = std::pin::pin!(pending.confirm(Scope::This, None, Back::Pop));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(save.as_mut().poll(&mut cx).is_pending());
        assert_eq!(phone.log(), "PATCH remove");
        let next = app.update(profile(2)).unwrap();
        let other_phone = device(&next.mount);
        let other = worker.bind(app.task_binding(&next.mount).unwrap()).unwrap();
        assert!(
            other
                .editor(&other_phone)
                .unwrap()
                .reminder_review()
                .unwrap()
                .is_none()
        );
        assert_eq!(
            save.as_mut().poll(&mut cx),
            Poll::Ready(Err(Stop::Unavailable))
        );
        assert_eq!(phone.log(), "PATCH remove");
        assert!(other_phone.log().is_empty());
    }
    let returned = app.update(profile(1)).unwrap();
    let resumed = worker
        .bind(app.task_binding(&returned.mount).unwrap())
        .unwrap();
    assert!(resumed.editor(&phone).is_none());
    let mut restored = phone.profile.relaunch();
    restored.task_mount = Some(returned.mount.clone());
    let review = resumed.editor(&restored).unwrap();
    let warning = review.reminder_review().unwrap().unwrap();
    app.dispose();
    assert_eq!(warning.acknowledge(), Err(Stop::Unavailable));
    let (_fresh, fresh, _worker, tasks) = mounted();
    assert!(tasks.editor(&restored).is_none());
    let mut reopened = phone.profile.relaunch();
    reopened.task_mount = Some(fresh);
    let new_editor = tasks.editor(&reopened).unwrap();
    new_editor
        .reminder_review()
        .unwrap()
        .unwrap()
        .acknowledge()
        .unwrap();
    assert!(new_editor.reminder_review().unwrap().is_none());
}

#[test]
fn a_store_change_cannot_reenter_an_editor_or_return_a_result_after_disposal() {
    let (mut app, mount, _worker, tasks) = mounted();
    let phone = device(&mount);
    let editor = tasks.editor(&phone).unwrap();
    let result = tasks.update(|_| {
        assert!(tasks.editor(&phone).is_none());
        assert!(matches!(
            editor.prepare(NEW, form(false)),
            Err(Stop::Unavailable)
        ));
        assert!(tasks.update(|_| ()).is_none());
        app.dispose();
        5
    });
    assert_eq!(result, None);
    assert!(phone.log().is_empty());
}

#[test]
fn loading_keeps_same_account_rows_but_rejects_late_replies() {
    let (mut app, mount, mut worker, first) = mounted();
    let phone = device(&mount);
    let editor = first.editor(&phone).unwrap();
    seed(&first, &phone);
    let load = first
        .update(|s| {
            s.start(Action::Fetch {
                companion: "pet".into(),
            })
            .unwrap()
        })
        .unwrap();
    assert_eq!(first.update(|s| s.loading()), Some(true));
    let mut auth = profile(1);
    auth.loading = true;
    assert!(app.update(auth).is_none());
    let next = app.update(profile(1)).unwrap();
    let tasks = worker.bind(app.task_binding(&next.mount).unwrap()).unwrap();
    assert!(matches!(
        editor.prepare(NEW, form(false)),
        Err(Stop::Unavailable)
    ));
    tasks
        .update(|s| {
            assert!(!s.loading());
            assert!(!s.progress()["pet"].has_request());
            assert!(matches!(
                s.settle(load, Ok(&json!([])), &phone, &mut |_| panic!(
                    "late publish"
                )),
                Outcome::Discarded
            ));
            assert_eq!(s.items().len(), 1);
        })
        .unwrap();
    assert!(tasks.editor(&phone).is_none());
    let current = device(&next.mount);
    let active = tasks.editor(&current).unwrap();
    assert!(active.prepare(EDIT, form(false)).is_ok());
    assert_eq!(first.update(|_| true), None);
}

#[test]
fn signing_out_releases_cached_tasks_even_when_the_same_profile_signs_back_in() {
    let (mut app, _, mut worker, first) = mounted();
    let phone = Phone::default();
    seed(&first, &phone);
    for linked in [true, false] {
        let auth = if linked {
            Auth {
                signed_in: false,
                ..profile(1)
            }
        } else {
            let mut missing = profile(1);
            missing.user.as_mut().unwrap().linked = false;
            missing
        };
        let out = app.update(auth).unwrap();
        assert!(app.task_binding(&out.mount).is_none());
        let next = app.update(profile(1)).unwrap();
        let tasks = worker.bind(app.task_binding(&next.mount).unwrap()).unwrap();
        assert_eq!(tasks.update(|s| s.items().len()), Some(0));
        seed(&tasks, &phone);
    }
}

#[test]
fn the_ui_can_switch_profiles_while_the_editor_worker_waits_for_the_calendar() {
    use std::{sync::mpsc::sync_channel, thread};
    let mut app = App::mount(Store::new(Shell), profile(1), Shell, |_| {});
    let view = app.render().unwrap();
    let first = app.task_binding(&view.mount).unwrap();
    let original = view.mount.clone();
    let (started, waiting) = sync_channel(0);
    let (resume, changed) = sync_channel(0);
    let worker = thread::spawn(move || {
        let mut worker = TaskWorker::default();
        let owner = worker.bind(first).unwrap();
        let phone = device(&original);
        phone.fault.set("slow");
        seed(&owner, &phone);
        let editor = owner.editor(&phone).unwrap();
        let pending = editor.prepare(EDIT, form(true)).unwrap();
        let mut save = std::pin::pin!(pending.confirm(Scope::This, None, Back::Pop));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(save.as_mut().poll(&mut cx).is_pending());
        assert_eq!(phone.log(), "PATCH remove");
        started.send(thread::current().id()).unwrap();
        let next = worker.bind(changed.recv().unwrap()).unwrap();
        assert_eq!(
            save.as_mut().poll(&mut cx),
            Poll::Ready(Err(Stop::Unavailable))
        );
        assert_eq!(phone.log(), "PATCH remove");
        assert!(owner.update(|_| ()).is_none());
        assert_eq!(next.update(|s| s.items().len()), Some(0));
    });
    assert_ne!(waiting.recv().unwrap(), thread::current().id());
    let other = app.update(profile(2)).unwrap();
    assert!(!view.mount.is_live());
    resume
        .send(app.task_binding(&other.mount).unwrap())
        .unwrap();
    worker.join().unwrap();
}

#[test]
fn a_worker_never_replaces_a_live_view_with_another_app() {
    let (mut app, mount, mut worker, first) = mounted();
    let (mut other, other_mount, _worker, _second) = mounted();
    let phone = Phone::default();
    seed(&first, &phone);
    assert!(
        worker
            .bind(other.task_binding(&other_mount).unwrap())
            .is_none()
    );
    let current = worker.bind(app.task_binding(&mount).unwrap()).unwrap();
    assert!(Rc::ptr_eq(&current, &first));
    assert_eq!(current.update(|s| s.items().len()), Some(1));
}

#[test]
fn an_editor_cannot_use_another_screens_calendar() {
    let (mut app, mount, mut worker, first) = mounted();
    let (_other_app, other_mount, _other_worker, other) = mounted();
    let first_phone = device(&mount);
    let second_phone = device(&other_mount);
    assert!(first.editor(&Phone::default()).is_none());
    assert!(first.editor(&first_phone).is_some());
    assert!(other.editor(&second_phone).is_some());
    assert!(first.editor(&second_phone).is_none());
    assert!(other.editor(&first_phone).is_none());
    let replacement = app.update(profile(2)).unwrap();
    assert!(!mount.is_live());
    assert!(other_mount.is_live());
    let next = worker
        .bind(app.task_binding(&replacement.mount).unwrap())
        .unwrap();
    assert!(next.editor(&first_phone).is_none());
    assert!(next.editor(&second_phone).is_none());
    assert!(first_phone.log().is_empty());
    assert!(second_phone.log().is_empty());
}
