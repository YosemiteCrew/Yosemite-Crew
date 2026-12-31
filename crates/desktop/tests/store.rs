use serde_json::{Value, from_value, json, to_value};
use yc_desktop::store::MutationStore;
use yc_shared::sync::{Acknowledgement, ChangeBatch, Engine, OfflineStore, Row, Transport};

fn row(input: Value) -> Row {
    from_value(input).unwrap()
}

fn stored_payload(snapshot: &[u8], id: &str) -> Option<String> {
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    db.deserialize_read_exact(rusqlite::MAIN_DB, snapshot, snapshot.len(), true)
        .unwrap();
    use rusqlite::OptionalExtension;
    db.query_row("SELECT payload FROM mutations WHERE id = ?1", [id], |r| {
        r.get(0)
    })
    .optional()
    .unwrap()
}

#[test]
fn desktop_snapshots_preserve_dirty_flags_payloads_and_ids() {
    let mut store = MutationStore::open(None, || 1234).unwrap();
    let payload = r#"{"notes":"Café 🐾"}"#;
    let id = "appt/2's";
    store.insert(id, Some("visit"), Some(payload)).unwrap();
    store.insert("other", None, None).unwrap();
    store.insert("old", None, None).unwrap();
    store.remove("old").unwrap();
    assert_eq!(store.dirty_count().unwrap(), 2);
    store.mark_synced("mutations", &[]).unwrap();
    let saved = store.save().unwrap();
    assert!(saved.starts_with(b"SQLite format 3\0"));
    let mut restored = MutationStore::open(Some(&saved), || 4567).unwrap();
    assert_eq!(
        to_value(restored.dirty_rows("mutations").unwrap()).unwrap(),
        json!([
            {"id":id,"entityType":"visit","payload":payload,"_dirty":1,"_synced_at":1234},
            {"id":"other","entityType":null,"payload":null,"_dirty":1,"_synced_at":1234}
        ])
    );
    let uploaded = restored.dirty_rows("mutations").unwrap();
    restored.mark_synced("mutations", &uploaded[..1]).unwrap();
    assert!(restored.mark_synced("mutations", &uploaded[..1]).is_err());
    assert_eq!(restored.dirty_count().unwrap(), 1);
    let remaining = restored.dirty_rows("mutations").unwrap();
    assert_eq!(remaining[0]["id"], "other");
    restored.insert(id, None, Some("replacement")).unwrap();
    assert_eq!(restored.dirty_count().unwrap(), 2);
    assert_eq!(
        restored.dirty_rows("mutations").unwrap()[1]["payload"],
        "replacement"
    );
}

#[test]
fn invalid_batches_do_not_replace_existing_mutations() {
    assert!(MutationStore::open(Some(b"unreadable"), || 0).is_err());
    let mut store = MutationStore::open(None, || 10).unwrap();
    assert!(store.dirty_rows("other").is_err());
    assert!(store.mark_synced("other", &[]).is_err());
    assert!(store.apply_changes("other", 0, 1, vec![]).is_err());
    assert!(store.checkpoint("other").is_err());
    store
        .apply_changes(
            "mutations",
            0,
            1,
            vec![row(json!({"id":"a","payload":"old"}))],
        )
        .unwrap();
    store.insert("local", None, Some("pending")).unwrap();
    assert!(store.apply_changes("mutations", 1, 0, vec![]).is_err());
    assert!(store.apply_changes("mutations", 0, 2, vec![]).is_err());
    for invalid in [
        json!({"id":true}),
        json!({}),
        json!({"id":"b","unexpected":"field"}),
        json!({"id":"b","payload":[]}),
        json!({"id":"local","payload":"older"}),
    ] {
        let changes = vec![row(json!({"id":"a","payload":"new"})), row(invalid)];
        assert!(store.apply_changes("mutations", 1, 2, changes).is_err());
        assert_eq!(store.checkpoint("mutations").unwrap(), 1);
        assert_eq!(store.dirty_count().unwrap(), 1);
        assert_eq!(
            store.dirty_rows("mutations").unwrap()[0]["payload"],
            "pending"
        );
        assert_eq!(stored_payload(&store.save().unwrap(), "a").unwrap(), "old");
    }
}

