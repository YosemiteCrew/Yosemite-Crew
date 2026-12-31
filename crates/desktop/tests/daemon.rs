use serde_json::{json, to_value};
use tempfile::tempdir;
use yc_desktop::daemon::{DEFAULT_INTERVAL, Daemon, Delivery};
use yc_desktop::queue::{Change, Kind, Queue};
use yc_shared::sync::Connection;

fn item(id: &str) -> Change {
    Change {
        kind: Kind::Delete,
        entity_type: "appointment".into(),
        entity_id: id.into(),
        data: None,
    }
}

#[cfg(unix)]
#[test]
fn linked_queue_and_lock_files_block_delivery_without_touching_the_target() {
    use std::fs;
    use std::os::unix::fs::symlink;
    for name in ["sync-queue.json", "sync-queue.lock", "sync-delivery.lock"] {
        let dir = tempdir().unwrap();
        let q = Queue::new(dir.path());
        let change = q.push(item("visit"), 42).unwrap();
        let target = dir.path().join("unrelated");
        let path = dir.path().join(name);
        let contents = json!([change]).to_string();
        fs::write(&target, &contents).unwrap();
        if path.exists() {
            fs::remove_file(&path).unwrap();
        }
        symlink(&target, &path).unwrap();
        let mut daemon = Daemon::new(q, true);
        daemon.start();
        let mut attempts = 0;
        assert!(
            daemon
                .tick(true, |id, _| {
                    attempts += 1;
                    Delivery::Accepted(id.to_owned())
                })
                .is_err()
        );
        assert_eq!(attempts, 0);
        assert_eq!(fs::read_to_string(target).unwrap(), contents);
        assert!(path.is_symlink());
    }
}

#[test]
fn reconnect_flushes_pending_work_only_while_running() {
    let dir = tempdir().unwrap();
    let queue = Queue::new(dir.path());
    let first = queue.push(item("one"), 10).unwrap();
    let mut daemon = Daemon::new(queue, false);
    assert_eq!(DEFAULT_INTERVAL.as_millis(), 30_000);
    let status = daemon.status().unwrap();
    assert!(!status.running && status.online == Connection::Offline);
    assert_eq!(status.pending_count, 1);
    assert!(daemon.start());
    assert!(!daemon.start());
    assert!(
        daemon
            .tick(false, |_, _| unreachable!())
            .unwrap()
            .is_empty()
    );
    assert!(
        daemon
            .connection_changed(false, |_, _| unreachable!())
            .unwrap()
            .is_empty()
    );
    daemon.stop();
    daemon.stop();
    assert!(daemon.tick(true, |_, _| unreachable!()).unwrap().is_empty());
    assert!(daemon.start());
    let outcomes = daemon
        .connection_changed(true, |id, change| {
            assert_eq!(id, first.id);
            assert_eq!(
                to_value(change).unwrap(),
                json!({
                    "type":"delete","entityType":"appointment","entityId":"one","data":null
                })
            );
            Delivery::Accepted(id.to_owned())
        })
        .unwrap();
    assert_eq!(outcomes, [(first.id.clone(), Delivery::Accepted(first.id))]);
    let status = daemon.status().unwrap();
    assert!(status.running && status.online == Connection::Online);
    assert_eq!(status.pending_count, 0);
    assert!(daemon.tick(true, |_, _| unreachable!()).unwrap().is_empty());
}

#[test]
fn a_batch_preserves_send_order_retries_and_late_arrivals() {
    let dir = tempdir().unwrap();
    let queue = Queue::new(dir.path());
    let mut daemon = Daemon::new(Queue::new(dir.path()), true);
    for id in ["conflict", "lost", "ok"] {
        queue.push(item(id), 1).unwrap();
    }
    daemon.start();
    let mut sent = vec![];
    let outcomes = daemon
        .tick(true, |id, change| {
            sent.push(change.entity_id.clone());
            match change.entity_id.as_str() {
                "conflict" => Delivery::Rejected(Some("conflict".into())),
                "lost" => Delivery::Failed("offline".into()),
                "ok" => {
                    queue.push(item("late"), 2).unwrap();
                    Delivery::Accepted(id.to_owned())
                }
                _ => panic!("sent a later batch"),
            }
        })
        .unwrap();
    assert_eq!(sent, ["conflict", "lost", "ok"]);
    assert_eq!(outcomes[0].1, Delivery::Rejected(Some("conflict".into())));
    assert_eq!(outcomes[1].1, Delivery::Failed("offline".into()));
    assert_eq!(outcomes[2].1, Delivery::Accepted(outcomes[2].0.clone()));
    let remaining = queue.all().unwrap();
    assert_eq!(
        remaining
            .iter()
            .map(|m| (m.change.entity_id.as_str(), m.retry_count))
            .collect::<Vec<_>>(),
        [("conflict", 1), ("lost", 1), ("late", 0)]
    );
    assert_eq!(daemon.status().unwrap().pending_count, 3);
    assert_eq!(
        daemon
            .tick(true, |id, _| Delivery::Accepted(id.into()))
            .unwrap()
            .len(),
        3
    );
    assert!(queue.all().unwrap().is_empty());
}

