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
    assert!(daemon.tick(false, |_| unreachable!()).unwrap().is_empty());
    assert!(
        daemon
            .connection_changed(false, |_| unreachable!())
            .unwrap()
            .is_empty()
    );
    daemon.stop();
    daemon.stop();
    assert!(daemon.tick(true, |_| unreachable!()).unwrap().is_empty());
    assert!(daemon.start());
    let outcomes = daemon
        .connection_changed(true, |change| {
            assert_eq!(
                to_value(change).unwrap(),
                json!({
                    "type":"delete","entityType":"appointment","entityId":"one","data":null
                })
            );
            Delivery::Accepted
        })
        .unwrap();
    assert_eq!(outcomes, [(first.id, Delivery::Accepted)]);
    let status = daemon.status().unwrap();
    assert!(status.running && status.online == Connection::Online);
    assert_eq!(status.pending_count, 0);
    assert!(daemon.tick(true, |_| unreachable!()).unwrap().is_empty());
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
        .tick(true, |change| {
            sent.push(change.entity_id.clone());
            match change.entity_id.as_str() {
                "conflict" => Delivery::Rejected(Some("conflict".into())),
                "lost" => Delivery::Failed("offline".into()),
                "ok" => {
                    queue.push(item("late"), 2).unwrap();
                    Delivery::Accepted
                }
                _ => panic!("sent a later batch"),
            }
        })
        .unwrap();
    assert_eq!(sent, ["conflict", "lost", "ok"]);
    assert_eq!(outcomes[0].1, Delivery::Rejected(Some("conflict".into())));
    assert_eq!(outcomes[1].1, Delivery::Failed("offline".into()));
    assert_eq!(outcomes[2].1, Delivery::Accepted);
    let remaining = queue.all().unwrap();
    assert_eq!(
        remaining
            .iter()
            .map(|m| (m.change.entity_id.as_str(), m.retry_count))
            .collect::<Vec<_>>(),
        [("conflict", 1), ("lost", 1), ("late", 0)]
    );
    assert_eq!(daemon.status().unwrap().pending_count, 3);
    assert_eq!(daemon.tick(true, |_| Delivery::Accepted).unwrap().len(), 3);
    assert!(queue.all().unwrap().is_empty());
}
