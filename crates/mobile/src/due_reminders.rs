use serde::Deserialize;
use std::sync::{Arc, Weak};

pub const ENDPOINT: &str = "/v1/care-reminders/mobile/due";
pub const PAGE_SIZE: usize = 100;
pub const MAX_PAGES: usize = 50;
pub const TITLE: &str = "careReminders.title";

#[derive(Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Status {
    Pending,
    Sent,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reminder {
    pub id: String,
    pub patient_id: String,
    pub patient_name: String,
    pub organisation_id: String,
    pub reminder_type: String,
    pub message: String,
    pub due_date: String,
    pub overdue: bool,
    pub status: Status,
    pub sent_at: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    reminders: Option<Vec<Reminder>>,
    next_cursor: Option<String>,
    has_more: bool,
}

/// One uninterrupted authorization. The host owns this value and drops it
/// on sign-out, account or session replacement, or a change in access.
#[derive(Default)]
pub struct Session(Arc<()>);

impl Session {
    fn binding(&self) -> Weak<()> {
        Arc::downgrade(&self.0)
    }
}

/// Each page must belong to the same signed-in session.
pub trait Transport {
    type Error;

    /// Identify the authorization used for the next read. Without a binding,
    /// switching companions always discards the previous display.
    fn session(&self) -> Option<&Session> {
        None
    }

    fn signed_in(&mut self) -> Result<bool, Self::Error>;
    fn get(
        &mut self,
        path: &str,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<Vec<u8>, Self::Error>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum ListError<E> {
    SignIn,
    Request(E),
    InvalidPage,
    Pagination(&'static str),
}

pub fn list<T: Transport>(transport: &mut T) -> Result<Vec<Reminder>, ListError<T::Error>> {
    let session = transport.session().map(Session::binding);
    list_for(transport, session.as_ref())
}

fn list_for<T: Transport>(
    transport: &mut T,
    session: Option<&Weak<()>>,
) -> Result<Vec<Reminder>, ListError<T::Error>> {
    let check = |current: Option<&Session>| match (session, current) {
        (None, None) => Ok(()),
        (Some(expected), Some(actual)) if expected.ptr_eq(&actual.binding()) => Ok(()),
        _ => Err(ListError::SignIn),
    };
    check(transport.session())?;
    if !transport.signed_in().map_err(ListError::Request)? {
        return Err(ListError::SignIn);
    }
    let mut reminders = Vec::new();
    let mut cursor = None;
    for _ in 0..MAX_PAGES {
        check(transport.session())?;
        let bytes = transport
            .get(ENDPOINT, PAGE_SIZE, cursor.as_deref())
            .map_err(ListError::Request)?;
        check(transport.session())?;
        let page: Page = serde_json::from_slice(&bytes).map_err(|_| ListError::InvalidPage)?;
        reminders.extend(page.reminders.unwrap_or_default());
        if !page.has_more {
            return Ok(reminders);
        }
        if page.next_cursor.as_deref().is_none_or(str::is_empty) || page.next_cursor == cursor {
            return Err(ListError::Pagination(
                "Care reminder pagination did not advance",
            ));
        }
        cursor = page.next_cursor;
    }
    Err(ListError::Pagination(
        "Care reminder pagination exceeded the page limit",
    ))
}

pub struct Card<'a> {
    pub id: &'a str,
    pub type_key: &'static str,
    pub due_key: &'static str,
    pub date: String,
    pub message: &'a str,
    pub status_key: &'static str,
}

fn type_key(kind: &str) -> &'static str {
    match kind {
        "VACCINATION_BOOSTER" => "careReminders.types.VACCINATION_BOOSTER",
        "ANNUAL_CHECKUP" => "careReminders.types.ANNUAL_CHECKUP",
        "PARASITE_TREATMENT" => "careReminders.types.PARASITE_TREATMENT",
        "DENTAL_CLEANING" => "careReminders.types.DENTAL_CLEANING",
        "FOLLOW_UP" => "careReminders.types.FOLLOW_UP",
        _ => "careReminders.types.CUSTOM",
    }
}

pub enum Body<'a> {
    Loading,
    Alert {
        message: &'static str,
        retry: Option<&'static str>,
    },
    List {
        intro: &'static str,
        empty: Option<&'static str>,
        cards: Vec<Card<'a>>,
    },
}

#[derive(Clone, Copy)]
enum Failure {
    SignIn,
    Failed,
}

/// A response belongs to exactly one selection or retry, even on a revisit.
pub struct Request {
    visit: Arc<str>,
    session: Option<Weak<()>>,
}

