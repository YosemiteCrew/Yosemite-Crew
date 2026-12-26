use serde_json::{Value, from_value, json, to_value};
use yc_desktop::store::MutationStore;
use yc_shared::sync::{Acknowledgement, Engine, OfflineStore, Row, Transport};

fn row(input: Value) -> Row {
    from_value(input).unwrap()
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
    restored
        .mark_synced("mutations", &[id.into(), "missing".into()])
        .unwrap();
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
    assert!(store.upsert("other", vec![]).is_err());
    store
        .upsert("mutations", vec![row(json!({"id":"a","payload":"old"}))])
        .unwrap();
    for invalid in [
        json!({"id":true}),
        json!({}),
        json!({"id":"b","unexpected":"field"}),
        json!({"id":"b","payload":[]}),
    ] {
        let changes = vec![row(json!({"id":"a","payload":"new"})), row(invalid)];
        assert!(store.upsert("mutations", changes).is_err());
        assert_eq!(store.dirty_count().unwrap(), 1);
        assert_eq!(store.dirty_rows("mutations").unwrap()[0]["payload"], "old");
    }
}

struct Remote {
    online: bool,
    rows: Vec<Row>,
}

impl Transport for Remote {
    fn upsert_rows(&mut self, _: &str, rows: Vec<Row>) -> Result<Acknowledgement, String> {
        self.rows.extend(rows);
        Ok(Acknowledgement {
            success: self.online,
            errors: None,
        })
    }

    fn fetch_changes(&mut self, _: &str, _: i64) -> Result<Vec<Row>, String> {
        Ok(vec![row(json!({"id":"remote","payload":"other"}))])
    }
}

#[test]
fn only_acknowledged_uploads_leave_the_persistent_dirty_set() {
    let mut engine = Engine {
        store: MutationStore::open(None, || 100).unwrap(),
        transport: Remote {
            online: false,
            rows: vec![],
        },
        now: || 200,
        last_sync_at: Default::default(),
    };
    engine
        .store
        .insert("a", Some("visit"), Some("local"))
        .unwrap();
    let first = engine.full_sync(&["mutations"]);
    assert_eq!((first[0].pushed, first[0].pulled), (0, 1));
    assert_eq!(engine.store.dirty_count().unwrap(), 1);
    engine.transport.online = true;
    let second = engine.full_sync(&["mutations"]);
    assert_eq!((second[0].pushed, second[0].pulled), (1, 1));
    assert!(second[0].errors.is_empty());
    assert_eq!(
        to_value(&engine.transport.rows).unwrap(),
        json!([
            {"id":"a","entityType":"visit","payload":"local"},
            {"id":"a","entityType":"visit","payload":"local"}
        ])
    );
    let bytes = engine.store.save().unwrap();
    assert_eq!(
        MutationStore::open(Some(&bytes), || 300)
            .unwrap()
            .dirty_count()
            .unwrap(),
        0
    );
}
