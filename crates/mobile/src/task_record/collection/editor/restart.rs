//! A reminder edit can outlive the screen or the app. Persist only whether
//! a change still needs attention, never the task or a replayable request.

use super::{Editor, Effects, Stop};
use std::fs::File;

const REVIEW: &str = "A previous reminder change could not be confirmed. Check your calendar before changing reminders.";

pub(super) struct Change(Option<File>);

fn open(effects: &impl Effects) -> Result<(File, bool), Stop> {
    let file = effects.reminder_file().map_err(|_| Stop::Unavailable)?;
    file.try_lock().map_err(|err| match err {
        std::fs::TryLockError::WouldBlock => Stop::Busy,
        std::fs::TryLockError::Error(_) => Stop::Unavailable,
    })?;
    let len = file.metadata().map_err(|_| Stop::Unavailable)?.len();
    Ok((file, len != 0))
}

impl Change {
    pub(super) fn begin(effects: &impl Effects, needed: bool) -> Result<Self, Stop> {
        if !needed {
            return Ok(Self(None));
        }
        let (file, pending) = open(effects)?;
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
    pub(super) fn finish(self) -> Result<(), Stop> {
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
    check: Change,
}

impl<E: Effects> Review<'_, '_, E> {
    pub fn message(&self) -> &'static str {
        REVIEW
    }

    /// Only after the user checks the calendar. Dismissing the warning
    /// leaves it available on the next launch.
    pub fn acknowledge(self) -> Result<(), Stop> {
        self.editor.current()?;
        self.check.finish()
    }
}

impl<'store, E: Effects> Editor<'store, E> {
    /// Check once after restoring the selected account. This never repeats
    /// the save, removal or creation, even when the task list is empty.
    pub fn reminder_review(&self) -> Result<Option<Review<'_, 'store, E>>, Stop> {
        self.current()?;
        let (file, pending) = open(self.effects)?;
        Ok(pending.then_some(Review {
            editor: self,
            check: Change(Some(file)),
        }))
    }
}
