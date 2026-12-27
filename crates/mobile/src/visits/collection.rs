//! Appointment reads and local visit preparation for one account.
//! Drop the collection on account change. Reset invalidates outstanding reads.
pub mod booking;
use super::{Error, Host, Session, V, Visits, normalize_appointment_status_for_ui, state::Access};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Weak};

/// Never rebind a live host. Check the same account and cancellation when
/// attaching authentication. Return only display-safe failure messages.
pub trait CollectionHost: Host {
    fn fresh_access(&self) -> Access;
    fn cancelled(&self) -> bool;
    fn now_ms(&self) -> i64;
    fn message(&self, error: Error) -> Option<String>;
}

#[derive(Clone, PartialEq, Eq)]
pub struct Draft {
    pub observations: String,
    pub questions: String,
    pub include_observations: bool,
    pub include_questions: bool,
}

#[derive(Default)]
pub struct Load {
    pub hydrated: bool,
    pub failure: Option<String>,
    pub active: Option<u64>,
    pub last_loaded_at: Option<i64>,
}

enum Query {
    List { companion: String, request: u64 },
    Detail(String),
}
pub struct Pending<'a, H> {
    visits: Visits<'a, H>,
    epoch: Weak<()>,
    query: Query,
}
pub struct Completion {
    epoch: Weak<()>,
    query: Query,
    result: Result<Vec<V>, String>,
}

impl<H: CollectionHost> Pending<'_, H> {
    pub fn read(self) -> Completion {
        let host = self.visits.host;
        let live = || self.epoch.strong_count() != 0 && !host.cancelled();
        let fallback = match self.query {
            Query::List { .. } => "Unable to fetch appointments",
            Query::Detail(_) => "Unable to load appointment",
        };
        let access = if !live() {
            Access::Unavailable
        } else if self.visits.session == Session::Absent {
            Access::Missing
        } else {
            host.fresh_access()
        };
        let result = match access {
            _ if !live() => Err("Aborted".into()),
            Access::Missing => Err("Missing access token. Please sign in again.".into()),
            Access::Expired => Err("Your session expired. Please sign in again.".into()),
            Access::Unavailable => Err(fallback.into()),
            Access::Active => match &self.query {
                Query::List { companion, .. } => self.visits.list_appointments(companion),
                Query::Detail(id) => self.visits.get_appointment(id).map(|item| vec![item]),
            }
            .map_err(|error| match error {
                Error::Cancelled => "Aborted".into(),
                other => host
                    .message(other)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| fallback.into()),
            }),
        };
        Completion {
            epoch: self.epoch,
            query: self.query,
            result,
        }
    }
}

pub struct Collection<'a, H> {
    visits: Visits<'a, H>,
    epoch: Arc<()>,
    next: u64,
    items: Vec<V>,
    display: Vec<V>,
    loads: BTreeMap<String, Load>,
    drafts: BTreeMap<String, Draft>,
    removed: BTreeSet<String>,
    removed_ids: BTreeSet<String>,
    pub loading: bool,
    pub error: Option<String>,
}

fn usable(key: &str) -> bool {
    !matches!(key, "" | "__proto__" | "constructor" | "prototype")
}

fn field<'a>(item: &'a V, key: &str) -> &'a str {
    item[key].as_str().unwrap_or_default()
}

pub fn terminal(status: &str) -> bool {
    matches!(
        normalize_appointment_status_for_ui(status).as_str(),
        "COMPLETED" | "CANCELLED" | "REJECTED" | "DECLINED" | "NO_SHOW"
    )
}

impl<'a, H: CollectionHost> Collection<'a, H> {
    pub fn new(visits: Visits<'a, H>) -> Self {
        Self {
            visits,
            epoch: Arc::new(()),
            next: 0,
            items: vec![],
            display: vec![],
            loads: BTreeMap::new(),
            drafts: BTreeMap::new(),
            removed: BTreeSet::new(),
            removed_ids: BTreeSet::new(),
            loading: false,
            error: None,
        }
    }