struct Remote {
    online: bool,
    rows: Vec<Row>,
    log: Vec<Row>,
    reads: Vec<i64>,
    during_read: Option<Row>,
}

impl Transport for Remote {
    fn upsert_rows(&mut self, _: &str, rows: Vec<Row>) -> Result<Acknowledgement, String> {
        if self.online {
            self.log.extend(rows.iter().cloned());
        }
        self.rows.extend(rows);
        Ok(Acknowledgement {
            success: self.online,
            errors: None,
        })
    }

    fn fetch_changes(&mut self, _: &str, since: i64) -> Result<ChangeBatch, String> {
        self.reads.push(since);
        let batch = ChangeBatch {
            through: self.log.len() as i64,
            rows: self.log[since as usize..].to_vec(),
        };
        self.log.extend(self.during_read.take());
        Ok(batch)
    }
}

#[test]
fn only_acknowledged_uploads_leave_the_persistent_dirty_set() {
    let mut engine = Engine {
        store: MutationStore::open(None, || 100).unwrap(),
        transport: Remote {
            online: false,
            rows: vec![],
            log: vec![row(json!({"id":"a","payload":"stale"}))],
            reads: vec![],
            during_read: None,
        },
        now: || 200,
        last_sync_at: Default::default(),
    };
    engine
        .store
        .insert("a", Some("visit"), Some("local"))
        .unwrap();
    let first = engine.full_sync(&["mutations"]);
    assert_eq!((first[0].pushed, first[0].pulled), (0, 0));
    assert!(!first[0].errors.is_empty());
    assert!(engine.transport.reads.is_empty());
    assert!(engine.last_sync_at.is_empty());
    assert_eq!(engine.store.dirty_count().unwrap(), 1);
    let saved = engine.store.save().unwrap();
    assert_eq!(stored_payload(&saved, "a").unwrap(), "local");
    let mut engine = Engine {
        store: MutationStore::open(Some(&saved), || 150).unwrap(),
        transport: engine.transport,
        now: || 200,
        last_sync_at: Default::default(),
    };
    assert_eq!(engine.store.checkpoint("mutations").unwrap(), 0);
    engine.transport.online = true;
    let second = engine.full_sync(&["mutations"]);
    assert_eq!((second[0].pushed, second[0].pulled), (1, 2));
    assert!(second[0].errors.is_empty());
    assert_eq!(
        to_value(&engine.transport.rows).unwrap(),
        json!([
            {"id":"a","entityType":"visit","payload":"local"},
            {"id":"a","entityType":"visit","payload":"local"}
        ])
    );
    let bytes = engine.store.save().unwrap();
    assert_eq!(stored_payload(&bytes, "a").unwrap(), "local");
    assert_eq!(engine.store.checkpoint("mutations").unwrap(), 2);
    assert_eq!(engine.last_sync_at["mutations"], 200);
    assert_eq!(
        MutationStore::open(Some(&bytes), || 300)
            .unwrap()
            .dirty_count()
            .unwrap(),
        0
    );
}

#[test]
fn an_edit_during_upload_survives_acknowledgement_and_restart() {
    let mut store = MutationStore::open(None, || 100).unwrap();
    store.insert("a", None, Some("first")).unwrap();
    store.insert("b", None, Some("initial")).unwrap();
    let sent = store.dirty_rows("mutations").unwrap();
    store.insert("b", None, Some("edited")).unwrap();
    assert!(store.mark_synced("mutations", &sent).is_err());
    let saved = store.save().unwrap();
    let mut restored = MutationStore::open(Some(&saved), || 200).unwrap();
    let retry = restored.dirty_rows("mutations").unwrap();
    assert_eq!(retry.len(), 2);
    assert_eq!(retry[1]["payload"], "edited");
    restored.mark_synced("mutations", &retry).unwrap();
    assert_eq!(restored.dirty_count().unwrap(), 0);
    assert_eq!(
        stored_payload(&restored.save().unwrap(), "b").unwrap(),
        "edited"
    );
}

