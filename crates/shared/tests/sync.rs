use serde_json::{Value, from_value, json, to_value};
use yc_shared::sync::{
    Acknowledgement, ChangeBatch, Engine, OfflineStore, Row, StatusInput, Timestamps, Transport,
};

fn summary(input: Value) -> Value {
    to_value(from_value::<StatusInput>(input).unwrap().summarize()).unwrap()
}

#[test]
fn status_preserves_counts_timestamps_and_state_priority() {
    let mut input = json!({
        "engineReady":false,"endpointConfigured":false,
        "daemonStatus":{"running":true,"online":"offline","pendingCount":2},
        "dirtyCounts":{"visits":3,"other":-4},"lastSyncTimestamps":{"visits":1234},"lastError":"conflict"
    });
    assert_eq!(
        summary(input.clone()),
        json!({
            "state":"not-ready","engineReady":false,"endpointConfigured":false,"online":false,
            "pendingMutations":2,"dirtyRows":3,"dirtyCounts":{"visits":3,"other":-4},
            "lastSyncTimestamps":{"visits":1234},"lastError":"conflict"
        })
    );
    input["engineReady"] = json!(true);
    assert_eq!(summary(input.clone())["state"], "offline");
    input["daemonStatus"]["online"] = json!("online");
    assert_eq!(summary(input.clone())["state"], "error");
    input["lastError"] = json!("");
    assert_eq!(summary(input.clone())["state"], "blocked");
    input["endpointConfigured"] = json!(true);
    input["dirtyCounts"] = json!({});
    assert_eq!(summary(input)["state"], "pending");
    assert_eq!(
        summary(json!({"engineReady":true,"endpointConfigured":false})),
        json!({
            "state":"idle","engineReady":true,"endpointConfigured":false,"online":true,
            "pendingMutations":0,"dirtyRows":0,"dirtyCounts":{},"lastSyncTimestamps":{},"lastError":null
        })
    );
}

#[derive(Default)]
struct Store {
    dirty: Vec<Row>,
    marked: Vec<Row>,
    positions: Timestamps,
    saved: Vec<Row>,
}

impl OfflineStore for Store {
    fn dirty_rows(&mut self, _: &str) -> Result<Vec<Row>, String> {
        Ok(self.dirty.clone())
    }
    fn mark_synced(&mut self, table: &str, uploaded: &[Row]) -> Result<(), String> {
        if table == "locked" {
            return Err("mark failed".into());
        }
        self.marked.extend_from_slice(uploaded);
        Ok(())
    }
    fn checkpoint(&self, table: &str) -> Result<i64, String> {
        Ok(self.positions.get(table).copied().unwrap_or_default())
    }

    fn apply_changes(
        &mut self,
        table: &str,
        expected: i64,
        next: i64,
        rows: Vec<Row>,
    ) -> Result<(), String> {
        assert_eq!(self.checkpoint(table)?, expected);
        if table == "locked" {
            return Err("write failed".into());
        }
        self.positions.insert(table.into(), next);
        self.saved.extend(rows);
        Ok(())
    }
}

#[derive(Default)]
struct Remote {
    calls: Vec<String>,
    received: Vec<Row>,
    incoming: Vec<Row>,
}

impl Transport for Remote {
    fn upsert_rows(&mut self, table: &str, rows: Vec<Row>) -> Result<Acknowledgement, String> {
        self.calls.push(format!("push {table}"));
        self.received.extend(rows);
        match table {
            "conflict" => Ok(Acknowledgement {
                success: false,
                errors: Some(vec!["conflict".into(), "".into()]),
            }),
            "denied" => Ok(Acknowledgement {
                success: false,
                errors: None,
            }),
            "unknown" => Ok(Acknowledgement {
                success: false,
                errors: Some(vec![String::new()]),
            }),
            "partial" if self.calls.len() == 1 => Ok(Acknowledgement {
                success: true,
                errors: Some(vec!["second change pending".into()]),
            }),
            "partial" => Ok(Acknowledgement {
                success: true,
                errors: Some(vec![]),
            }),
            "offline" => Err("send failed".into()),
            _ => Ok(Acknowledgement {
                success: true,
                errors: None,
            }),
        }
    }
    fn fetch_changes(&mut self, table: &str, since: i64) -> Result<ChangeBatch, String> {
        self.calls.push(format!("pull {table} {since}"));
        if table == "offline" {
            return Err("read failed".into());
        }
        Ok(ChangeBatch {
            rows: self.incoming.clone(),
            through: if table == "stale" {
                since - 1
            } else {
                since + 100
            },
        })
    }
}

fn engine() -> Engine<Store, Remote, impl FnMut() -> i64> {
    let mut time = 2000;
    Engine {
        store: Store {
            positions: [("visits".into(), 55)].into(),
            ..Store::default()
        },
        transport: Remote::default(),
        now: move || {
            time += 1;
            time
        },
        last_sync_at: [("visits".into(), 5000)].into(),
    }
}

fn row(data: Value) -> Row {
    from_value(data).unwrap()
}

