//! The desktop mutation endpoint accepts uploads only.
pub mod commands;

use crate::store::MutationStore;
use reqwest::{
    Url,
    blocking::{Client, Response},
    header::{AUTHORIZATION, HeaderValue},
    redirect,
};
use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};
use yc_shared::sync::{
    Acknowledgement, ChangeBatch, Engine, Row, SyncResult, Timestamps, Transport,
};

const INVALID_ADDRESS: &str = "Invalid sync endpoint.";
const NO_ENDPOINT: &str = "no sync endpoint configured";
const NOT_SIGNED_IN: &str = "Sign in to the original practice to sync.";

#[derive(Clone, PartialEq, Eq)]
pub struct Profile {
    pub practice: String,
    pub staff: String,
}

pub struct Grant {
    pub profile: Profile,
    pub destination: Url,
    pub authorization: HeaderValue,
    pub expires: SystemTime,
}

pub struct Receipt {
    pub profile: Profile,
    pub committed: Vec<Row>,
}

/// The practice's sync service defines how completed changes are confirmed.
pub trait UploadSession {
    fn current(&mut self) -> Option<Grant>;
    fn committed(&mut self, response: Response) -> Option<Receipt>;
}

struct Sender<S> {
    upload: MutationUpload,
    profile: Profile,
    session: S,
}

pub struct DesktopSync<C, S> {
    engine: Engine<MutationStore<C>, Sender<S>, C>,
    last_manual: Vec<SyncResult>,
    last_attempt: Option<i64>,
}

#[derive(Clone)]
pub struct MutationUpload {
    endpoint: Option<Url>,
    client: Client,
}

fn address(base: &str) -> Result<Url, &'static str> {
    let mut url = Url::parse(base).map_err(|_| INVALID_ADDRESS)?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if !(url.scheme() == "https" || (url.scheme() == "http" && local))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(INVALID_ADDRESS);
    }
    url.path_segments_mut()
        .map_err(|_| INVALID_ADDRESS)?
        .pop_if_empty()
        .push("mutations");
    Ok(url)
}

impl MutationUpload {
    /// Create on the worker that owns the blocking sync engine.
    pub fn new(base: Option<&str>) -> Result<Self, &'static str> {
        let endpoint = base.filter(|s| !s.is_empty()).map(address).transpose()?;
        let mut builder = Client::builder();
        if endpoint.as_ref().is_some_and(|url| url.scheme() == "http") {
            builder = builder.no_proxy();
        }
        let client = builder
            .redirect(redirect::Policy::none())
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| "Unable to initialize sync.")?;
        Ok(Self { endpoint, client })
    }

    pub fn open<C: FnMut() -> i64 + Clone, S: UploadSession>(
        self,
        saved: Option<&[u8]>,
        profile: Profile,
        session: S,
        now: C,
    ) -> Result<DesktopSync<C, S>, String> {
        let mut store = MutationStore::open(saved, now.clone())?;
        store.require_owner(&profile.practice, &profile.staff)?;
        Ok(DesktopSync {
            last_manual: Vec::new(),
            last_attempt: None,
            engine: Engine {
                store,
                transport: Sender {
                    upload: self,
                    profile,
                    session,
                },
                now,
                last_sync_at: Timestamps::new(),
            },
        })
    }
}

impl<C: FnMut() -> i64, S: UploadSession> DesktopSync<C, S> {
    pub fn insert(
        &mut self,
        id: &str,
        entity: Option<&str>,
        payload: Option<&str>,
    ) -> Result<(), String> {
        self.engine.store.insert(id, entity, payload)
    }

    pub fn save(&mut self) -> Result<Vec<u8>, String> {
        self.engine.store.save()
    }

    pub(crate) fn carry_history(&mut self, previous: &Self) {
        self.last_manual = previous
            .last_manual
            .iter()
            .map(|r| SyncResult {
                table: r.table.clone(),
                pushed: r.pushed,
                pulled: r.pulled,
                errors: r.errors.clone(),
            })
            .collect();
        self.last_attempt = previous.last_attempt;
        self.engine.last_sync_at = previous.engine.last_sync_at.clone();
    }

    pub fn pending(&self) -> Result<i64, String> {
        self.engine.store.dirty_count()
    }

    pub fn last_sync_at(&self) -> &Timestamps {
        &self.engine.last_sync_at
    }

    pub fn sync(&mut self) -> Vec<SyncResult> {
        let results = self.engine.full_sync(&["mutations"]);
        // Settings shows the time of the attempt even when edits still need sending.
        self.last_attempt = if results.iter().all(|result| result.errors.is_empty()) {
            self.last_sync_at().get("mutations").copied()
        } else {
            Some((self.engine.now)())
        };
        results
    }
}

fn index_changes(rows: &[Row]) -> Result<BTreeMap<&str, &Row>, String> {
    let mut pending = BTreeMap::new();
    for row in rows {
        let id = row
            .get("id")
            .and_then(|id| id.as_str())
            .filter(|id| !id.trim().is_empty())
            .ok_or("Missing row identifier.")?;
        if pending.insert(id, row).is_some() {
            return Err("Duplicate row identifier.".into());
        }
    }
    Ok(pending)
}