#[test]
fn a_change_after_the_server_snapshot_is_fetched_after_restart() {
    let mut engine = Engine {
        store: MutationStore::open(None, || 6000).unwrap(),
        transport: Remote {
            online: true,
            rows: vec![],
            log: vec![row(json!({"id":"a","payload":"before"}))],
            reads: vec![],
            during_read: Some(row(json!({"id":"a","payload":"after"}))),
        },
        now: || 7000,
        last_sync_at: Default::default(),
    };
    assert_eq!(engine.full_sync(&["mutations"])[0].pulled, 1);
    let saved = engine.store.save().unwrap();
    assert_eq!(stored_payload(&saved, "a").unwrap(), "before");
    let mut restarted = Engine {
        store: MutationStore::open(Some(&saved), || 500).unwrap(),
        transport: engine.transport,
        now: || 200,
        last_sync_at: engine.last_sync_at,
    };
    assert_eq!(restarted.store.checkpoint("mutations").unwrap(), 1);
    assert_eq!(restarted.full_sync(&["mutations"])[0].pulled, 1);
    assert_eq!(restarted.transport.reads, [0, 1]);
    assert_eq!(restarted.store.checkpoint("mutations").unwrap(), 2);
    assert_eq!(
        stored_payload(&restarted.store.save().unwrap(), "a").unwrap(),
        "after"
    );
    assert_eq!(restarted.store.dirty_count().unwrap(), 0);
}

fn legacy_store(sql: &str) -> MutationStore<fn() -> i64> {
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch(sql).unwrap();
    let bytes = db.serialize(rusqlite::MAIN_DB).unwrap();
    MutationStore::<fn() -> i64>::open(Some(&bytes), || 10).unwrap()
}

#[test]
fn incompatible_schema_cannot_advance_a_checkpoint() {
    let mut store = legacy_store("CREATE TABLE mutations (old_id TEXT)");
    let batch = vec![row(json!({"id":"a"}))];
    assert!(store.insert("a", None, None).is_err());
    assert!(store.remove("a").is_err());
    assert!(store.dirty_count().is_err());
    assert!(store.dirty_rows("mutations").is_err());
    assert!(store.mark_synced("mutations", &batch).is_err());
    assert!(store.apply_changes("mutations", 0, 1, batch).is_err());
    assert_eq!(store.checkpoint("mutations").unwrap(), 0);
}

#[test]
fn incompatible_dirty_values_never_produce_a_partial_upload() {
    for values in [
        "NULL,NULL,NULL,1,0",
        "'b',X'00',NULL,1,0",
        "'b',NULL,X'00',1,0",
        "'b',NULL,NULL,1.0,0",
        "'b',NULL,NULL,1,'unknown'",
    ] {
        let mut store = legacy_store(&format!(
            "CREATE TABLE mutations(id,entityType,payload,_dirty,_synced_at);
             INSERT INTO mutations VALUES ('a',NULL,NULL,1,0),({values})"
        ));
        assert_eq!(store.dirty_count().unwrap(), 2);
        assert!(store.dirty_rows("mutations").is_err());
    }
}

#[test]
fn malformed_acknowledgements_roll_back_the_whole_batch() {
    let mut store = MutationStore::<fn() -> i64>::open(None, || 10).unwrap();
    store.insert("a", None, None).unwrap();
    store.insert("b", None, None).unwrap();
    let pending = store.dirty_rows("mutations").unwrap();
    for field in ["id", "entityType", "payload"] {
        let mut sent = pending.clone();
        sent[1].insert(field.into(), json!(false));
        assert_eq!(
            store.mark_synced("mutations", &sent),
            Err(format!("Invalid {field}"))
        );
        assert_eq!(store.dirty_rows("mutations").unwrap(), pending);
    }
    let invalid = row(json!({"id":"c","entityType":[]}));
    assert_eq!(
        store.apply_changes("mutations", 0, 1, vec![invalid]),
        Err("Invalid entityType".into())
    );
    assert_eq!(store.checkpoint("mutations").unwrap(), 0);
}

