//! Desktop sync state and the order of local and remote operations.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub type Row = Map<String, Value>;
pub type Timestamps = BTreeMap<String, i64>;

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Connection {
    Online,
    Offline,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaemonStatus {
    pub running: bool,
    pub online: Connection,
    pub pending_count: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusInput {
    pub engine_ready: bool,
    pub endpoint_configured: bool,
    pub daemon_status: Option<DaemonStatus>,
    #[serde(default)]
    pub dirty_counts: BTreeMap<String, i64>,
    #[serde(default)]
    pub last_sync_timestamps: Timestamps,
    pub last_error: Option<String>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    NotReady,
    Offline,
    Error,
    Blocked,
    Pending,
    Idle,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub state: State,
    pub engine_ready: bool,
    pub endpoint_configured: bool,
    pub online: bool,
    pub pending_mutations: i64,
    pub dirty_rows: u128,
    pub dirty_counts: BTreeMap<String, i64>,
    pub last_sync_timestamps: Timestamps,
    pub last_error: Option<String>,
}

impl StatusInput {
    pub fn summarize(self) -> Summary {
        let dirty_rows = self.dirty_counts.values().map(|&v| v.max(0) as u128).sum();
        let (online, pending_mutations) = self.daemon_status.map_or((true, 0), |d| {
            (d.online == Connection::Online, d.pending_count)
        });
        let last_error = self.last_error.filter(|s| !s.is_empty());
        let state = if !self.engine_ready {
            State::NotReady
        } else if !online {
            State::Offline
        } else if last_error.is_some() {
            State::Error
        } else if dirty_rows == 0 && pending_mutations <= 0 {
            State::Idle
        } else if self.endpoint_configured {
            State::Pending
        } else {
            State::Blocked
        };
        Summary {
            state,
            engine_ready: self.engine_ready,
            endpoint_configured: self.endpoint_configured,
            online,
            pending_mutations,
            dirty_rows,
            dirty_counts: self.dirty_counts,
            last_sync_timestamps: self.last_sync_timestamps,
            last_error,
        }
    }
}

pub trait OfflineStore {
    fn dirty_rows(&mut self, table: &str) -> Result<Vec<Row>, String>;
    /// Only clear the exact versions accepted by the server.
    fn mark_synced(&mut self, table: &str, uploaded: &[Row]) -> Result<(), String>;
    fn checkpoint(&self, table: &str) -> Result<i64, String>;
    /// Apply the complete batch and its checkpoint together, preserving pending edits.
    fn apply_changes(
        &mut self,
        table: &str,
        expected: i64,
        next: i64,
        rows: Vec<Row>,
    ) -> Result<(), String>;
}

pub struct Acknowledgement {
    pub success: bool,
    pub errors: Option<Vec<String>>,
}

pub struct ChangeBatch {
    pub rows: Vec<Row>,
    /// Server position through which this response contains every change.
    pub through: i64,
}

pub trait Transport {
    fn upsert_rows(&mut self, table: &str, rows: Vec<Row>) -> Result<Acknowledgement, String>;
    fn fetch_changes(&mut self, table: &str, since: i64) -> Result<ChangeBatch, String>;
}

#[derive(Debug, PartialEq, Serialize)]
pub struct SyncResult {
    pub table: String,
    pub pushed: usize,
    pub pulled: usize,
    pub errors: Vec<String>,
}

impl SyncResult {
    fn empty(table: &str) -> Self {
        Self {
            table: table.into(),
            pushed: 0,
            pulled: 0,
            errors: vec![],
        }
    }
}

/// Run the blocking store and transport on the desktop sync worker.
pub struct Engine<S, T, C> {
    pub store: S,
    pub transport: T,
    pub now: C,
    /// Completion times for the status display. Pulls resume from the store's checkpoint.
    pub last_sync_at: Timestamps,
}

impl<S: OfflineStore, T: Transport, C: FnMut() -> i64> Engine<S, T, C> {
    fn push(&mut self, table: &str) -> Result<SyncResult, String> {
        let mut result = SyncResult::empty(table);
        let rows = self.store.dirty_rows(table)?;
        if rows.is_empty() {
            return Ok(result);
        }
        let mut outgoing = rows.clone();
        for row in &mut outgoing {
            row.retain(|key, _| key != "_dirty" && key != "_synced_at");
            if !matches!(row.get("id"), Some(Value::String(_) | Value::Number(_))) {
                return Err("Missing row identifier.".into());
            }
        }
        let ack = self.transport.upsert_rows(table, outgoing)?;
        if ack.success && ack.errors.as_ref().is_none_or(Vec::is_empty) {
            self.store.mark_synced(table, &rows)?;
            result.pushed = rows.len();
        } else {
            result.errors = ack.errors.unwrap_or_default();
            result.errors.retain(|error| !error.is_empty());
            if result.errors.is_empty() {
                result.errors.push("Unknown server error".into());
            }
        }
        Ok(result)
    }

    pub fn push_dirty_rows(&mut self, table: &str) -> SyncResult {
        self.push(table).unwrap_or_else(|error| SyncResult {
            errors: vec![error],
            ..SyncResult::empty(table)
        })
    }

    fn pull(&mut self, table: &str, since: Option<i64>) -> Result<usize, String> {
        let expected = self.store.checkpoint(table)?;
        let start = since.unwrap_or(expected);
        let ChangeBatch { mut rows, through } = self.transport.fetch_changes(table, start)?;
        if through < expected.max(start) {
            return Err("Outdated server snapshot.".into());
        }
        let count = rows.len();
        for row in &mut rows {
            row.insert("_dirty".into(), 0.into());
            row.insert("_synced_at".into(), (self.now)().into());
        }
        let next = if since.is_none() { through } else { expected };
        self.store.apply_changes(table, expected, next, rows)?;
        Ok(count)
    }

    pub fn pull_changes(&mut self, table: &str, since: Option<i64>) -> SyncResult {
        let mut result = SyncResult::empty(table);
        match self.pull(table, since) {
            Ok(count) => result.pulled = count,
            Err(error) => result.errors.push(error),
        }
        result
    }

    pub fn full_sync(&mut self, tables: &[&str]) -> Vec<SyncResult> {
        let mut results = Vec::with_capacity(tables.len());
        for &table in tables {
            let mut result = self.push_dirty_rows(table);
            if result.errors.is_empty() {
                let pull = self.pull_changes(table, None);
                if pull.errors.is_empty() {
                    self.last_sync_at.insert(table.into(), (self.now)());
                }
                result.pulled = pull.pulled;
                result.errors = pull.errors;
            }
            results.push(result);
        }
        results
    }
}
