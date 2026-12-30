//! Drive one mounted task editor. Each confirmation consumes its prepared form.

pub mod restart;
pub mod screen;
use restart::Change;
pub mod upload;

use super::super::{
    draft::{DraftError, Form, validation::Mode},
    first,
};
use super::{
    Action, Collection, Host, Operation, Outcome, Record, Request, Scope, Value, companion_key,
    json, task_key,
};
use crate::application::Mount;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Back {
    Pop,
    Home,
    Tasks,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Destination {
    Created(String),
    Return(Back),
}

pub enum Target<'a> {
    New {
        companion: Option<&'a str>,
        selected: bool,
    },
    Edit {
        task: &'a str,
        companion: &'a str,
    },
    Delete {
        task: &'a str,
        companion: &'a str,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prompt {
    None,
    SaveSeries,
    DeleteSeries,
    ConfirmDelete,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    Busy,
    Fields(Value),
    MissingCompanion,
    Unavailable,
    InvalidChoice,
    Draft(DraftError),
    Alert {
        title: &'static str,
        message: String,
        saved: bool,
    },
}

/// Each effect is scoped to the mounted owner. A request completes once.
pub trait Effects: Host + upload::Transport {
    /// Open a fresh handle to the same private, non-truncated, read/write file
    /// for the mounted account. Keep it separate from the task cache. Run this
    /// workflow off the UI thread, including the durable writes.
    fn reminder_file(&self) -> std::io::Result<std::fs::File>;
    fn send(&self, request: &Request) -> impl Future<Output = Result<Value, String>>;
    /// Confirm only when every linked event is absent, including events
    /// already removed in an earlier attempt.
    fn remove(&self, event: &str) -> impl Future<Output = Result<bool, String>>;
    fn create(
        &self,
        saved: &Record,
        provider: Option<&str>,
    ) -> impl Future<Output = Result<Option<String>, String>>;
    fn changed(&self, store: &Collection);
    fn navigate(&self, destination: Destination);
}

fn checked_reply<'a>(
    request: &Request,
    companion: &str,
    data: &'a Value,
) -> Result<&'a Value, &'static str> {
    if matches!(request.operation, Operation::Edit(_) | Operation::Add) {
        let id = first(data, &["_id", "id"]).and_then(Value::as_str);
        let patient =
            first(data, &["companionId", "patientId", "companion_id"]).and_then(Value::as_str);
        let different = match &request.operation {
            Operation::Edit(task) => Some(task.as_str()) != id,
            _ => false,
        };
        if patient != Some(companion) || !id.is_some_and(task_key) || different {
            return Err("Task response does not match the current record");
        }
    }
    Ok(data)
}

pub struct Editor<'a, E> {
    tasks: &'a RefCell<Collection>,
    effects: &'a E,
    owner: Rc<()>,
    mount: Option<Mount>,
    busy: Cell<bool>,
    closed: Cell<bool>,
    interrupted: RefCell<Option<ReminderUpdate>>,
}

struct ReminderUpdate {
    change: Change,
    record: Record,
    provider: Option<String>,
    sync: bool,
}

fn check_calendar() -> Stop {
    Stop::Alert {
        title: "Task saved",
        message: "Some previous reminders may still appear. No new reminders were added. Check your calendar.".into(),
        saved: true,
    }
}

#[derive(PartialEq, Eq)]
struct Existing {
    task: String,
    tool: Option<String>,
    event: Option<String>,
    series: bool,
    delete: bool,
}

fn selected<'a>(store: &'a Collection, task: &str, companion: &str) -> Result<&'a Record, Stop> {
    let mut matches = store.items.iter().filter(|row| row.0["id"] == task);
    let row = matches.next().ok_or(Stop::Unavailable)?;
    if matches.next().is_some()
        || row.0["companionId"] != companion
        || !task_key(task)
        || !companion_key(companion)
    {
        return Err(Stop::Unavailable);
    }
    Ok(row)
}

impl Existing {
    fn read(store: &Collection, task: &str, companion: &str, delete: bool) -> Result<Self, Stop> {
        let row = selected(store, task, companion)?;
        let text = |key: &str| row.0.get(key).and_then(Value::as_str).map(String::from);
        Ok(Self {
            task: task.to_owned(),
            tool: text("observationToolId"),
            event: text("calendarEventId").filter(|s| !s.is_empty()),
            series: row.0["frequency"] != "once",
            delete,
        })
    }
}

pub struct Pending<'a, 'store, E> {
    editor: &'a Editor<'store, E>,
    companion: String,
    existing: Option<Existing>,
    form: Form,
}