fn confirmed(mut pending: BTreeMap<&str, &Row>, receipt: Receipt, profile: &Profile) -> bool {
    if &receipt.profile != profile || receipt.committed.len() != pending.len() {
        return false;
    }
    receipt.committed.iter().all(|row| {
        row.get("id")
            .and_then(|id| id.as_str())
            .and_then(|id| pending.remove(id))
            == Some(row)
    })
}

impl<S: UploadSession> Transport for Sender<S> {
    fn upsert_rows(&mut self, table: &str, rows: Vec<Row>) -> Result<Acknowledgement, String> {
        if table != "mutations" {
            return Err("Unregistered offline table".into());
        }
        let url = self.upload.endpoint.as_ref().ok_or(NO_ENDPOINT)?;
        let pending = index_changes(&rows)?;
        let mut grant = self.session.current().ok_or(NOT_SIGNED_IN)?;
        if grant.profile != self.profile
            || &grant.destination != url
            || grant.expires <= SystemTime::now()
            || grant
                .authorization
                .as_bytes()
                .iter()
                .all(u8::is_ascii_whitespace)
        {
            return Err(NOT_SIGNED_IN.into());
        }
        grant.authorization.set_sensitive(true);
        let response = self
            .upload
            .client
            .post(url.clone())
            .header(AUTHORIZATION, grant.authorization)
            .json(&rows)
            .send()
            .map_err(|error| error.without_url().to_string())?;
        let success = matches!(response.status().as_u16(), 200 | 201 | 204)
            && self
                .session
                .committed(response)
                .is_some_and(|receipt| confirmed(pending, receipt, &self.profile));
        Ok(Acknowledgement {
            success,
            errors: None,
        })
    }

    fn fetch_changes(&mut self, table: &str, since: i64) -> Result<ChangeBatch, String> {
        if table != "mutations" {
            return Err("Unregistered offline table".into());
        }
        Ok(ChangeBatch {
            rows: Vec::new(),
            through: since,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[derive(Default)]
    struct Session {
        grant: Option<Grant>,
        requests: usize,
        replies: Vec<u16>,
    }

    impl UploadSession for Session {
        fn current(&mut self) -> Option<Grant> {
            self.requests += 1;
            self.grant.take()
        }

        fn committed(&mut self, response: Response) -> Option<Receipt> {
            self.replies.push(response.status().as_u16());
            None
        }
    }

    #[test]
    fn an_unconfirmed_upload_must_obtain_a_new_grant_on_retry() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let upload =
            MutationUpload::new(Some(&format!("http://{}", listener.local_addr().unwrap())))
                .unwrap();
        let profile = Profile {
            practice: "practice".into(),
            staff: "staff".into(),
        };
        let grant = Grant {
            profile: profile.clone(),
            destination: upload.endpoint.clone().unwrap(),
            authorization: HeaderValue::from_static("Sample"),
            expires: SystemTime::now() + Duration::from_secs(60),
        };
        let mut sender = Sender {
            upload,
            profile,
            session: Session {
                grant: Some(grant),
                ..Session::default()
            },
        };
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            while !request.ends_with(br#"[{"id":"saved"}]"#) {
                let n = stream.read(&mut buffer).unwrap();
                assert!(n > 0);
                request.extend_from_slice(&buffer[..n]);
            }
            stream
                .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                .unwrap();
        });
        let rows: Vec<Row> = serde_json::from_value(json!([{"id":"saved"}])).unwrap();
        let ack = sender.upsert_rows("mutations", rows.clone()).unwrap();
        server.join().unwrap();
        assert!(!ack.success);
        assert_eq!(
            sender.upsert_rows("mutations", rows).err().unwrap(),
            NOT_SIGNED_IN
        );
        assert_eq!(sender.session.requests, 2);
        assert_eq!(sender.session.replies, [204]);
    }

    #[test]
    fn the_upload_table_never_advances_a_pull_cursor() {
        let mut sender = Sender {
            upload: MutationUpload::new(None).unwrap(),
            profile: Profile {
                practice: "practice".into(),
                staff: "staff".into(),
            },
            session: Session::default(),
        };
        assert_eq!(
            sender.upsert_rows("mutations", vec![]).err().unwrap(),
            NO_ENDPOINT
        );
        assert_eq!(
            sender.upsert_rows("unknown", vec![]).err().unwrap(),
            "Unregistered offline table"
        );
        assert_eq!(
            sender.fetch_changes("unknown", 42).err().unwrap(),
            "Unregistered offline table"
        );
        let page = sender.fetch_changes("mutations", 42).unwrap();
        assert_eq!(page.through, 42);
        assert!(page.rows.is_empty());
        assert_eq!(sender.session.requests, 0);
        assert!(sender.session.replies.is_empty());
    }

    #[test]
    fn ambiguous_batches_are_refused_before_sending() {
        let mut sender = Sender {
            upload: MutationUpload::new(Some("https://example.invalid")).unwrap(),
            profile: Profile {
                practice: "practice".into(),
                staff: "staff".into(),
            },
            session: Session::default(),
        };
        for data in [
            json!([{}]),
            json!([{"id":" "}]),
            json!([{"id":"same"},{"id":"same"}]),
        ] {
            let rows = serde_json::from_value(data).unwrap();
            assert!(sender.upsert_rows("mutations", rows).is_err());
            assert_eq!(sender.session.requests, 0);
            assert!(sender.session.replies.is_empty());
        }
    }
}
