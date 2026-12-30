use super::{EDIT, MESSAGE, Phone, Scope, Stop, form, run};
use std::fs::{self, DirBuilder, File, Permissions};
use std::io::{self, ErrorKind};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use yc_mobile::task_record::collection::editor::restart::ReminderFile;

fn mounted(path: &std::path::Path) -> io::Result<ReminderFile> {
    assert_eq!(path.parent(), Some(std::env::temp_dir().as_path()));
    ReminderFile::mount(File::open(std::env::temp_dir())?, path.file_name().unwrap())
}

fn open_marker(path: &std::path::Path) -> io::Result<File> {
    mounted(path)?.open()
}

struct ProfileDir(PathBuf);

impl ProfileDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("reminders-{}-{seq}", std::process::id()));
        DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }

    fn mount(&self, mut phone: Phone) -> Phone {
        phone.profile.mounted = Some(mounted(&self.0));
        phone
    }

    fn marker(&self) -> PathBuf {
        self.0.join("task-reminders")
    }
}

impl Drop for ProfileDir {
    fn drop(&mut self) {
        for name in [self.marker(), self.0.join("previous")] {
            if name.symlink_metadata().is_ok() {
                fs::remove_file(name).unwrap();
            }
        }
        fs::remove_dir(&self.0).unwrap();
    }
}

#[test]
fn the_same_profile_resumes_after_all_handles_are_closed() {
    let a = ProfileDir::new();
    let b = ProfileDir::new();
    {
        let phone = a.mount(Phone::seeded(false, true));
        phone.fault.set("unconfirmed");
        assert!(matches!(
            run(&phone, EDIT, form(true), Scope::This),
            Err(Stop::Alert { saved: true, .. })
        ));
        assert_eq!(phone.log(), "PATCH remove");
    }
    assert_eq!(fs::read(a.marker()).unwrap(), [0]);
    assert_eq!(
        a.marker().metadata().unwrap().permissions().mode() & 0o777,
        0o600
    );
    let other = b.mount(Phone::default());
    assert!(other.editor().reminder_review().unwrap().is_none());
    assert!(other.log().is_empty());
    let first = a.mount(Phone::default());
    let editor = first.editor();
    let review = editor.reminder_review().unwrap().unwrap();
    assert_eq!(review.message(), MESSAGE);
    let later = a.mount(Phone::default());
    assert!(matches!(later.editor().reminder_review(), Err(Stop::Busy)));
    drop(review);
    let editor = later.editor();
    let review = editor.reminder_review().unwrap().unwrap();
    review.acknowledge().unwrap();
    assert!(
        a.mount(Phone::default())
            .editor()
            .reminder_review()
            .unwrap()
            .is_none()
    );
    assert!(first.log().is_empty() && later.log().is_empty());
}

