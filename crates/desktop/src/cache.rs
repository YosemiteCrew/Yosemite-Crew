use base64::prelude::{BASE64_STANDARD, BASE64_STANDARD_NO_PAD, Engine as _};
use openssl::{hash::MessageDigest, memcmp, pkey::PKey, sign::Signer};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use rustix::fs::{AtFlags, Mode, OFlags, linkat, openat, renameat, unlinkat};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::os::unix::fs::MetadataExt;
use std::{
    cmp::Reverse,
    collections::BTreeMap,
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use url::{Origin, Url};

pub const CACHE_FILENAME: &str = "offline-cache-v1.json";
pub const MAX_AGE_MS: i64 = 604_800_000;
pub const MAX_SIZE_BYTES: usize = 100 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 500;
const MAGIC: &[u8] = b"YCENC\x01";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    Storage,
    Invalid,
    Provider,
    Changed,
}
type Result<T> = std::result::Result<T, Error>;

impl From<io::Error> for Error {
    fn from(_: io::Error) -> Self {
        Error::Storage
    }
}
impl From<openssl::error::ErrorStack> for Error {
    fn from(_: openssl::error::ErrorStack) -> Self {
        Error::Provider
    }
}

pub trait Platform {
    fn encrypt(&self, plain: &str) -> Result<Vec<u8>>;
    fn decrypt(&self, cipher: &[u8]) -> Result<String>;
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
enum Buffer {
    Buffer { data: Vec<u8> },
}
fn read_body<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Buffer, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Body {
        Current(Buffer),
        Legacy(String),
    }
    match Body::deserialize(d)? {
        Body::Current(b) => Ok(b),
        Body::Legacy(s) => {
            let data = BASE64_STANDARD
                .decode(&s)
                .or_else(|_| BASE64_STANDARD_NO_PAD.decode(s))
                .map_err(serde::de::Error::custom)?;
            Ok(Buffer::Buffer { data })
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub url: String,
    #[serde(deserialize_with = "read_body")]
    body: Buffer,
    pub content_type: String,
    pub status_code: u16,
    pub headers: BTreeMap<String, String>,
    pub cached_at: i64,
    #[serde(default)]
    byte_length: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
}
impl Entry {
    pub fn new(url: &str, body: impl Into<Vec<u8>>, content_type: &str, cached_at: i64) -> Self {
        let data = body.into();
        Self {
            url: url.into(),
            byte_length: data.len(),
            body: Buffer::Buffer { data },
            content_type: content_type.into(),
            status_code: 200,
            headers: BTreeMap::new(),
            cached_at,
            version: Some(1),
        }
    }
    pub fn body(&self) -> &[u8] {
        let Buffer::Buffer { data } = &self.body;
        data
    }
}

fn origin(s: &str) -> Result<Origin> {
    let u = Url::parse(s).map_err(|_| Error::Invalid)?;
    if !matches!(u.scheme(), "http" | "https")
        || !u.username().is_empty()
        || u.password().is_some()
        || s.contains('\\')
        || s.chars().any(char::is_control)
    {
        return Err(Error::Invalid);
    }
    Ok(u.origin())
}

struct Disk<'a> {
    provider: &'a dyn Platform,
    legacy_id: &'a [u8],
    previous: Option<Vec<u8>>,
    guard: File,
}

fn tag(id: &[u8], cipher: &[u8]) -> Result<Vec<u8>> {
    let key = PKey::hmac(id)?;
    let mut signer = Signer::new(MessageDigest::sha256(), &key)?;
    Ok(signer.sign_oneshot_to_vec(cipher)?)
}
impl Disk<'_> {
    fn load(&self, raw: &[u8]) -> Result<Vec<Entry>> {
        for header in [MAGIC, &MAGIC[..5]] {
            if let Some((stored, cipher)) = raw
                .strip_prefix(header)
                .and_then(|v| v.split_at_checked(32))
                && !cipher.is_empty()
                && memcmp::eq(stored, &tag(self.legacy_id, cipher)?)
            {
                return serde_json::from_str(&self.provider.decrypt(cipher)?)
                    .map_err(|_| Error::Invalid);
            }
        }
        Err(Error::Invalid)
    }
    fn save(&mut self, dir: &Path, entries: &[Entry]) -> Result<()> {
        let plain = serde_json::to_string(entries).map_err(|_| Error::Invalid)?;
        let cipher = self.provider.encrypt(&plain)?;
        if cipher.is_empty()
            || cipher == plain.as_bytes()
            || self.provider.decrypt(&cipher)? != plain
        {
            return Err(Error::Provider);
        }
        let raw = [MAGIC, &tag(self.legacy_id, &cipher)?, &cipher].concat();
        let mut suffix = [0; 16];
        openssl::rand::rand_bytes(&mut suffix)?;
        let name = format!(".offline-{:032x}", u128::from_be_bytes(suffix));
        let dirfd = &self.guard;
        let mut tmp = File::from(
            openat(
                dirfd,
                name.as_str(),
                OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::NOFOLLOW,
                Mode::RUSR | Mode::WUSR,
            )
            .map_err(io::Error::from)?,
        );
        let mut write = || -> Result<()> {
            tmp.write_all(&raw)?;
            tmp.sync_all()?;
            if snapshot(dirfd, dir)? != self.previous {
                return Err(Error::Changed);
            }
            if self.previous.is_some() {
                renameat(dirfd, name.as_str(), dirfd, CACHE_FILENAME).map_err(io::Error::from)?;
            } else {
                linkat(
                    dirfd,
                    name.as_str(),
                    dirfd,
                    CACHE_FILENAME,
                    AtFlags::empty(),
                )
                .map_err(io::Error::from)?;
            }
            Ok(())
        };

        let result = write();
        if result.is_err() || self.previous.is_none() {
            unlinkat(dirfd, name.as_str(), AtFlags::empty()).map_err(io::Error::from)?;
        }
        result?;
        dirfd.sync_all()?;
        self.previous = Some(raw);
        Ok(())
    }
}

