use serde_json::{Value, json, to_value};
use std::fs;
use tempfile::tempdir;
use yc_desktop::queue::{Change, Kind, Queue};

fn change(id: &str) -> Change {
    Change {
        kind: Kind::Update,
        entity_type: "appointment".into(),
        entity_id: id.into(),
        data: Some(serde_json::from_value(json!({"room":"A","flags":[1,null]})).unwrap()),
    }
}

#[test]
fn legacy_queue_survives_restart_and_can_be_read_by_the_previous_client() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("sync-queue.json");
    let original = json!({
        "type":"delete","entityType":"appointment","entityId":"one","data":null,
        "id":"mutation-1-42","timestamp":1,"retryCount":2,"extra":{"future":true}
    });
    fs::write(&path, json!([original]).to_string()).unwrap();
    let q = Queue::new(dir.path());
    let added = q.push(change("two"), 120).unwrap();
    assert!(added.id.starts_with("mutation-120-"));
    let stored: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(
        stored,
        json!([original, {
            "type":"update","entityType":"appointment","entityId":"two",
            "data":{"room":"A","flags":[1,null]},"id":added.id,"timestamp":120,"retryCount":0
        }])
    );
    let reopened = Queue::new(dir.path());
    assert_eq!(to_value(reopened.all().unwrap()).unwrap(), stored);
    assert!(reopened.pop("mutation-1-42").unwrap());
    assert!(!q.pop("mutation-1-42").unwrap());
    assert_eq!(q.all().unwrap(), vec![added]);
}

#[test]
fn pending_and_failed_changes_stay_in_order_until_confirmation() {
    let dir = tempdir().unwrap();
    let q = Queue::new(dir.path());
    assert!(q.all().unwrap().is_empty());
    assert_eq!(q.mark_failed("missing").unwrap(), None);
    let first = q.push(change("first"), 10).unwrap();
    let second = q.push(change("second"), 10).unwrap();
    assert_ne!(first.id, second.id);
    for attempt in 1..=6 {
        let updated = q.mark_failed(&first.id).unwrap().unwrap();
        assert_eq!(updated.retry_count, attempt);
        assert_eq!(updated.failed(), attempt >= 5);
    }
    let entries = q.all().unwrap();
    assert!(entries[0].failed());
    assert_eq!(entries[0].retry_count, 6);
    assert_eq!(entries[1], second);
    assert_eq!(q.peek(Some(1)).unwrap(), vec![entries[0].clone()]);
    assert!(q.peek(Some(0)).unwrap().is_empty());
    q.clear().unwrap();
    assert!(Queue::new(dir.path()).all().unwrap().is_empty());
}

#[test]
fn independent_writers_keep_every_change_and_default_batches_are_ten() {
    let dir = tempdir().unwrap();
    std::thread::scope(|scope| {
        for name in ["one", "two"] {
            let q = Queue::new(dir.path());
            scope.spawn(move || {
                for index in 0..6 {
                    let mut row = change(&format!("{name}-{index}"));
                    row.kind = Kind::Create;
                    q.push(row, 30).unwrap();
                }
            });
        }
    });
    let q = Queue::new(dir.path());
    let all = q.all().unwrap();
    assert_eq!(all.len(), 12);
    assert_eq!(q.peek(None).unwrap(), all[..10]);
    for name in ["one", "two"] {
        let ids = all
            .iter()
            .filter(|m| m.change.entity_id.starts_with(name))
            .map(|m| m.change.entity_id.clone())
            .collect::<Vec<_>>();
        assert_eq!(
            ids,
            (0..6).map(|i| format!("{name}-{i}")).collect::<Vec<_>>()
        );
    }
}

#[test]
fn unreadable_or_incompatible_queues_are_never_overwritten_by_new_work() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("sync-queue.json");
    let q = Queue::new(dir.path());
    for bytes in ["{", "{}", "[null]", r#"[{"type":"future"}]"#] {
        fs::write(&path, bytes).unwrap();
        assert!(q.peek(None).is_err());
        assert!(q.push(change("sample"), 0).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
    }
    q.clear().unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "[]");
    assert!(Queue::new(&path).push(change("sample"), 0).is_err());
}

#[test]
fn an_exhausted_retry_counter_does_not_wrap_or_discard_the_change() {
    let dir = tempdir().unwrap();
    let q = Queue::new(dir.path());
    let mut entry = q.push(change("sample"), 0).unwrap();
    entry.retry_count = u64::MAX;
    let path = dir.path().join("sync-queue.json");
    fs::write(&path, json!([entry]).to_string()).unwrap();
    assert!(q.mark_failed(&entry.id).is_err());
    assert_eq!(q.all().unwrap(), vec![entry]);
}

#[test]
fn failed_clear_preserves_the_destination() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("sync-queue.json");
    fs::create_dir(&path).unwrap();
    let q = Queue::new(dir.path());
    assert!(q.clear().is_err());
    assert!(path.is_dir());
    let invalid = Queue::new(&dir.path().join("sync-queue.lock"));
    assert!(invalid.all().is_err());
    assert!(invalid.clear().is_err());
}

#[test]
fn a_restarted_writer_skips_ids_already_on_disk() {
    let dir = tempdir().unwrap();
    let q = Queue::new(dir.path());
    let mut entry = q.push(change("old"), 42).unwrap();
    let seq: u64 = entry.id.rsplit('-').next().unwrap().parse().unwrap();
    // Reserve a range because other writers also consume sequence numbers.
    let saved: Vec<_> = (1..=128)
        .map(|offset| {
            entry.id = format!("mutation-42-{}", seq + offset);
            entry.clone()
        })
        .collect();
    fs::write(
        dir.path().join("sync-queue.json"),
        serde_json::to_vec(&saved).unwrap(),
    )
    .unwrap();
    let added = Queue::new(dir.path()).push(change("new"), 42).unwrap();
    assert!(saved.iter().all(|m| m.id != added.id));
    assert_eq!(q.all().unwrap().len(), saved.len() + 1);
}

#[cfg(unix)]
#[test]
fn failed_save_preserves_the_previous_batch() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempdir().unwrap();
    let q = Queue::new(dir.path());
    let first = q.push(change("first"), 1).unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
    if tempfile::NamedTempFile::new_in(dir.path()).is_err() {
        assert!(q.push(change("second"), 2).is_err());
        assert!(q.mark_failed(&first.id).is_err());
        assert!(q.pop(&first.id).is_err());
    }
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(Queue::new(dir.path()).all().unwrap(), [first]);
}