#[test]
fn a_missing_or_shared_profile_does_not_start_an_edit() {
    let dir = ProfileDir::new();
    let mut phone = dir.mount(Phone::seeded(false, true));
    fs::set_permissions(&dir.0, Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        run(&phone, EDIT, form(true), Scope::This),
        Err(Stop::Unavailable)
    );
    assert!(phone.log().is_empty());
    assert!(!dir.marker().exists());
    let child = |name: &str| ReminderFile::mount(File::open(&dir.0).unwrap(), name.as_ref());
    phone.profile.mounted = Some(child("missing"));
    assert!(matches!(
        phone.editor().reminder_review(),
        Err(Stop::Unavailable)
    ));
    assert_eq!(
        child("missing").and_then(|d| d.open()).unwrap_err().kind(),
        ErrorKind::NotFound
    );
    let file = dir.0.join("wrong");
    fs::write(&file, b"").unwrap();
    fs::set_permissions(&file, Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        child("wrong").and_then(|d| d.open()).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    fs::remove_file(file).unwrap();
}

#[test]
fn one_profile_cannot_acknowledge_another_profiles_marker() {
    let a = ProfileDir::new();
    let b = ProfileDir::new();
    open_marker(&a.0).unwrap().set_len(1).unwrap();
    for link in [true, false] {
        if link {
            symlink(a.marker(), b.marker()).unwrap();
        } else {
            fs::hard_link(a.marker(), b.marker()).unwrap();
        }
        let other = b.mount(Phone::default());
        assert!(matches!(
            other.editor().reminder_review(),
            Err(Stop::Unavailable)
        ));
        assert!(other.log().is_empty());
        assert_eq!(fs::read(a.marker()).unwrap(), [0]);
        fs::remove_file(b.marker()).unwrap();
    }
    fs::set_permissions(a.marker(), Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        open_marker(&a.0).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(fs::read(a.marker()).unwrap(), [0]);
}

#[test]
fn replacing_a_profile_while_it_is_open_cannot_redirect_an_edit() {
    let a = ProfileDir::new();
    let b = ProfileDir::new();
    let phone = a.mount(Phone::seeded(false, true));
    assert!(phone.editor().reminder_review().unwrap().is_none());
    let before = open_marker(&a.0).unwrap();
    before.set_len(1).unwrap();
    fs::rename(a.marker(), b.marker()).unwrap();
    assert!(matches!(
        phone.editor().reminder_review(),
        Err(Stop::Unavailable)
    ));
    let replacement = open_marker(&a.0).unwrap();
    assert_eq!(
        run(&phone, EDIT, form(true), Scope::This),
        Err(Stop::Unavailable)
    );
    assert!(phone.log().is_empty());
    assert_eq!(before.metadata().unwrap().len(), 1);
    assert_eq!(replacement.metadata().unwrap().len(), 0);
    fs::remove_file(a.marker()).unwrap();
    fs::rename(b.marker(), a.marker()).unwrap();
    fs::set_permissions(a.marker(), Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(
        phone.editor().reminder_review(),
        Err(Stop::Unavailable)
    ));
    fs::set_permissions(a.marker(), Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        phone.editor().reminder_review().unwrap().unwrap().message(),
        MESSAGE
    );
}

#[test]
fn replacing_the_app_directory_requires_a_new_mount() {
    let a = ProfileDir::new();
    let b = ProfileDir::new();
    let phone = a.mount(Phone::seeded(false, true));
    fs::remove_dir(&b.0).unwrap();
    fs::rename(&a.0, &b.0).unwrap();
    DirBuilder::new().mode(0o700).create(&a.0).unwrap();
    assert_eq!(
        run(&phone, EDIT, form(true), Scope::This),
        Err(Stop::Unavailable)
    );
    assert!(phone.log().is_empty());
    assert!(!a.marker().exists());
    assert!(!b.marker().exists());
    let replacement = a.mount(Phone::default());
    assert!(replacement.editor().reminder_review().unwrap().is_none());
}

#[test]
fn a_file_changed_during_open_never_replaces_the_pending_warning() {
    let account = ProfileDir::new();
    let dir = &account.0;
    let marker = mounted(dir).unwrap();
    marker.open().unwrap().set_len(1).unwrap();
    let path = dir.join("task-reminders");
    let previous = dir.join("previous");
    let other = ProfileDir::new();
    let unrelated = marker.open_with(&|_| open_marker(&other.0));
    assert_eq!(unrelated.unwrap_err().kind(), ErrorKind::NotFound);
    assert!(fs::read(other.marker()).unwrap().is_empty());
    let failed = marker.open_with(&|reopen| {
        fs::rename(&path, &previous)?;
        reopen()
    });
    assert_eq!(failed.unwrap_err().kind(), ErrorKind::NotFound);
    fs::rename(&previous, &path).unwrap();

    let removed = marker.open_with(&|reopen| {
        let handle = reopen()?;
        fs::rename(&path, &previous)?;
        Ok(handle)
    });
    assert_eq!(removed.unwrap_err().kind(), ErrorKind::NotFound);
    fs::rename(&previous, &path).unwrap();

    let shared = marker.open_with(&|reopen| {
        let handle = reopen()?;
        fs::set_permissions(&path, Permissions::from_mode(0o644))?;
        Ok(handle)
    });
    assert_eq!(shared.unwrap_err().kind(), ErrorKind::PermissionDenied);
    fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();

    for before in [true, false] {
        let result = marker.open_with(&|reopen| {
            let acquired = before.then(reopen).transpose()?;
            fs::rename(&path, &previous)?;
            let other = File::create_new(&path)?;
            other.set_permissions(Permissions::from_mode(0o600))?;
            acquired.map_or_else(reopen, Ok::<_, io::Error>)
        });
        assert_eq!(result.unwrap_err().kind(), ErrorKind::NotFound);
        assert!(fs::read(&path).unwrap().is_empty());
        fs::remove_file(&path).unwrap();
        fs::rename(&previous, &path).unwrap();
    }
    assert_eq!(fs::read(&path).unwrap(), [0]);
    fs::remove_file(&path).unwrap();
    assert!(!path.exists());
}

#[test]
fn acknowledging_a_stale_warning_cannot_clear_a_different_profile() {
    let a = ProfileDir::new();
    let b = ProfileDir::new();
    open_marker(&a.0).unwrap().set_len(1).unwrap();
    let phone = a.mount(Phone::default());
    let editor = phone.editor();
    let review = editor.reminder_review().unwrap().unwrap();
    fs::rename(a.marker(), b.marker()).unwrap();
    open_marker(&a.0).unwrap().set_len(1).unwrap();
    assert_eq!(review.acknowledge(), Err(Stop::Unavailable));
    assert_eq!(fs::read(a.marker()).unwrap(), [0]);
    assert_eq!(fs::read(b.marker()).unwrap(), [0]);
    assert!(phone.log().is_empty());
}

#[test]
fn the_profile_must_still_match_when_the_host_returns_the_marker() {
    let a = ProfileDir::new();
    let b = ProfileDir::new();
    let handle = mounted(&a.0).unwrap();
    handle.open().unwrap().set_len(1).unwrap();
    let shared = handle.open_with(&|reopen| {
        let file = reopen()?;
        fs::set_permissions(&a.0, Permissions::from_mode(0o755))?;
        Ok(file)
    });
    assert_eq!(shared.unwrap_err().kind(), ErrorKind::PermissionDenied);
    fs::set_permissions(&a.0, Permissions::from_mode(0o700)).unwrap();
    let result = handle.open_with(&|reopen| {
        let file = reopen()?;
        fs::remove_dir(&b.0)?;
        fs::rename(&a.0, &b.0)?;
        DirBuilder::new().mode(0o700).create(&a.0)?;
        fs::rename(b.marker(), a.marker())?;
        Ok(file)
    });
    assert_eq!(result.unwrap_err().kind(), ErrorKind::NotFound);
    assert_eq!(fs::read(a.marker()).unwrap(), [0]);
    assert!(!b.marker().exists());
}

#[test]
fn switching_profiles_during_review_preserves_the_original_warning() {
    let a = ProfileDir::new();
    open_marker(&a.0).unwrap().set_len(1).unwrap();
    let phone = a.mount(Phone::default());
    let editor = phone.editor();
    let warning = editor.reminder_review().unwrap().unwrap();
    phone.fault.set("reset on open");
    assert_eq!(warning.acknowledge(), Err(Stop::Unavailable));
    assert_eq!(fs::read(a.marker()).unwrap(), [0]);
    assert!(matches!(
        phone.editor().reminder_review(),
        Err(Stop::Unavailable)
    ));
    assert!(phone.log().is_empty());
}

#[test]
fn switching_profiles_while_starting_a_change_leaves_no_pending_edit() {
    let a = ProfileDir::new();
    let phone = a.mount(Phone::seeded(false, true));
    phone.fault.set("reset on open");
    assert_eq!(
        run(&phone, super::DELETE, super::Form::default(), Scope::This),
        Err(Stop::Unavailable)
    );
    assert!(phone.log().is_empty());
    assert!(fs::read(a.marker()).unwrap().is_empty());
    assert!(
        a.mount(Phone::default())
            .editor()
            .reminder_review()
            .unwrap()
            .is_none()
    );
}

#[test]
fn the_app_can_mount_only_one_direct_profile_at_a_time() {
    let a = ProfileDir::new();
    let b = ProfileDir::new();
    open_marker(&b.0).unwrap().set_len(1).unwrap();
    let mount = |name: &std::ffi::OsStr| {
        ReminderFile::mount(File::open(&a.0).unwrap(), name).and_then(|d| d.open())
    };
    for name in [
        "",
        ".",
        "..",
        "child/",
        "one/two",
        "../another",
        "child\0name",
    ] {
        assert_eq!(
            mount(name.as_ref()).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
    }
    assert_eq!(
        mount(b.0.as_os_str()).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    let alias = a.0.join("previous");
    symlink(&b.0, &alias).unwrap();
    assert_eq!(
        mount("previous".as_ref()).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(fs::read(b.marker()).unwrap(), [0]);
    assert!(!a.marker().exists());
}

#[test]
fn switching_profiles_before_a_removal_returns_does_not_clear_or_replace_the_alert() {
    use super::{Back, Context, Poll, Waker};
    for sync in [false, true] {
        let a = ProfileDir::new();
        let b = ProfileDir::new();
        let phone = a.mount(Phone::seeded(false, true));
        phone.fault.set("slow");
        let editor = phone.editor();
        let edit = editor.prepare(EDIT, form(sync)).unwrap();
        let mut task = std::pin::pin!(edit.confirm(Scope::This, None, Back::Pop));
        let mut cx = Context::from_waker(Waker::noop());
        assert_eq!(task.as_mut().poll(&mut cx), Poll::Pending);
        fs::rename(a.marker(), b.marker()).unwrap();
        open_marker(&a.0).unwrap().set_len(1).unwrap();
        assert_eq!(
            task.as_mut().poll(&mut cx),
            Poll::Ready(Err(Stop::Unavailable))
        );
        assert_eq!(phone.log(), "PATCH remove");
        assert_eq!(fs::read(a.marker()).unwrap(), [0]);
        assert_eq!(fs::read(b.marker()).unwrap(), [0]);
    }
}

#[test]
fn a_retry_requires_the_same_profile_before_touching_the_calendar() {
    let a = ProfileDir::new();
    let b = ProfileDir::new();
    let phone = a.mount(Phone::seeded(false, true));
    phone.fault.set("unconfirmed");
    let editor = phone.editor();
    let edit = editor.prepare(EDIT, form(true)).unwrap();
    assert!(matches!(
        super::ready(edit.confirm(Scope::This, None, super::Back::Pop)),
        Err(Stop::Alert { saved: true, .. })
    ));
    fs::rename(a.marker(), b.marker()).unwrap();
    open_marker(&a.0).unwrap().set_len(1).unwrap();
    phone.fault.set("");
    assert_eq!(
        super::ready(editor.retry_reminders()),
        Err(Stop::Unavailable)
    );
    assert_eq!(phone.log(), "PATCH remove");
    assert_eq!(fs::read(a.marker()).unwrap(), [0]);
    assert_eq!(fs::read(b.marker()).unwrap(), [0]);
}

#[test]
fn relaunch_checks_the_restored_profile() {
    use super::{Back, Context, Waker};
    use crate::account::{mounted_as, profile, seed};
    use std::process::{Command, exit};

    const CHILD: &str = "YC_REMINDER_CHILD_PROFILE";
    const INTERRUPTED: i32 = 73;

    // The parent assigned each directory its own sequence number before launch.
    fn account(path: &std::path::Path) -> u32 {
        let name = path.file_name().unwrap().to_str().unwrap();
        let (_, number) = name.rsplit_once('-').unwrap();
        number.parse::<u32>().unwrap() + 1
    }

    if let Some(name) = std::env::var_os(CHILD) {
        let path = std::env::temp_dir().join(&name);
        assert_eq!(path.file_name(), Some(name.as_os_str()));
        assert!(name.as_encoded_bytes().starts_with(b"reminders-"));
        let (mut app, mount, _worker, owner) = mounted_as(account(&path));
        assert_eq!(app.update(profile(account(&path))).unwrap().mount, mount);
        let mut phone = Phone {
            task_mount: Some(mount),
            ..Phone::default()
        };
        phone.profile.mounted = Some(mounted(&path));
        phone.fault.set("slow");
        seed(&owner, &phone);
        let editor = owner.editor(&phone).unwrap();
        let pending = editor.prepare(EDIT, form(true)).unwrap();
        let mut save = std::pin::pin!(pending.confirm(Scope::This, None, Back::Pop));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(save.as_mut().poll(&mut cx).is_pending());
        assert_eq!(phone.log(), "PATCH remove");
        // End the process before the calendar replies, without dropping the pending edit.
        exit(INTERRUPTED);
    }

    let original = ProfileDir::new();
    let other = ProfileDir::new();
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "restart::directory::relaunch_checks_the_restored_profile",
            "--test-threads=1",
        ])
        .env(CHILD, original.0.file_name().unwrap())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(INTERRUPTED));
    assert_eq!(fs::read(original.marker()).unwrap(), [0]);

    let owner_id = account(&original.0);
    let other_id = account(&other.0);
    assert_ne!(other_id, owner_id);
    let (mut app, mount, mut worker, first) = mounted_as(other_id);
    assert_eq!(app.update(profile(other_id)).unwrap().mount, mount);
    let mut second_phone = other.mount(Phone::default());
    second_phone.task_mount = Some(mount);
    let unrelated = first.editor(&second_phone).unwrap();
    assert!(unrelated.reminder_review().unwrap().is_none());
    assert_eq!(fs::read(original.marker()).unwrap(), [0]);

    let restored = app.update(profile(owner_id)).unwrap();
    assert_eq!(
        app.update(profile(account(&original.0))).unwrap().mount,
        restored.mount
    );
    assert!(first.editor(&second_phone).is_none());
    let owner = worker
        .bind(app.task_binding(&restored.mount).unwrap())
        .unwrap();
    let mut phone = original.mount(Phone::default());
    phone.task_mount = Some(restored.mount);
    assert!(first.editor(&phone).is_none());
    let editor = owner.editor(&phone).unwrap();
    let warning = editor.reminder_review().unwrap().unwrap();
    assert_eq!(warning.message(), MESSAGE);
    drop(warning);
    let stale = editor.reminder_review().unwrap().unwrap();
    let signed_out = app.update(Default::default()).unwrap();
    assert!(app.task_binding(&signed_out.mount).is_none());
    assert_eq!(stale.acknowledge(), Err(Stop::Unavailable));
    assert_eq!(fs::read(original.marker()).unwrap(), [0]);

    let returned = app.update(profile(owner_id)).unwrap();
    assert_eq!(
        app.update(profile(account(&original.0))).unwrap().mount,
        returned.mount
    );
    let next = worker
        .bind(app.task_binding(&returned.mount).unwrap())
        .unwrap();
    let mut reopened = original.mount(Phone::default());
    reopened.task_mount = Some(returned.mount);
    let recovered = next.editor(&reopened).unwrap();
    let review = recovered.reminder_review().unwrap().unwrap();
    review.acknowledge().unwrap();
    assert!(recovered.reminder_review().unwrap().is_none());
    assert!(fs::read(original.marker()).unwrap().is_empty());
    assert!(fs::read(other.marker()).unwrap().is_empty());
    assert!(phone.log().is_empty());
    assert!(second_phone.log().is_empty());
    assert!(reopened.log().is_empty());
}
