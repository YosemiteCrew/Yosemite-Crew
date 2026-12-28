//! Home startup only. The host supplies immutable selector results and stable,
//! mount-local aliases for values and JS reference identities. Process effects
//! in order, committing a new snapshot when state (including marks) changes.
//! Rotate generation on account replacement and call unmount on release.

use std::rc::Rc;

pub const TIMEOUT_MS: u64 = 12_000;
pub type Alias = u32;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Id {
    #[default]
    Undefined,
    Null,
    Empty,
    Key(Alias),
}

impl Id {
    fn or(self, fallback: Self) -> Self {
        match self {
            Self::Null | Self::Undefined => fallback,
            _ => self,
        }
    }

    fn key(self) -> Option<Alias> {
        match self {
            Self::Key(k) => Some(k),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Session {
    pub reference: Alias,
    pub id: Id,
    pub parent: Id,
}

#[derive(Default, Clone, Copy)]
pub struct Bindings {
    pub dispatch: Alias,
    pub set_query: Alias,
    pub clear_results: Alias,
    pub show: Alias,
    pub hide: Alias,
}

/// Normalized JS truthiness. A cached result or rejection settles only when idle.
#[derive(Clone, Copy, Default)]
pub struct Request {
    pub loading: bool,
    pub hydrated: bool,
    pub failed: bool,
}

impl Request {
    pub fn settled(self) -> bool {
        !self.loading && (self.hydrated || self.failed)
    }
}

#[derive(Default, Clone)]
pub struct Input {
    pub generation: Alias,
    pub bindings: Bindings,
    /// Current focus for this commit. Deliver intervening focus/blur events
    /// via Home::focus and reflect the result in subsequent snapshots.
    pub focused: bool,
    pub user: Option<Session>,
    pub auth_parent: Id,
    pub list_reference: Alias,
    /// Raw c.id for each item, in order. Only selection uses the alternates.
    pub companions: Vec<Id>,
    pub first_legacy_id: Id,
    pub first_identifier: Id,
    pub selected: Id,
    pub currency: Id,
    pub companions_loading: bool,
    pub companions_failed: bool,
    pub access_loading: bool,
    pub hospitals_loading: bool,
    /// For 'default-companion'.
    pub notifications: Request,
    /// Hydration and failure keyed by target().
    pub appointments: Request,
    pub tasks_hydrated: bool,
    /// Hydration by target(), failure and summary by selected ?? null.
    /// The expense list's error is never an input.
    pub expenses: Request,
    pub summary_reference: Id,
    pub summary_total: Option<Alias>,
    pub summary_currency: Id,
    /// Already resolved by the host for the selected companion.
    pub appointments_visible: bool,
    pub expenses_visible: bool,
    pub upcoming: bool,
}

impl Input {
    fn first(&self) -> Id {
        self.companions.first().map_or(Id::Null, |id| {
            id.or(self.first_legacy_id)
                .or(self.first_identifier)
                .or(Id::Null)
        })
    }

    pub fn target(&self) -> Id {
        self.selected.or(self.first())
    }

    fn parent(&self) -> Id {
        self.user.map_or(Id::Undefined, |u| u.parent)
    }

    fn active(&self) -> bool {
        self.user.is_some_and(|u| u.id.key().is_some())
    }

    fn any(&self) -> bool {
        !self.companions.is_empty()
    }

    fn sections(&self) -> Sections {
        if !self.any() {
            return if self.companions_failed {
                Sections::ListError
            } else {
                Sections::FirstCompanion
            };
        }
        let appointments = if !self.appointments_visible {
            Appointments::Restricted
        } else if self.upcoming {
            Appointments::Card
        } else if self.appointments.failed {
            Appointments::Retry
        } else {
            Appointments::Empty
        };
        let expenses = if !self.expenses_visible {
            Expenses::Restricted
        } else if self.expenses.failed {
            Expenses::Retry
        } else if self.summary_reference.key().is_some() {
            Expenses::Yearly {
                total: self.summary_total,
                currency: self.summary_currency.or(self.currency),
            }
        } else {
            Expenses::Yearly {
                total: None,
                currency: self.currency,
            }
        };
        Sections::Selector {
            appointments,
            expenses,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sections {
    /// ListErrorState, home-companions-load-error. Hide all derived sections.
    ListError,
    /// Add-first hero plus both "No companions yet" tiles.
    FirstCompanion,
    Selector {
        appointments: Appointments,
        expenses: Expenses,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Appointments {
    Restricted,
    Card,
    /// home.home_appointments_load_failed + home.home_load_failed_action
    Retry,
    Empty,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Expenses {
    Restricted,
    /// home.home_expenses_load_failed + home.home_load_failed_action
    Retry,
    /// Compact card. None denotes zero. Host resolves the symbol with '$' fallback.
    Yearly {
        total: Option<Alias>,
        currency: Id,
    },
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Marks {
    pub companions: bool,
    pub appointments: bool,
    pub expenses: bool,
    pub access: bool,
    pub hospitals: bool,
    pub notifications: bool,
}

impl Marks {
    fn summary(&mut self, d: Alias, id: Alias, out: &mut Vec<Effect>) {
        self.expenses = true;
        out.push(Effect::Dispatch(d, Action::ExpenseSummary(id)));
    }

    fn appointments(&mut self, d: Alias, id: Alias, out: &mut Vec<Effect>) {
        self.appointments = true;
        out.push(Effect::Dispatch(d, Action::Appointments(id)));
    }

    fn notifications(&mut self, d: Alias, out: &mut Vec<Effect>) {
        self.notifications = true;
        out.push(Effect::Dispatch(d, Action::DefaultNotifications));
    }

    fn started(self, i: &Input) -> bool {
        i.active()
            && (i.parent().key().is_none() || self.companions)
            && (i.user.is_none() || i.notifications.hydrated || self.notifications)
            && (i.auth_parent.key().is_none() || !i.any() || self.access)
            && (i.target().key().is_none() || self.appointments)
            && (i.selected.key().is_none()
                || ((i.expenses.hydrated || self.expenses) && self.hospitals))
    }

    fn complete(self, i: &Input) -> bool {
        let appointments = Request {
            hydrated: i.target().key().is_none() || i.appointments.hydrated,
            ..i.appointments
        };
        !(self.companions && i.companions_loading
            || self.access && i.access_loading
            || self.hospitals && i.hospitals_loading)
            && (!self.notifications || i.notifications.settled())
            && (!self.appointments || appointments.settled())
            && (!self.expenses || i.expenses.settled())
    }
}

/// Opaque identity, never reused while the host retains a callback.
#[derive(Clone, Default)]
pub struct Ticket(Rc<()>);

impl PartialEq for Ticket {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Ticket {}

#[derive(PartialEq, Eq)]
pub enum Action {
    Select(Alias),
    Tasks(Alias),
    /// Only the mount/dependency path carries a continuation.
    Companions(Alias, Option<Ticket>),
    InitializeMockData,
    ParentAccess(Alias, Vec<Id>),
    Appointments(Alias),
    Hospitals(Alias),
    DefaultNotifications,
    ExpenseSummary(Alias),
}

#[derive(PartialEq, Eq)]
pub enum Effect {
    Dispatch(Alias, Action),
    ResetQuery(Alias),
    ClearResults(Alias),
    Show(Alias),
    Hide(Alias),
    Arm(Ticket, u64),
    Cancel(Ticket),
}

#[derive(Clone, Copy)]
pub enum Retry {
    Companions,
    Appointments,
    Expenses,
}

pub struct Frame {
    binding: Ticket,
    pub sections: Sections,
    pub marks: Marks,
    pub started: bool,
    pub complete: bool,
    pub ready: bool,
    pub effects: Vec<Effect>,
}

struct Committed {
    input: Input,
    binding: Ticket,
    ready: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Listener {
    Search,
    Notifications,
    Summary,
}

#[derive(Default)]
pub struct Home {
    listeners: Vec<Listener>,
    last: Option<Committed>,
    marks: Marks,
    access: Option<(Alias, usize)>,
    currency: Option<Id>,
    pending: Vec<(Ticket, Alias)>,
    timer: Option<Ticket>,
    finished: bool,
}

impl Home {
    pub fn marks(&self) -> Marks {
        self.marks
    }

    pub fn loading(&self) -> bool {
        self.timer.is_some() && !self.finished
    }

    /// The previous frame's effect cleanups precede all new effect setups.
    pub fn commit(&mut self, i: Input) -> Frame {
        let mut effects = Vec::new();
        if self
            .last
            .as_ref()
            .is_some_and(|c| c.input.generation != i.generation)
        {
            effects = self.unmount();
        }
        let marks = self.marks;
        let started = marks.started(&i);
        let complete = marks.complete(&i);
        let ready = started && complete && (!i.any() || i.target().key().is_some());
        let last = self.last.take();
        let b = i.bindings;
        let loader_changed = last.as_ref().is_none_or(|c| {
            let p = &c.input;
            c.ready != ready
                || p.active() != i.active()
                || p.bindings.show != b.show
                || p.bindings.hide != b.hide
        });
        if loader_changed {
            self.cancel(&mut effects);
        }
        if let Some(c) = &last
            && c.input.bindings.hide != b.hide
        {
            effects.push(Effect::Hide(c.input.bindings.hide));
        }
        self.requests(last.as_ref().map(|c| &c.input), &i, &mut effects);
        if loader_changed {
            if !i.active() {
                effects.push(Effect::Hide(b.hide));
            } else if self.finished || ready {
                self.finished = true;
                effects.push(Effect::Hide(b.hide));
            } else {
                let ticket = Ticket::default();
                effects.push(Effect::Show(b.show));
                effects.push(Effect::Arm(ticket.clone(), TIMEOUT_MS));
                self.timer = Some(ticket);
            }
        }
        let binding = Ticket::default();
        let sections = i.sections();
        self.last = Some(Committed {
            input: i,
            binding: binding.clone(),
            ready,
        });
        Frame {
            binding,
            sections,
            marks,
            started,
            complete,
            ready,
            effects,
        }
    }

    fn requests(&mut self, prev: Option<&Input>, i: &Input, out: &mut Vec<Effect>) {
        let d = i.bindings.dispatch;
        // All request effects depend on dispatch. Each remaining comparison
        // corresponds to that effect's own dependency array.
        let prev = prev.filter(|p| p.bindings.dispatch == d);
        let selected = i.selected.key();
        let target = i.target().key();
        let selection_changed = prev.is_none_or(|p| p.selected != i.selected);
        let list_changed = prev.is_none_or(|p| p.list_reference != i.list_reference);
        let target_changed = prev.is_none_or(|p| p.target() != i.target());
        let user_changed =
            prev.is_none_or(|p| p.user.map(|u| u.reference) != i.user.map(|u| u.reference));
        let focused = i.focused && prev.is_none_or(|p| !p.focused);
        let hydrated = i.expenses.hydrated;
        let hydration_changed = prev.is_none_or(|p| p.expenses.hydrated != hydrated);
        let auto = i
            .first()
            .key()
            .filter(|_| selected.is_none() && (selection_changed || list_changed));

        if let Some(id) = selected
            && i.any()
            && (!hydrated || i.summary_reference.key().is_none())
            && (selection_changed
                || hydration_changed
                || prev.is_none_or(|p| {
                    p.any() != i.any() || p.summary_reference != i.summary_reference
                }))
        {
            self.marks.summary(d, id, out);
        }
        if let Some(id) = auto {
            out.push(Effect::Dispatch(d, Action::Select(id)));
        }
        let search_changed = target_changed
            || prev.is_none_or(|p| {
                p.tasks_hydrated != i.tasks_hydrated
                    || p.bindings.set_query != i.bindings.set_query
                    || p.bindings.clear_results != i.bindings.clear_results
            });
        // The inert focus host delivers events in subscription order.
        // On dependency changes the affected listeners rejoin at the end.
        for (listener, changed) in [
            (Listener::Search, search_changed),
            (Listener::Notifications, user_changed),
            (Listener::Summary, selection_changed),
        ] {
            if changed {
                self.listeners.retain(|l| *l != listener);
                self.listeners.push(listener);
            }
        }
        if i.focused && (focused || search_changed) {
            Self::search(i, out);
        }
        if let Some(parent) = i.parent().key()
            && prev.is_none_or(|p| p.parent() != i.parent())
        {
            self.marks.companions = true;
            let ticket = Ticket::default();
            self.pending.push((ticket.clone(), d));
            out.push(Effect::Dispatch(
                d,
                Action::Companions(parent, Some(ticket)),
            ));
        }
        if let Some(parent) = i.auth_parent.key()
            && i.any()
            && (list_changed || prev.is_none_or(|p| p.auth_parent != i.auth_parent))
            && self.access != Some((parent, i.companions.len()))
        {
            self.access = Some((parent, i.companions.len()));
            out.push(Effect::Dispatch(
                d,
                Action::ParentAccess(parent, i.companions.clone()),
            ));
            self.marks.access = true;
        }
        if let Some(id) = auto {
            out.push(Effect::Dispatch(d, Action::Select(id)));
        }
        if let Some(id) = target
            && (selection_changed || target_changed)
        {
            if selected.is_none() {
                out.push(Effect::Dispatch(d, Action::Select(id)));
            }
            self.marks.appointments(d, id, out);
        }
        if let Some(id) = selected
            && selection_changed
        {
            self.marks.hospitals = true;
            out.push(Effect::Dispatch(d, Action::Hospitals(id)));
        }
        if i.user.is_some()
            && !i.notifications.hydrated
            && (user_changed || prev.is_none_or(|p| p.notifications.hydrated))
        {
            self.marks.notifications(d, out);
        }
        if i.focused && i.user.is_some() && (focused || user_changed) {
            self.marks.notifications(d, out);
        }
        let previous = *self.currency.get_or_insert(i.currency);
        if let Some(id) = selected
            && hydrated
            && previous != i.currency
            && (selection_changed
                || hydration_changed
                || prev.is_none_or(|p| p.currency != i.currency))
        {
            self.currency = Some(i.currency);
            self.marks.summary(d, id, out);
        }
        if let Some(id) = selected
            && i.focused
            && (focused || selection_changed)
        {
            self.marks.summary(d, id, out);
        }
    }

    fn search(i: &Input, out: &mut Vec<Effect>) {
        out.push(Effect::ResetQuery(i.bindings.set_query));
        out.push(Effect::ClearResults(i.bindings.clear_results));
        if let Some(id) = i.target().key()
            && !i.tasks_hydrated
        {
            out.push(Effect::Dispatch(i.bindings.dispatch, Action::Tasks(id)));
        }
    }

    /// A focus event between commits runs the three focus listeners only.
    pub fn focus(&mut self, frame: &Frame, focused: bool) -> Vec<Effect> {
        let mut out = Vec::new();
        if let Some(c) = &mut self.last
            && c.binding == frame.binding
            && c.input.focused != focused
        {
            c.input.focused = focused;
            if focused {
                let i = &c.input;
                let d = i.bindings.dispatch;
                for listener in &self.listeners {
                    match listener {
                        Listener::Search => Self::search(i, &mut out),
                        Listener::Notifications if i.user.is_some() => {
                            self.marks.notifications(d, &mut out)
                        }
                        Listener::Summary if let Some(id) = i.selected.key() => {
                            self.marks.summary(d, id, &mut out)
                        }
                        _ => {}
                    }
                }
            }
        }
        out
    }

    /// Only controls rendered in the latest frame may issue retries.
    pub fn retry(&mut self, frame: &Frame, retry: Retry) -> Vec<Effect> {
        let mut out = Vec::new();
        if let Some(c) = &self.last
            && c.binding == frame.binding
        {
            let i = &c.input;
            let d = i.bindings.dispatch;
            match (i.sections(), retry) {
                (Sections::ListError, Retry::Companions) => {
                    if let Some(parent) = i.parent().key() {
                        self.marks.companions = true;
                        out.push(Effect::Dispatch(d, Action::Companions(parent, None)));
                    }
                }
                (
                    Sections::Selector {
                        appointments: Appointments::Retry,
                        ..
                    },
                    Retry::Appointments,
                ) => {
                    if let Some(id) = i.target().key() {
                        self.marks.appointments(d, id, &mut out);
                    }
                }
                (
                    Sections::Selector {
                        expenses: Expenses::Retry,
                        ..
                    },
                    Retry::Expenses,
                ) => {
                    if let Some(id) = i.selected.key() {
                        self.marks.summary(d, id, &mut out);
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// JS await resumes even for a resolved rejected-action object. Pass false
    /// only for an actual throw/rejected promise. Retries have no continuation.
    pub fn dispatched(&mut self, ticket: &Ticket, resolved: bool) -> Option<Effect> {
        let index = self.pending.iter().position(|(t, _)| t == ticket)?;
        let (_, d) = self.pending.swap_remove(index);
        resolved.then_some(Effect::Dispatch(d, Action::InitializeMockData))
    }

    /// Elapsed since this Arm. Keep the handle for the original clearTimeout
    /// cleanup even after firing. Timeout does not itself schedule a render.
    pub fn timeout(&mut self, ticket: &Ticket, elapsed_ms: u64) -> Option<Effect> {
        if self.timer.as_ref() != Some(ticket) || self.finished || elapsed_ms < TIMEOUT_MS {
            return None;
        }
        self.finished = true;
        self.last
            .as_ref()
            .map(|c| Effect::Hide(c.input.bindings.hide))
    }

    fn cancel(&mut self, out: &mut Vec<Effect>) {
        if let Some(timer) = self.timer.take() {
            out.push(Effect::Cancel(timer));
        }
    }

    pub fn unmount(&mut self) -> Vec<Effect> {
        let mut out = Vec::new();
        self.cancel(&mut out);
        if let Some(c) = self.last.take() {
            out.push(Effect::Hide(c.input.bindings.hide));
        }
        *self = Self::default();
        out
    }
}
