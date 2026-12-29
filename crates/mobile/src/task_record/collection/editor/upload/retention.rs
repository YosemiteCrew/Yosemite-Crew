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
    version: Option<String>,
    retain_until: i64,
}

pub struct Placement(pub(super) Option<String>);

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
            version: None,
            retain_until,
        })
    }
}

impl PendingFile {
    pub fn key(&self) -> &str {
        &self.key
    }
    /// Return only after persisting the reservation for the new destination.
    pub fn transfer(&self) -> Placement {
        Placement(None)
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
        self.version.get_or_insert_with(|| version.to_owned()) == version
    }

    fn matches(&self, usage: Usage<'_>) -> bool {
        matches!(usage, Usage::Unused { key, version }
            if self.key == key && self.version.as_deref() == Some(version))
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
            .then(|| Placement(Some(self.key.clone())))
    }

    /// Recheck inside the storage transaction. Retire only the observed version,
    /// or just the empty reservation if the provider confirmed absence.
    pub fn reclaimable(&self, owner: &str, now: i64, usage: Usage<'_>) -> bool {
        self.owner == owner
            && now >= self.retain_until
            && (self.matches(usage)
                || (self.version.is_none()
                    && matches!(usage, Usage::Absent { key } if self.key == key)))
    }
}
