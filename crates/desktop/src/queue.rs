//! The desktop's persistent queue of changes waiting for a connection.
mod recovery;
pub use recovery::RecoveryPlan;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tempfile::NamedTempFile;

const MAX_RETRIES: u64 = 5;
const BATCH_SIZE: usize = 10;
static SEQUENCE: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Create,
    Update,
    Delete,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    #[serde(rename = "type")]
    pub kind: Kind,
    pub entity_type: String,
    pub entity_id: String,
    pub data: Option<Map<String, Value>>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Mutation {
    #[serde(flatten)]
    pub change: Change,
    pub id: String,
    pub timestamp: i64,
    pub retry_count: u64,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

impl Mutation {
    pub fn failed(&self) -> bool {
        self.retry_count >= MAX_RETRIES
    }

    fn retry(&mut self) -> io::Result<()> {
        self.retry_count = self
            .retry_count
            .checked_add(1)
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "Invalid retry count"))?;
        Ok(())
    }
}

pub struct Queue {
    directory: PathBuf,
}

pub(crate) struct QueueLock(File);

impl Drop for QueueLock {
    fn drop(&mut self) {
        // A child starting during a batch can still hold a copy of this handle.
        // Release the lock when the operation ends, including early returns.
        let _ = self.0.unlock();
    }
}

fn file_options() -> fs::OpenOptions {
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    options
}

fn regular_file(file: File) -> io::Result<File> {
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(&file.metadata()?) != 1 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "Expected a regular file",
        ));
    }
    Ok(file)
}

impl Queue {
    pub fn new(directory: &Path) -> Self {
        Self {
            directory: directory.to_owned(),
        }
    }

    fn path(&self) -> PathBuf {
        self.directory.join("sync-queue.json")
    }

    pub fn all(&self) -> io::Result<Vec<Mutation>> {
        match self
            .validate_directory()
            .and_then(|_| file_options().open(self.path()))
        {
            Ok(file) => {
                let entries: Vec<Mutation> = serde_json::from_reader(regular_file(file)?)?;
                let mut ids = HashSet::with_capacity(entries.len());
                if entries
                    .iter()
                    .any(|entry| entry.id.trim().is_empty() || !ids.insert(&entry.id))
                {
                    return Err(io::Error::new(
                        ErrorKind::InvalidData,
                        "Ambiguous pending change",
                    ));
                }
                Ok(entries)
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    pub fn peek(&self, limit: Option<usize>) -> io::Result<Vec<Mutation>> {
        let mut entries = self.all()?;
        entries.truncate(limit.unwrap_or(BATCH_SIZE));
        Ok(entries)
    }

    fn validate_directory(&self) -> io::Result<()> {
        if !self.directory.symlink_metadata()?.is_dir() {
            return Err(io::Error::new(
                ErrorKind::PermissionDenied,
                "Expected a queue directory",
            ));
        }
        Ok(())
    }

    fn lock_options(&self) -> io::Result<fs::OpenOptions> {
        fs::create_dir_all(&self.directory)?;
        self.validate_directory()?;
        let mut options = file_options();
        options.create(true).truncate(false).write(true);
        Ok(options)
    }

    fn writer(&self) -> io::Result<QueueLock> {
        let lock = regular_file(
            self.lock_options()?
                .open(self.directory.join("sync-queue.lock"))?,
        )?;
        lock.lock()?;
        Ok(QueueLock(lock))
    }

    pub(crate) fn begin_delivery(&self) -> io::Result<(QueueLock, Vec<Mutation>)> {
        let lock = regular_file(
            self.lock_options()?
                .open(self.directory.join("sync-delivery.lock"))?,
        )?;
        lock.try_lock()?;
        let lock = QueueLock(lock);
        let _writer = self.writer()?;
        Ok((lock, self.peek(None)?))
    }

    fn stage(&self, entries: &(impl Serialize + ?Sized)) -> io::Result<NamedTempFile> {
        let mut next = NamedTempFile::new_in(&self.directory)?;
        serde_json::to_writer(&mut next, entries)?;
        next.as_file().sync_all()?;
        Ok(next)
    }

    fn save(&self, entries: &[Mutation]) -> io::Result<()> {
        self.stage(entries)?.persist(self.path())?;
        #[cfg(unix)]
        File::open(&self.directory)?.sync_all()?;
        Ok(())
    }

    fn update<R>(&self, edit: impl FnOnce(&mut Vec<Mutation>) -> io::Result<R>) -> io::Result<R> {
        let _writer = self.writer()?;
        let mut entries = self.all()?;
        let result = edit(&mut entries)?;
        self.save(&entries)?;
        Ok(result)
    }

    pub fn push(&self, change: Change, timestamp: i64) -> io::Result<Mutation> {
        self.update(|entries| {
            let id = loop {
                let seq = SEQUENCE.fetch_add(1, Ordering::Relaxed);
                let candidate = format!("mutation-{timestamp}-{seq}");
                if !entries.iter().any(|entry| entry.id == candidate) {
                    break candidate;
                }
            };
            let entry = Mutation {
                change,
                id,
                timestamp,
                retry_count: 0,
                extra: Map::new(),
            };
            entries.push(entry.clone());
            Ok(entry)
        })
    }

    pub fn pop(&self, id: &str) -> io::Result<bool> {
        self.update(|entries| {
            let Some(index) = entries.iter().position(|entry| entry.id == id) else {
                return Ok(false);
            };
            entries.remove(index);
            Ok(true)
        })
    }

    pub fn mark_failed(&self, id: &str) -> io::Result<Option<Mutation>> {
        self.update(|entries| {
            let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
                return Ok(None);
            };
            entry.retry()?;
            Ok(Some(entry.clone()))
        })
    }

    pub(crate) fn finish_delivery(&self, sent: &Mutation, accepted: bool) -> io::Result<()> {
        self.update(|entries| {
            let index = entries.iter().position(|row| row == sent).ok_or_else(|| {
                io::Error::new(ErrorKind::InvalidData, "Pending change was replaced")
            })?;
            if accepted {
                entries.remove(index);
            } else {
                entries[index].retry()?;
            }
            Ok(())
        })
    }

    pub fn clear(&self) -> io::Result<()> {
        let _writer = self.writer()?;
        self.save(&[])
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn an_inherited_handle_cannot_delay_the_next_delivery() {
        let dir = tempfile::tempdir().unwrap();
        let queue = Queue::new(dir.path());
        let (batch, _) = queue.begin_delivery().unwrap();
        let inherited = batch.0.try_clone().unwrap();
        assert!(matches!(queue.begin_delivery(), Err(e) if e.kind() == ErrorKind::WouldBlock));
        drop(batch);
        let next = queue.begin_delivery().unwrap();
        drop(inherited);
        assert!(matches!(queue.begin_delivery(), Err(e) if e.kind() == ErrorKind::WouldBlock));
        drop(next);
        queue.begin_delivery().unwrap();
    }

    #[test]
    fn an_inherited_handle_cannot_hold_the_writer_after_the_edit() {
        let dir = tempfile::tempdir().unwrap();
        let queue = Queue::new(dir.path());
        let writer = queue.writer().unwrap();
        let inherited = writer.0.try_clone().unwrap();
        let other = queue
            .lock_options()
            .unwrap()
            .open(dir.path().join("sync-queue.lock"))
            .unwrap();
        assert!(matches!(
            other.try_lock(),
            Err(fs::TryLockError::WouldBlock)
        ));
        drop(writer);
        other.try_lock().unwrap();
        drop(inherited);
    }
}
