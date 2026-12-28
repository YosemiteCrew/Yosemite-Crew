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
pub enum Usage {
    Unused,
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

    /// Check the bytes of the exact stored version while holding its reservation.
    pub fn retry(
        &self,
        owner: &str,
        now: i64,
        usage: Usage,
        file: &Selection<'_>,
        stored: &[u8],
    ) -> Option<Placement> {
        (usage == Usage::Unused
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

    /// Recheck in the storage transaction that retires the exact pending version.
    pub fn reclaimable(&self, owner: &str, now: i64, usage: Usage) -> bool {
        self.owner == owner && now >= self.retain_until && usage == Usage::Unused
    }
}
