//! Account-wide notifications with companion-scoped load history.
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

pub const DEFAULT: &str = "default-companion";
const ENDPOINT: &str = "/v1/notification/mobile";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, PartialOrd, Ord)]
pub enum Category {
    #[default]
    All,
    Messages,
    Appointments,
    Tasks,
    Documents,
    Health,
    Dietary,
    Hygiene,
    Payment,
}
use Category::*;

pub const PILLS: [(Category, &str); 7] = [
    (All, "All"),
    (Appointments, "Appointments"),
    (Payment, "Payments"),
    (Health, "Care & Health"),
    (Messages, "Messages / OTP"),
    (Tasks, "Tasks"),
    (Documents, "Documents"),
];

fn category(raw: &str) -> (Category, &'static str) {
    match raw.to_ascii_lowercase().as_str() {
        "appointment" | "appointments" | "appts" => (Appointments, "calendarIcon"),
        "payment" | "payments" | "invoice" | "billing" | "expense" | "expenses" => {
            (Payment, "walletIcon")
        }
        "care" | "health" => (Health, "healthIcon"),
        "auth" | "otp" | "login" | "messages" => (Messages, "chatIcon"),
        "tasks" => (Tasks, "checkIcon"),
        "documents" => (Documents, "documentIcon"),
        "dietary" => (Dietary, "dietryIcon"),
        "hygiene" => (Hygiene, "hygeineIcon"),
        _ => (All, "notificationIcon"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Unread,
    Read,
    Archived,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    Low,
    Medium,
    High,
    Urgent,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Related {
    Task,
    Appointment,
    Document,
    Message,
    Payment,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    New,
    Seen,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Day {
    Today,
    Yesterday,
    Earlier,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    TaskView,
    ViewAppointment,
    DocumentPreview,
}

/// The host parses dates with device Date.parse semantics and supplies UTC ISO strings.
pub struct Instant {
    pub ms: i64,
    pub iso: String,
}
pub trait Clock {
    fn now(&self) -> Instant;
    fn parse(&self, value: &str) -> Option<Instant>;
    fn local_midnight_ms(&self) -> i64;
}

/// Decoded string fields retain empty strings. Omit null and absent values.
/// Metadata is opaque to the inbox and must never be treated as an authority.
#[derive(Default)]
pub struct Record {
    pub fields: BTreeMap<String, String>,
    pub is_seen: bool,
    pub seen: bool,
    pub metadata: Option<String>,
    pub data: Option<String>,
}

/// Array-valued fields of a decoded response, in service precedence order.
#[derive(Default)]
pub struct Payload {
    pub data: Option<Vec<Record>>,
    pub notifications: Option<Vec<Record>>,
    pub items: Option<Vec<Record>>,
    pub array: Option<Vec<Record>>,
}

pub struct Notification {
    pub id: String,
    pub companion_id: String,
    pub title: String,
    pub description: String,
    pub category: Category,
    pub icon: String,
    pub avatar_url: Option<String>,
    pub timestamp: Instant,
    pub status: Status,
    pub priority: Priority,
    pub deep_link: Option<String>,
    pub related_id: Option<String>,
    pub related_type: Option<Related>,
    pub metadata: Option<String>,
}

impl Record {
    fn normalize(self, index: usize, clock: &impl Clock) -> Notification {
        let get = |keys: &[&str]| keys.iter().find_map(|k| self.fields.get(*k).cloned());
        let lower = |keys: &[&str]| get(keys).unwrap_or_default().to_ascii_lowercase();
        let (category, icon) = category(&lower(&["category", "type"]));
        let status = if get(&["archivedAt"]).is_some_and(|s| !s.is_empty()) {
            Status::Archived
        } else {
            match lower(&["status", "state"]).as_str() {
                "archived" => Status::Archived,
                "read" | "seen" => Status::Read,
                _ if self.is_seen || self.seen => Status::Read,
                _ => Status::Unread,
            }
        };
        Notification {
            id: get(&["id", "notificationId", "_id"])
                .unwrap_or_else(|| format!("notif_{}_{index}", clock.now().ms)),
            companion_id: get(&["companionId", "petId", "ownerId", "userId"])
                .unwrap_or_else(|| DEFAULT.into()),
            title: get(&["title", "heading"]).unwrap_or_else(|| "Notification".into()),
            description: get(&["description", "body", "message"]).unwrap_or_default(),
            category,
            icon: get(&["icon"]).unwrap_or_else(|| icon.into()),
            avatar_url: get(&["avatarUrl", "imageUrl"]),
            timestamp: get(&["timestamp", "createdAt", "updatedAt", "sentAt"])
                .filter(|s| !s.is_empty())
                .and_then(|s| clock.parse(&s))
                .unwrap_or_else(|| clock.now()),
            status,
            priority: match lower(&["priority"]).as_str() {
                "low" => Priority::Low,
                "high" => Priority::High,
                "urgent" => Priority::Urgent,
                _ => Priority::Medium,
            },
            deep_link: get(&["deepLink", "link"]),
            related_id: get(&["relatedId", "entityId", "itemId"]),
            related_type: match lower(&["relatedType", "type"]).as_str() {
                "task" => Some(Related::Task),
                "appointment" => Some(Related::Appointment),
                "document" => Some(Related::Document),
                "message" => Some(Related::Message),
                "payment" | "invoice" => Some(Related::Payment),
                _ => None,
            },
            metadata: self.metadata.or(self.data),
        }
    }
}

impl Payload {
    pub fn normalize(self, clock: &impl Clock) -> Vec<Notification> {
        let mut rows: Vec<_> = self
            .data
            .or(self.notifications)
            .or(self.items)
            .or(self.array)
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(i, r)| r.normalize(i, clock))
            .collect();
        rows.sort_by_key(|r| Reverse(r.timestamp.ms));
        rows
    }
}

#[derive(Default)]
pub struct Load {
    pub loaded_at: Option<i64>,
    pub failure: Option<String>,
    pub active: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Seen,
    Archive,
}
pub enum Failure {
    /// Only a display-safe message may cross the host boundary.
    Message(String),
    Unknown,
    Cancelled,
}
impl Failure {
    fn message(self, fallback: &str) -> String {
        match self {
            Self::Message(s) => s,
            Self::Unknown => fallback.into(),
            Self::Cancelled => "Aborted".into(),
        }
    }
}

pub struct Fetch {
    scope: String,
    id: u64,
}
pub struct Change {
    id: String,
    action: Action,
}

/// Move-only ticket bound to one session. Dropping the session invalidates all tickets.
pub struct Request<T> {
    epoch: Weak<()>,
    operation: T,
}

pub enum Method {
    Get,
    Post,
}
/// All requests are bodyless. The trusted host must atomically validate the live
/// session, bind its fresh optional auth headers and fixed API origin, and
/// cancel on session changes. Never follow redirects, retry or log payloads.
pub trait Transport {
    fn send(&mut self, session: Session, method: Method, path: &str);
}

pub struct Session(Weak<()>);
impl Session {
    pub fn live(&self) -> bool {
        self.0.strong_count() != 0
    }
}

#[derive(Default)]
pub struct Inbox {
    epoch: Option<Arc<()>>,
    next: u64,
    items: Vec<Notification>,
    loads: BTreeMap<String, Load>,
    pub loading: bool,
    pub error: Option<String>,
    pub last_fetch: Option<i64>,
    pub filter: Category,
    pub tab: Tab,
}

fn usable(key: &str) -> bool {
    !matches!(key, "" | "__proto__" | "constructor" | "prototype")
}

impl Inbox {
    /// Call on every account transition, even when replacing a signed-in session.
    pub fn reset(&mut self, signed_in: bool) {
        *self = Self {
            epoch: signed_in.then(|| Arc::new(())),
            ..Self::default()
        };
    }

    fn accepts<T>(&self, request: &Request<T>) -> bool {
        self.epoch
            .as_ref()
            .is_some_and(|epoch| Weak::ptr_eq(&request.epoch, &Arc::downgrade(epoch)))
    }

    pub fn fetch(&mut self, scope: &str, host: &mut impl Transport) -> Option<Request<Fetch>> {
        let epoch = Arc::downgrade(self.epoch.as_ref()?);
        self.next = self.next.checked_add(1)?;
        self.loading = true;
        self.error = None;
        if usable(scope) {
            let load = self.loads.entry(scope.into()).or_default();
            load.failure = None;
            load.active = Some(self.next);
        }
        host.send(Session(epoch.clone()), Method::Get, ENDPOINT);
        Some(Request {
            epoch,
            operation: Fetch {
                scope: scope.into(),
                id: self.next,
            },
        })
    }

    pub fn fetched(
        &mut self,
        request: Request<Fetch>,
        result: Result<Payload, Failure>,
        clock: &impl Clock,
    ) {
        if !self.accepts(&request) {
            return;
        }
        let Fetch { mut scope, id } = request.operation;
        self.loading = false;
        match result {
            Ok(payload) => {
                self.items = payload.normalize(clock);
                self.error = None;
                let now = clock.now().ms;
                self.last_fetch = Some(now);
                if scope.is_empty() {
                    scope = DEFAULT.into();
                }
                if usable(&scope) {
                    let load = self.loads.entry(scope).or_default();
                    load.loaded_at = Some(now);
                    load.failure = None;
                    if load.active == Some(id) {
                        load.active = None;
                    }
                }
            }
            Err(err) => {
                let message = err.message("Failed to fetch notifications");
                if let Some(load) = self.loads.get_mut(&scope)
                    && load.active == Some(id)
                {
                    load.failure = Some(if message.is_empty() {
                        "Failed to load".into()
                    } else {
                        message.clone()
                    });
                }
                self.error = Some(message);
            }
        }
    }

    pub fn change(
        &mut self,
        id: &str,
        action: Action,
        host: &mut impl Transport,
    ) -> Option<Request<Change>> {
        let epoch = Arc::downgrade(self.epoch.as_ref()?);
        self.error = None;
        let request = Request {
            epoch: epoch.clone(),
            operation: Change {
                id: id.into(),
                action,
            },
        };
        if id.is_empty() {
            self.changed(request, Ok(()));
            return None;
        }
        // IDs are interpolated literally. Reject path traversal and URL delimiters.
        if id.split('/').any(|s| matches!(s, "." | ".."))
            || id.contains(['?', '#', '\\', '%'])
            || id.chars().any(char::is_control)
        {
            self.changed(request, Err(Failure::Unknown));
            return None;
        }
        let suffix = match action {
            Action::Seen => "seen",
            Action::Archive => "archive",
        };
        host.send(
            Session(epoch.clone()),
            Method::Post,
            &format!("{ENDPOINT}/{id}/{suffix}"),
        );
        Some(request)
    }

    pub fn changed(&mut self, request: Request<Change>, result: Result<(), Failure>) {
        if !self.accepts(&request) {
            return;
        }
        let Change { id, action } = request.operation;
        if let Err(err) = result {
            self.error = Some(err.message(match action {
                Action::Seen => "Failed to mark notification as read",
                Action::Archive => "Failed to archive notification",
            }));
        } else if let Some(row) = self.items.iter_mut().find(|r| r.id == id) {
            if action == Action::Archive {
                row.status = Status::Archived
            } else if row.status == Status::Unread {
                row.status = Status::Read
            }
        }
    }
}

pub enum Phase {
    Loading,
    Error,
    Empty,
    Content,
}
pub struct View<'a> {
    pub phase: Phase,
    pub stale: bool,
    pub sections: Vec<(Day, Vec<&'a Notification>)>,
    pub swipe_enabled: bool,
    pub refreshing: bool,
}

pub struct Selection {
    pub seen: Option<Request<Change>>,
    pub target: Option<(Destination, String)>,
}

impl Notification {
    pub fn target(&self) -> Option<(Destination, String)> {
        let id = self.related_id.as_ref().filter(|s| !s.is_empty())?;
        let link = self.deep_link.as_deref().unwrap_or_default();
        let destination = if link.starts_with("/tasks/") {
            Destination::TaskView
        } else if link.starts_with("/appointments/") {
            Destination::ViewAppointment
        } else if link.starts_with("/documents/") {
            Destination::DocumentPreview
        } else {
            match self.related_type {
                Some(Related::Task) => Destination::TaskView,
                Some(Related::Appointment) => Destination::ViewAppointment,
                Some(Related::Document) => Destination::DocumentPreview,
                _ => return None,
            }
        };
        Some((destination, id.clone()))
    }
}

impl Inbox {
    pub fn items(&self) -> &[Notification] {
        &self.items
    }
    pub fn load(&self, scope: &str) -> Option<&Load> {
        self.loads.get(scope)
    }
    pub fn unread(&self, category: Category) -> usize {
        self.items
            .iter()
            .filter(|n| n.status == Status::Unread && (category == All || category == n.category))
            .count()
    }
    pub fn badge(&self, category: Category) -> Option<String> {
        match self.unread(category) {
            0 => None,
            count @ 1..=9 => Some(count.to_string()),
            _ => Some("9+".into()),
        }
    }
    pub fn grouped(&self) -> BTreeMap<Category, Vec<&Notification>> {
        let mut groups: BTreeMap<_, _> = [
            All,
            Messages,
            Appointments,
            Tasks,
            Documents,
            Health,
            Dietary,
            Hygiene,
            Payment,
        ]
        .into_iter()
        .map(|c| (c, vec![]))
        .collect();
        for row in &self.items {
            groups.entry(row.category).or_default().push(row);
        }
        groups
    }

    /// None selects the account feed. An empty companion key selects no rows.
    pub fn visible(&self, scope: Option<&str>) -> Vec<&Notification> {
        let status = match self.tab {
            Tab::New => Status::Unread,
            Tab::Seen => Status::Read,
        };
        let mut rows = self.matching(scope, self.filter);
        rows.retain(|row| row.status == status);
        rows.sort_by_key(|row| Reverse(row.timestamp.ms));
        rows
    }

    pub fn select(&mut self, display_index: usize, host: &mut impl Transport) -> Option<Selection> {
        let row = *self.visible(None).get(display_index)?;
        let target = row.target();
        let id = row.id.clone();
        let seen = if row.status == Status::Unread {
            self.change(&id, Action::Seen, host)
        } else {
            None
        };
        Some(Selection { seen, target })
    }

    /// The screen uses the default load history even when rows span companions.
    pub fn view(&self, clock: &impl Clock, pulling: bool) -> View<'_> {
        let midnight = clock.local_midnight_ms();
        let mut sections: Vec<(Day, Vec<&Notification>)> = vec![];
        for row in self.visible(None) {
            let day = if row.timestamp.ms >= midnight {
                Day::Today
            } else if row.timestamp.ms >= midnight.saturating_sub(86_400_000) {
                Day::Yesterday
            } else {
                Day::Earlier
            };
            if let Some((last, rows)) = sections.last_mut()
                && *last == day
            {
                rows.push(row)
            } else {
                sections.push((day, vec![row]))
            }
        }
        let load = self.load(DEFAULT);
        let failed = load.is_some_and(|l| l.failure.is_some());
        let phase = if !sections.is_empty() {
            Phase::Content
        } else if self.loading {
            Phase::Loading
        } else if failed {
            Phase::Error
        } else if load.is_some_and(|l| l.loaded_at.is_some()) {
            Phase::Empty
        } else {
            Phase::Loading
        };
        View {
            phase,
            stale: failed && !sections.is_empty(),
            sections,
            swipe_enabled: self.tab == Tab::New,
            refreshing: pulling || self.loading,
        }
    }
}

impl Inbox {
    pub fn by_id(&self, id: &str) -> Option<&Notification> {
        self.items.iter().find(|row| row.id == id)
    }
    pub fn recent(&self, limit: usize) -> &[Notification] {
        &self.items[..limit.min(self.items.len())]
    }
    pub fn high_priority(&self) -> impl Iterator<Item = &Notification> {
        self.items
            .iter()
            .filter(|n| matches!(n.priority, Priority::High | Priority::Urgent))
    }
    pub fn urgent_unread(&self) -> impl Iterator<Item = &Notification> {
        self.items
            .iter()
            .filter(|n| n.priority == Priority::Urgent && n.status == Status::Unread)
    }
    pub fn by_status(&self, status: Status) -> impl Iterator<Item = &Notification> {
        self.items.iter().filter(move |n| n.status == status)
    }
    pub fn matching(&self, scope: Option<&str>, category: Category) -> Vec<&Notification> {
        self.items
            .iter()
            .filter(|n| {
                (category == All || category == n.category)
                    && scope.is_none_or(|key| !key.is_empty() && key == n.companion_id)
            })
            .collect()
    }
    /// Insert a locally received row at the front of the current session's feed.
    pub fn prepend(&mut self, session: &Session, row: Notification) {
        if self
            .epoch
            .as_ref()
            .is_some_and(|epoch| Weak::ptr_eq(&session.0, &Arc::downgrade(epoch)))
        {
            self.items.insert(0, row);
        }
    }
}