impl<E> Drop for Pending<'_, '_, E> {
    fn drop(&mut self) {
        self.editor.busy.set(false);
    }
}

impl<'store, E: Effects> Editor<'store, E> {
    pub fn new(tasks: &'store RefCell<Collection>, effects: &'store E) -> Self {
        let owner = tasks.borrow().owner.clone();
        Self {
            tasks,
            effects,
            owner,
            mount: None,
            busy: Cell::new(false),
            closed: Cell::new(false),
            interrupted: RefCell::new(None),
        }
    }
    pub(crate) fn on_mount(mut self, mount: Mount) -> Self {
        self.mount = Some(mount);
        self
    }

    fn current(&self) -> Result<(), Stop> {
        if self.mount.as_ref().is_none_or(Mount::is_live)
            && self
                .tasks
                .try_borrow()
                .is_ok_and(|store| Rc::ptr_eq(&self.owner, &store.owner))
        {
            Ok(())
        } else {
            Err(Stop::Unavailable)
        }
    }
    pub fn prepare(&self, target: Target<'_>, form: Form) -> Result<Pending<'_, 'store, E>, Stop> {
        self.current()?;
        if self.closed.get() {
            return Err(Stop::Unavailable);
        }
        if self.busy.get() {
            return Err(Stop::Busy);
        }
        let delete = matches!(target, Target::Delete { .. });
        if !delete {
            let mode = match target {
                Target::New { selected, .. } => Mode::Add { selected },
                _ => Mode::Edit,
            };
            let errors = form.validate(mode, self.effects);
            if !errors.is_empty() {
                return Err(Stop::Fields(Value::Object(errors)));
            }
        }
        let (companion, existing) = match target {
            Target::New { companion, .. } => (
                companion
                    .filter(|c| companion_key(c))
                    .ok_or(Stop::MissingCompanion)?,
                None,
            ),
            Target::Edit { task, companion } | Target::Delete { task, companion } => (
                companion,
                Some(Existing::read(
                    &self.tasks.borrow(),
                    task,
                    companion,
                    delete,
                )?),
            ),
        };
        self.busy.set(true);
        Ok(Pending {
            editor: self,
            companion: companion.into(),
            existing,
            form,
        })
    }

    fn start(&self, action: Action) -> Result<Request, Stop> {
        self.current()?;
        let req = self
            .tasks
            .borrow_mut()
            .start(action)
            .map_err(|_| Stop::Unavailable)?;
        self.effects.changed(&self.tasks.borrow());
        Ok(req)
    }

    async fn deliver(&self, mut req: Request, companion: &str) -> Result<Outcome, Stop> {
        loop {
            self.current()?;
            let result = self.effects.send(&req).await;
            self.current()?;
            let reply = result
                .as_ref()
                .map_err(String::as_str)
                .and_then(|data| checked_reply(&req, companion, data));
            if reply.is_ok() && matches!(req.operation, Operation::Cancel(_)) {
                self.closed.set(true);
            }
            let outcome = self
                .tasks
                .borrow_mut()
                .settle(req, reply, self.effects, &mut |s| self.effects.changed(s));
            match outcome {
                Outcome::Refresh(next) => req = next,
                _ => return Ok(outcome),
            }
        }
    }

    fn unchanged(&self, saved: &Record) -> Result<(), Stop> {
        self.current()?;
        let store = self.tasks.borrow();
        let mut matches = store
            .items
            .iter()
            .filter(|row| row.0["id"] == saved.0["id"]);
        if matches.next().is_some_and(|row| row.0 == saved.0) && matches.next().is_none() {
            Ok(())
        } else {
            Err(Stop::Unavailable)
        }
    }

    fn defer_reminders(&self, saved: &Record, old: &str, form: &Form, change: Change) -> Stop {
        let link = saved.0.get("calendarEventId").and_then(Value::as_str);
        if self.unchanged(saved).is_ok() && link.is_none_or(|id| id.is_empty() || id == old) {
            let mut record = Record(saved.0.clone());
            record.0.insert("calendarEventId".into(), json!(old));
            self.remember(
                record.0["id"].as_str().expect("verified task ID"),
                Some(old),
            );
            self.interrupted.replace(Some(ReminderUpdate {
                change,
                record,
                provider: form.calendar_provider.clone(),
                sync: form.sync_with_calendar,
            }));
        }
        check_calendar()
    }