pub(crate) fn directory(dir: &Path) -> Result<File> {
    if !dir.is_absolute()
        || dir
            .components()
            .any(|a| matches!(a, std::path::Component::ParentDir))
        || dir.parent().is_none()
    {
        return Err(Error::Storage);
    }

    let mut parent = File::open("/")?;
    for part in dir.iter().skip(1) {
        parent = File::from(
            openat(
                &parent,
                part,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW,
                Mode::empty(),
            )
            .map_err(io::Error::from)?,
        );
    }
    Ok(parent)
}
pub(crate) fn verify_profile(guard: &File, dir: &Path) -> Result<std::fs::Metadata> {
    let pinned = guard.metadata()?;
    let current = directory(dir)?.metadata()?;
    if (pinned.dev(), pinned.ino()) != (current.dev(), current.ino()) {
        return Err(Error::Changed);
    }
    Ok(current)
}
fn snapshot(guard: &File, dir: &Path) -> Result<Option<Vec<u8>>> {
    let root = verify_profile(guard, dir)?;
    let mut file = match openat(
        guard,
        CACHE_FILENAME,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK,
        Mode::empty(),
    ) {
        Ok(fd) => File::from(fd),
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(err) => return Err(io::Error::from(err).into()),
    };
    let meta = file.metadata()?;
    if !meta.is_file() || meta.nlink() != 1 || meta.uid() != root.uid() {
        return Err(Error::Storage);
    }
    let mut raw = Vec::new();
    file.read_to_end(&mut raw)?;
    Ok(Some(raw))
}

