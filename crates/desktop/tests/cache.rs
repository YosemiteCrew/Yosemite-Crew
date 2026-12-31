#![cfg(unix)]
use openssl::{
    hash::MessageDigest,
    pkey::PKey,
    sign::Signer,
    symm::{Cipher, decrypt, encrypt},
};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::symlink, path::Path};
use tempfile::{TempDir, tempdir_in};
use yc_desktop::cache::*;

const SITE: &str = "https://example.invalid";
const A: &str = "https://example.invalid/a";
const B: &str = "https://example.invalid/b";
const C: &str = "https://example.invalid/c";
const ID: &[u8] = b"synthetic-format";

struct Mock;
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
fn profile() -> TempDir {
    tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap()
}
fn open(dir: &Path) -> Cache<'static> {
    Cache::open(dir, &[SITE], &Mock, ID).unwrap()
}
fn page(url: &str, time: i64) -> Entry {
    Entry::new(url, "é", "text/html", time)
}

#[test]
fn startup_purges_old_pages_before_the_first_read_and_on_disk() {
    let dir = profile();
    let p = dir.path();
    let policy = yc_desktop::navigation::Navigation::from_settings(|k| {
        (k == "YC_DESKTOP_START_URL").then(|| A.to_owned())
    });
    let mut cache = open(p);
    cache.set(page(A, 9)).unwrap();
    cache.set(page(B, 10)).unwrap();
    drop(cache);
    let cache = Cache::start(p, &policy, &Mock, ID, MAX_AGE_MS + 10).unwrap();
    assert_eq!(cache.urls(), [B]);
    drop(cache);
    assert_eq!(open(p).urls(), [B]);
}
fn fixture(dir: &Path, header: &[u8], plain: &str) {
    let cipher = Mock.encrypt(plain).unwrap();
    let key = PKey::hmac(ID).unwrap();
    let mut signer = Signer::new(MessageDigest::sha256(), &key).unwrap();
    signer.update(&cipher).unwrap();
    fs::write(
        dir.join(CACHE_FILENAME),
        [header, &signer.sign_to_vec().unwrap(), &cipher].concat(),
    )
    .unwrap();
}

#[test]
fn restart_and_purge() {
    let dir = profile();
    let p = dir.path();
    let mut c = open(p);
    c.set(page(A, 9)).unwrap();
    c.set(page(B, 10)).unwrap();
    c.set(page(A, 11)).unwrap();
    assert_eq!(c.urls(), [B, A]);
    c.flush().unwrap();
    drop(c);
    let mut c = open(p);
    assert_eq!(
        c.stats(),
        json!({"entryCount":2,"totalBytes":4,"oldestEntry":10,"newestEntry":11})
    );
    assert_eq!(c.clear_expired(MAX_AGE_MS + 11).unwrap(), 1);
    assert_eq!(c.clear_expired(MAX_AGE_MS + 11).unwrap(), 0);
    assert!(!c.delete(B).unwrap());
    assert!(c.delete(A).unwrap());
    drop(c);
    assert!(open(p).entries().is_empty());
}

#[test]
fn stable_limits() {
    let dir = profile();
    let mut c = Cache::memory(dir.path(), &[SITE]).unwrap();
    c.max_entries = 2;
    for (url, t) in [(A, 2), (B, 1), (C, 2)] {
        c.set(page(url, t)).unwrap();
    }
    assert_eq!(c.urls(), [A, C]);
    c.max_bytes = 3;
    c.set(page(B, 3)).unwrap();
    assert_eq!(c.urls(), [B]);
    c.set(Entry::new(A, "large", "text/plain", 4)).unwrap();
    assert_eq!(c.urls(), [A]);
    c.flush().unwrap();
    assert!(!dir.path().join(CACHE_FILENAME).exists());
}

#[test]
fn legacy_bodies() {
    let dir = profile();
    let p = dir.path();
    for header in [b"YCENC".as_slice(), b"YCENC\x01"] {
        for body in [
            json!("AP8="),
            json!("AP8"),
            json!({"type":"Buffer","data":[0,255]}),
        ] {
            let mut row = serde_json::to_value(page(A, 1)).unwrap();
            row["body"] = body;
            row["byteLength"] = json!(90);
            row.as_object_mut().unwrap().remove("version");
            fixture(p, header, &json!([row]).to_string());
            let c = open(p);
            assert!(c.get(A).unwrap().body() == [0, 255]);
            assert_eq!(c.stats()["totalBytes"], 2);
        }
    }
}

