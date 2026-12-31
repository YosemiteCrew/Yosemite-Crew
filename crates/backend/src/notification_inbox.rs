pub(crate) mod storage;

use serde::{Serialize, Serializer};
use serde_json::value::RawValue;
use std::collections::HashSet;

pub struct VerifiedMobile<'a> {
    pub provider_user_id: &'a str,
}

#[derive(Clone, Copy)]
pub enum Request<'a> {
    List,
    Seen { notification_id: Option<&'a str> },
    Archive { notification_id: Option<&'a str> },
}

pub struct Response {
    pub status: u16,
    pub body: String,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Timestamp(i64);

impl Timestamp {
    pub fn from_millis(ms: i64) -> Option<Self> {
        (ms.unsigned_abs() <= 8_640_000_000_000_000).then_some(Self(ms))
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        const DAY: i64 = 86_400_000;
        // UTC dates retain the millisecond part, including before 1970.
        let time = self.0.rem_euclid(DAY);
        let days = self.0.div_euclid(DAY) + 719_468;
        let era = days.div_euclid(146_097);
        let d = days.rem_euclid(146_097);
        let y = (d - d / 1460 + d / 36524 - d / 146096) / 365;
        let day_of_year = d - (365 * y + y / 4 - y / 100);
        let m = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * m + 2) / 5 + 1;
        let month = if m < 10 { m + 3 } else { m - 9 };
        let year = era * 400 + y + i64::from(month <= 2);
        let year = if (0..10000).contains(&year) {
            format!("{year:04}")
        } else {
            format!("{year:+07}")
        };
        serializer.collect_str(&format_args!(
            "{year}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
            time / 3_600_000,
            time / 60_000 % 60,
            time / 1000 % 60,
            time % 1000
        ))
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Kind {
    ChatMessage,
    Appointments,
    Reminders,
    Promotions,
    Payments,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Notification {
    pub id: String,
    pub user_id: String,
    pub title: String,
    pub body: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    pub enabled: bool,
    pub is_seen: bool,
    pub archived_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Box<RawValue>>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Owner {
    pub provider_user_id: String,
    pub parent_id: String,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    pub id: String,
    pub user_id: String,
}

#[derive(Clone, Copy)]
pub enum Update {
    MarkSeen,
    ArchiveIfNull(Timestamp),
}

pub struct UpdateResult {
    pub target: Target,
    pub count: u64,
}

#[derive(Debug)]
pub struct StoreError;

pub trait InboxStore {
    type Inbox: ScopedInbox;

    fn get_by_provider_user_id(&mut self, id: &str) -> Result<Option<Owner>, StoreError>;

    /// A change is committed only on success and while the same owner is linked.
    fn transaction<T>(
        &mut self,
        owner: &Owner,
        operation: impl FnOnce(&mut Self::Inbox) -> Result<T, StoreError>,
    ) -> Result<T, StoreError>;
}

pub trait ScopedInbox {
    /// Archived notifications remain visible, with the most recent entries first.
    fn list_newest_first(&mut self, user_id: &str) -> Result<Vec<Notification>, StoreError>;
    fn update_many(&mut self, target: &Target, update: Update) -> Result<UpdateResult, StoreError>;
    fn find_first_id(&mut self, target: &Target) -> Result<Option<Target>, StoreError>;
}

fn trim(s: &str) -> &str {
    s.trim_matches(yc_shared::ecma_whitespace)
}

enum Outcome {
    List(Vec<Notification>),
    Seen,
    Archived,
    AlreadyArchived,
    NotFound,
}

fn list(inbox: &mut impl ScopedInbox, owner: &str) -> Result<Outcome, StoreError> {
    let rows = inbox.list_newest_first(owner)?;
    let mut ids = HashSet::new();
    if rows
        .iter()
        .any(|r| r.user_id != owner || !ids.insert(&r.id))
        || rows.windows(2).any(|p| p[0].created_at < p[1].created_at)
    {
        return Err(StoreError);
    }
    Ok(Outcome::List(rows))
}

fn update(
    inbox: &mut impl ScopedInbox,
    target: Target,
    change: Update,
) -> Result<Outcome, StoreError> {
    let result = inbox.update_many(&target, change)?;
    if result.target != target || result.count > 1 {
        return Err(StoreError);
    }
    match (change, result.count) {
        (Update::MarkSeen, 0) => Ok(Outcome::NotFound),
        (Update::MarkSeen, _) => Ok(Outcome::Seen),
        (Update::ArchiveIfNull(_), 0) => match inbox.find_first_id(&target)? {
            Some(found) if found == target => Ok(Outcome::AlreadyArchived),
            Some(_) => Err(StoreError),
            None => Ok(Outcome::NotFound),
        },
        (Update::ArchiveIfNull(_), _) => Ok(Outcome::Archived),
    }
}

#[derive(Serialize)]
#[serde(untagged)]
enum Payload {
    List { notifications: Vec<Notification> },
    Message { message: &'static str },
}

struct Reply {
    status: u16,
    body: Payload,
}

fn message(status: u16, text: &'static str) -> Reply {
    Reply {
        status,
        body: Payload::Message { message: text },
    }
}

impl Request<'_> {
    pub(crate) fn failure_text(self) -> &'static str {
        match self {
            Self::List => "Failed to list notifications.",
            Self::Seen { .. } => "Failed to mark notification as seen.",
            Self::Archive { .. } => "Failed to archive notification.",
        }
    }

    fn failure(self) -> Reply {
        message(500, self.failure_text())
    }
}

pub fn handle(
    store: &mut impl InboxStore,
    identity: Option<VerifiedMobile<'_>>,
    request: Request<'_>,
    now: impl FnOnce() -> Timestamp,
) -> Response {
    let reply = dispatch(store, identity, request, now);
    match serde_json::to_string(&reply.body) {
        Ok(body) => Response {
            status: reply.status,
            body,
        },
        Err(_) => Response {
            status: 500,
            body: serde_json::json!({"message":request.failure_text()}).to_string(),
        },
    }
}

fn dispatch(
    store: &mut impl InboxStore,
    identity: Option<VerifiedMobile<'_>>,
    request: Request<'_>,
    now: impl FnOnce() -> Timestamp,
) -> Reply {
    let id = match request {
        Request::List => None,
        Request::Seen { notification_id } | Request::Archive { notification_id } => {
            let Some(id) = notification_id.filter(|s| !s.is_empty()) else {
                return message(400, "notificationId is required.");
            };
            Some(id)
        }
    };
    let Some(provider_id) = identity
        .map(|i| trim(i.provider_user_id))
        .filter(|s| !s.is_empty())
    else {
        return message(401, "Not authenticated: userId is missing.");
    };
    let owner = match store.get_by_provider_user_id(provider_id) {
        Ok(Some(o)) if o.provider_user_id == provider_id && !o.parent_id.is_empty() => o,
        Ok(_) => return message(404, "User not found."),
        Err(_) => return request.failure(),
    };
    if trim(&owner.parent_id).is_empty() || id.is_some_and(|s| trim(s).is_empty()) {
        return request.failure();
    }
    let outcome = store.transaction(&owner, |inbox| {
        let Some(id) = id else {
            return list(inbox, &owner.parent_id);
        };
        let target = Target {
            id: id.into(),
            user_id: owner.parent_id.clone(),
        };
        let change = if matches!(request, Request::Seen { .. }) {
            Update::MarkSeen
        } else {
            Update::ArchiveIfNull(now())
        };
        update(inbox, target, change)
    });
    match outcome {
        Ok(Outcome::List(notifications)) => Reply {
            status: 200,
            body: Payload::List { notifications },
        },
        Ok(Outcome::Seen) => message(200, "Notification marked as seen."),
        Ok(Outcome::Archived | Outcome::AlreadyArchived) => message(200, "Notification archived."),
        Ok(Outcome::NotFound) => message(404, "Notification not found."),
        Err(_) => request.failure(),
    }
}