pub struct Cache<'a> {
    directory: PathBuf,
    origins: Vec<Origin>,
    entries: Vec<Entry>,
    disk: Option<Disk<'a>>,
    pub max_entries: usize,
    pub max_bytes: usize,
}
impl<'a> Cache<'a> {
    /// Remove expired pages before the first offline request.
    pub fn start(
        profile: &Path,
        navigation: &crate::navigation::Navigation,
        provider: &'a dyn Platform,
        legacy_id: &'a [u8],
        now: i64,
    ) -> Result<Self> {
        let allowed: Vec<_> = navigation.offline_origins().collect();
        let mut cache = Self::open(profile, &allowed, provider, legacy_id)?;
        cache.clear_expired(now)?;
        Ok(cache)
    }
    pub fn memory(profile: &Path, allowed: &[&str]) -> Result<Self> {
        if !profile.is_absolute() {
            return Err(Error::Storage);
        }
        Ok(Self {
            directory: profile.into(),
            origins: allowed.iter().map(|s| origin(s)).collect::<Result<_>>()?,
            entries: vec![],
            disk: None,
            max_entries: MAX_ENTRIES,
            max_bytes: MAX_SIZE_BYTES,
        })
    }
    pub fn open(
        profile: &Path,
        allowed: &[&str],
        provider: &'a dyn Platform,
        legacy_id: &'a [u8],
    ) -> Result<Self> {
        let cache = Self::memory(profile, allowed)?;
        let guard = directory(profile)?;
        guard.try_lock().map_err(|_| Error::Storage)?;
        cache.attach(guard, provider, legacy_id)
    }

    pub(crate) fn attach(
        mut self,
        guard: File,
        provider: &'a dyn Platform,
        legacy_id: &'a [u8],
    ) -> Result<Self> {
        if legacy_id.is_empty() {
            return Err(Error::Invalid);
        }
        let disk = Disk {
            provider,
            legacy_id,
            previous: snapshot(&guard, &self.directory)?,
            guard,
        };
        if let Some(raw) = &disk.previous {
            for mut entry in disk.load(raw)? {
                self.validate(&entry.url)?;
                if self.has(&entry.url) {
                    return Err(Error::Invalid);
                }
                entry.byte_length = entry.body().len();
                self.entries.push(entry);
            }
        }
        self.disk = Some(disk);
        Ok(self)
    }
    pub(crate) fn validate(&self, url: &str) -> Result<()> {
        if self.origins.contains(&origin(url)?) {
            Ok(())
        } else {
            Err(Error::Invalid)
        }
    }
    fn publish(&mut self, entries: Vec<Entry>) -> Result<()> {
        if let Some(disk) = &mut self.disk {
            disk.save(&self.directory, &entries)?
        }
        self.entries = entries;
        Ok(())
    }
    pub(crate) fn verify(&self) -> Result<()> {
        self.flush()?;
        if let Some(disk) = &self.disk
            && let Some(raw) = &disk.previous
        {
            disk.load(raw)?;
        }
        Ok(())
    }
    pub fn flush(&self) -> Result<()> {
        if let Some(disk) = &self.disk
            && snapshot(&disk.guard, &self.directory)? != disk.previous
        {
            return Err(Error::Changed);
        }
        Ok(())
    }
    pub fn get(&self, url: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.url == url)
    }
    pub fn has(&self, url: &str) -> bool {
        self.get(url).is_some()
    }
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }
    pub fn urls(&self) -> Vec<&str> {
        self.entries.iter().map(|e| e.url.as_str()).collect()
    }
    pub fn set(&mut self, mut entry: Entry) -> Result<()> {
        self.validate(&entry.url)?;
        entry.byte_length = entry.body().len();
        let mut next: Vec<_> = self
            .entries
            .iter()
            .filter(|e| e.url != entry.url)
            .cloned()
            .collect();
        next.push(entry);
        if next.len() > self.max_entries {
            next.sort_by_key(|e| Reverse(e.cached_at));
            next.truncate(self.max_entries);
        }
        let mut total: usize = next.iter().map(|e| e.byte_length).sum();
        if total > self.max_bytes {
            next.sort_by_key(|e| Reverse(e.cached_at));
            while total > self.max_bytes && next.len() > 1 {
                total -= next[next.len() - 1].byte_length;
                next.pop();
            }
        }
        self.publish(next)
    }
    pub fn delete(&mut self, url: &str) -> Result<bool> {
        if !self.has(url) {
            return Ok(false);
        }
        self.publish(
            self.entries
                .iter()
                .filter(|e| e.url != url)
                .cloned()
                .collect(),
        )?;
        Ok(true)
    }
    pub fn clear(&mut self) -> Result<()> {
        self.publish(vec![])
    }
    pub fn clear_expired(&mut self, now: i64) -> Result<usize> {
        let cutoff = now.saturating_sub(MAX_AGE_MS);
        let kept: Vec<_> = self
            .entries
            .iter()
            .filter(|e| e.cached_at >= cutoff)
            .cloned()
            .collect();
        let removed = self.entries.len() - kept.len();
        if removed > 0 {
            self.publish(kept)?
        }
        Ok(removed)
    }
    pub fn stats(&self) -> Value {
        let times = self.entries.iter().map(|e| e.cached_at);
        json!({"entryCount":self.entries.len(),"totalBytes":self.entries.iter().map(|e|e.byte_length).sum::<usize>(),
            "oldestEntry":times.clone().min().unwrap_or_default(),"newestEntry":times.max().unwrap_or_default()})
    }
}