#[test]
fn reject_unverified() {
    let dir = profile();
    let p = dir.path();
    let path = p.join(CACHE_FILENAME);
    let invalid = || {
        assert!(matches!(
            Cache::open(p, &[SITE], &Mock, ID),
            Err(Error::Invalid)
        ))
    };
    for raw in [b"[]".as_slice(), b"YCENC", &[1; 50]] {
        fs::write(&path, raw).unwrap();
        invalid();
        assert!(fs::read(&path).unwrap() == raw);
    }
    fixture(p, b"YCENC\x01", "[]");
    let mut raw = fs::read(&path).unwrap();
    raw[9] ^= 1;
    fs::write(&path, raw).unwrap();
    invalid();
    let row = serde_json::to_value(page(A, 0)).unwrap();
    for plain in ["{}".to_owned(), json!([row, row]).to_string()] {
        fixture(p, b"YCENC", &plain);
        invalid();
    }
    assert!(Cache::open(p, &[SITE], &Mock, b"").is_err());
    for body in [json!("?"), json!(null)] {
        let mut bad = row.clone();
        bad["body"] = body;
        fixture(p, b"YCENC", &json!([bad]).to_string());
        invalid();
    }
    fixture(
        p,
        b"YCENC",
        &json!([page("https://another.invalid", 1)]).to_string(),
    );
    invalid();
    assert!(Cache::open(p, &["bad"], &Mock, ID).is_err());
    assert!(Mock.decrypt(&[0]).is_err());
}

#[test]
fn preserve_changed_files() {
    let dir = profile();
    let p = dir.path();
    let mut c = open(p);
    assert!(Cache::open(p, &[SITE], &Mock, ID).is_err());
    c.set(page(A, 1)).unwrap();
    fs::write(p.join(CACHE_FILENAME), b"changed").unwrap();
    assert_eq!(c.clear(), Err(Error::Changed));
    assert_eq!(c.flush(), Err(Error::Changed));
    assert_eq!(c.delete(A), Err(Error::Changed));
    assert_eq!(c.clear_expired(MAX_AGE_MS + 2), Err(Error::Changed));
    assert_eq!(
        ipc(Some(&mut c), Session::Unlocked(p), "yc:clear-cache", &[]),
        Err(Error::Changed)
    );
    assert!(c.has(A));
    assert!(fs::read(p.join(CACHE_FILENAME)).unwrap() == b"changed");
}

#[test]
fn private_paths() {
    let dir = profile();
    let root = dir.path();
    let p = root.join("one");
    let q = root.join("two");
    fs::create_dir(&p).unwrap();
    symlink(&p, &q).unwrap();
    assert!(Cache::open(&q, &[SITE], &Mock, ID).is_err());
    assert!(Cache::open(&p.join("../one"), &[SITE], &Mock, ID).is_err());
    let mut c = open(&p);
    let path = p.join(CACHE_FILENAME);
    let other = root.join("other");
    fs::write(&other, b"[]").unwrap();
    symlink(&other, &path).unwrap();
    assert_eq!(c.clear(), Err(Error::Storage));
    fs::remove_file(&path).unwrap();
    fs::hard_link(&other, &path).unwrap();
    assert_eq!(c.clear(), Err(Error::Storage));
    fs::rename(&p, root.join("old")).unwrap();
    assert_eq!(c.flush(), Err(Error::Storage));
    fs::create_dir(&p).unwrap();
    assert_eq!(c.clear(), Err(Error::Changed));
    assert_eq!(
        ipc(
            Some(&mut c),
            Session::Unlocked(&p),
            "yc:get-cache-status",
            &[]
        )
        .unwrap()["error"],
        "cache-not-ready"
    );
    drop(c);
    symlink(&other, &path).unwrap();
    assert!(Cache::open(&p, &[SITE], &Mock, ID).is_err());
}

