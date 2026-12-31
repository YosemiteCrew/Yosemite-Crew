use super::{MutationUpload, Session, profile, reply, session};
use serde_json::{Value, json};
use std::cell::Cell;
use std::io::ErrorKind;
use std::net::TcpListener;
use std::thread;
use std::time::{Duration, Instant};
use yc_desktop::{
    daemon::Daemon,
    queue::{Change, Kind, Queue},
    upload::commands::{SyncHost, SyncReply},
};
use yc_shared::sync::{Connection, DaemonStatus};

const STATUS: &str = "yc:get-sync-status";
const SYNC: &str = "yc:sync-now";

fn expect(name: &str, result: Result<Option<SyncReply<'_>>, String>) {
    let reply = result.unwrap().unwrap();
    let reference: Value =
        serde_json::from_str(include_str!("../fixtures/sync-commands.json")).unwrap();
    assert_eq!(
        json!({"label":reply.settings_label(), "reply":reply}),
        reference[name],
        "{name}"
    );
}

fn daemon(online: Connection, pending_count: i64) -> Option<DaemonStatus> {
    Some(DaemonStatus {
        running: true,
        online,
        pending_count,
    })
}

#[test]
fn startup_precedes_offline_and_unknown_channels_are_unhandled() {
    let starting = || SyncHost::<fn() -> i64, Session>::Starting {
        endpoint_configured: true,
    };
    expect("starting", starting().dispatch(STATUS, false, None));
    expect(
        "unavailable",
        starting().dispatch(SYNC, false, daemon(Connection::Offline, 2)),
    );
    assert!(
        starting()
            .dispatch("yc:sync-now ", true, None)
            .unwrap()
            .is_none()
    );
}

#[test]
fn the_network_blocks_manual_upload_even_if_the_daemon_is_online() {
    let mut store = MutationUpload::new(None)
        .unwrap()
        .open(None, profile(), session("https://example.invalid"), || 10)
        .unwrap();
    store.insert("one", None, None).unwrap();
    assert!(
        SyncHost::Ready(&mut store)
            .dispatch("yc:sync-now-extra", true, None)
            .unwrap()
            .is_none()
    );
    expect(
        "blocked",
        SyncHost::Ready(&mut store).dispatch(STATUS, true, None),
    );
    expect(
        "networkDown",
        SyncHost::Ready(&mut store).dispatch(SYNC, false, daemon(Connection::Online, 1)),
    );
    expect(
        "blocked",
        SyncHost::Ready(&mut store).dispatch(STATUS, true, None),
    );
    expect(
        "noEndpoint",
        SyncHost::Ready(&mut store).dispatch(SYNC, true, None),
    );
    expect(
        "offlineHistory",
        SyncHost::Ready(&mut store).dispatch(STATUS, false, daemon(Connection::Offline, 1)),
    );
    assert!(store.last_sync_at().is_empty());
    let saved = store.save().unwrap();
    let mut reopened = MutationUpload::new(None)
        .unwrap()
        .open(
            Some(&saved),
            profile(),
            session("https://example.invalid"),
            || 10,
        )
        .unwrap();
    expect(
        "blocked",
        SyncHost::Ready(&mut reopened).dispatch(STATUS, true, None),
    );
}

fn serve(listener: TcpListener) {
    listener.set_nonblocking(true).unwrap();
    for (status, receipt) in [(503, "first"), (200, "partial"), (204, "first")] {
        let deadline = Instant::now() + Duration::from_secs(5);
        let stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(err) if err.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(5))
                }
                Err(err) => panic!("missing sync request: {err}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        assert_eq!(
            reply(stream, status, receipt),
            json!([{"id":"note-1","entityType":"visit","payload":"Café"}])
        );
    }
}

#[test]
fn only_a_confirmed_retry_clears_edits_and_refreshes_the_manual_result() {
    let clock = Cell::new(10);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/local/v1/", listener.local_addr().unwrap());
    let mut store = MutationUpload::new(Some(&endpoint))
        .unwrap()
        .open(None, profile(), session(&endpoint), || clock.get())
        .unwrap();
    store.insert("note-1", Some("visit"), Some("Café")).unwrap();
    let server = thread::spawn(move || serve(listener));
    expect(
        "pending",
        SyncHost::Ready(&mut store).dispatch(STATUS, true, None),
    );
    expect(
        "refused",
        SyncHost::Ready(&mut store).dispatch(SYNC, true, None),
    );
    clock.set(15);
    assert_eq!(store.sync()[0].errors, ["Unknown server error"]);
    expect(
        "previousAttempt",
        SyncHost::Ready(&mut store).dispatch(STATUS, true, None),
    );
    assert!(store.last_sync_at().is_empty());
    clock.set(20);
    expect(
        "confirmed",
        SyncHost::Ready(&mut store).dispatch(SYNC, true, None),
    );
    server.join().unwrap();
    assert_eq!(store.last_sync_at()["mutations"], 20);
    clock.set(30);
    assert_eq!(store.sync()[0].pushed, 0);
    expect(
        "background",
        SyncHost::Ready(&mut store).dispatch(STATUS, true, None),
    );

    let dir = tempfile::tempdir().unwrap();
    let queue = Queue::new(dir.path());
    for id in ["one", "two"] {
        queue
            .push(
                Change {
                    kind: Kind::Update,
                    entity_type: "visit".into(),
                    entity_id: id.into(),
                    data: None,
                },
                30,
            )
            .unwrap();
    }
    let pending = Daemon::new(queue, true).status().unwrap();
    expect(
        "queued",
        SyncHost::Ready(&mut store).dispatch(STATUS, true, Some(pending)),
    );
    expect(
        "daemonOffline",
        SyncHost::Ready(&mut store).dispatch(SYNC, true, daemon(Connection::Offline, 0)),
    );
}

#[test]
fn the_window_cannot_change_profiles_or_reveal_a_saved_edit() {
    let endpoint = "http://127.0.0.1:0";
    let mut wrong = session(endpoint);
    wrong.profile.staff = "someone else".into();
    let mut store = MutationUpload::new(Some(endpoint))
        .unwrap()
        .open(None, profile(), wrong, || 20)
        .unwrap();
    store
        .insert("note-1", Some("visit"), Some("unsent note"))
        .unwrap();
    let failed = SyncHost::Ready(&mut store)
        .dispatch(SYNC, true, None)
        .unwrap()
        .unwrap();
    let failed = serde_json::to_value(failed).unwrap();
    assert_eq!(failed["ok"], false);
    assert_eq!(failed["error"], "Sign in to the original practice to sync.");
    assert_eq!(failed["status"]["dirtyRows"], 1);
    let status = SyncHost::Ready(&mut store)
        .dispatch(STATUS, true, None)
        .unwrap()
        .unwrap();
    assert_eq!(status.settings_label(), "Last sync failed");
    let history = serde_json::to_value(status).unwrap();
    assert_eq!(history["lastResults"], failed["results"]);
    for value in [failed, history] {
        let text = value.to_string();
        for field in ["unsent note", "someone else", endpoint, "note-1", "Sample"] {
            assert!(!text.contains(field));
        }
    }
}
