use super::*;
use std::os::unix::fs::{MetadataExt, symlink};
use yc_desktop::{
    cache::{CACHE_FILENAME, Cache, Entry, MAX_AGE_MS},
    startup::pages::*,
};
mod provider {
    use openssl::symm::{Cipher, decrypt, encrypt};
    use yc_desktop::cache::{Error, Platform};
    pub struct Mock;
    impl Platform for Mock {
        fn encrypt(&self, plain: &str) -> Result<Vec<u8>, Error> {
            Ok(encrypt(
                Cipher::aes_256_cbc(),
                &[0; 32],
                Some(&[0; 16]),
                plain.as_bytes(),
            )?)
        }
        fn decrypt(&self, cipher: &[u8]) -> Result<String, Error> {
            String::from_utf8(decrypt(
                Cipher::aes_256_cbc(),
                &[0; 32],
                Some(&[0; 16]),
                cipher,
            )?)
            .map_err(|_| Error::Invalid)
        }
    }
    pub struct Broken(pub u8);
    impl Platform for Broken {
        fn encrypt(&self, plain: &str) -> Result<Vec<u8>, Error> {
            match self.0 {
                0 => Ok(vec![]),
                1 => Err(Error::Provider),
                3 => Ok(plain.as_bytes().to_vec()),
                _ => Ok(vec![1]),
            }
        }
        fn decrypt(&self, _: &[u8]) -> Result<String, Error> {
            Err(Error::Provider)
        }
    }
}
use provider::{Broken, Mock};
const ID: &[u8] = b"synthetic-format";
const STATUS: &str = "yc:get-cache-status";
const CONTENT: &str = "yc:get-cached-content";
const LIST: &str = "yc:get-cached-urls";
const CLEAR: &str = "yc:clear-cache";
type Shell = Desktop<Pages<'static>>;
impl PageHost for Fake {
    fn generation(&self, _: Key, _: u64, _: &str) -> Option<u64> {
        self.epoch
    }
    fn permits(&self, url: &str) -> bool {
        !url.contains("/other")
    }
    fn online(&self) -> bool {
        self.online
    }
}
fn policy() -> Navigation {
    Navigation::from_settings(|k| (k == "YC_DESKTOP_START_URL").then(|| HOME.into()))
}
fn uid(d: &TempDir) -> u32 {
    d.path().metadata().unwrap().uid()
}
fn bind(d: &TempDir) -> Shell {
    Desktop::cached(
        Binding {
            root: d.path(),
            uid: uid(d),
            provider: &Mock,
            legacy_id: ID,
        },
        5,
        policy(),
        Url::parse("file:///app/offline.html").unwrap(),
        100,
    )
    .unwrap()
}
fn launch(w: &mut Shell, h: &mut Fake) -> Key {
    let k = w
        .open(
            Launch {
                saved: &Value::Null,
                displays: &[],
                version: "2",
                last_seen: "2",
                channel: "stable",
                orientation: Orientation::Horizontal,
            },
            10,
            h,
        )
        .unwrap();
    w.handle(k, Event::Published, 20, h).unwrap();
    k
}
fn seed(d: &TempDir) -> Cache<'static> {
    Cache::open(d.path(), &["https://clinic.example"], &Mock, ID).unwrap()
}
fn start(entries: Vec<Entry>) -> (TempDir, Shell, Fake, Key) {
    let d = fixture();
    let mut c = seed(&d);
    for e in entries {
        c.set(e).unwrap()
    }
    drop(c);
    let mut w = bind(&d);
    let mut h = fake();
    let k = launch(&mut w, &mut h);
    (d, w, h, k)
}
fn setup() -> (TempDir, Shell, Fake, Key) {
    start(vec![Entry::new(OLD, "é", "text/html", 100)])
}
fn request(w: &mut Shell, k: Key, h: &Fake) -> Request {
    w.begin_page(k, h.view, OLD, true, h).unwrap()
}
fn command(w: &mut Shell, k: Key, h: &Fake, ch: &str) -> Result<Value, Error> {
    w.cache_command(k, h.view, ch, &[json!(OLD)], 100, h)
}

