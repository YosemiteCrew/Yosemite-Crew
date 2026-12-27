use super::*;
use base64::prelude::{BASE64_STANDARD, Engine as _};
use reqwest::{blocking::Response, header::HeaderValue};
use std::{
    cell::Cell,
    io::{self, BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::Path,
    rc::Rc,
    time::{Duration, SystemTime},
};
use yc_desktop::{
    cache::Platform as _,
    queue::{Change, Kind, Mutation, Queue},
    startup::sync::{Backend, Dispatch, Identity, Worker},
    upload::{Grant, Profile as Account, Receipt, UploadSession},
};

const NOW: &str = "yc:sync-now";
const GET: &str = "yc:get-sync-status";
type Job = Worker<Session>;

fn account() -> Account {
    Account {
        practice: "test".into(),
        staff: "staff".into(),
    }
}
struct Session {
    target: Option<Url>,
    epoch: Rc<Cell<u64>>,
}
impl UploadSession for Session {
    fn current(&mut self) -> Option<Grant> {
        Some(Grant {
            profile: account(),
            destination: self.target.clone()?,
            authorization: HeaderValue::from_static("Sample"),
            expires: SystemTime::now() + Duration::from_secs(60),
        })
    }
    fn committed(&mut self, response: Response) -> Option<Receipt> {
        let kind = response.headers().get("x-test")?.to_str().unwrap();
        if kind == "retire" {
            self.epoch.set(2)
        }
        Some(Receipt {
            profile: account(),
            committed: serde_json::from_value(
                json!([{"id":"one","entityType":"test","payload":"inert"}]),
            )
            .unwrap(),
        })
    }
}
struct Lab {
    h: Fake,
    d: TempDir,
    epoch: Rc<Cell<u64>>,
    other: bool,
    mode: &'static str,
    base: Option<String>,
    sent: Cell<usize>,
    frame: Cell<u64>,
}
impl Host for Lab {
    fn principal(&self) -> u64 {
        self.h.owner
    }
    fn locked(&self) -> bool {
        self.h.external
    }
    fn apply(&mut self, _: Key, _: &Navigation, _: &Step) -> bool {
        unreachable!()
    }
    fn snapshot(&self) -> Option<Snapshot> {
        None
    }
    fn show_cached(&mut self, _: Key, _: &str) -> bool {
        unreachable!()
    }
}
impl PageHost for Lab {
    fn generation(&self, _: Key, _: u64, _: &str) -> Option<u64> {
        let n = self.frame.get();
        if self.mode == "navigate" {
            self.frame.set(n + 1)
        }
        Some(n)
    }
    fn permits(&self, _: &str) -> bool {
        true
    }
    fn online(&self) -> bool {
        self.h.online
    }
}
fn change() -> Change {
    Change {
        kind: Kind::Update,
        entity_type: "inert".into(),
        entity_id: "two".into(),
        data: None,
    }
}
impl Backend for Lab {
    type Session = Session;
    fn identify(&self, _: Key, root: &Path, partition: &str) -> Option<Identity> {
        assert_eq!(self.d.path(), root);
        assert_eq!(partition, policy().partition());
        let mut a = account();
        if self.other {
            a.staff = "replacement".into()
        }
        Some(Identity {
            account: a,
            generation: self.epoch.get(),
        })
    }
    fn load(&self, _: &Identity) -> io::Result<Option<Vec<u8>>> {
        let path = self.d.path().join("synthetic.snapshot");
        if self.mode == "switch" {
            self.epoch.set(self.epoch.get() + 1);
        }
        if self.mode == "unreadable" {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if !path.try_exists()? {
            return Ok(None);
        }
        let raw = Mock.decrypt(&fs::read(path)?).unwrap();
        Ok(Some(BASE64_STANDARD.decode(raw).unwrap()))
    }
    fn replace(&self, id: &Identity, expected: Option<&[u8]>, next: &[u8]) -> io::Result<()> {
        if self.load(id)?.as_deref() != expected
            || self.mode == "reject"
            || id.generation != self.epoch.get()
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let root = self.d.path();
        let mut file = tempfile::NamedTempFile::new_in(root)?;
        file.write_all(&Mock.encrypt(&BASE64_STANDARD.encode(next)).unwrap())?;
        file.as_file().sync_all()?;
        file.persist(root.join("synthetic.snapshot"))?;
        fs::File::open(root)?.sync_all()
    }
    fn session(&self, _: &Identity) -> Session {
        Session {
            target: self
                .base
                .as_ref()
                .map(|b| Url::parse(&format!("{b}/mutations")).unwrap()),
            epoch: self.epoch.clone(),
        }
    }
    fn queued_account(&self, edit: &Mutation) -> Option<Account> {
        assert!(self.queue().all().unwrap().contains(edit));
        let mut original = account();
        match self.mode {
            "unbound" => return None,
            "another practice" => original.practice = "second".into(),
            "retire at lookup" => self.epoch.set(2),
            _ => {}
        }
        Some(original)
    }

    fn queue_receipt(&self, owner: &Identity, edit: &Mutation) -> Option<(Identity, Mutation)> {
        self.sent.set(self.sent.get() + 1);
        let mut copy = edit.clone();
        let mut identity = owner.clone();
        match self.mode {
            "reenter" => {
                let q = self.queue();
                q.push(change(), 99).unwrap();
                let mut nested = yc_desktop::daemon::Daemon::new(q, true);
                nested.start();
                assert!(nested.tick(true, |_, _| panic!()).is_err());
            }
            "retire" => self.epoch.set(2),
            "wrong" => copy.change.entity_id = "wrong".into(),
            "other" => identity.account.practice = "other".into(),
            "missing" => return None,
            _ => {}
        }
        Some((identity, copy))
    }
}
impl Lab {
    fn queue(&self) -> Queue {
        Queue::new(self.d.path())
    }
    fn start(&self, w: &mut Shell, k: Key) -> Job {
        w.start_sync(k, self, self.base.as_deref(), 0, || 42)
            .unwrap()
    }
    fn reply(&self, w: &Shell, j: &mut Job, ch: &str) -> Value {
        let Dispatch::Reply(v) = j.command(w, self, self.h.view, ch).unwrap() else {
            panic!()
        };
        v
    }
    fn pending(&self, w: &Shell, j: &mut Job) -> Key {
        let Dispatch::Pending(t) = j.command(w, self, self.h.view, NOW).unwrap() else {
            panic!()
        };
        t
    }
    fn dirty(&self, w: &Shell, j: &mut Job) -> Value {
        self.reply(w, j, GET)["status"]["dirtyRows"].clone()
    }
}
fn lab() -> (Lab, Shell, Key) {
    let (d, w, mut h, k) = setup();
    h.online = true;
    (
        Lab {
            d,
            h,
            epoch: Rc::new(Cell::new(1)),
            other: false,
            mode: "",
            base: None,
            sent: Cell::new(0),
            frame: Cell::new(1),
        },
        w,
        k,
    )
}
fn insert(j: &mut Job, w: &Shell, b: &Lab) -> Result<(), Error> {
    j.insert(w, b, "one", Some("test"), Some("inert"))
}
fn prepared() -> (Lab, Shell, Key, Job) {
    let (b, mut w, k) = lab();
    let mut j = b.start(&mut w, k);
    j.ready(&w, &b, 0).unwrap();
    insert(&mut j, &w, &b).unwrap();
    (b, w, k, j)
}
#[test]
fn starting_offline_and_manual_history() {
    let (mut b, mut w, k) = lab();
    b.queue().push(change(), 10).unwrap();
    let mut j = b.start(&mut w, k);
    let starting = b.reply(&w, &mut j, NOW);
    assert_eq!(starting["error"], "sync-not-ready");
    assert_eq!(starting["status"]["pendingMutations"], 1);
    assert!(j.store_tick(&w, &b, 0).unwrap().is_none());
    assert!(insert(&mut j, &w, &b).is_err());
    b.mode = "unreadable";
    assert_eq!(j.ready(&w, &b, 0), Err(Error::Storage));
    b.mode = "";
    j.ready(&w, &b, 0).unwrap();
    assert_eq!(j.ready(&w, &b, 0), Err(Error::Busy));
    insert(&mut j, &w, &b).unwrap();
    b.h.online = false;
    j.connection_changed(&w, &b).unwrap();
    let offline = b.reply(&w, &mut j, NOW);
    assert_eq!(offline["error"], "offline");
    assert_eq!(offline["status"]["dirtyRows"], 1);
    b.h.online = true;
    j.connection_changed(&w, &b).unwrap();
    let t = b.pending(&w, &mut j);
    let manual = j.complete(&w, &b, t).unwrap().unwrap();
    assert_eq!(manual["error"], "no sync endpoint configured");
    let history = b.reply(&w, &mut j, GET);
    assert_eq!(history["lastResults"], manual["results"]);
    assert_eq!(history["status"]["state"], "error");
    assert_eq!(history["status"]["pendingMutations"], 0);
    assert_eq!(history["status"]["lastSyncTimestamps"]["mutations"], 42);
    insert(&mut j, &w, &b).unwrap();
    assert_eq!(b.reply(&w, &mut j, GET), history);
}
#[test]
fn separate_timers_and_overlap() {
    let (b, w, k, mut j) = prepared();
    b.queue().push(change(), 1).unwrap();
    j.queue_tick(&w, &b, 29999).unwrap();
    assert_eq!(b.sent.get(), 0);
    j.queue_tick(&w, &b, 30000).unwrap();
    assert_eq!(b.sent.get(), 1);
    assert_eq!(b.dirty(&w, &mut j), 1);
    assert_eq!(j.store_tick(&w, &b, 59999).unwrap(), None);
    let t = j.store_tick(&w, &b, 60000).unwrap().unwrap();
    assert!(matches!(j.command(&w, &b, b.h.view, NOW), Err(Error::Busy)));
    assert_eq!(insert(&mut j, &w, &b), Err(Error::Busy));
    assert_eq!(j.store_tick(&w, &b, 120000).unwrap(), None);
    assert_eq!(j.complete(&w, &b, k), Err(Error::Stale));
    assert_eq!(j.complete(&w, &b, t), Ok(None));
    assert_eq!(b.reply(&w, &mut j, GET)["lastResults"], json!([]));
    assert_eq!(j.complete(&w, &b, t), Err(Error::Stale));
}
#[test]
fn batch_snapshot_and_reentry() {
    let (mut b, mut w, k) = lab();
    let mut j = b.start(&mut w, k);
    let q = b.queue();
    for i in 0..11 {
        q.push(change(), i).unwrap();
    }
    b.mode = "reenter";
    j.queue_tick(&w, &b, 30000).unwrap();
    assert_eq!(b.sent.get(), 10);
    assert_eq!(q.all().unwrap().len(), 11);
    b.h.online = false;
    j.queue_tick(&w, &b, 60000).unwrap();
    assert_eq!(b.sent.get(), 10);
}
#[test]
fn queue_requires_exact_confirmation_and_live_identity() {
    let (mut b, mut w, k) = lab();
    let mut j = b.start(&mut w, k);
    let q = b.queue();
    let edit = q.push(change(), 1).unwrap();
    for mode in ["missing", "wrong", "other"] {
        b.mode = mode;
        j.connection_changed(&w, &b).unwrap();
    }
    assert_eq!(q.all().unwrap()[0].retry_count, 3);
    b.mode = "retire";
    assert!(j.connection_changed(&w, &b).is_err());
    assert_eq!(q.all().unwrap()[0].id, edit.id);
    assert_eq!(q.all().unwrap()[0].retry_count, 3);
}
#[test]
fn restarting_sync_cannot_transfer_another_accounts_edits() {
    let (mut b, mut w, k) = lab();
    let q = b.queue();
    let edit = q.push(change(), 1).unwrap();
    let first = b.start(&mut w, k);
    w.stop_sync(first);
    b.other = true;
    let mut second = b.start(&mut w, k);
    assert!(second.connection_changed(&w, &b).is_err());
    assert_eq!(b.sent.get(), 0);
    assert_eq!(q.all().unwrap().as_slice(), std::slice::from_ref(&edit));
    w.stop_sync(second);

    b.other = false;
    let mut restored = b.start(&mut w, k);
    for mode in ["unbound", "another practice"] {
        b.mode = mode;
        assert!(restored.connection_changed(&w, &b).is_err());
        assert_eq!(b.sent.get(), 0);
        assert_eq!(q.all().unwrap().as_slice(), std::slice::from_ref(&edit));
    }
    b.mode = "";
    restored.queue_tick(&w, &b, 30_000).unwrap();
    assert_eq!(b.sent.get(), 1);
    assert!(q.all().unwrap().is_empty());
}

#[test]
fn session_change_during_queue_lookup_prevents_delivery() {
    let (mut b, mut w, k) = lab();
    let q = b.queue();
    let edit = q.push(change(), 1).unwrap();
    let mut worker = b.start(&mut w, k);
    b.mode = "retire at lookup";
    assert_eq!(worker.queue_tick(&w, &b, 30_000), Err(Error::Stale));
    assert_eq!(b.sent.get(), 0);
    assert_eq!(q.all().unwrap(), [edit]);
}

#[test]
fn failing_replacement_leaves_original_snapshot() {
    let (mut b, mut w, k) = lab();
    let mut j = b.start(&mut w, k);
    j.ready(&w, &b, 0).unwrap();
    b.mode = "reject";
    assert_eq!(insert(&mut j, &w, &b), Err(Error::Storage));
    assert_eq!(b.dirty(&w, &mut j), 0);
    b.mode = "";
    insert(&mut j, &w, &b).unwrap();
    let t = b.pending(&w, &mut j);
    b.mode = "reject";
    assert_eq!(j.complete(&w, &b, t), Err(Error::Storage));
    assert_eq!(b.reply(&w, &mut j, GET)["lastResults"], json!([]));
    drop(j);
    drop(w);
    b.mode = "";
    let mut w = bind(&b.d);
    let k = launch(&mut w, &mut b.h);
    let mut j = b.start(&mut w, k);
    j.ready(&w, &b, 1).unwrap();
    assert_eq!(b.dirty(&w, &mut j), 1);
}
#[test]
fn stale_frame_and_offline_cancel_pending() {
    let (mut b, w, _, mut j) = prepared();
    assert!(j.command(&w, &b, b.h.view, "unknown").is_err());
    assert!(j.command(&w, &b, b.h.view + 1, GET).is_err());
    b.mode = "navigate";
    assert!(matches!(
        j.command(&w, &b, b.h.view, GET),
        Err(Error::Stale)
    ));
    b.mode = "";
    let t = b.pending(&w, &mut j);
    b.frame.set(8);
    assert_eq!(j.complete(&w, &b, t), Err(Error::Stale));
    let t = b.pending(&w, &mut j);
    b.h.online = false;
    assert_eq!(j.complete(&w, &b, t), Err(Error::Stale));
    b.h.online = true;
    let t = b.pending(&w, &mut j);
    b.h.online = false;
    j.connection_changed(&w, &b).unwrap();
    b.h.online = true;
    assert_eq!(j.complete(&w, &b, t), Err(Error::Stale));
}
#[test]
fn veto_rearms_and_shutdown_retires() {
    let (mut b, mut w, k, mut j) = prepared();
    assert!(matches!(
        w.start_sync(k, &b, None, 0, || 1),
        Err(Error::Busy)
    ));
    let t = b.pending(&w, &mut j);
    j.before_quit();
    assert!(j.command(&w, &b, b.h.view, GET).is_err());
    b.h.external = true;
    assert!(j.quit_cancelled(&w, &b, 1000).is_err());
    b.h.external = false;
    j.quit_cancelled(&w, &b, 1000).unwrap();
    assert_eq!(j.quit_cancelled(&w, &b, 1000), Err(Error::Busy));
    assert_eq!(j.complete(&w, &b, t), Err(Error::Stale));
    assert_eq!(j.store_tick(&w, &b, 60000).unwrap(), None);
    assert!(j.store_tick(&w, &b, 61000).unwrap().is_some());
    w.stop_sync(j);
    let mut j = b.start(&mut w, k);
    j.ready(&w, &b, 0).unwrap();
    assert_eq!(b.dirty(&w, &mut j), 1);
}
#[test]
fn account_replacement_and_new_window() {
    let (mut b, mut w, k, mut j) = prepared();
    let t = b.pending(&w, &mut j);
    b.other = true;
    assert_eq!(j.complete(&w, &b, t), Err(Error::Stale));
    w.close(k, 100, &mut b.h).unwrap();
    let next = launch(&mut w, &mut b.h);
    let mut second = b.start(&mut w, next);
    w.stop_sync(j);
    assert_eq!(second.ready(&w, &b, 0), Err(Error::Storage));
    w.stop_sync(second);
    b.other = false;
    let mut third = b.start(&mut w, next);
    third.ready(&w, &b, 0).unwrap();
    assert_eq!(b.dirty(&w, &mut third), 1);
    w.sign_out(next, 200, &mut b.h).unwrap();
    assert!(third.command(&w, &b, b.h.view, GET).is_err());
}
#[test]
fn lock_retires_worker_after_unlock() {
    let (mut b, mut w, k, mut j) = prepared();
    let t = b.pending(&w, &mut j);
    w.poll_idle(k, &mut b.h).unwrap();
    assert!(j.command(&w, &b, b.h.view, GET).is_err());
    w.verified(k, b.h.prompt.unwrap(), Verification::Verified, &mut b.h)
        .unwrap();
    assert_eq!(j.complete(&w, &b, t), Err(Error::Stale));
    let mut next = b.start(&mut w, k);
    next.ready(&w, &b, 0).unwrap();
    assert_eq!(b.dirty(&w, &mut next), 1);
}

#[test]
fn response_alone_is_never_a_commit() {
    for outcome in ["bare", "retire", "reject", "confirmed"] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let (mut b, mut w, k) = lab();
        b.base = Some(format!("http://{}", listener.local_addr().unwrap()));
        let mut j = b.start(&mut w, k);
        j.ready(&w, &b, 0).unwrap();
        insert(&mut j, &w, &b).unwrap();
        let t = b.pending(&w, &mut j);
        b.mode = outcome;
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut r = BufReader::new(stream);
            let mut headers = r.by_ref().lines();
            assert_eq!(headers.next().unwrap().unwrap(), "POST /mutations HTTP/1.1");
            let size = headers
                .map(|l| l.unwrap().to_lowercase())
                .take_while(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .iter()
                .find_map(|l| l.strip_prefix("content-length: "))
                .unwrap()
                .parse::<usize>()
                .unwrap();
            let mut body = vec![0; size];
            r.read_exact(&mut body).unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&body).unwrap(),
                json!([{"id":"one","entityType":"test","payload":"inert"}])
            );
            let proof = if outcome == "bare" {
                String::new()
            } else {
                format!("X-Test: {outcome}\r\n")
            };
            write!(
                r.get_mut(),
                "HTTP/1.1 204 No Content\r\n{proof}Connection: close\r\n\r\n"
            )
            .unwrap();
        });
        let result = j.complete(&w, &b, t);
        server.join().unwrap();
        match outcome {
            "retire" => assert_eq!(result, Err(Error::Stale)),
            "reject" => assert_eq!(result, Err(Error::Storage)),
            _ => assert_eq!(result.unwrap().unwrap()["ok"], outcome == "confirmed"),
        }
        w.stop_sync(j);
        b.mode = "";
        let mut j = b.start(&mut w, k);
        j.ready(&w, &b, 0).unwrap();
        assert_eq!(b.dirty(&w, &mut j), i32::from(outcome != "confirmed"));
    }
}