#[test]
fn unavailable_provider() {
    struct Broken(u8);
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
    let dir = profile();
    let p = dir.path();
    let mut c = Cache::open(p, &[SITE], &Broken(0), ID).unwrap();
    assert_eq!(c.set(page(A, 1)), Err(Error::Provider));
    assert!(!c.has(A));
    drop(c);
    for mock in [Broken(1), Broken(2), Broken(3)] {
        let mut c = Cache::open(p, &[SITE], &mock, ID).unwrap();
        assert_eq!(c.set(page(A, 1)), Err(Error::Provider));
        assert!(!p.join(CACHE_FILENAME).exists());
    }
    fixture(p, b"YCENC", "[]");
    assert!(matches!(
        Cache::open(p, &[SITE], &Broken(0), ID),
        Err(Error::Provider)
    ));
}

#[test]
fn responses() {
    let dir = profile();
    let p = dir.path();
    let mut c = open(p);
    let mut e = page(A, 9);
    e.headers.insert("x-yc-title".into(), "title".into());
    c.set(page(B, 7)).unwrap();
    c.set(e).unwrap();
    let session = Session::Unlocked(p);
    let mut call = |name: &str, args: &[Value]| ipc(Some(&mut c), session, name, args).unwrap();
    assert_eq!(call("yc:get-cache-status", &[])["stats"]["totalBytes"], 4);
    assert_eq!(
        call("yc:get-cached-urls", &[]),
        json!({"ok":true,"urls":[{"url":A,"title":"title","cachedAt":9},{"url":B,"title":"","cachedAt":7}]})
    );
    let name = "yc:get-cached-content";
    assert_eq!(call(name, &[json!(1)])["error"], "invalid-url");
    assert_eq!(call(name, &[json!(C)])["error"], "not-found");
    assert!(
        call(name, &[json!(A)])
            == json!({"ok":true,"content":"w6k=","contentType":"text/html","headers":{"x-yc-title":"title"},"cachedAt":9})
    );
    assert_eq!(call("yc:clear-cache", &[]), json!({"ok":true}));
    assert_eq!(
        ipc(Some(&mut c), session, "unknown", &[]),
        Err(Error::Invalid)
    );
    assert_eq!(
        c.stats(),
        json!({"totalBytes":0,"entryCount":0,"oldestEntry":0,"newestEntry":0})
    );
}

#[test]
fn isolation() {
    let dir = profile();
    let other = profile();
    let mut c = open(dir.path());
    for bad in [
        "https://example.invalid.evil/a",
        "https://example.invalid:444/a",
        "http://example.invalid/a",
        "https://u@example.invalid/a",
        "file:///a",
        "bad",
    ] {
        assert_eq!(c.set(page(bad, 0)), Err(Error::Invalid));
    }
    c.set(page(A, 1)).unwrap();
    for session in [
        Session::Locked,
        Session::SignedOut,
        Session::Unlocked(other.path()),
    ] {
        assert_eq!(
            ipc(Some(&mut c), session, "yc:get-cached-urls", &[]).unwrap(),
            json!({"ok":true,"urls":[]})
        );
        assert_eq!(
            ipc(Some(&mut c), session, "yc:get-cached-content", &[json!(A)]).unwrap()["error"],
            "cache-not-ready"
        );
        assert!(before_request(Some(&c), session, false, A) == json!({"cancel":false}));
    }
}

#[test]
fn navigation() {
    let dir = profile();
    let mut c = open(dir.path());
    let session = Session::Unlocked(dir.path());
    c.set(Entry::new(A, "<é> !*'()~", "text/html; charset=UTF-8", 1))
        .unwrap();
    c.set(Entry::new(B, "", "text/html", 1)).unwrap();
    c.set(Entry::new(C, "data", "text/plain", 1)).unwrap();
    assert!(
        before_request(Some(&c), session, false, A)
            == json!({"redirectURL":"data:text/html;charset=utf-8,%3C%C3%A9%3E%20!*'()~"})
    );
    for (online, url) in [(true, A), (false, B), (false, C), (false, SITE)] {
        assert!(before_request(Some(&c), session, online, url) == json!({"cancel":false}));
    }
}
