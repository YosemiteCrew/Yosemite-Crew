//! The desktop's persistent queue of changes waiting for a connection.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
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
}

pub struct Queue {
    directory: PathBuf,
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
        match File::open(self.path()) {
            Ok(file) => Ok(serde_json::from_reader(file)?),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    pub fn peek(&self, limit: Option<usize>) -> io::Result<Vec<Mutation>> {
        let mut entries = self.all()?;
        entries.truncate(limit.unwrap_or(BATCH_SIZE));
        Ok(entries)
    }

    fn writer(&self) -> io::Result<File> {
        fs::create_dir_all(&self.directory)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.directory.join("sync-queue.lock"))?;
        lock.lock()?;
        Ok(lock)
    }

    fn save(&self, entries: &[Mutation]) -> io::Result<()> {
        let mut next = NamedTempFile::new_in(&self.directory)?;
        serde_json::to_writer(&mut next, entries)?;
        next.as_file().sync_all()?;
        next.persist(self.path())?;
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
            entry.retry_count = entry
                .retry_count
                .checked_add(1)
                .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "Invalid retry count"))?;
            Ok(Some(entry.clone()))
        })
    }

    pub fn clear(&self) -> io::Result<()> {
        let _writer = self.writer()?;
        self.save(&[])
    }
}
