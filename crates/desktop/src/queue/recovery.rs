//! Explicit review of incompatible changes before the queue becomes replayable.
use super::{Mutation, Queue};
use serde_json::value::RawValue;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use tempfile::{Builder, NamedTempFile};

#[cfg(all(test, unix))]
mod tests;

/// A snapshot for review. The queued changes are deliberately omitted from diagnostics.
pub struct RecoveryPlan {
    reviewed_directory: PathBuf,
    source: PathBuf,
    backup: PathBuf,
    // Keep both inodes allocated even if their directory entries are replaced.
    source_file: File,
    backup_file: File,
    original: Vec<u8>,
    replacement: Box<RawValue>,
    rejected: Vec<usize>,
    retained: usize,
}

impl RecoveryPlan {
    fn verify(&self, path: &Path) -> io::Result<()> {
        if path != self.source
            || self.backup.parent() != path.parent()
            || snapshot(&self.backup, Some(&self.backup_file), true)?.1 != self.original
            || snapshot(path, Some(&self.source_file), false)?.1 != self.original
        {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "Queue or recovery backup changed",
            ));
        }
        Ok(())
    }

    /// Zero-based positions in the original array, in file order.
    pub fn rejected_positions(&self) -> &[usize] {
        &self.rejected
    }

    pub fn retained_count(&self) -> usize {
        self.retained
    }

    pub fn backup_path(&self) -> &Path {
        &self.backup
    }

    fn commit(&self, path: &Path, next: NamedTempFile, directory: &File) -> io::Result<()> {
        self.verify(path)?;
        next.persist(path)?;
        directory.sync_all()
    }
}

fn directory_handle(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Directory handles require FILE_FLAG_BACKUP_SEMANTICS. FlushFileBuffers
        // requires write access and may still fail on some filesystems.
        options.write(true).custom_flags(0x0200_0000);
    }
    options.open(path)
}

#[cfg(unix)]
fn identity(metadata: &std::fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (metadata.dev(), metadata.ino())
}

fn snapshot(path: &Path, reviewed: Option<&File>, _private: bool) -> io::Result<(File, Vec<u8>)> {
    let before = path.symlink_metadata()?;
    if !before.is_file() || path.canonicalize()? != path {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            "Expected a regular file",
        ));
    }
    let mut file = super::file_options().open(path)?;
    let opened = file.metadata()?;
    if !opened.is_file() || opened.permissions().readonly() {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            "Read-only queue file",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if identity(&before) != identity(&opened)
            || opened.nlink() != 1
            || opened.mode() & 0o600 != 0o600
            || (_private && opened.mode() & 0o077 != 0)
            || matches!(reviewed, Some(previous) if identity(&previous.metadata()?) != identity(&opened))
        {
            return Err(io::Error::new(
                ErrorKind::PermissionDenied,
                "Queue file identity or permissions changed",
            ));
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if let Some(previous) = reviewed
            && previous.metadata()?.creation_time() != opened.creation_time()
        {
            return Err(io::Error::new(ErrorKind::InvalidData, "Queue file changed"));
        }
    }
    let bytes = read_snapshot(&mut file, path, &opened)?;
    Ok((file, bytes))
}

fn read_snapshot(
    file: &mut File,
    _path: &Path,
    _opened: &std::fs::Metadata,
) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let after = _path.symlink_metadata()?;
        if identity(_opened) != identity(&after)
            || (_opened.ctime(), _opened.ctime_nsec()) != (after.ctime(), after.ctime_nsec())
        {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "Queue file changed during read",
            ));
        }
    }
    Ok(bytes)
}

fn save_backup(
    mut copy: NamedTempFile,
    directory: &File,
    original: &[u8],
) -> io::Result<(File, PathBuf)> {
    copy.write_all(original)?;
    copy.as_file().sync_all()?;
    let backup = copy.keep()?;
    directory.sync_all()?;
    Ok(backup)
}

impl Queue {
    fn recovery_queue(&self) -> io::Result<Self> {
        self.validate_directory()?;
        Ok(Self::new(&self.directory.canonicalize()?))
    }

    /// Keep a private, durable copy for review. A compatible array needs no migration.
    /// The original stays in place, blocking replay even across a restart.
    /// Requires a filesystem that supports opening and syncing the queue directory.
    pub fn prepare_recovery(&self) -> io::Result<Option<RecoveryPlan>> {
        let queue = self.recovery_queue()?;
        let _writer = queue.writer()?;
        let source = queue.path();
        let (source_file, original) = snapshot(&source, None, false)?;
        let rows: Vec<&RawValue> = serde_json::from_slice(&original).map_err(|_| {
            io::Error::new(ErrorKind::InvalidData, "Expected a JSON array of changes")
        })?;
        let ids: Vec<_> = rows
            .iter()
            .map(|row| {
                serde_json::from_str::<Mutation>(row.get())
                    .ok()
                    .map(|entry| entry.id)
            })
            .collect();
        let mut counts = HashMap::new();
        for id in ids.iter().flatten() {
            *counts.entry(id.as_str()).or_insert(0usize) += 1;
        }
        let mut rejected = Vec::new();
        let mut retained = Vec::new();
        for (index, row) in rows.into_iter().enumerate() {
            if ids[index]
                .as_ref()
                .is_some_and(|id| !id.trim().is_empty() && counts.get(id.as_str()) == Some(&1))
            {
                retained.push(row);
            } else {
                rejected.push(index);
            }
        }
        if rejected.is_empty() {
            return Ok(None);
        }

        // Retain original JSON tokens, including fields unknown to this client.
        let replacement = serde_json::value::to_raw_value(&retained)?;
        let retained = retained.len();
        let (backup_file, backup) = queue.backup(&original)?;
        Ok(Some(RecoveryPlan {
            reviewed_directory: self.directory.clone(),
            source,
            backup,
            source_file,
            backup_file,
            original,
            replacement,
            rejected,
            retained,
        }))
    }

    fn backup(&self, original: &[u8]) -> io::Result<(File, PathBuf)> {
        // Require directory sync support before creating a recovery file.
        let directory = directory_handle(&self.directory)?;
        let copy = Builder::new()
            .prefix("sync-queue-")
            .suffix(".bak")
            .tempfile_in(&self.directory)?;
        save_backup(copy, &directory, original)
    }

    /// Approve replay of all retained changes, including those after rejected positions.
    /// Call only after reviewing dependencies and reconciling rejected changes.
    /// A stale plan or missing backup requires a new review. The backup is never removed.
    /// If the final directory sync fails, the replacement may already be visible.
    pub fn apply_reviewed_recovery(&self, plan: &RecoveryPlan) -> io::Result<()> {
        let queue = self.recovery_queue()?;
        if self.directory.as_os_str() != plan.reviewed_directory.as_os_str() {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "Queue directory differs from reviewed location",
            ));
        }
        let _writer = queue.writer()?;
        let path = queue.path();
        let directory = directory_handle(&queue.directory)?;
        // Never stage user data in a different queue. Recheck after the slow
        // write and sync, just before the atomic rename.
        plan.verify(&path)?;
        let next = queue.stage(&plan.replacement)?;
        plan.commit(&path, next, &directory)
    }
}