#[test]
fn rejected_database_writes_preserve_local_work_after_restart() {
    let mut store = legacy_store(
        "CREATE TABLE mutations(id TEXT PRIMARY KEY, entityType TEXT, payload TEXT,
          _dirty INTEGER CHECK(_dirty=1), _synced_at INTEGER);
         INSERT INTO mutations VALUES ('a',NULL,'pending',1,0);
         CREATE TRIGGER keep_pending BEFORE DELETE ON mutations
         BEGIN SELECT RAISE(ABORT,'pending'); END;",
    );
    let pending = store.dirty_rows("mutations").unwrap();
    assert!(store.remove("a").is_err());
    assert!(store.mark_synced("mutations", &pending).is_err());
    let batch = vec![row(json!({"id":"b"}))];
    assert!(store.apply_changes("mutations", 0, 1, batch).is_err());
    let saved = store.save().unwrap();
    let mut reopened = MutationStore::<fn() -> i64>::open(Some(&saved), || 12).unwrap();
    assert_eq!(reopened.checkpoint("mutations").unwrap(), 0);
    assert_eq!(reopened.dirty_rows("mutations").unwrap(), pending);
    assert!(stored_payload(&saved, "b").is_none());

    let mut frozen = legacy_store(
        "CREATE TABLE sync_checkpoints(table_name TEXT PRIMARY KEY, position INTEGER CHECK(position=0))",
    );
    assert!(frozen.apply_changes("mutations", 0, 1, vec![]).is_err());
    assert_eq!(frozen.checkpoint("mutations").unwrap(), 0);
}

#[test]
fn restored_store_accepts_only_current_batches_for_registered_tables() {
    type Store = MutationStore<fn() -> i64>;
    assert!(Store::open(Some(b"truncated"), || 0).is_err());
    let mut store = Store::open(None, || 1).unwrap();
    store.insert("a", None, Some("before")).unwrap();
    let pending = store.dirty_rows("mutations").unwrap();
    store.remove("a").unwrap();
    store.insert("a", None, Some("after")).unwrap();
    let bytes = store.save().unwrap();
    let mut restored = Store::open(Some(&bytes), || 2).unwrap();
    assert!(restored.mark_synced("mutations", &pending).is_err());
    assert!(restored.dirty_rows("unknown").is_err());
    assert!(restored.mark_synced("unknown", &pending).is_err());
    assert!(
        restored
            .apply_changes("unknown", 0, 1, pending.clone())
            .is_err()
    );
    assert!(restored.apply_changes("mutations", 0, 1, pending).is_err());
    assert_eq!(restored.checkpoint("mutations").unwrap(), 0);
    let current = restored.dirty_rows("mutations").unwrap();
    restored.mark_synced("mutations", &[]).unwrap();
    assert_eq!(restored.dirty_count().unwrap(), 1);
    restored.mark_synced("mutations", &current).unwrap();
    let remote = row(json!({"id":"a","payload":"server","_synced_at":3}));
    restored
        .apply_changes("mutations", 0, 1, vec![remote])
        .unwrap();
    assert!(restored.apply_changes("mutations", 0, 2, vec![]).is_err());
    for invalid in [
        json!({"id":"a","unexpected":true}),
        json!({}),
        json!({"id":1}),
        json!({"id":"a","payload":false}),
    ] {
        assert!(
            restored
                .apply_changes("mutations", 1, 2, vec![row(invalid)])
                .is_err()
        );
    }
    assert_eq!(restored.checkpoint("mutations").unwrap(), 1);
    assert_eq!(
        stored_payload(&restored.save().unwrap(), "a").as_deref(),
        Some("server")
    );
}
