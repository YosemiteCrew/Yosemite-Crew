#[path = "upload/commands.rs"]
mod commands;

use reqwest::{Url, blocking::Response, header::HeaderValue};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, SystemTime};
use yc_desktop::{
    store::MutationStore,
    upload::{Grant, MutationUpload, Profile, Receipt, UploadSession},
};

fn profile() -> Profile {
    Profile {
        practice: "practice".into(),
        staff: "staff".into(),
    }
}

fn session(base: &str) -> Session {
    Session {
        profile: profile(),
        destination: Url::parse(&format!("{}/mutations", base.trim_end_matches('/'))).unwrap(),
        expires: SystemTime::now() + Duration::from_secs(300),
        value: Some(HeaderValue::from_static("Sample")),
    }
}

struct Session {
    profile: Profile,
    destination: Url,
    expires: SystemTime,
    value: Option<HeaderValue>,
}

impl UploadSession for Session {
    fn current(&mut self) -> Option<Grant> {
        Some(Grant {
            profile: self.profile.clone(),
            destination: self.destination.clone(),
            expires: self.expires,
            authorization: self.value.clone()?,
        })
    }

    fn committed(&mut self, response: Response) -> Option<Receipt> {
        let mut owner = profile();
        let first = json!({"id":"note-1","entityType":"visit","payload":"Café"});
        let second = json!({"id":"note-2","entityType":"visit","payload":null});
        let changes = match response.headers().get("x-test-result")?.to_str().ok()? {
            "first" => json!([first]),
            "partial" => json!([second]),
            "duplicate" => json!([first, first]),
            "stale" => json!([second,{"id":"note-1","entityType":"visit","payload":"old"}]),
            "other" => {
                owner.practice = "other".into();
                json!([first, second])
            }
            "both" => json!([second, first]),
            _ => return None,
        };
        Some(Receipt {
            profile: owner,
            committed: serde_json::from_value(changes).unwrap(),
        })
    }
}

fn reply(stream: TcpStream, status: u16, result: &str) -> Value {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(stream);
    let mut lines = reader.by_ref().lines();
    assert_eq!(
        lines.next().unwrap().unwrap(),
        "POST /local/v1/mutations HTTP/1.1"
    );
    let headers: Vec<_> = lines
        .map(|line| line.unwrap().to_lowercase())
        .take_while(|line| !line.is_empty())
        .collect();
    assert!(
        headers
            .iter()
            .any(|line| line == "content-type: application/json")
    );
    let length = headers
        .iter()
        .find_map(|line| line.strip_prefix("content-length: "))
        .unwrap()
        .parse::<usize>()
        .unwrap();
    assert!(headers.iter().any(|line| line == "authorization: sample"));
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).unwrap();
    write!(reader.get_mut(), "HTTP/1.1 {status} Result\r\nLocation: /elsewhere\r\nX-Test-Result: {result}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
    serde_json::from_slice(&body).unwrap()
}

#[test]
fn the_desktop_upload_retries_a_refused_batch_and_accepts_no_content() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/local/v1/", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        [307, 503, 204].map(|status| reply(listener.accept().unwrap().0, status, "first"))
    });
    let mut engine = MutationUpload::new(Some(&endpoint))
        .unwrap()
        .open(None, profile(), session(&endpoint), || 20)
        .unwrap();
    engine
        .insert("note-1", Some("visit"), Some("Café"))
        .unwrap();
    for _ in 0..2 {
        let outcome = &engine.sync()[0];
        assert_eq!(outcome.errors, ["Unknown server error"]);
        assert_eq!((outcome.pushed, outcome.pulled), (0, 0));
        assert_eq!(engine.pending().unwrap(), 1);
    }
    let outcome = &engine.sync()[0];
    assert!(outcome.errors.is_empty());
    assert_eq!((outcome.pushed, outcome.pulled), (1, 0));
    assert_eq!(engine.pending().unwrap(), 0);
    assert_eq!(engine.last_sync_at()["mutations"], 20);
    for body in server.join().unwrap() {
        assert_eq!(
            body,
            json!([{"id":"note-1","entityType":"visit","payload":"Café"}])
        );
    }
}

#[test]
fn an_unconfigured_store_keeps_edits_and_never_invents_a_pull_position() {
    for base in [None, Some("")] {
        let mut client = MutationUpload::new(base)
            .unwrap()
            .open(None, profile(), session("https://example.invalid"), || 42)
            .unwrap();
        client.insert("one", None, None).unwrap();
        assert_eq!(client.sync()[0].errors, ["no sync endpoint configured"]);
        assert!(client.last_sync_at().is_empty());
        assert_eq!(client.pending().unwrap(), 1);
    }
    for base in [
        "http://example.invalid",
        "ftp://example.invalid",
        "https://example.invalid#part",
        "bad address",
        "https://example.invalid/?extra",
    ] {
        assert!(MutationUpload::new(Some(base)).is_err());
    }
}

#[test]
fn endpoint_authority_cannot_carry_user_information() {
    let mut url = reqwest::Url::parse("https://example.invalid/sync").unwrap();
    url.set_username("sample").unwrap();
    assert!(MutationUpload::new(Some(url.as_str())).is_err());
    url.set_username("").unwrap();
    url.set_password(Some("sample")).unwrap();
    assert!(MutationUpload::new(Some(url.as_str())).is_err());
    url.set_password(None).unwrap();
    assert!(MutationUpload::new(Some(url.as_str())).is_ok());
}