#[test]
fn snapshot_change_before_delivery_aborts() {
    let (b, w, _, mut j) = prepared();
    let t = b.pending(&w, &mut j);
    let path = b.d.path().join("synthetic.snapshot");
    fs::remove_file(path).unwrap();
    assert_eq!(j.complete(&w, &b, t), Err(Error::Storage));
    assert_eq!(b.dirty(&w, &mut j), 1);
}

#[test]
fn revoked_worker_cannot_initialize_edit_or_flush() {
    let (mut b, mut w, k) = lab();
    assert!(matches!(
        w.start_sync(k, &b, Some("file:///bad"), 0, || 1),
        Err(Error::Host)
    ));
    b.h.external = true;
    assert!(matches!(
        w.start_sync(k, &b, None, 0, || 1),
        Err(Error::Stale)
    ));
    b.h.external = false;
    let mut j = b.start(&mut w, k);
    b.queue().push(change(), 1).unwrap();
    b.epoch.set(2);
    assert_eq!(j.ready(&w, &b, 0), Err(Error::Stale));
    assert_eq!(insert(&mut j, &w, &b), Err(Error::Stale));
    assert_eq!(j.store_tick(&w, &b, 60000), Err(Error::Stale));
    assert_eq!(j.queue_tick(&w, &b, 30000), Err(Error::Stale));
    assert_eq!(j.connection_changed(&w, &b), Err(Error::Stale));
    assert_eq!(b.sent.get(), 0);
}