pub struct Completion {
    request: Request,
    result: Result<Vec<Reminder>, Failure>,
}

impl Request {
    pub fn run(self, transport: &mut impl Transport) -> Completion {
        let result = match list_for(transport, self.session.as_ref()) {
            Ok(mut rows) => {
                rows.retain(|r| r.patient_id == self.visit.as_ref());
                Ok(rows)
            }
            Err(ListError::SignIn) => Err(Failure::SignIn),
            Err(_) => Err(Failure::Failed),
        };
        Completion {
            request: self,
            result,
        }
    }
}

// A success replaces the last completed list but leaves the last error
// associated with its companion until a different failure or a retry.
#[derive(Default)]
struct Attempt {
    loaded: Option<(Arc<str>, Vec<Reminder>)>,
    error: Option<(Arc<str>, Failure)>,
}

#[derive(Default)]
pub struct Screen {
    session: Option<Weak<()>>,
    active: Option<Arc<str>>,
    attempt: Attempt,
}

impl Screen {
    /// Use a fresh screen per mount. Bind it to the same authorization as
    /// the transport so only this lifetime can reuse a completed display.
    pub fn for_session(session: &Session) -> Self {
        Self {
            session: Some(session.binding()),
            ..Self::default()
        }
    }

    fn live(&self) -> bool {
        self.session.as_ref().is_none_or(|s| s.strong_count() != 0)
    }

    fn start(&mut self, visit: Arc<str>) -> Request {
        self.active = Some(visit.clone());
        Request {
            visit,
            session: self.session.clone(),
        }
    }

    pub fn select(&mut self, companion: &str) -> Option<Request> {
        if !self.live() || self.active.as_deref() == Some(companion) {
            return None;
        }
        if self.session.is_none() {
            self.attempt = Attempt::default();
        }
        Some(self.start(Arc::from(companion)))
    }

    fn visible(&self) -> Option<Result<&[Reminder], Failure>> {
        let active = self.active.as_deref()?;
        let (loaded, rows) = self.attempt.loaded.as_ref()?;
        if !self.live() || loaded.as_ref() != active {
            return None;
        }
        if let Some((key, error)) = &self.attempt.error
            && key.as_ref() == active
        {
            return Some(Err(*error));
        }
        Some(Ok(rows))
    }

    pub fn retry(&mut self) -> Option<Request> {
        if !matches!(self.visible(), Some(Err(Failure::Failed))) {
            return None;
        }
        let companion = Arc::from(self.active.as_deref()?);
        // Retry advances the attempt for the whole screen. Neither old key
        // can match a subsequent selection.
        self.attempt = Attempt::default();
        Some(self.start(companion))
    }

    /// Dispose of pending requests and visible content on unmount.
    pub fn leave(&mut self) {
        self.active = None;
        self.attempt = Attempt::default();
        if self.session.is_some() {
            self.session = Some(Weak::new());
        }
    }

    pub fn finish(&mut self, completion: Completion) {
        let visit = completion.request.visit;
        if !self.live()
            || !self
                .active
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(active, &visit))
        {
            return;
        }
        let rows = match completion.result {
            Ok(rows) => rows,
            Err(error) => {
                self.attempt.error = Some((visit.clone(), error));
                Vec::new()
            }
        };
        self.attempt.loaded = Some((visit, rows));
    }

    pub fn body(&self, mut local_date: impl FnMut(&str) -> String) -> Body<'_> {
        match self.visible() {
            None => Body::Loading,
            Some(Err(Failure::SignIn)) => Body::Alert {
                message: "careReminders.signInAgain",
                retry: None,
            },
            Some(Err(Failure::Failed)) => Body::Alert {
                message: "careReminders.loadFailed",
                retry: Some("careReminders.retry"),
            },
            Some(Ok(rows)) => {
                let mut cards = Vec::with_capacity(rows.len());
                for r in rows {
                    let date = local_date(&r.due_date);
                    if !self.live() {
                        return Body::Loading;
                    }
                    cards.push(Card {
                        id: &r.id,
                        type_key: type_key(&r.reminder_type),
                        due_key: if r.overdue {
                            "careReminders.overdue"
                        } else {
                            "careReminders.due"
                        },
                        date,
                        message: &r.message,
                        status_key: match r.status {
                            Status::Sent => "careReminders.sent",
                            Status::Pending => "careReminders.scheduled",
                        },
                    });
                }
                Body::List {
                    intro: "careReminders.intro",
                    empty: rows.is_empty().then_some("careReminders.empty"),
                    cards,
                }
            }
        }
    }
}
