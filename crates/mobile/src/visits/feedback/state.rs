//! Feedback caches for one signed-in screen. Drop the state on account change.
//! Start a read, render the loading entries, then apply its completion.
use super::{FeedbackHost, Session, V, Visits, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Active,
    Missing,
    Expired,
    Unavailable,
}

/// Bound to one account. Never rebind a live host to another account.
/// The transport must also check this scope when attaching authentication.
pub trait FeedbackSession: FeedbackHost {
    fn fresh_access(&self) -> Access;
    fn cancelled(&self) -> bool;
}

enum Target {
    Organisation(String),
    Practitioners(Vec<String>),
}

pub struct Pending<'a, H> {
    epoch: Weak<()>,
    visits: Visits<'a, H>,
    target: Target,
}

pub struct Completion {
    epoch: Weak<()>,
    target: Target,
    result: Option<V>,
}

impl<H: FeedbackSession> Pending<'_, H> {
    /// Run once outside the render path. A disposed screen cannot start a read.
    pub fn read(self) -> Completion {
        let host = self.visits.host;
        let live = || self.epoch.strong_count() != 0 && !host.cancelled();
        let result = if live()
            && self.visits.session == Session::Present
            && host.fresh_access() == Access::Active
            && live()
        {
            match &self.target {
                Target::Organisation(id) => self.visits.get_organisation_rating_status(id),
                Target::Practitioners(_) => self.visits.get_practitioner_feedback_for_parent(),
            }
            .ok()
        } else {
            None
        };
        Completion {
            epoch: self.epoch,
            target: self.target,
            result,
        }
    }
}

/// Values preserve absent fields separately from explicit nulls in the service response.
pub struct FeedbackState<'a, H> {
    visits: Visits<'a, H>,
    epoch: Arc<()>,
    organisations: BTreeMap<String, V>,
    practitioners: BTreeMap<String, V>,
}

impl<'a, H: FeedbackSession> FeedbackState<'a, H> {
    pub fn new(visits: Visits<'a, H>) -> Self {
        Self {
            visits,
            epoch: Arc::new(()),
            organisations: BTreeMap::new(),
            practitioners: BTreeMap::new(),
        }
    }

    pub fn organisations(&self) -> &BTreeMap<String, V> {
        &self.organisations
    }
    pub fn practitioners(&self) -> &BTreeMap<String, V> {
        &self.practitioners
    }

    fn pending(&self, target: Target) -> Pending<'a, H> {
        Pending {
            epoch: Arc::downgrade(&self.epoch),
            visits: Visits {
                host: self.visits.host,
                origin: self.visits.origin,
                platform: self.visits.platform,
                session: self.visits.session,
            },
            target,
        }
    }

    pub fn organisation(&mut self, id: Option<&str>) -> Option<Pending<'a, H>> {
        let id = id.filter(|id| !id.is_empty())?;
        // Every stored entry is either loading or has a boolean rating status.
        if self.organisations.contains_key(id) {
            return None;
        }
        self.organisations
            .insert(id.into(), json!({"loading":true}));
        Some(self.pending(Target::Organisation(id.into())))
    }

    pub fn appointments(&mut self, ids: &[Option<&str>], force: bool) -> Option<Pending<'a, H>> {
        let mut targets = Vec::new();
        for &id in ids.iter().flatten() {
            if id.is_empty()
                || self
                    .practitioners
                    .get(id)
                    .is_some_and(|entry| entry["loading"] == true || !force)
            {
                continue;
            }
            // Mark immediately so duplicate IDs in the same batch are skipped.
            self.practitioners
                .insert(id.into(), json!({"isRated":false,"loading":true}));
            targets.push(id.into());
        }
        if targets.is_empty() {
            return None;
        }
        Some(self.pending(Target::Practitioners(targets)))
    }

    pub fn finish(&mut self, completion: Completion) {
        if !completion.epoch.ptr_eq(&Arc::downgrade(&self.epoch)) {
            return;
        }
        let result = completion.result.filter(|_| !self.visits.host.cancelled());
        match completion.target {
            Target::Organisation(id) => {
                let mut value = result.unwrap_or_else(|| json!({"isRated":false}));
                value["loading"] = V::Bool(false);
                self.organisations.insert(id, value);
            }
            Target::Practitioners(ids) => {
                // The parent response may include appointments outside the requested set.
                let entries = match result {
                    Some(V::Object(map)) => map,
                    _ => Default::default(),
                };
                for id in ids {
                    if !entries.contains_key(&id) {
                        self.practitioners.insert(
                            id,
                            json!({"isRated":false,"loading":false,"loadError":true}),
                        );
                    }
                }
                for (id, mut value) in entries {
                    value["loading"] = V::Bool(false);
                    value["loadError"] = V::Bool(false);
                    self.practitioners.insert(id, value);
                }
            }
        }
    }
}