#[test]
fn interrupted_connections_do_not_acknowledge_changes_or_expose_the_address() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/private-practice", listener.local_addr().unwrap());
    let server = thread::spawn(move || drop(listener.accept().unwrap()));
    let mut client = MutationUpload::new(Some(&endpoint))
        .unwrap()
        .open(None, profile(), session(&endpoint), || 1)
        .unwrap();
    client.insert("one", None, None).unwrap();
    let result = client.sync();
    let error = &result[0].errors[0];
    assert!(!error.is_empty() && !error.contains("private-practice"));
    assert_eq!(client.pending().unwrap(), 1);
    server.join().unwrap();
}

#[test]
fn incomplete_or_unrelated_replies_keep_the_entire_batch_after_restart() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/local/v1", listener.local_addr().unwrap());
    let replies = [
        (204, ""),
        (202, "both"),
        (207, "both"),
        (200, "other"),
        (201, "stale"),
        (200, "partial"),
        (200, "duplicate"),
        (200, "both"),
    ];
    let server = thread::spawn(move || {
        replies.map(|(status, result)| reply(listener.accept().unwrap().0, status, result))
    });
    let open = |saved: Option<&[u8]>| {
        MutationUpload::new(Some(&endpoint))
            .unwrap()
            .open(saved, profile(), session(&endpoint), || 12)
            .unwrap()
    };
    let mut client = open(None);
    client
        .insert("note-1", Some("visit"), Some("Café"))
        .unwrap();
    client.insert("note-2", Some("visit"), None).unwrap();
    for _ in 1..replies.len() {
        let outcome = &client.sync()[0];
        assert_eq!(outcome.pushed, 0);
        assert!(!outcome.errors.is_empty());
        assert!(client.last_sync_at().is_empty());
        client = open(Some(&client.save().unwrap()));
        assert_eq!(client.pending().unwrap(), 2);
    }
    assert_eq!(client.sync()[0].pushed, 2);
    assert_eq!(open(Some(&client.save().unwrap())).pending().unwrap(), 0);
    let requests = server.join().unwrap();
    assert!(requests.iter().all(|body| body == &requests[0]));
}

#[test]
fn switched_expired_or_missing_sessions_never_send_a_saved_edit() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}/local/v1", listener.local_addr().unwrap());
    for fault in [
        "missing",
        "expired",
        "blank",
        "staff",
        "practice",
        "destination",
    ] {
        let mut current = session(&endpoint);
        match fault {
            "missing" => current.value = None,
            "expired" => current.expires = SystemTime::UNIX_EPOCH,
            "blank" => current.value = Some(HeaderValue::from_static("")),
            "staff" => current.profile.staff = "other".into(),
            "practice" => current.profile.practice = "other".into(),
            _ => current.destination.set_path("/other/mutations"),
        }
        let mut client = MutationUpload::new(Some(&endpoint))
            .unwrap()
            .open(None, profile(), current, || 1)
            .unwrap();
        client.insert("one", None, None).unwrap();
        assert_eq!(
            client.sync()[0].errors,
            ["Sign in to the original practice to sync."]
        );
        assert!(client.last_sync_at().is_empty());
        assert_eq!(client.pending().unwrap(), 1);
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}

#[test]
fn restored_work_is_bound_to_the_original_practice_and_staff_member() {
    let open = |data: Option<&[u8]>, owner: Profile| {
        MutationUpload::new(None).unwrap().open(
            data,
            owner,
            session("https://example.invalid"),
            || 99,
        )
    };
    let mut client = open(None, profile()).unwrap();
    client.insert("saved", None, None).unwrap();
    let snapshot = client.save().unwrap();
    for (practice, staff) in [
        ("practice", "other"),
        ("other", "staff"),
        (" ", "staff"),
        ("practice", ""),
    ] {
        assert!(
            open(
                Some(&snapshot),
                Profile {
                    practice: practice.into(),
                    staff: staff.into()
                }
            )
            .is_err()
        );
    }
    assert_eq!(
        open(Some(&snapshot), profile()).unwrap().pending().unwrap(),
        1
    );
    let mut legacy = MutationStore::open(None, || 100).unwrap();
    let empty = legacy.save().unwrap();
    assert_eq!(open(Some(&empty), profile()).unwrap().pending().unwrap(), 0);
    legacy.insert("old", Some("visit"), None).unwrap();
    let saved = legacy.save().unwrap();
    assert!(open(Some(&saved), profile()).is_err());
    assert_eq!(
        MutationStore::open(Some(&saved), || 101)
            .unwrap()
            .dirty_count()
            .unwrap(),
        1
    );
}

#[test]
fn unreadable_or_incompatible_profile_snapshots_prevent_upload() {
    let open = |data: &[u8]| {
        MutationUpload::new(None).unwrap().open(
            Some(data),
            profile(),
            session("https://example.invalid"),
            || 42,
        )
    };
    assert!(open(b"truncated").is_err());
    for schema in [
        "CREATE TABLE other(id); CREATE INDEX sync_owner ON other(id)",
        "CREATE TABLE sync_owner(slot INTEGER PRIMARY KEY)",
        "CREATE TABLE sync_owner(slot INTEGER PRIMARY KEY, practice, staff, required TEXT NOT NULL)",
    ] {
        let mut db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(schema).unwrap();
        let snapshot = db.serialize(rusqlite::MAIN_DB).unwrap();
        assert!(open(&snapshot).is_err(), "{schema}");
    }
}
