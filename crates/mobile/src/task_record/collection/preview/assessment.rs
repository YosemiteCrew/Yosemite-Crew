//! Complete a task's observational questionnaire and hand the confirmed
//! submission to the appointment form. Booking remains a separate action.

pub mod appointment;
mod providers;
mod scales;
mod steps;

use super::{
    Binding, Collection, Definition, Source, TOOLS, Value, load_active, normalize, task_key,
};
pub use providers::{Directory, Provider};
use serde_json::json;
use std::{cell::RefCell, rc::Rc};
pub use steps::{Choice, Step};

pub trait Submit: Source {
    /// Use the currently selected account and return only displayable errors.
    /// A transport interruption after dispatch has an unknown outcome.
    fn post(&self, path: &str, body: Value) -> impl Future<Output = Result<Value, Error>>;
    fn offers(&self, practice: &str, service: &str) -> bool;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Missing,
    NoSteps(String),
    Unavailable,
    SelectProvider,
    Incomplete,
    Rejected(String),
    Unconfirmed,
}

#[derive(PartialEq, Eq)]
pub enum Exit {
    Home,
    Back,
    Tasks,
}

pub fn discard(only_task_route: bool, can_go_back: bool) -> Exit {
    if only_task_route {
        Exit::Home
    } else if can_go_back {
        Exit::Back
    } else {
        Exit::Tasks
    }
}

fn confirms_companion(reply: &Value, companion: &str) -> bool {
    let patient = reply.get("patientId");
    let alias = reply.get("companionId");
    patient.or(alias).is_some_and(|v| v == companion) && alias.is_none_or(|v| v == companion)
}

pub struct Booking<'a> {
    target: Binding<'a>,
    link: Link,
    params: Value,
    dispatched: bool,
}
impl Booking<'_> {
    pub fn companion(&self) -> &str {
        &self.target.companion
    }

    pub fn params(&self) -> &Value {
        &self.params
    }
}

pub struct Content {
    pub header: String,
    pub title: String,
    pub paragraphs: Vec<String>,
    pub instructions: String,
    pub footer: String,
    pub empty_title: &'static str,
    pub empty_message: &'static str,
    pub steps: Vec<Step>,
    pub providers: Vec<Provider>,
}

impl Content {
    fn build(
        tool: &str,
        category: &str,
        creator: &str,
        definition: Option<&Definition>,
        directory: &Directory<'_>,
    ) -> Option<Self> {
        let name = definition.and_then(|d| d.name.as_deref());
        let local = scales::scale(tool, name.unwrap_or_default(), category);
        let info = local.map(|v| v.overview);
        let header = name.or_else(|| info.map(|v| v.name)).unwrap_or(tool);
        let description = definition.and_then(|d| d.description.as_deref());
        let questions = steps::steps(local, definition)?;
        if questions.is_empty() || definition.is_some_and(|d| !d.active) {
            return None;
        }
        let (empty_title, empty_message) = if local.is_some() {
            (
                "Not just yet!",
                "Right now, your medical team isn't handing out the observation tool — guess they're too busy managing your furry sidekick!",
            )
        } else {
            (
                "No providers found nearby",
                "We could not find any nearby providers for this observational tool yet. Please try again later.",
            )
        };
        let paragraphs = if let Some(scale) = local {
            std::iter::once(scale.overview.paragraph)
                .chain(scale.paragraphs.iter().copied())
                .map(str::to_owned)
                .collect()
        } else {
            vec![description.filter(|d|!d.is_empty()).unwrap_or("Answer a quick checklist to help your care team understand how your companion is doing today.").to_owned()]
        };
        Some(Self {
            header: header.into(),
            title: info.map_or(header, |v| v.title).into(),
            paragraphs,
            instructions: info
                .map_or_else(|| description.unwrap_or_default(), |v| v.instructions)
                .into(),
            footer: info.map_or("", |v| v.attribution).into(),
            empty_title,
            empty_message,
            steps: questions,
            providers: directory.entries(header, category, creator),
        })
    }
}

#[derive(Clone, PartialEq)]
struct Link {
    tool: String,
    creator: String,
}
impl Link {
    fn read(target: &Binding<'_>) -> Option<Self> {
        if !target.current() {
            return None;
        }
        let tasks = target.tasks.borrow();
        let fields = tasks
            .items
            .iter()
            .find(|r| r.fields()["id"] == target.task)?
            .fields();
        let details = fields.get("details")?;
        if details["taskType"] != "take-observational-tool" {
            return None;
        }
        let tool = details["toolType"].as_str()?;
        if !task_key(tool)
            || fields
                .get("observationToolId")
                .and_then(Value::as_str)
                .is_some_and(|v| v != tool)
        {
            return None;
        }
        let creator = fields
            .get("createdBy")
            .and_then(Value::as_str)
            .unwrap_or_default();
        Some(Self {
            tool: tool.into(),
            creator: creator.into(),
        })
    }
}

