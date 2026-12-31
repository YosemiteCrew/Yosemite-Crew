//! Retention decisions for a pending task attachment. The storage adapter
//! serializes retries and retirement with task writes and other references.

use super::super::Scope;

/// One freshly issued destination. The source bytes live only for this check.
pub struct Selection<'a> {
    pub companion: &'a str,
    pub task: Option<&'a str>,
    pub scope: Scope,
    pub picker_id: Option<&'a str>,
    pub mime: &'a str,
    pub bytes: &'a [u8],
    pub key: &'a str,
}

/// Only an authoritative check of all references and outstanding writes can
/// establish that a previous submission left this object unused.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Usage<'a> {
    /// No upload exists. Only the reservation can be retired.
    Absent {
        key: &'a str,
    },
    /// The provider confirmed this version is stable and has no references or pending writes.
    Unused {
        key: &'a str,
        version: &'a str,
    },
    Attached,
    Unconfirmed,
}

/// Keep this record with the pending object in storage, outside the task form.
/// Neither a picker URI nor a temporary upload link is a durable identity.
pub struct PendingFile {
    owner: String,
    companion: String,
    task: Option<String>,
    scope: Scope,
    picker_id: Option<String>,
    mime: String,
    key: String,
    upload: Upload,
    retain_until: i64,
}

enum Upload {
    Pending,
    Unversioned,
    Recorded(String),
}

pub struct Placement {
    pub(super) issued: String,
    pub(super) reuse: Option<String>,
}

/// The destination accepted this particular file.
pub struct Uploaded(pub(super) String);

impl Selection<'_> {
    /// Use the provider's clock and retention policy. The retry window
    /// must extend beyond the time the destination will accept new uploads.
    pub fn pending(
        &self,
        owner: &str,
        upload_until: i64,
        retain_until: i64,
    ) -> Option<PendingFile> {
        if owner.trim().is_empty()
            || self.key.trim().is_empty()
            || upload_until <= 0
            || retain_until <= upload_until
        {
            return None;
        }
        Some(PendingFile {
            owner: owner.to_owned(),
            companion: self.companion.to_owned(),
            task: self.task.map(str::to_owned),
            scope: self.scope,
            picker_id: self
                .picker_id
                .filter(|v| !v.trim().is_empty())
                .map(str::to_owned),
            mime: self.mime.to_owned(),
            key: self.key.to_owned(),
            upload: Upload::Pending,
            retain_until,
        })
    }
}

impl PendingFile {
    pub fn key(&self) -> &str {
        &self.key
    }
    /// Return only after persisting the reservation for the new destination.
    pub fn transfer(&self) -> Option<Placement> {
        matches!(self.upload, Upload::Pending).then(|| Placement {
            issued: self.key.clone(),
            reuse: None,
        })
    }

    /// A successful unversioned write can be attached, but is never evidence
    /// that a particular version may be reused or deleted.
    pub fn confirm_upload(
        &mut self,
        owner: &str,
        key: &str,
        status: u16,
        version: Option<&str>,
    ) -> Option<Uploaded> {
        if !(200..300).contains(&status) {
            return None;
        }
        let accepted = match version {
            None | Some("null") => {
                if self.owner != owner
                    || self.key != key
                    || matches!(self.upload, Upload::Recorded(_))
                {
                    return None;
                }
                self.upload = Upload::Unversioned;
                true
            }
            Some(id) => self.record_upload(owner, key, id),
        };
        accepted.then(|| Uploaded(key.to_owned()))
    }

    /// Record the provider's immutable upload receipt with the reservation.
    /// A later observation may confirm it, but cannot replace it.
    pub fn record_upload(&mut self, owner: &str, key: &str, version: &str) -> bool {
        if owner != self.owner
            || key != self.key
            || version.trim().is_empty()
            || version.trim() != version
            || version == "null"
        {
            return false;
        }
        match &self.upload {
            Upload::Pending => {
                self.upload = Upload::Recorded(version.to_owned());
                true
            }
            Upload::Recorded(previous) => previous == version,
            Upload::Unversioned => false,
        }
    }

    fn matches(&self, usage: Usage<'_>) -> bool {
        matches!((&self.upload, usage), (Upload::Recorded(previous), Usage::Unused { key, version })
            if self.key == key && previous == version)
    }

    /// Check the bytes of the exact stored version while holding its reservation.
    pub fn retry(
        &self,
        owner: &str,
        now: i64,
        usage: Usage<'_>,
        file: &Selection<'_>,
        stored: &[u8],
    ) -> Option<Placement> {
        (self.matches(usage)
            && now > 0
            && now < self.retain_until
            && self.owner == owner
            && self.companion == file.companion
            && self.task.as_deref() == file.task
            && self.scope == file.scope
            && self.picker_id.is_some()
            && self.picker_id.as_deref() == file.picker_id
            && self.mime == file.mime
            && file.bytes == stored)
            .then(|| Placement {
                issued: file.key.to_owned(),
                reuse: Some(self.key.clone()),
            })
    }

    /// Recheck inside the storage transaction. Retire only the observed version,
    /// or just the empty reservation if the provider confirmed absence.
    pub fn reclaimable(&self, owner: &str, now: i64, usage: Usage<'_>) -> bool {
        self.owner == owner
            && now >= self.retain_until
            && (self.matches(usage)
                || (matches!(self.upload, Upload::Pending)
                    && matches!(usage, Usage::Absent { key } if self.key == key)))
    }
}
