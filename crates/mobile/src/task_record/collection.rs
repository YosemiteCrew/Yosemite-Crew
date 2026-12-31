//! One companion task store per signed-in owner. Consume each request once.
//! The caller owns transport and delivers completions on the UI thread.

pub mod editor;
pub mod preview;

use super::{Host, Record, map, truthy};
use crate::task_home::{Item, Load};
use crate::task_list::Id;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    This,
    All,
    ThisAndFollowing,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::This => "THIS",
            Self::All => "ALL",
            Self::ThisAndFollowing => "THIS_AND_FOLLOWING",
        }
    }
}

pub enum Action {
    Fetch {
        companion: String,
    },
    Add {
        draft: Value,
    },
    Edit {
        task: String,
        updates: Value,
        scope: Scope,
        companion: Option<String>,
    },
    Cancel {
        task: String,
        scope: Scope,
        companion: Option<String>,
    },
    Mark {
        task: String,
        status: String,
        completion: Value,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    NoCompanion,
    Busy,
    InvalidIdentity,
}

fn companion_key(id: &str) -> bool {
    !matches!(id, "" | "__proto__" | "constructor" | "prototype")
}

fn task_key(id: &str) -> bool {
    !matches!(id, "" | "." | "..")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn status_code(status: &str) -> &'static str {
    match status.to_ascii_uppercase().as_str() {
        "IN_PROGRESS" | "INPROGRESS" => "IN_PROGRESS",
        "COMPLETED" | "COMPLETE" => "COMPLETED",
        "CANCELLED" | "CANCELED" => "CANCELLED",
        _ => "PENDING",
    }
}

enum Operation {
    Fetch(String),
    Add,
    Edit(String),
    Cancel(String),
    Mark(String),
    Refresh {
        companion: String,
        saved: Option<Record>,
    },
}

pub struct Request {
    owner: Rc<()>,
    operation: Operation,
    body: Option<Value>,
    scope: Option<Scope>,
    companion: Option<String>,
    tag: Rc<()>,
}

impl Request {
    pub fn method(&self) -> &'static str {
        match self.operation {
            Operation::Edit(_) => "PATCH",
            Operation::Cancel(_) => "DELETE",
            _ => "POST",
        }
    }

    pub fn path(&self) -> String {
        let suffix = match &self.operation {
            Operation::Add => "",
            Operation::Fetch(_) | Operation::Refresh { .. } => "task",
            Operation::Mark(id) => return format!("/v1/task/mobile/{id}/status"),
            Operation::Edit(id) | Operation::Cancel(id) => id,
        };
        format!("/v1/task/mobile/{suffix}")
    }

    pub fn body(&self) -> Option<&Value> {
        self.body.as_ref()
    }
    pub fn scope(&self) -> Option<Scope> {
        self.scope
    }
}

pub enum Outcome {
    Discarded,
    Failed(String),
    Fetched,
    Saved(Option<Record>),
    Refresh(Request),
}

#[derive(Default)]
pub struct Progress {
    pub hydrated: bool,
    pub failed: Option<String>,
    pub loaded_at: Option<i64>,
    active: Option<Rc<()>>,
}

impl Progress {
    pub fn has_request(&self) -> bool {
        self.active.is_some()
    }
}

#[derive(Default)]
pub struct Collection {
    tools: Vec<preview::Definition>,
    owner: Rc<()>,
    items: Vec<Record>,
    progress: BTreeMap<String, Progress>,
    loading: bool,
    error: Option<String>,
}

