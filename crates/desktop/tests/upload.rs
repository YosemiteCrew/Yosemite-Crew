use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;
use yc_desktop::{store::MutationStore, upload::MutationUpload};
use yc_shared::sync::{Engine, Transport};

fn reply(stream: TcpStream, status: u16) -> Value {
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
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).unwrap();
    write!(reader.get_mut(), "HTTP/1.1 {status} Result\r\nLocation: /elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
    serde_json::from_slice(&body).unwrap()
}

#[test]
fn the_desktop_upload_retries_a_refused_batch_and_accepts_no_content() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/local/v1/", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        [307, 503, 204].map(|status| reply(listener.accept().unwrap().0, status))
    });
    let mut engine = Engine {
        store: MutationStore::open(None, || 10).unwrap(),
        transport: MutationUpload::new(Some(&endpoint)).unwrap(),
        now: || 20,
        last_sync_at: Default::default(),
    };
    engine
        .store
        .insert("note-1", Some("visit"), Some("Café"))
        .unwrap();
    for _ in 0..2 {
        let outcome = &engine.full_sync(&["mutations"])[0];
        assert_eq!(outcome.errors, ["Unknown server error"]);
        assert_eq!((outcome.pushed, outcome.pulled), (0, 0));
        assert_eq!(engine.store.dirty_count().unwrap(), 1);
    }
    let outcome = &engine.full_sync(&["mutations"])[0];
    assert!(outcome.errors.is_empty());
    assert_eq!((outcome.pushed, outcome.pulled), (1, 0));
    assert_eq!(engine.store.dirty_count().unwrap(), 0);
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
        let mut transport = MutationUpload::new(base).unwrap();
        assert_eq!(
            transport.upsert_rows("mutations", vec![]).err().unwrap(),
            "no sync endpoint configured"
        );
        let page = transport.fetch_changes("mutations", 42).unwrap();
        assert_eq!(page.through, 42);
        assert!(page.rows.is_empty());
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
    let mut transport = MutationUpload::new(Some("https://example.invalid")).unwrap();
    assert_eq!(
        transport.upsert_rows("unknown", vec![]).err().unwrap(),
        "Unregistered offline table"
    );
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
    let mut transport = MutationUpload::new(Some(&endpoint)).unwrap();
    let error = transport.upsert_rows("mutations", vec![]).err().unwrap();
    assert!(!error.is_empty() && !error.contains("private-practice"));
    server.join().unwrap();
}