#[test]
fn shared_claim_excludes_independent_writers_until_last_drop() {
    let d = fixture();
    let p = d.path();
    let pair = || Profile::pair(p, uid(&d), &policy(), &Mock, ID);
    let denied = || {
        assert!(Profile::bind(p).is_err());
        assert!(Cache::open(p, &[HOME], &Mock, ID).is_err());
        assert!(pair().is_err());
    };
    let (s, mut c) = pair().unwrap();
    denied();
    drop(s);
    denied();
    c.set(Entry::new(OLD, "é", "text/html", 100)).unwrap();
    drop(c);
    let (s, c) = pair().unwrap();
    assert!(c.has(OLD));
    drop(c);
    denied();
    s.replace(FileKind::Session, Some(b"[]")).unwrap();
    drop(s);
    assert!(pair().is_ok());
}

#[test]
fn stale_and_untrusted_roots_fail_closed() {
    let d = fixture();
    let p = d.path();
    assert!(Profile::pair(p, uid(&d) ^ 1, &policy(), &Mock, ID).is_err());
    assert!(Profile::pair(p, uid(&d), &policy(), &Mock, b"").is_err());
    let (s, mut c) = Profile::pair(p, uid(&d), &policy(), &Mock, ID).unwrap();
    let other = fixture();
    let moved = other.path().join("moved");
    fs::rename(p, &moved).unwrap();
    fs::create_dir(p).unwrap();
    assert!(s.read(FileKind::Hint).is_err());
    assert!(s.replace(FileKind::Hint, Some(b"x")).is_err());
    assert!(c.clear().is_err());
    assert!(!p.join(HINT).exists());
}

#[test]
fn native_callbacks_match_recording() {
    let (_d, mut w, h, k) = setup();
    let r = request(&mut w, k, &h);
    let mut out = json!({"page":w.finish_page(r,100,&h).unwrap()});
    for ch in [STATUS, LIST, CONTENT, CLEAR] {
        out[&ch[3..]] = command(&mut w, k, &h, ch).unwrap()
    }
    assert_eq!(
        out,
        json!({"page":{"redirectURL":"data:text/html;charset=utf-8,%C3%A9"},"get-cache-status":{"ok":true,"stats":{"entryCount":1,"totalBytes":2,"oldestEntry":100,"newestEntry":100}},"get-cached-urls":{"ok":true,"urls":[{"url":"https://clinic.example/previous","title":"","cachedAt":100}]},"get-cached-content":{"ok":true,"content":"w6k=","contentType":"text/html","headers":{},"cachedAt":100},"clear-cache":{"ok":true}})
    );
    assert_eq!(
        command(&mut w, k, &h, CONTENT).unwrap()["error"],
        "not-found"
    );
    assert!(command(&mut w, k, &h, "yc:unknown").is_err());
}

#[test]
fn only_live_authorized_main_document() {
    let (_d, mut w, mut h, k) = setup();
    assert!(w.begin_page(k, h.view, HOME, true, &h).is_err());
    assert!(w.begin_page(k, h.view, OLD, false, &h).is_err());
    assert!(w.begin_page(k, h.view + 1, OLD, true, &h).is_err());
    assert!(w.cache_command(k, h.view + 1, LIST, &[], 100, &h).is_err());
    h.online = true;
    assert!(w.begin_page(k, h.view, OLD, true, &h).is_err());
    h.owner += 1;
    assert!(command(&mut w, k, &h, LIST).is_err());
    h.owner -= 1;
    h.external = true;
    assert!(command(&mut w, k, &h, CLEAR).is_err());
    h.external = false;
    h.epoch = None;
    assert!(command(&mut w, k, &h, STATUS).is_err());
}