pub struct Assessment<'a> {
    target: Binding<'a>,
    link: Link,
    resolved: String,
    fields: Option<Rc<[Value]>>,
    category: String,
    content: Content,
    provider: Option<usize>,
    touched: bool,
    index: Option<usize>,
    answers: Vec<Option<usize>>,
    sent: bool,
}

impl<'a> Assessment<'a> {
    /// Drop the read when its screen closes.
    pub async fn load(
        tasks: &'a RefCell<Collection>,
        task: &str,
        companion: &str,
        category: &str,
        directory: &Directory<'_>,
        source: &impl Source,
    ) -> Result<Self, Error> {
        let target = Binding::open(tasks, task, companion).ok_or(Error::Missing)?;
        let link = Link::read(&target).ok_or(Error::Missing)?;
        let id = target
            .load_definition(source, &link.tool)
            .await
            .ok_or(Error::Unavailable)?;
        let store = tasks.borrow();
        let remote = store.definition(&id);
        let content = Content::build(&link.tool, category, &link.creator, remote, directory)
            .ok_or_else(|| {
                Error::NoSteps(
                    remote
                        .and_then(|d| d.name.as_ref())
                        .unwrap_or(&link.tool)
                        .clone(),
                )
            })?;
        let screen = Self {
            resolved: remote.map_or(&link.tool, |d| &d.id).clone(),
            fields: remote.map(|r| r.fields.clone()),
            target,
            link,
            category: category.into(),
            answers: vec![None; content.steps.len()],
            content,
            provider: None,
            touched: false,
            index: None,
            sent: false,
        };
        screen.current()?;
        Ok(screen)
    }

    fn current(&self) -> Result<(), Error> {
        let current = Link::read(&self.target).ok_or(Error::Unavailable)?;
        let tasks = self.target.tasks.borrow();
        let latest = tasks.definition(&self.resolved);
        if self.link.tool == current.tool
            && self.link.creator == current.creator
            && latest.is_none_or(|d| {
                d.active && d.name.as_ref().is_none_or(|s| s == &self.content.header)
            })
            && latest.map(|d| &d.fields) == self.fields.as_ref()
        {
            Ok(())
        } else {
            Err(Error::Unavailable)
        }
    }

    fn editable(&self) -> Result<(), Error> {
        self.current()?;
        if self.sent {
            Err(Error::Unconfirmed)
        } else {
            Ok(())
        }
    }

    pub fn content(&self) -> Option<&Content> {
        self.current().ok().map(|()| &self.content)
    }
    pub fn step(&self) -> Option<usize> {
        self.current().ok().and(self.index)
    }
    pub fn choice(&self) -> Option<usize> {
        self.answers[self.step()?]
    }
    pub fn complete(&self) -> bool {
        self.step()
            .is_some_and(|i| !self.content.steps[i].required || self.answers[i].is_some())
    }
    pub fn selected(&self) -> Option<usize> {
        self.current().ok()?;
        self.provider
            .or_else(|| (!self.touched && self.content.providers.len() == 1).then_some(0))
    }
    pub fn prompt(&self) -> bool {
        self.touched && self.selected().is_none()
    }

    pub fn refresh(&mut self, directory: &Directory<'_>) -> Result<(), Error> {
        self.editable()?;
        let rows = directory.entries(&self.content.header, &self.category, &self.link.creator);
        if let Some(position) = self.selected() {
            let previous = &self.content.providers[position];
            self.provider = rows.iter().position(|row| row.same(previous));
            if self.provider.is_none() {
                self.index = None;
                self.touched = true;
            }
        }
        self.content.providers = rows;
        Ok(())
    }

    pub fn choose_provider(&mut self, practice: &str, service: &str) -> Result<(), Error> {
        self.editable()?;
        if self.index.is_some() {
            return Err(Error::SelectProvider);
        }
        let index = self
            .content
            .providers
            .iter()
            .position(|v| v.matches(practice, service))
            .ok_or(Error::SelectProvider)?;
        self.touched = true;
        self.provider = (self.provider != Some(index)).then_some(index);
        Ok(())
    }