#[derive(Clone, Copy)]
pub enum Session<'a> {
    Locked,
    SignedOut,
    Unlocked(&'a Path),
}
impl Session<'_> {
    fn permits(self, cache: &Cache<'_>) -> bool {
        matches!(self, Self::Unlocked(dir) if dir == cache.directory)
            && cache
                .disk
                .as_ref()
                .is_none_or(|disk| verify_profile(&disk.guard, &cache.directory).is_ok())
    }
}

pub fn ipc(
    cache: Option<&mut Cache<'_>>,
    session: Session<'_>,
    channel: &str,
    args: &[Value],
) -> Result<Value> {
    let Some(cache) = cache.filter(|c| session.permits(c)) else {
        return Ok(if channel == "yc:get-cached-urls" {
            json!({"ok":true,"urls":[]})
        } else {
            json!({"ok":false,"error":"cache-not-ready"})
        });
    };
    Ok(match channel {
        "yc:get-cache-status" => json!({"ok":true,"stats":cache.stats()}),
        "yc:clear-cache" => {
            cache.clear()?;
            json!({"ok":true})
        }
        "yc:get-cached-urls" => {
            let mut rows: Vec<_> = cache.entries().iter().collect();
            rows.sort_by_key(|e| Reverse(e.cached_at));
            let urls: Vec<_> = rows
                .iter()
                .map(|e| {
                    let title = e.headers.get("x-yc-title").map_or("", String::as_str);
                    json!({"url":e.url,"title":title,"cachedAt":e.cached_at})
                })
                .collect();
            json!({"ok":true,"urls":urls})
        }
        "yc:get-cached-content" => {
            let Some(url) = args.first().and_then(Value::as_str) else {
                return Ok(json!({"ok":false,"error":"invalid-url"}));
            };
            let Some(e) = cache.get(url) else {
                return Ok(json!({"ok":false,"error":"not-found"}));
            };
            json!({"ok":true,"content":BASE64_STANDARD.encode(e.body()),"contentType":e.content_type,"headers":e.headers,"cachedAt":e.cached_at})
        }
        _ => return Err(Error::Invalid),
    })
}

const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');
pub fn before_request(
    cache: Option<&Cache<'_>>,
    session: Session<'_>,
    online: bool,
    url: &str,
) -> Value {
    if !online
        && let Some(cache) = cache
        && session.permits(cache)
        && let Some(e) = cache.get(url)
        && e.content_type.starts_with("text/html")
        && !e.body().is_empty()
    {
        let text = String::from_utf8_lossy(e.body());
        return json!({"redirectURL":format!("data:text/html;charset=utf-8,{}",utf8_percent_encode(&text,COMPONENT))});
    }
    json!({"cancel":false})
}
