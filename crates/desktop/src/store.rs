//! Offline storage for the mutation table used by the desktop application.
use rusqlite::{Connection, MAIN_DB, params};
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
             )",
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

    fn mark_synced(&mut self, table: &str, ids: &[String]) -> Result<(), String> {
        table_name(table)?;
        if ids.is_empty() {
            return Ok(());
        }
        let timestamp = (self.now)();
        let transaction = self.db.transaction().map_err(database_error)?;
        {
            let mut statement = transaction
                .prepare("UPDATE mutations SET _dirty = 0, _synced_at = ?1 WHERE id = ?2")
                .map_err(database_error)?;
            for id in ids {
                statement
                    .execute(params![timestamp, id])
                    .map_err(database_error)?;
            }
        }
        transaction.commit().map_err(database_error)
    }

    fn upsert(&mut self, table: &str, rows: Vec<Row>) -> Result<(), String> {
        table_name(table)?;
        let transaction = self.db.transaction().map_err(database_error)?;
        {
            let mut statement = transaction
                .prepare(
                    "INSERT OR REPLACE INTO mutations (id, entityType, payload, _dirty, _synced_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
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
                let dirty = row.get("_dirty").and_then(Value::as_i64).unwrap_or(1);
                let timestamp = row
                    .get("_synced_at")
                    .and_then(Value::as_i64)
                    .unwrap_or_else(&mut self.now);
                statement
                    .execute(params![
                        id,
                        text(&row, "entityType")?,
                        text(&row, "payload")?,
                        dirty,
                        timestamp
                    ])
                    .map_err(database_error)?;
            }
        }
        transaction.commit().map_err(database_error)
    }
}
