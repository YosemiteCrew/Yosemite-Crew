//! A reminder edit can outlive the screen or the app. Persist only whether
//! a change still needs attention, never the task or a replayable request.

use super::{Editor, Effects, Stop};
use std::fs::File;

const REVIEW: &str = "A previous reminder change could not be confirmed. Check your calendar before changing reminders.";

pub(super) struct Change(Option<File>);

fn open(editor: &Editor<'_, impl Effects>) -> Result<(File, bool), Stop> {
    let file = editor
        .effects
        .reminder_file()
        .map_err(|_| Stop::Unavailable)?;
    editor.current()?;
    file.try_lock().map_err(|err| match err {
        std::fs::TryLockError::WouldBlock => Stop::Busy,
        std::fs::TryLockError::Error(_) => Stop::Unavailable,
    })?;
    let len = file.metadata().map_err(|_| Stop::Unavailable)?.len();
    Ok((file, len != 0))
}

impl Change {
    pub(super) fn begin(editor: &Editor<'_, impl Effects>, needed: bool) -> Result<Self, Stop> {
        if !needed {
            return Ok(Self(None));
        }
        let (file, pending) = open(editor)?;
        if pending {
            return Err(Stop::Alert {
                title: "Check your calendar",
                message: REVIEW.into(),
                saved: false,
            });
        }
        file.set_len(1)
            .and_then(|_| file.sync_all())
            .map_err(|_| Stop::Unavailable)?;
        Ok(Self(Some(file)))
    }

    fn same_marker(&self, _effects: &impl Effects) -> Result<(), Stop> {
        #[cfg(unix)]
        if let Some(file) = &self.0 {
            _effects
                .reminder_file()
                .and_then(|current| current.metadata())
                .and_then(|entry| ReminderFile::same_file(file, &entry))
                .map_err(|_| Stop::Unavailable)?;
        }
        Ok(())
    }

    pub(super) fn verify(&self, editor: &Editor<'_, impl Effects>) -> Result<(), Stop> {
        editor.current()?;
        self.same_marker(editor.effects)?;
        editor.current()
    }

    pub(super) fn finish(self, editor: &Editor<'_, impl Effects>) -> Result<(), Stop> {
        self.verify(editor)?;
        self.clear()
    }

    /// The form never sent a task. Roll back only the original locked marker,
    /// even if the user left during attachment selection.
    pub(super) fn cancel_unsent(self, effects: &impl Effects) -> Result<(), Stop> {
        self.same_marker(effects)?;
        self.clear()
    }

    fn clear(self) -> Result<(), Stop> {
        if let Some(file) = self.0 {
            file.set_len(0)
                .and_then(|_| file.sync_all())
                .map_err(|_| Stop::Unavailable)?;
        }
        Ok(())
    }
}

#[must_use]
pub struct Review<'a, 'store, E> {
    editor: &'a Editor<'store, E>,
    file: File,
}

impl<E: Effects> Review<'_, '_, E> {
    pub fn message(&self) -> &'static str {
        REVIEW
    }

    /// Only after the user checks the calendar. Dismissing the warning
    /// leaves it available on the next launch.
    pub fn acknowledge(self) -> Result<(), Stop> {
        Change(Some(self.file)).finish(self.editor)
    }
}

impl<'store, E: Effects> Editor<'store, E> {
    /// Check once after restoring the selected account. This never repeats
    /// the save, removal or creation, even when the task list is empty.
    pub fn reminder_review(&self) -> Result<Option<Review<'_, 'store, E>>, Stop> {
        self.current()?;
        let (file, pending) = open(self)?;
        Ok(pending.then_some(Review { editor: self, file }))
    }
}

/// A reminder checkpoint bound to one mounted profile. Keep this handle while
/// the profile is active. Mount again only after restoring the same account.
#[cfg(unix)]
pub struct ReminderFile {
    root: File,
    profile: std::ffi::OsString,
    directory: File,
    uid: u32,
    marker: std::cell::OnceCell<File>,
}

#[cfg(unix)]
type Reopen<'a> = dyn Fn() -> std::io::Result<File> + 'a;

#[cfg(unix)]
impl ReminderFile {
    /// Supply the app's open profiles directory and one existing profile name.
    pub fn mount(root: File, profile: &std::ffi::OsStr) -> std::io::Result<Self> {
        use std::os::unix::ffi::OsStrExt;
        let name = profile.as_bytes();
        if matches!(name, b"" | b"." | b"..") || name.contains(&b'/') || name.contains(&0) {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        use std::os::unix::fs::MetadataExt;
        let (directory, info) = Self::profile_dir(&root, profile)?;
        Ok(Self {
            root,
            profile: profile.to_owned(),
            directory,
            uid: info.uid(),
            marker: std::cell::OnceCell::new(),
        })
    }

    fn profile_dir(
        root: &File,
        profile: &std::ffi::OsStr,
    ) -> std::io::Result<(File, std::fs::Metadata)> {
        use rustix::fs::{Mode, OFlags, openat};
        use std::os::unix::fs::MetadataExt;
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let file = match openat(root, profile, flags, Mode::empty()) {
            Ok(fd) => File::from(fd),
            Err(rustix::io::Errno::NOTDIR | rustix::io::Errno::LOOP) => {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            Err(e) => return Err(e.into()),
        };
        let info = file.metadata()?;
        if info.mode() & 0o077 != 0 {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        Ok((file, info))
    }

    fn verify_profile(&self) -> std::io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let (_, directory) = Self::profile_dir(&self.root, &self.profile)?;
        if directory.uid() != self.uid {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        Self::same_file(&self.directory, &directory)
    }

    fn same_file(file: &File, named: &std::fs::Metadata) -> std::io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let actual = file.metadata()?;
        if (named.dev(), named.ino()) != (actual.dev(), actual.ino()) {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        Ok(())
    }

    fn marker(&self, create: bool) -> std::io::Result<(File, std::fs::Metadata)> {
        use rustix::fs::{Mode, OFlags, openat};
        use std::os::unix::fs::MetadataExt;
        let mut flags = OFlags::RDWR | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOFOLLOW;
        if create {
            flags |= OFlags::CREATE | OFlags::EXCL;
        }
        let file = File::from(openat(
            &self.directory,
            "task-reminders",
            flags,
            Mode::RUSR | Mode::WUSR,
        )?);
        let info = file.metadata()?;
        if !info.is_file()
            || info.nlink() != 1
            || info.mode() & 0o777 != 0o600
            || info.uid() != self.uid
        {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        Ok((file, info))
    }

    /// Return a fresh handle for each edit, including concurrent editors.
    pub fn open(&self) -> std::io::Result<File> {
        self.open_with(&|reopen| reopen())
    }

    /// The platform can coordinate the reopen with profile changes. Both the
    /// returned handle and the current entry must still belong to this mount.
    pub fn open_with(
        &self,
        coordinate: &dyn Fn(&Reopen<'_>) -> std::io::Result<File>,
    ) -> std::io::Result<File> {
        use std::io::ErrorKind;
        self.verify_profile()?;
        let marker = match self.marker.get() {
            Some(marker) => marker,
            None => {
                let (held, _) = match self.marker(false) {
                    Err(e) if e.kind() == ErrorKind::NotFound => self.marker(true)?,
                    other => other?,
                };
                self.directory.sync_all()?;
                self.marker.get_or_init(|| held)
            }
        };
        let file = coordinate(&|| self.marker(false).map(|(file, _)| file))?;
        self.verify_profile()?;
        let (_, named) = self.marker(false)?;
        Self::same_file(&file, &named)?;
        Self::same_file(marker, &named)?;
        Ok(file)
    }
}