#[test]
fn replay_stops_at_unreadable_snapshots_and_failed_acknowledgements() {
    use std::fs;
    let dir = tempdir().unwrap();
    let q = Queue::new(dir.path());
    let first = q.push(item("first"), 1).unwrap();
    let second = q.push(item("second"), 2).unwrap();
    fs::write(
        dir.path().join("sync-queue.json"),
        json!([first, null, second]).to_string(),
    )
    .unwrap();
    let mut daemon = Daemon::new(q, false);
    daemon.start();
    assert!(daemon.status().is_err());
    let mut sent = Vec::new();
    let lock = dir.path().join("sync-queue.lock");
    let mut replay = |online, accept, break_writer, sent: &mut Vec<String>| {
        daemon.connection_changed(online, |id, change| {
            sent.push(change.entity_id.clone());
            if break_writer {
                fs::remove_file(&lock).unwrap();
                fs::create_dir(&lock).unwrap();
            }
            if accept {
                Delivery::Accepted(id.to_owned())
            } else {
                Delivery::Failed("offline".into())
            }
        })
    };
    let review = Queue::new(dir.path()).prepare_recovery().unwrap().unwrap();
    assert!(replay(false, true, false, &mut sent).unwrap().is_empty());
    assert!(replay(true, true, false, &mut sent).is_err());
    assert!(sent.is_empty());
    let q = Queue::new(dir.path());
    q.apply_reviewed_recovery(&review).unwrap();
    for accepted in [true, false] {
        assert!(replay(true, accepted, true, &mut sent).is_err());
        assert_eq!(sent, ["first"]);
        sent.clear();
        assert!(replay(true, accepted, false, &mut sent).is_err());
        assert!(sent.is_empty());
        fs::remove_dir(&lock).unwrap();
    }
    assert_eq!(q.all().unwrap(), [first, second]);
    assert_eq!(replay(true, false, false, &mut sent).unwrap().len(), 2);
    assert_eq!(replay(true, true, false, &mut sent).unwrap().len(), 2);
    assert_eq!(sent, ["first", "second", "first", "second"]);
    assert_eq!(daemon.status().unwrap().pending_count, 0);
}