    /// The user may retry just the interrupted calendar change. Consume the
    /// attempt before awaiting the device so two taps cannot create two groups.
    pub async fn retry_reminders(&self) -> Result<(), Stop> {
        let update = self.interrupted.take().ok_or(Stop::Unavailable)?;
        let saved = &update.record;
        self.unchanged(saved)?;
        update.change.verify(self)?;
        let old = saved.0["calendarEventId"]
            .as_str()
            .expect("retained reminder");
        let removed = self.effects.remove(old).await;
        self.unchanged(saved)?;
        update.change.verify(self)?;
        if !matches!(removed, Ok(true)) {
            self.interrupted.replace(Some(update));
            return Err(check_calendar());
        }
        let task = saved.0["id"].as_str().expect("verified task ID");
        if !update.sync {
            self.remember(task, None);
            return update.change.finish(self);
        }
        let result = self.effects.create(saved, update.provider.as_deref()).await;
        self.unchanged(saved)?;
        update.change.verify(self)?;
        let warning = || Stop::Alert {
            title: "Task saved",
            message: "The reminder update could not be confirmed. Check your calendar.".into(),
            saved: true,
        };
        let event = result
            .ok()
            .flatten()
            .filter(|s| !s.is_empty())
            .ok_or_else(warning)?;
        let req = self.link(task, &event)?;
        let companion = saved.0["companionId"].as_str().expect("verified companion");
        if let Outcome::Saved(Some(row)) = self.deliver(req, companion).await? {
            if row.0["calendarEventId"] == event {
                return update.change.finish(self);
            }
            if row.0.get("calendarEventId").is_none_or(Value::is_null)
                && self.unchanged(&row).is_ok()
            {
                self.remember(task, Some(&event));
            }
        }
        Err(warning())
    }

    fn link(&self, task: &str, event: &str) -> Result<Request, Stop> {
        self.remember(task, Some(event));
        self.start(Action::Edit {
            task: task.into(),
            updates: json!({"calendarEventId":event}),
            scope: Scope::This,
            companion: None,
        })
    }

    fn remember(&self, task: &str, event: Option<&str>) {
        self.tasks.borrow_mut().set_calendar_event(task, event);
        self.effects.changed(&self.tasks.borrow());
    }
}

impl<E: Effects> Pending<'_, '_, E> {
    fn current(&self) -> Result<(), Stop> {
        self.editor.current()?;
        if let Some(task) = &self.existing
            && Existing::read(
                &self.editor.tasks.borrow(),
                &task.task,
                &self.companion,
                task.delete,
            )? != *task
        {
            return Err(Stop::Unavailable);
        }
        Ok(())
    }

    pub fn prompt(&self) -> Prompt {
        match self.existing.as_ref().map(|t| (t.delete, t.series)) {
            Some((true, true)) => Prompt::DeleteSeries,
            Some((true, false)) => Prompt::ConfirmDelete,
            Some((false, true)) => Prompt::SaveSeries,
            _ => Prompt::None,
        }
    }

    fn alert(&self, scope: Scope, message: String, saved: bool) -> Stop {
        let title = match self.prompt() {
            Prompt::DeleteSeries if scope == Scope::This => "Unable to delete task for this day",
            Prompt::DeleteSeries | Prompt::ConfirmDelete => "Unable to delete task",
            _ if self.existing.is_none() => "Unable to add task",
            _ => "Unable to update task",
        };
        Stop::Alert {
            title,
            message,
            saved,
        }
    }

    async fn discard_event(&self) -> Result<bool, String> {
        if let Some(event) = self.existing.as_ref().and_then(|t| t.event.as_deref()) {
            self.editor.effects.remove(event).await
        } else {
            Ok(true)
        }
    }

    async fn write_request(&mut self, scope: Scope, zone: Option<&str>) -> Result<Request, Stop> {
        if !self.form.attachments.is_empty() {
            let files = std::mem::take(&mut self.form.attachments);
            let uploaded = self.upload_files(files, scope).await;
            self.current()?;
            self.form.attachments =
                uploaded.map_err(|message| self.alert(scope, message, false))?;
        }
        let tool = self.existing.as_ref().and_then(|t| t.tool.as_deref());
        let draft = self
            .form
            .draft(&self.companion, tool, zone, self.editor.effects)
            .map_err(Stop::Draft)?;
        let action = match &self.existing {
            Some(info) => Action::Edit {
                task: info.task.clone(),
                updates: draft,
                scope,
                companion: Some(self.companion.clone()),
            },
            None => Action::Add { draft },
        };
        self.editor.start(action)
    }

    fn check_link(row: &Record, old: Option<&str>) -> Result<(), Stop> {
        if let Some(link) = row.0.get("calendarEventId").and_then(Value::as_str)
            && !link.is_empty()
            && Some(link) != old
        {
            return Err(check_calendar());
        }
        Ok(())
    }