#[test]
fn queue_alias_and_malformed_snapshot_block_dispatch() {
    let (b, mut w, k) = lab();
    let q = b.queue();
    q.push(change(), 1).unwrap();
    let p = b.d.path().join("sync-queue.json");
    let alias = b.d.path().join("alias");
    fs::hard_link(&p, &alias).unwrap();
    assert!(matches!(
        w.start_sync(k, &b, None, 0, || 1),
        Err(Error::Storage)
    ));
    fs::remove_file(alias).unwrap();
    let mut j = b.start(&mut w, k);
    j.ready(&w, &b, 0).unwrap();
    let t = b.pending(&w, &mut j);
    fs::write(&p, b"bad").unwrap();
    assert!(matches!(
        j.command(&w, &b, b.h.view, GET),
        Err(Error::Storage)
    ));
    assert_eq!(j.complete(&w, &b, t), Err(Error::Storage));
    assert_eq!(j.queue_tick(&w, &b, 30000), Err(Error::Storage));
    assert_eq!(fs::read(p).unwrap(), b"bad");
}

#[test]
fn delayed_load_loses_identity_or_storage() {
    let (mut b, mut w, k) = lab();
    let mut j = b.start(&mut w, k);
    b.mode = "switch";
    assert_eq!(j.ready(&w, &b, 0), Err(Error::Stale));
    w.stop_sync(j);
    b.mode = "";
    let mut j = b.start(&mut w, k);
    j.ready(&w, &b, 0).unwrap();
    insert(&mut j, &w, &b).unwrap();
    let t = b.pending(&w, &mut j);
    b.mode = "unreadable";
    assert_eq!(j.complete(&w, &b, t), Err(Error::Storage));
    b.mode = "";
    let t = b.pending(&w, &mut j);
    b.mode = "switch";
    assert_eq!(j.complete(&w, &b, t), Err(Error::Stale));
}