    fn client(&self) -> Visits<'a, H> {
        Visits {
            host: self.visits.host,
            origin: self.visits.origin,
            platform: self.visits.platform,
            session: self.visits.session,
        }
    }
    pub fn reset(&mut self) {
        *self = Self::new(self.client());
    }
    pub fn items(&self) -> &[V] {
        &self.items
    }
    pub fn load(&self, companion: &str) -> Option<&Load> {
        self.loads.get(companion)
    }
    pub fn drafts(&self) -> &BTreeMap<String, Draft> {
        &self.drafts
    }
    pub fn save_draft(&mut self, id: &str, draft: Draft) {
        if !self.removed_ids.contains(id) {
            self.drafts.insert(id.into(), draft);
        }
    }

    pub fn by_companion(&self, id: Option<&str>) -> impl Iterator<Item = &V> {
        self.items
            .iter()
            .filter(move |r| id.is_some_and(|s| !s.is_empty() && r["companionId"] == s))
    }
    pub fn upcoming(&self, id: Option<&str>) -> impl Iterator<Item = &V> {
        self.by_companion(id)
            .filter(|r| !terminal(field(r, "status")))
    }
    pub fn past(&self, id: Option<&str>) -> impl Iterator<Item = &V> {
        self.by_companion(id)
            .filter(|r| terminal(field(r, "status")))
    }

    fn pending(&self, query: Query) -> Pending<'a, H> {
        Pending {
            visits: self.client(),
            epoch: Arc::downgrade(&self.epoch),
            query,
        }
    }
    pub fn list(&mut self, companion: &str) -> Option<Pending<'a, H>> {
        if self.removed.contains(companion) {
            return None;
        }
        self.next = self.next.checked_add(1)?;
        self.loading = true;
        self.error = None;
        if usable(companion) {
            let load = self.loads.entry(companion.into()).or_default();
            load.failure = None;
            load.active = Some(self.next);
        }
        Some(self.pending(Query::List {
            companion: companion.into(),
            request: self.next,
        }))
    }
    pub fn detail(&self, id: &str) -> Option<Pending<'a, H>> {
        (!self.removed_ids.contains(id)).then(|| self.pending(Query::Detail(id.into())))
    }

    /// Apply a local companion-removal event. Keep prior failure and timing history.
    pub fn companion_removed(&mut self, companion: &str) {
        self.removed.insert(companion.into());
        self.items.retain(|row| {
            if row["companionId"] != companion {
                return true;
            }
            let id = field(row, "id");
            self.drafts.remove(id);
            self.removed_ids.insert(id.into());
            false
        });
        self.display
            .retain(|d| !self.removed_ids.contains(field(d, "appointmentId")));
        if let Some(load) = self.loads.get_mut(companion) {
            load.hydrated = false;
        }
    }

    fn allowed(&self, row: &V) -> bool {
        !self.removed.contains(field(row, "companionId"))
            && !self.removed_ids.contains(field(row, "id"))
    }

    pub fn finish(&mut self, completion: Completion) {
        if !completion.epoch.ptr_eq(&Arc::downgrade(&self.epoch)) {
            return;
        }
        let result = if self.visits.host.cancelled() {
            Err("Aborted".into())
        } else {
            completion.result
        };
        match completion.query {
            Query::List { companion, request } => {
                self.loading = false;
                if self.removed.contains(&companion) {
                    return;
                }
                match result {
                    Ok(rows) => self.replace(&companion, request, rows),
                    Err(message) => {
                        if let Some(load) = self.loads.get_mut(&companion)
                            && (load.active == Some(request)
                                || (load.active.is_none() && !load.hydrated))
                        {
                            load.failure = Some(message.clone());
                        }
                        self.error = Some(message);
                    }
                }
            }
            Query::Detail(id) => {
                if self.removed_ids.contains(&id) {
                    return;
                }
                match result {
                    Ok(rows) => {
                        for row in rows {
                            if self.allowed(&row) {
                                self.merge(row);
                            }
                        }
                    }
                    Err(message) => {
                        self.items.retain(|row| row["id"] != id);
                        self.error = Some(message);
                    }
                }
            }
        }
    }

    fn merge(&mut self, row: V) {
        if let Some(existing) = self.items.iter_mut().find(|r| r["id"] == row["id"]) {
            if let (Some(old), V::Object(new)) = (existing.as_object_mut(), row) {
                old.extend(new);
            }
        } else {
            self.items.push(row);
        }
    }

    fn replace(&mut self, companion: &str, request: u64, mut rows: Vec<V>) {
        rows.retain(|r| self.allowed(r));
        if let Some(load) = self.loads.get_mut(companion) {
            // Older successes still replace rows, but cannot prune drafts or retire a newer request.
            if load.active == Some(request) {
                let incoming: BTreeSet<_> = rows.iter().map(|r| field(r, "id")).collect();
                for row in &self.items {
                    let id = field(row, "id");
                    if row["companionId"] == companion && !incoming.contains(id) {
                        self.drafts.remove(id);
                    }
                }
                load.active = None;
            }
            load.hydrated = true;
            load.failure = None;
            load.last_loaded_at = Some(self.visits.host.now_ms());
        }
        self.items.retain(|row| row["companionId"] != companion);
        self.items.extend(rows);
    }
}