#[test]
fn upload_strips_only_local_flags_and_marks_original_ids_after_acknowledgement() {
    let mut e = engine();
    assert_eq!(e.push_dirty_rows("visits").pushed, 0);
    assert!(e.transport.calls.is_empty());
    e.store.dirty = vec![
        row(json!({"id":"a","_dirty":1,"_synced_at":4,"_label":"raw"})),
        row(json!({"id":7,"data":null})),
    ];
    let result = e.push_dirty_rows("visits");
    assert_eq!(
        to_value(result).unwrap(),
        json!({"table":"visits","pushed":2,"pulled":0,"errors":[]})
    );
    assert_eq!(e.store.marked, e.store.dirty);
    assert_eq!(e.store.marked[0]["id"], "a");
    assert_eq!(e.store.marked[1]["id"], 7);
    assert_eq!(
        to_value(e.transport.received).unwrap(),
        json!([{"id":"a","_label":"raw"},{"id":7,"data":null}])
    );
    assert_eq!(e.store.dirty[0]["_dirty"], 1);
}

#[test]
fn pull_uses_explicit_zero_then_restored_time_and_stamps_each_local_row() {
    let mut e = engine();
    e.transport.incoming = vec![
        row(json!({"id":"remote","_dirty":1,"_synced_at":3})),
        row(json!({"id":"next"})),
    ];
    assert_eq!(e.pull_changes("visits", Some(0)).pulled, 2);
    assert_eq!(e.store.positions["visits"], 55);
    assert_eq!(
        to_value(&e.store.saved).unwrap(),
        json!([
            {"id":"remote","_dirty":0,"_synced_at":2001},{"id":"next","_dirty":0,"_synced_at":2002}
        ])
    );
    e.transport.incoming.clear();
    assert_eq!(e.pull_changes("visits", None).pulled, 0);
    assert_eq!(e.transport.calls, ["pull visits 0", "pull visits 55"]);
    assert_eq!(e.store.positions["visits"], 155);
    assert_eq!(e.last_sync_at["visits"], 5000);
}

#[test]
fn full_sync_continues_in_order_and_only_advances_successful_pulls() {
    let mut e = engine();
    e.store.dirty = vec![row(json!({"id":"one"}))];
    let result = e.full_sync(&["conflict", "offline", "visits", "visits"]);
    assert_eq!(
        e.transport.calls,
        [
            "push conflict",
            "push offline",
            "push visits",
            "pull visits 55",
            "push visits",
            "pull visits 155"
        ]
    );
    assert_eq!(result[0].errors, ["conflict"]);
    assert_eq!(result[1].errors, ["send failed"]);
    assert_eq!((result[2].pushed, result[2].pulled), (1, 0));
    assert_eq!(
        e.store.marked,
        [row(json!({"id":"one"})), row(json!({"id":"one"}))]
    );
    assert_eq!(e.store.positions["visits"], 255);
    assert_eq!(e.last_sync_at["visits"], 2002);
    assert!(!e.last_sync_at.contains_key("conflict"));
    assert!(!e.last_sync_at.contains_key("offline"));
    assert!(!e.store.positions.contains_key("conflict"));
    assert!(!e.store.positions.contains_key("offline"));
}

#[test]
fn partial_acceptance_keeps_the_batch_and_does_not_advance_the_checkpoint() {
    let mut e = engine();
    e.store.dirty = vec![row(json!({"id":"first"})), row(json!({"id":"second"}))];
    let result = e.full_sync(&["partial"]);
    assert_eq!(result[0].errors, ["second change pending"]);
    assert_eq!(result[0].pushed, 0);
    assert!(e.store.marked.is_empty());
    assert!(!e.store.positions.contains_key("partial"));
    assert!(!e.last_sync_at.contains_key("partial"));
    assert_eq!(e.transport.calls, ["push partial"]);

    let accepted = e.full_sync(&["partial"]);
    assert_eq!(accepted[0].pushed, 2);
    assert!(accepted[0].errors.is_empty());
    assert_eq!(e.store.positions["partial"], 100);
    assert_eq!(e.transport.received.len(), 4);
    assert_eq!(e.transport.received[..2], e.store.dirty);
    assert_eq!(e.transport.received[2..], e.store.dirty);
    assert_eq!(e.store.marked, e.store.dirty);
}

#[test]
fn failed_writes_and_rejected_batches_never_count_as_synced() {
    let mut e = engine();
    e.store.dirty = vec![row(json!({}))];
    assert_eq!(
        e.push_dirty_rows("visits").errors,
        ["Missing row identifier."]
    );
    assert!(e.transport.calls.is_empty());
    e.store.dirty = vec![row(json!({"id":"x"}))];
    assert_eq!(e.push_dirty_rows("denied").errors, ["Unknown server error"]);
    assert_eq!(
        e.full_sync(&["unknown"])[0].errors,
        ["Unknown server error"]
    );
    assert!(!e.store.positions.contains_key("unknown"));
    e.transport.incoming = vec![row(json!({"id":"y"}))];
    let results = e.full_sync(&["locked"]);
    assert_eq!(results[0].errors, ["mark failed"]);
    assert_eq!(e.pull_changes("locked", None).errors, ["write failed"]);
    assert_eq!(e.pull_changes("offline", None).errors, ["read failed"]);
    assert_eq!(
        e.pull_changes("stale", None).errors,
        ["Outdated server snapshot."]
    );
    assert_eq!((results[0].pushed, results[0].pulled), (0, 0));
    assert!(e.store.marked.is_empty() && e.store.saved.is_empty());
    assert!(!e.store.positions.contains_key("locked"));
}