#[test]
fn supersession_cancellation_and_generation() {
    let (_d, mut w, mut h, k) = setup();
    let r = request(&mut w, k, &h);
    let current = request(&mut w, k, &h);
    w.cancel_page(&r);
    assert!(w.finish_page(r, 100, &h).is_err());
    assert!(w.finish_page(current, 100, &h).is_ok());
    let r = request(&mut w, k, &h);
    w.cancel_page(&r);
    assert!(w.finish_page(r, 100, &h).is_err());
    let r = request(&mut w, k, &h);
    h.epoch = Some(2);
    assert!(w.finish_page(r, 100, &h).is_err());
    let r = request(&mut w, k, &h);
    h.online = true;
    assert!(w.finish_page(r, 100, &h).is_err());
    h.online = false;
    let r = request(&mut w, k, &h);
    command(&mut w, k, &h, CLEAR).unwrap();
    assert!(w.finish_page(r, 100, &h).is_err());
}

#[test]
fn exact_expiry_is_checked_at_delivery_and_persisted() {
    let (d, mut w, h, k) = setup();
    let r = request(&mut w, k, &h);
    assert!(w.finish_page(r, 100 + MAX_AGE_MS, &h).unwrap()["redirectURL"].is_string());
    let r = request(&mut w, k, &h);
    assert_eq!(
        w.finish_page(r, 101 + MAX_AGE_MS, &h).unwrap(),
        json!({"cancel":false})
    );
    drop(w);
    assert!(!seed(&d).has(OLD));
}

#[test]
fn revoked_practice_and_blocked_path_do_not_leak() {
    for url in [
        "https://clinic.example/other",
        "https://clinic.example/developers",
    ] {
        let (_d, mut w, h, k) = start(vec![Entry::new(url, "blocked", "text/html", 100)]);
        for ch in [LIST, STATUS, CONTENT] {
            assert!(
                w.cache_command(k, h.view, ch, &[json!(url)], 100, &h)
                    .is_err()
            );
        }
        assert_eq!(command(&mut w, k, &h, CLEAR).unwrap()["ok"], true);
    }
}

#[test]
fn invalid_responses_never_redirect() {
    for (kind, status, at) in [
        ("text/htmlx", 200, 100),
        ("text/html", 403, 100),
        ("text/html", 200, 101),
    ] {
        let mut e = Entry::new(OLD, "x", kind, at);
        e.status_code = status;
        let (_d, mut w, h, k) = start(vec![e]);
        let r = request(&mut w, k, &h);
        assert!(w.finish_page(r, 100, &h).is_err());
    }
}

#[test]
fn navigation_retires_even_same_url_and_logout_clears() {
    let (d, mut w, mut h, k) = setup();
    let r = request(&mut w, k, &h);
    w.handle(
        k,
        Event::Tab(Action::Event(h.view, View::Started)),
        30,
        &mut h,
    )
    .unwrap();
    assert!(w.finish_page(r, 100, &h).is_err());
    w.handle(
        k,
        Event::Navigated("https://clinic.example/signin"),
        40,
        &mut h,
    )
    .unwrap();
    assert!(command(&mut w, k, &h, CONTENT).is_err());
    drop(w);
    assert!(!seed(&d).has(OLD));
}

#[test]
fn idle_retires_requests_even_after_verification() {
    let (_d, mut w, mut h, k) = setup();
    let r = request(&mut w, k, &h);
    w.poll_idle(k, &mut h).unwrap();
    assert!(command(&mut w, k, &h, CONTENT).is_err());
    w.verified(k, h.prompt.unwrap(), Verification::Verified, &mut h)
        .unwrap();
    assert!(w.finish_page(r, 100, &h).is_err());
    assert_eq!(command(&mut w, k, &h, CONTENT).unwrap()["ok"], true);
}

#[test]
fn interrupted_idle_cleanup_purges_on_cold_restart() {
    let (d, mut w, mut h, k) = setup();
    w.poll_idle(k, &mut h).unwrap();
    w.verified(k, h.prompt.unwrap(), Verification::Cancelled, &mut h)
        .unwrap();
    w.request(k, h.screen.unwrap(), "password", &mut h).unwrap();
    assert!(w.cleared(k, h.clear.unwrap(), false, 30, &mut h).is_err());
    assert!(marker(&d));
    drop(w);
    let mut w = bind(&d);
    let mut h = fake();
    let k = launch(&mut w, &mut h);
    assert!(h.log.contains(&"cold-clear"));
    assert!(!marker(&d));
    assert!(command(&mut w, k, &h, LIST).is_err());
    drop(w);
    assert!(!seed(&d).has(OLD));
}