    pub fn answer(&mut self, question: &str, index: usize) -> Result<(), Error> {
        self.editable()?;
        let i = self.index.ok_or(Error::Incomplete)?;
        let step = &self.content.steps[i];
        if step.id != question || index >= step.choices.len() {
            return Err(Error::Incomplete);
        }
        self.answers[i] = Some(index);
        Ok(())
    }

    pub fn back(&mut self) -> Result<(), Error> {
        self.editable()?;
        self.index = self.index.ok_or(Error::Incomplete)?.checked_sub(1);
        Ok(())
    }

    pub fn advance(&mut self) -> Result<(), Error> {
        self.editable()?;
        if self.selected().is_none() {
            self.touched = true;
            return Err(Error::SelectProvider);
        }
        self.index = Some(match self.index {
            None => 0,
            Some(i) if self.complete() && i + 1 < self.content.steps.len() => i + 1,
            _ => return Err(Error::Incomplete),
        });
        Ok(())
    }

    fn submission(&self) -> Result<(Value, Value), Error> {
        if self.index != Some(self.content.steps.len() - 1) {
            return Err(Error::Incomplete);
        }
        let mut answers = json!({});
        let mut responses = json!({});
        for (i, step) in self.content.steps.iter().enumerate() {
            let Some(answer) = self.answers[i].map(|j| step.choices[j].id.as_str()) else {
                if step.required {
                    return Err(Error::Incomplete);
                }
                continue;
            };
            if (step.required && answer.is_empty()) || answers.get(&step.submission).is_some() {
                return Err(Error::Incomplete);
            }
            answers[&step.submission] = json!(answer);
            responses[&step.id] = json!([answer]);
        }
        Ok((answers, responses))
    }

    async fn destination(&self, source: &impl Submit) -> Result<String, Error> {
        let id = &self.link.tool;
        if id.len() == 24 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(id.clone());
        }
        let tasks = self.target.tasks;
        if tasks.borrow().definition(id).is_none() {
            load_active(tasks, source).await;
            self.current()?;
        }
        let store = tasks.borrow();
        let resolved = store.definition(id).map_or(id.as_str(), |v| v.id.as_str());
        if resolved != self.resolved || !task_key(resolved) {
            return Err(Error::Unavailable);
        }
        Ok(resolved.into())
    }

    /// Keep a single submission outstanding. Only a confirmed rejection
    /// allows another attempt. The caller selects the companion before opening
    /// the booking form with the returned parameters.
    pub async fn submit(&mut self, source: &impl Submit) -> Result<Booking<'a>, Error> {
        self.editable()?;
        let (answers, responses) = self.submission()?;
        let resolved = self.destination(source).await?;
        let provider =
            self.content.providers[self.selected().ok_or(Error::SelectProvider)?].fields();
        let practice = provider["businessId"]
            .as_str()
            .ok_or(Error::SelectProvider)?;
        let service = provider["serviceId"]
            .as_str()
            .ok_or(Error::SelectProvider)?;
        if !source.offers(practice, service) {
            return Err(Error::SelectProvider);
        }
        self.sent = true;
        let reply = source
            .post(
                &format!("{TOOLS}/{resolved}/submissions"),
                json!({
                    "companionId":self.target.companion,"taskId":self.target.task,"answers":answers
                }),
            )
            .await;
        self.current()?;
        if matches!(reply, Err(Error::Rejected(_))) {
            self.sent = false;
        }
        let result = reply?;
        let id = super::super::super::first(&result, &["_id", "id"])
            .and_then(Value::as_str)
            .filter(|s| task_key(s))
            .ok_or(Error::Unconfirmed)?;
        if result["taskId"] != self.target.task
            || result["toolId"] != resolved
            || result.get("id").is_some_and(|v| v != id)
            || !confirms_companion(&result, &self.target.companion)
            || !source.offers(practice, service)
        {
            return Err(Error::Unconfirmed);
        }
        let params = json!({
            "businessId":practice,"serviceId":service,
            "serviceName":provider["serviceName"],"serviceSpecialty":provider["serviceSpecialty"],
            "serviceSpecialtyId":provider["specialityId"],"appointmentType":"Observational Tool",
            "otContext":{"toolId":self.resolved,"provider":provider,"responses":responses,"submissionId":id}
        });
        Ok(Booking {
            target: self.target.clone(),
            link: self.link.clone(),
            dispatched: false,
            params,
        })
    }
}
