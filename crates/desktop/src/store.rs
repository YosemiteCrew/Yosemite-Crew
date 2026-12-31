//! Offline storage for the mutation table used by the desktop application.
use rusqlite::{Connection, MAIN_DB, OptionalExtension, params};
use serde_json::{Value, json};
use yc_shared::sync::{OfflineStore, Row};

const TABLE: &str = "mutations";

pub struct MutationStore<C> {
    db: Connection,
    now: C,
}

fn table_name(table: &str) -> Result<(), String> {
    if table == TABLE {
        Ok(())
    } else {
        Err("Unregistered offline table".into())
    }
}

fn database_error(error: rusqlite::Error) -> String {
    error.to_string()
}

fn text<'a>(row: &'a Row, field: &str) -> Result<Option<&'a str>, String> {
    match row.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value)),
        _ => Err(format!("Invalid {field}")),
    }
}

impl<C: FnMut() -> i64> MutationStore<C> {
    pub(crate) fn require_owner(&mut self, practice: &str, staff: &str) -> Result<(), String> {
        if practice.trim().is_empty() || staff.trim().is_empty() {
            return Err("Missing practice or staff member.".into());
        }
        let tx = self.db.transaction().map_err(database_error)?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS sync_owner (
                slot INTEGER PRIMARY KEY CHECK (slot = 1),
                practice TEXT NOT NULL, staff TEXT NOT NULL
            )",
        )
        .map_err(database_error)?;
        let matches = tx
            .query_row(
                "SELECT practice = ?1 AND staff = ?2 FROM sync_owner WHERE slot = 1",
                [practice, staff],
                |row| row.get::<_, bool>(0),
            )
            .optional()
            .map_err(database_error)?;
        match matches {
            Some(false) => return Err("The saved work belongs to another profile.".into()),
            Some(true) => {}
            None => {
                let inserted = tx
                    .execute(
                        "INSERT INTO sync_owner (slot, practice, staff)
                     SELECT 1, ?1, ?2 WHERE NOT EXISTS (SELECT 1 FROM mutations)",
                        [practice, staff],
                    )
                    .map_err(database_error)?;
                if inserted == 0 {
                    return Err("Review the original profile before syncing saved work.".into());
                }
            }
        }
        tx.commit().map_err(database_error)
    }

    pub fn open(saved: Option<&[u8]>, now: C) -> Result<Self, String> {
        let mut db = Connection::open_in_memory().map_err(database_error)?;
        db.pragma_update(None, "trusted_schema", false)
            .map_err(database_error)?;
        if let Some(data) = saved {
            db.deserialize_read_exact(MAIN_DB, data, data.len(), false)
                .map_err(database_error)?;
        }
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS mutations (
                id TEXT NOT NULL, entityType TEXT, payload TEXT,
                _dirty INTEGER NOT NULL DEFAULT 1, _synced_at INTEGER, PRIMARY KEY (id)
             );
             CREATE TABLE IF NOT EXISTS sync_checkpoints (
                table_name TEXT PRIMARY KEY NOT NULL, position INTEGER NOT NULL
             );
             INSERT OR IGNORE INTO sync_checkpoints VALUES ('mutations', 0)",
        )
        .map_err(database_error)?;
        Ok(Self { db, now })
    }

    pub fn save(&mut self) -> Result<Vec<u8>, String> {
        self.db
            .serialize(MAIN_DB)
            .map(|data| data.to_vec())
            .map_err(database_error)
    }

    pub fn dirty_count(&self) -> Result<i64, String> {
        self.db
            .query_row(
                "SELECT count(*) FROM mutations WHERE _dirty = 1",
                [],
                |row| row.get(0),
            )
            .map_err(database_error)
    }

    pub fn insert(
        &mut self,
        id: &str,
        entity_type: Option<&str>,
        payload: Option<&str>,
    ) -> Result<(), String> {
        self.db
            .execute(
                "INSERT OR REPLACE INTO mutations (id, entityType, payload, _dirty, _synced_at)
             VALUES (?1, ?2, ?3, 1, ?4)",
                params![id, entity_type, payload, (self.now)()],
            )
            .map_err(database_error)?;
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> Result<(), String> {
        self.db
            .execute("DELETE FROM mutations WHERE id = ?1", [id])
            .map_err(database_error)?;
        Ok(())
    }
}