#[test]
fn retry_after_a_lost_reply_keeps_the_same_change_across_restarts() {
    let dir = tempdir().unwrap();
    let saved = Queue::new(dir.path()).push(item("visit"), 42).unwrap();
    let receiver = dir.path().join("received.sqlite");
    for attempt in 0..2 {
        let db = rusqlite::Connection::open(&receiver).unwrap();
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS received(id TEXT PRIMARY KEY, payload TEXT NOT NULL)",
        )
        .unwrap();
        let mut daemon = Daemon::new(Queue::new(dir.path()), false);
        daemon.start();
        let outcomes = daemon
            .connection_changed(true, |id, change| {
                assert_eq!(id, saved.id);
                assert_eq!(change, &saved.change);
                let payload = serde_json::to_string(change).unwrap();
                let inserted = db
                    .execute(
                        "INSERT INTO received VALUES (?1, ?2) ON CONFLICT(id) DO NOTHING",
                        [id, &payload],
                    )
                    .unwrap();
                assert_eq!(inserted, 1 - attempt);
                if attempt == 0 {
                    Delivery::Failed("offline".into())
                } else {
                    Delivery::Accepted(id.to_owned())
                }
            })
            .unwrap();
        assert_eq!(outcomes.len(), 1);
        assert_eq!(daemon.status().unwrap().pending_count, (1 - attempt) as i64);
        assert_eq!(
            db.query_row("SELECT count(*) FROM received", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
}

#[test]
fn unrelated_receipts_cannot_clear_a_pending_visit() {
    let dir = tempdir().unwrap();
    let q = Queue::new(dir.path());
    let change = q.push(item("old"), 10).unwrap();
    let mut daemon = Daemon::new(Queue::new(dir.path()), true);
    daemon.start();
    let err = daemon
        .tick(true, |_, _| Delivery::Accepted("other".into()))
        .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(q.all().unwrap(), [change]);
}

#[test]
fn a_replaced_change_survives_either_outcome_of_the_original_send() {
    let dir = tempdir().unwrap();
    let q = Queue::new(dir.path());
    let mut edited = q.push(item("old"), 10).unwrap();
    let mut daemon = Daemon::new(Queue::new(dir.path()), true);
    daemon.start();
    for accepted in [false, true] {
        let err = daemon
            .tick(true, |id, _| {
                edited.change = item(if accepted { "revised" } else { "new" });
                std::fs::write(
                    dir.path().join("sync-queue.json"),
                    json!([edited]).to_string(),
                )
                .unwrap();
                if accepted {
                    Delivery::Accepted(id.into())
                } else {
                    Delivery::Failed("offline".into())
                }
            })
            .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(q.all().unwrap(), [edited.clone()]);
    }
}

#[test]
fn a_second_sender_waits_for_the_next_batch_without_blocking_new_edits() {
    let dir = tempdir().unwrap();
    let q = Queue::new(dir.path());
    q.push(item("first"), 10).unwrap();
    let mut first = Daemon::new(Queue::new(dir.path()), true);
    let mut second = Daemon::new(Queue::new(dir.path()), true);
    first.start();
    second.start();
    first
        .tick(true, |id, _| {
            let err = second
                .tick(true, |_, _| panic!("duplicate send"))
                .unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::WouldBlock);
            q.push(item("next"), 11).unwrap();
            Delivery::Accepted(id.into())
        })
        .unwrap();
    let results = second
        .tick(true, |id, change| {
            assert_eq!(change, &item("next"));
            Delivery::Accepted(id.into())
        })
        .unwrap();
    assert_eq!(results.len(), 1);
    assert!(q.all().unwrap().is_empty());
}

#[test]
fn a_cancelled_later_change_is_never_sent_from_an_old_batch() {
    let dir = tempdir().unwrap();
    let q = Queue::new(dir.path());
    q.push(item("first"), 1).unwrap();
    let cancelled = q.push(item("cancelled"), 2).unwrap();
    let mut daemon = Daemon::new(Queue::new(dir.path()), true);
    daemon.start();
    let err = daemon
        .tick(true, |id, change| {
            assert_eq!(change, &item("first"));
            assert!(q.pop(&cancelled.id).unwrap());
            Delivery::Accepted(id.into())
        })
        .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    assert!(q.all().unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn replay_refuses_nonregular_files_and_linked_directories() {
    use std::{fs, os::unix::fs::symlink, process::Command};
    let mut attempts = 0;
    for name in [
        "linked",
        "sync-queue.json",
        "sync-queue.lock",
        "sync-delivery.lock",
    ] {
        let dir = tempdir().unwrap();
        let link = dir.path().join("linked");
        let real = dir.path().join("real");
        fs::create_dir(&real).unwrap();
        symlink(&real, &link).unwrap();
        let path = real.join(name);
        let queue = if name == "linked" {
            Queue::new(&link)
        } else {
            assert!(
                Command::new("mkfifo")
                    .arg(&path)
                    .status()
                    .unwrap()
                    .success()
            );
            Queue::new(&real)
        };
        let mut daemon = Daemon::new(queue, true);
        daemon.start();
        assert!(
            daemon
                .tick(true, |id, _| {
                    attempts += 1;
                    Delivery::Accepted(id.into())
                })
                .is_err()
        );
        if name == "linked" {
            assert_eq!(fs::read_dir(&real).unwrap().count(), 0);
        } else {
            fs::remove_file(path).unwrap();
        }
    }
    assert_eq!(attempts, 0);
}

#[test]
fn replay_stops_when_failure_cannot_be_recorded() {
    let dir = tempdir().unwrap();
    let q = Queue::new(dir.path());
    let mut first = q.push(item("first"), 1).unwrap();
    let second = q.push(item("second"), 2).unwrap();
    first.retry_count = u64::MAX;
    let path = dir.path().join("sync-queue.json");
    let saved = json!([first, second]).to_string();
    std::fs::write(&path, &saved).unwrap();
    let mut daemon = Daemon::new(q, true);
    daemon.start();
    let mut sent = Vec::new();
    let result = daemon.tick(true, |id, _| {
        sent.push(id.to_owned());
        Delivery::Failed("offline".into())
    });
    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(sent, [first.id]);
    assert_eq!(std::fs::read_to_string(path).unwrap(), saved);
}

#[test]
fn a_reconnect_stops_at_a_mismatched_receipt_and_keeps_the_rest_in_order() {
    let dir = tempdir().unwrap();
    let queue = Queue::new(dir.path());
    let first = queue.push(item("one"), 10).unwrap();
    let second = queue.push(item("two"), 20).unwrap();
    let last = queue.push(item("three"), 30).unwrap();
    let mut daemon = Daemon::new(Queue::new(dir.path()), false);
    daemon.start();
    let mut sent = Vec::new();
    let result = daemon.connection_changed(true, |id, _| {
        sent.push(id.to_owned());
        Delivery::Accepted(first.id.clone())
    });
    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(sent, [first.id, second.id.clone()]);
    assert_eq!(queue.all().unwrap(), [second, last]);
    assert_eq!(daemon.status().unwrap().pending_count, 2);
}

#[test]
fn inspecting_a_new_profile_does_not_create_a_queue() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("new");
    let daemon = Daemon::new(Queue::new(&path), false);
    assert_eq!(daemon.status().unwrap().pending_count, 0);
    assert!(!path.exists());
}