#[test]
fn signout_removes_cache_session_and_pending() {
    let (d, mut w, mut h, k) = setup();
    let r = request(&mut w, k, &h);
    w.sign_out(k, 30, &mut h).unwrap();
    assert!(w.finish_page(r, 100, &h).is_err());
    assert!(!d.path().join(SESSION).exists());
    drop(w);
    assert!(!seed(&d).has(OLD));
}

#[test]
fn bad_marker_revokes_even_if_the_write_fails() {
    let (d, mut w, mut h, k) = setup();
    let r = request(&mut w, k, &h);
    let path = d.path().join(LOCK);
    symlink(d.path().join(HINT), &path).unwrap();
    assert!(command(&mut w, k, &h, STATUS).is_err());
    assert_eq!(w.sign_out(k, 30, &mut h), Err(Error::Storage));
    fs::remove_file(path).unwrap();
    assert!(command(&mut w, k, &h, CONTENT).is_err());
    assert!(w.finish_page(r, 100, &h).is_err());
}

#[test]
fn provider_failure_and_replaced_disk_preserve_evidence() {
    let (d, w, _h, _k) = setup();
    drop(w);
    let p = d.path().join(CACHE_FILENAME);
    let bytes = fs::read(&p).unwrap();
    assert!(Profile::pair(d.path(), uid(&d), &policy(), &Broken(1), ID).is_err());
    assert_eq!(fs::read(&p).unwrap(), bytes);
    let mut w = bind(&d);
    let mut h = fake();
    let k = launch(&mut w, &mut h);
    let r = request(&mut w, k, &h);
    fs::write(&p, b"changed").unwrap();
    assert_eq!(w.finish_page(r, 100, &h), Err(Error::Storage));
    assert_eq!(command(&mut w, k, &h, CONTENT), Err(Error::Storage));
    assert_eq!(w.sign_out(k, 30, &mut h), Err(Error::Storage));
    assert!(marker(&d));
    assert_eq!(fs::read(&p).unwrap(), b"changed");
}

#[test]
fn startup_denies_corruption_and_relative_profiles() {
    assert!(Cache::memory(std::path::Path::new("relative"), &[HOME]).is_err());
    let d = fixture();
    let p = d.path().join(CACHE_FILENAME);
    fs::write(&p, b"bad").unwrap();
    assert!(Cache::start(d.path(), &policy(), &Mock, ID, 0).is_err());
    assert!(
        Desktop::cached(
            Binding {
                root: d.path(),
                uid: uid(&d),
                provider: &Mock,
                legacy_id: ID
            },
            5,
            policy(),
            Url::parse("file:///app/offline.html").unwrap(),
            100
        )
        .is_err()
    );
    assert_eq!(fs::read(&p).unwrap(), b"bad");
}

#[test]
fn restart_restores_session_and_routes_misses_to_retry() {
    let (d, mut w, mut h, k) = setup();
    let r = request(&mut w, k, &h);
    w.close(k, 30, &mut h).unwrap();
    drop(w);
    let mut w = bind(&d);
    let next = launch(&mut w, &mut h);
    assert!(w.finish_page(r, 100, &h).is_err());
    assert!(command(&mut w, k, &h, CONTENT).is_err());
    assert_eq!(
        command(&mut w, next, &h, CONTENT).unwrap()["content"],
        "w6k="
    );
    command(&mut w, next, &h, CLEAR).unwrap();
    let r = request(&mut w, next, &h);
    assert_eq!(w.finish_page(r, 100, &h).unwrap(), json!({"cancel":false}));
    w.handle(
        next,
        Event::Failed {
            url: OLD,
            code: -106,
            main_frame: true,
            description: "offline",
        },
        40,
        &mut h,
    )
    .unwrap();
    let local = Url::parse(h.loads.last().unwrap()).unwrap();
    assert_eq!(local.path(), "/app/offline.html");
    w.handle(next, Event::Retry(h.view, &local), 50, &mut h)
        .unwrap();
    assert_eq!(h.loads.last().unwrap(), OLD);
}

#[path = "sync.rs"]
mod sync;