impl<C: FnMut() -> i64> OfflineStore for MutationStore<C> {
    fn dirty_rows(&mut self, table: &str) -> Result<Vec<Row>, String> {
        table_name(table)?;
        let mut statement = self.db.prepare(
            "SELECT id, entityType, payload, _dirty, _synced_at FROM mutations WHERE _dirty = 1"
        ).map_err(database_error)?;
        let rows = statement
            .query_map([], |row| {
                Ok(Row::from_iter([
                    ("id".to_owned(), json!(row.get::<_, String>(0)?)),
                    (
                        "entityType".to_owned(),
                        json!(row.get::<_, Option<String>>(1)?),
                    ),
                    (
                        "payload".to_owned(),
                        json!(row.get::<_, Option<String>>(2)?),
                    ),
                    ("_dirty".to_owned(), json!(row.get::<_, i64>(3)?)),
                    (
                        "_synced_at".to_owned(),
                        json!(row.get::<_, Option<i64>>(4)?),
                    ),
                ]))
            })
            .map_err(database_error)?;
        rows.collect::<Result<_, _>>().map_err(database_error)
    }

    fn mark_synced(&mut self, table: &str, uploaded: &[Row]) -> Result<(), String> {
        table_name(table)?;
        if uploaded.is_empty() {
            return Ok(());
        }
        let timestamp = (self.now)();
        let transaction = self.db.transaction().map_err(database_error)?;
        {
            let mut statement = transaction
                .prepare(
                    "UPDATE mutations SET _dirty = 0, _synced_at = ?1
                     WHERE id = ?2 AND _dirty = 1 AND entityType IS ?3
                     AND payload IS ?4 AND _synced_at IS ?5",
                )
                .map_err(database_error)?;
            for row in uploaded {
                let updated = statement
                    .execute(params![
                        timestamp,
                        text(row, "id")?,
                        text(row, "entityType")?,
                        text(row, "payload")?,
                        row.get("_synced_at").and_then(Value::as_i64)
                    ])
                    .map_err(database_error)?;
                if updated != 1 {
                    return Err("Local changes during upload.".into());
                }
            }
        }
        transaction.commit().map_err(database_error)
    }

    fn checkpoint(&self, table: &str) -> Result<i64, String> {
        table_name(table)?;
        self.db
            .query_row(
                "SELECT position FROM sync_checkpoints WHERE table_name = ?1",
                [table],
                |row| row.get(0),
            )
            .map_err(database_error)
    }

    fn apply_changes(
        &mut self,
        table: &str,
        expected: i64,
        next: i64,
        rows: Vec<Row>,
    ) -> Result<(), String> {
        table_name(table)?;
        let transaction = self.db.transaction().map_err(database_error)?;
        let updated = transaction
            .execute(
                "UPDATE sync_checkpoints SET position = ?1
                 WHERE table_name = ?2 AND position = ?3 AND position <= ?1",
                params![next, table, expected],
            )
            .map_err(database_error)?;
        if updated != 1 {
            return Err("Outdated server snapshot.".into());
        }
        {
            let mut statement = transaction
                .prepare(
                    "INSERT INTO mutations (id, entityType, payload, _dirty, _synced_at)
                     VALUES (?1, ?2, ?3, 0, ?4)
                     ON CONFLICT(id) DO UPDATE SET entityType = excluded.entityType,
                         payload = excluded.payload, _synced_at = excluded._synced_at
                     WHERE mutations._dirty = 0",
                )
                .map_err(database_error)?;
            for row in rows {
                if row.keys().any(|key| {
                    !matches!(
                        key.as_str(),
                        "id" | "entityType" | "payload" | "_dirty" | "_synced_at"
                    )
                }) {
                    return Err("Unknown mutation field".into());
                }
                let id = text(&row, "id")?.ok_or("Missing row identifier.")?;
                let timestamp = row
                    .get("_synced_at")
                    .and_then(Value::as_i64)
                    .unwrap_or_else(&mut self.now);
                let written = statement
                    .execute(params![
                        id,
                        text(&row, "entityType")?,
                        text(&row, "payload")?,
                        timestamp
                    ])
                    .map_err(database_error)?;
                if written != 1 {
                    return Err("Pending local changes.".into());
                }
            }
        }
        transaction.commit().map_err(database_error)
    }
}