impl Collection {
    pub fn items(&self) -> &[Record] {
        &self.items
    }
    pub fn cards(&self) -> Option<Vec<Item<'_>>> {
        self.items
            .iter()
            .enumerate()
            .map(|(i, r)| r.item(i as u64))
            .collect()
    }
    pub fn progress(&self) -> &BTreeMap<String, Progress> {
        &self.progress
    }
    pub fn loads(&self) -> Vec<Load<'_>> {
        self.progress
            .iter()
            .map(|(id, p)| Load {
                companion: Id(id),
                hydrated: p.hydrated,
                failure: p.failed.as_deref(),
                loaded_at: p.loaded_at.map(|v| v as f64),
            })
            .collect()
    }
    pub fn loading(&self) -> bool {
        self.loading
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    pub fn clear_error(&mut self) {
        self.error = None;
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    /// A loading gap keeps the same account's list but retires outstanding replies.
    pub(crate) fn remount(&mut self) {
        self.owner = Rc::new(());
        self.loading = false;
        for value in self.progress.values_mut() {
            value.active = None;
        }
    }

    pub fn rehydrate(&mut self) {
        self.loading = false;
        self.error = None;
        for value in self.progress.values_mut() {
            value.hydrated = false;
        }
    }
    pub fn set_calendar_event(&mut self, task: &str, event: Option<&str>) {
        if let Some(record) = self.find(task) {
            record.0.insert("calendarEventId".into(), json!(event));
        }
    }
    fn find(&mut self, task: &str) -> Option<&mut Record> {
        self.items.iter_mut().find(|r| r.0["id"] == task)
    }

    fn request(&self, operation: Operation, body: Option<Value>) -> Request {
        Request {
            owner: self.owner.clone(),
            operation,
            body,
            scope: None,
            companion: None,
            tag: Rc::new(()),
        }
    }

    pub fn start(&mut self, action: Action) -> Result<Request, Refused> {
        let req = match action {
            Action::Fetch { companion } => {
                if companion.is_empty() {
                    return Err(Refused::NoCompanion);
                }
                if self.loading {
                    return Err(Refused::Busy);
                }
                if !companion_key(&companion) {
                    return Err(Refused::InvalidIdentity);
                }
                let body = json!({"patientId":companion});
                let req = self.request(Operation::Fetch(companion.clone()), Some(body));
                let progress = self.progress.entry(companion).or_default();
                progress.failed = None;
                progress.active = Some(req.tag.clone());
                req
            }
            Action::Add { draft } => self.request(Operation::Add, Some(draft)),
            Action::Edit {
                task,
                updates,
                scope,
                companion,
            } => self.scoped(Operation::Edit(task), Some(updates), scope, companion),
            Action::Cancel {
                task,
                scope,
                companion,
            } => self.scoped(Operation::Cancel(task), None, scope, companion),
            Action::Mark {
                task,
                status,
                completion,
            } => {
                let mut body = json!({"status":status_code(&status)});
                if truthy(&completion) {
                    body["completion"] = completion;
                }
                self.request(Operation::Mark(task), Some(body))
            }
        };
        if let Operation::Edit(id) | Operation::Cancel(id) | Operation::Mark(id) = &req.operation
            && !task_key(id)
        {
            return Err(Refused::InvalidIdentity);
        }
        if req
            .companion
            .as_deref()
            .is_some_and(|id| !companion_key(id))
        {
            return Err(Refused::InvalidIdentity);
        }
        self.loading = true;
        self.error = None;
        Ok(req)
    }

    fn scoped(
        &self,
        op: Operation,
        body: Option<Value>,
        scope: Scope,
        companion: Option<String>,
    ) -> Request {
        Request {
            scope: Some(scope),
            companion: companion.filter(|c| !c.is_empty()),
            ..self.request(op, body)
        }
    }

    fn failure(&mut self, op: &Operation, tag: &Rc<()>, message: &str) -> Outcome {
        self.error = Some(message.to_owned());
        if let Operation::Fetch(key) = op {
            let state = self.progress.entry(key.clone()).or_default();
            if state
                .active
                .as_ref()
                .map_or(!state.hydrated, |a| Rc::ptr_eq(a, tag))
            {
                state.failed = Some(
                    if message.is_empty() {
                        "Failed to load"
                    } else {
                        message
                    }
                    .to_owned(),
                );
            }
        }
        Outcome::Failed(message.to_owned())
    }

    fn replace(&mut self, key: String, tag: &Rc<()>, rows: Vec<Record>, now: i64) {
        self.items.retain(|row| row.0["companionId"] != key);
        self.items.extend(rows);
        let state = self.progress.entry(key).or_default();
        state.hydrated = true;
        state.failed = None;
        state.loaded_at = Some(now);
        if state.active.as_ref().is_some_and(|a| Rc::ptr_eq(a, tag)) {
            state.active = None;
        }
    }

    /// The delivery callback observes the same reducer boundaries as the caller.
    /// A failed refresh never turns a confirmed edit into a second write.
    pub fn settle(
        &mut self,
        request: Request,
        result: Result<&Value, &str>,
        host: &impl Host,
        deliver: &mut dyn FnMut(&Self),
    ) -> Outcome {
        if !Rc::ptr_eq(&self.owner, &request.owner) {
            return Outcome::Discarded;
        }
        let Request {
            operation,
            scope,
            companion,
            tag,
            ..
        } = request;
        let outcome = match (operation, result) {
            (Operation::Refresh { companion, saved }, result) => {
                if let Ok(rows) = result.and_then(|data| records(data, &companion, host)) {
                    self.replace(companion, &tag, rows, host.now().unix_ms());
                    self.loading = false;
                    deliver(self);
                }
                Outcome::Saved(saved)
            }
            (op, Err(message)) => self.failure(&op, &tag, message),
            (ref op @ Operation::Fetch(ref key), Ok(data)) => match records(data, key, host) {
                Ok(rows) => {
                    self.replace(key.clone(), &tag, rows, host.now().unix_ms());
                    Outcome::Fetched
                }
                Err(message) => self.failure(op, &tag, message),
            },
            (Operation::Add, Ok(data)) => {
                let row = map(data, host);
                if let Some(key) = row.0["companionId"].as_str().filter(|s| companion_key(s)) {
                    self.progress.entry(key.into()).or_default().hydrated = true;
                }
                self.items.push(Record(row.0.clone()));
                Outcome::Saved(Some(row))
            }
            (Operation::Edit(id), Ok(data)) => {
                self.written(id, scope, companion, Some(map(data, host)))
            }
            (Operation::Mark(id), Ok(data)) => {
                let row = data.get("task").filter(|v| !v.is_null()).unwrap_or(data);
                self.written(id, None, None, Some(map(row, host)))
            }
            (Operation::Cancel(id), Ok(_)) => self.written(id, scope, companion, None),
        };
        if !matches!(outcome, Outcome::Refresh(_)) {
            self.loading = false;
            deliver(self)
        }
        outcome
    }

    fn written(
        &mut self,
        task: String,
        scope: Option<Scope>,
        companion: Option<String>,
        record: Option<Record>,
    ) -> Outcome {
        if matches!(scope, Some(Scope::All | Scope::ThisAndFollowing)) {
            if let Some(companion) = companion {
                let body = json!({"patientId":companion});
                return Outcome::Refresh(self.request(
                    Operation::Refresh {
                        companion,
                        saved: record,
                    },
                    Some(body),
                ));
            }
        } else if let Some(old) = self.find(&task) {
            if let Some(row) = &record {
                if row.0["id"] == task && old.0["companionId"] == row.0["companionId"] {
                    old.0.clone_from(&row.0);
                }
            } else {
                old.0.insert("status".into(), json!("CANCELLED"));
            }
        }
        Outcome::Saved(record)
    }
}

fn records(data: &Value, key: &str, host: &impl Host) -> Result<Vec<Record>, &'static str> {
    data.as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            let record = map(row, host);
            if record.0["companionId"] != key || record.item(0).is_none() {
                Err("Invalid task response")
            } else {
                Ok(record)
            }
        })
        .collect()
}