    fn refreshed_occurrence(&self, task: &str, old: Option<&str>) -> Result<Record, Stop> {
        let store = self.editor.tasks.borrow();
        let row = selected(&store, task, &self.companion)?;
        Self::check_link(row, old)?;
        Ok(Record(row.0.clone()))
    }

    async fn calendar(
        &self,
        record: &Record,
        scope: Scope,
        change: Change,
    ) -> Result<Option<(Request, String, Change)>, Stop> {
        change.verify(self.editor)?;
        let id = record.0["id"].as_str().expect("verified task ID");
        let old = self
            .existing
            .as_ref()
            .and_then(|task| task.event.as_deref());
        if old.is_none() && !self.form.sync_with_calendar {
            change.finish(self.editor)?;
            return Ok(None);
        }

        // A series refresh can return a different representation of the saved
        // occurrence. Compare against what the user saw before the device call.
        let refreshed;
        let expected = if scope == Scope::This {
            record
        } else {
            refreshed = self.refreshed_occurrence(id, old)?;
            &refreshed
        };
        self.editor.unchanged(expected)?;
        if let Some(old) = old {
            let removed = self.editor.effects.remove(old).await;
            change.verify(self.editor)?;
            self.editor.unchanged(expected)?;
            if !matches!(removed, Ok(true)) {
                return Err(self.editor.defer_reminders(record, old, &self.form, change));
            }
        }
        // A successful removal confirms only the reminder from the original form.
        Self::check_link(record, old)?;
        if !self.form.sync_with_calendar {
            self.editor.remember(id, None);
            change.finish(self.editor)?;
            return Ok(None);
        }
        let result = self
            .editor
            .effects
            .create(record, self.form.calendar_provider.as_deref())
            .await;
        change.verify(self.editor)?;
        self.editor.unchanged(expected)?;
        let Some(event) = result
            .map_err(|message| self.alert(scope, message, true))?
            .filter(|e| !e.is_empty())
        else {
            return Ok(None);
        };
        Ok(Some((self.editor.link(id, &event)?, event, change)))
    }

    /// The caller retains the future through the final calendar update, even
    /// after leaving the edit screen. Its failure stays in the task store.
    pub async fn confirm(
        mut self,
        scope: Scope,
        zone: Option<&str>,
        back: Back,
    ) -> Result<(), Stop> {
        self.current()?;
        if scope != Scope::This
            && !(scope == Scope::All && self.existing.as_ref().is_some_and(|t| t.series))
        {
            return Err(Stop::InvalidChoice);
        }
        let linked = self.existing.as_ref().is_some_and(|t| t.event.is_some());
        let reminders = linked || self.form.sync_with_calendar;
        let change = Change::begin(self.editor, reminders)?;
        if let Some(task) = self.existing.as_ref().filter(|t| t.delete) {
            let action = Action::Cancel {
                task: task.task.clone(),
                scope,
                companion: Some(self.companion.clone()),
            };
            let req = self.editor.start(action)?;
            if !matches!(
                self.editor.deliver(req, &self.companion).await?,
                Outcome::Saved(None)
            ) {
                change.finish(self.editor)?;
                return Err(self.alert(scope, "Please try again.".into(), false));
            }
            change.verify(self.editor)?;
            let cleanup = self.discard_event().await;
            change.verify(self.editor)?;
            self.editor.effects.navigate(Destination::Return(back));
            if matches!(cleanup, Ok(true)) {
                return change.finish(self.editor);
            }
            return Err(Stop::Alert {
                title: "Task cancelled",
                message: "A reminder may still appear. Remove it in your calendar.".into(),
                saved: true,
            });
        }
        let request = match self.write_request(scope, zone).await {
            Ok(request) => request,
            Err(e) => {
                change.cancel_unsent(self.editor.effects)?;
                return Err(e);
            }
        };
        let Outcome::Saved(Some(saved)) = self.editor.deliver(request, &self.companion).await?
        else {
            change.finish(self.editor)?;
            return Err(self.alert(scope, "Please try again.".into(), false));
        };
        self.editor.closed.set(reminders);
        let event = self.calendar(&saved, scope, change).await?;
        if self.existing.is_some() {
            self.editor.effects.navigate(Destination::Return(back));
        }
        if let Some((req, link, change)) = event
            && let Outcome::Saved(Some(row)) = self.editor.deliver(req, &self.companion).await?
            && row.0["calendarEventId"] == link
        {
            change.finish(self.editor)?;
        }
        if self.existing.is_none() {
            let day = saved
                .0
                .get("date")
                .and_then(Value::as_str)
                .ok_or(Stop::Unavailable)?;
            self.editor
                .effects
                .navigate(Destination::Created(day.into()));
        }
        Ok(())
    }
}
