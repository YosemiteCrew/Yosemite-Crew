//! Read the most recent responses for the selected companion's task.

mod answers;
pub mod assessment;

use super::{Collection, Host, Value, companion_key, task_key};
use answers::Responses;
use serde::Deserialize;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

const TOOLS: &str = "/v1/observation-tools/mobile/tools";
pub const HEADER: &str = "Observational tool";
pub const LOADING: &str = "Loading submission...";
pub const FAILURE: &str = "Unable to load submission. Please try again.";
pub const SECTION: &str = "Responses";
pub const EMPTY: &str = "No responses available.";

pub trait Source: Host {
    /// Read in the current account and return the original body in wire order.
    /// The active filter applies only to catalogue requests.
    fn get(&self, path: &str, only_active: bool) -> impl Future<Output = Option<String>>;
}

pub struct Overview {
    id: &'static str,
    name: &'static str,
    fallback: &'static str,
    pub title: &'static str,
    pub paragraph: &'static str,
    pub instructions: &'static str,
    pub attribution: &'static str,
}

const OVERVIEWS: &[Overview] = &[
    Overview {
        id: "feline-grimace-scale",
        name: "Feline Grimace Scale",
        fallback: "Feline grimace scale",
        title: "What is Feline Grimace Scale?",
        paragraph: "Improving feline health and welfare",
        instructions: "Observe the cat awake and undisturbed from a distance for 30 seconds and then score each FGS action unit.",
        attribution: "Feline Grimace Scale © Université de Montréal",
    },
    Overview {
        id: "canine-acute-pain-scale",
        name: "Canine Acute Pain Scale",
        fallback: "Canine acute pain scale",
        title: "What is Canine acute pain scale?",
        paragraph: "The Canine Acute Pain Scale is a veterinary tool used to evaluate short-term pain in dogs by observing their behavior, body posture, facial expressions, and reactions to touch. It assigns scores based on how comfortable or restless a dog appears at rest, their interest in surroundings, their response to palpation of a wound or surgical site, and the degree of body tension. Each category is rated on a scale, typically from 0 (no pain) to 4 (severe pain), and the scores are combined to determine the overall pain level.",
        instructions: "Observe your dog's behaviour and relations. Check all that apply for each pain score level.",
        attribution: "Canine acute pain scale © Colorado State University",
    },
    Overview {
        id: "equine-grimace-scale",
        name: "Equine Grimace Scale",
        fallback: "Equine Grimace Scale",
        title: "What is Equine Grimace Scale?",
        paragraph: "The Equine Grimace Scale (EGS) is a pain assessment tool developed to recognize and score facial expressions in horses that indicate discomfort or pain. It focuses on subtle changes in facial features such as ear position, orbital tightening (squinting of the eyes), tension above the eyes, nostril shape, and mouth strain. Each feature is scored to create an overall pain score that helps caregivers and veterinarians identify whether a horse is experiencing mild, moderate, or severe pain.",
        instructions: "Pay attention to your horse's behavior and interactions. For each pain score level, check all that apply.",
        attribution: "The Equine Grimace Scale (HGS) is based on research by Dalla Costa, E., Minero, M., Lebelt, D., Stucke, D., Canali, E., & Leach, M.C. (2014). Development of the Horse Grimace Scale (HGS) as a Pain Assessment Tool in Horses. PLOS ONE, 9(3): e92281.",
    },
];

fn normalize(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

fn overview(id: &str, name: &str) -> Option<&'static Overview> {
    OVERVIEWS.iter().find(|item| item.id == id).or_else(|| {
        let token = normalize(name);
        OVERVIEWS.iter().find(|item| normalize(item.name) == token)
    })
}

pub(super) struct Definition {
    id: String,
    name: Option<String>,
    labels: BTreeMap<String, String>,
    description: Option<String>,
    fields: Rc<[Value]>,
    active: bool,
}

fn read_definition(raw: &Value, id: &str) -> Definition {
    let labels = raw["fields"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|field| {
            let key = field["key"].as_str()?;
            Some((key.into(), field["label"].as_str().unwrap_or(key).into()))
        })
        .collect();
    Definition {
        id: id.into(),
        name: raw["name"].as_str().map(String::from),
        labels,
        description: raw["description"].as_str().map(String::from),
        fields: raw["fields"]
            .as_array()
            .map_or_else(Rc::default, |v| Rc::from(v.as_slice())),
        active: raw["isActive"] != false,
    }
}

/// Load the active catalogue for this account, discarding a late response
/// if the user signed out during the read.
pub async fn load_active(tasks: &RefCell<Collection>, source: &impl Source) {
    let owner = tasks.borrow().owner.clone();
    let Some(tools) = source
        .get(TOOLS, true)
        .await
        .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
    else {
        return;
    };
    let mut tasks = tasks.borrow_mut();
    if Rc::ptr_eq(&owner, &tasks.owner) {
        tasks.cache_observation_tools(&tools);
    }
}

impl Collection {
    fn remember_tool(&mut self, tool: Definition) {
        if let Some(stored) = self.tools.iter_mut().find(|t| t.id == tool.id) {
            *stored = tool;
        } else {
            self.tools.push(tool);
        }
    }

    fn cache_observation_tools(&mut self, tools: &[Value]) {
        for raw in tools {
            if let Some(id) = super::super::first(raw, &["_id", "id", "toolId", "key", "name"])
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                self.remember_tool(read_definition(raw, id));
            }
        }
    }

    fn definition(&self, key: &str) -> Option<&Definition> {
        self.tools.iter().find(|tool| tool.id == key).or_else(|| {
            let by_name = |s: &str| {
                let token = normalize(s);
                self.tools.iter().find(|t| {
                    !token.is_empty()
                        && t.name
                            .as_deref()
                            .is_some_and(|name| normalize(name) == token)
                })
            };
            by_name(key).or_else(|| overview(key, key).and_then(|item| by_name(item.name)))
        })
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Submission {
    task_id: Option<String>,
    companion_id: Option<String>,
    tool_id: Option<String>,
    tool_name: Option<String>,
    name: Option<String>,
    summary: Option<String>,
    submitted_at: Option<String>,
    created_at: Option<String>,
    answers_preview: Option<Responses>,
    answers: Option<Responses>,
}

pub struct Row {
    pub key: String,
    pub label: String,
    pub value: String,
}

pub struct Record {
    pub title: String,
    pub subtitle: String,
    pub summary: Option<String>,
    pub overview: Option<&'static Overview>,
    pub rows: Vec<Row>,
}

pub enum State {
    Loading,
    Failed,
    Ready(Record),
}

fn subtitle(host: &impl Host, text: Option<&str>) -> String {
    const MONTHS: [&str; 12] = [
        "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
    ];
    let Some(instant) = text.and_then(|s| super::super::parse(host, s)) else {
        return "Assessment record".into();
    };
    let wall = host.local_clock(&instant);
    let date = wall.as_iso().split_once('T').expect("date with time").0;
    let (year, rest) = date.split_at(date.len() - 6);
    let year: i32 = year.parse().expect("year");
    let month: usize = rest[1..3].parse().expect("month");
    format!("Submitted on {}-{}-{year}", &rest[4..], MONTHS[month - 1])
}

#[derive(Clone)]
struct Binding<'a> {
    tasks: &'a RefCell<Collection>,
    owner: Rc<()>,
    task: String,
    companion: String,
}
impl<'a> Binding<'a> {
    fn open(tasks: &'a RefCell<Collection>, task: &str, companion: &str) -> Option<Self> {
        if !task_key(task) || !companion_key(companion) {
            return None;
        }
        let owner = tasks.borrow().owner.clone();
        let screen = Self {
            tasks,
            owner,
            task: task.into(),
            companion: companion.into(),
        };
        screen.current().then_some(screen)
    }

    fn current(&self) -> bool {
        let tasks = self.tasks.borrow();
        let mut rows = tasks.items.iter().filter(|r| r.0["id"] == self.task);
        Rc::ptr_eq(&self.owner, &tasks.owner)
            && rows
                .next()
                .is_some_and(|r| r.0["companionId"] == self.companion)
            && rows.next().is_none()
    }

    async fn load_definition(&self, source: &impl Source, key: &str) -> Option<String> {
        if key.is_empty() || self.tasks.borrow().definition(key).is_some() {
            return Some(key.into());
        }
        let mut id = key.to_owned();
        if !(key.len() == 24 && key.bytes().all(|b| b.is_ascii_hexdigit())) {
            load_active(self.tasks, source).await;
            if !self.current() {
                return None;
            }
            if let Some(def) = self.tasks.borrow().definition(key) {
                id.clone_from(&def.id)
            }
        }
        if task_key(&id) {
            let response = source.get(&format!("{TOOLS}/{id}"), false).await;
            if !self.current() {
                return None;
            }
            if let Some(item) = response.and_then(|s| serde_json::from_str::<Value>(&s).ok())
                && item.is_object()
                && super::super::first(&item, &["_id", "id"]).is_none_or(|v| v == &id)
            {
                self.tasks
                    .borrow_mut()
                    .remember_tool(read_definition(&item, &id));
            }
        }
        Some(id)
    }
}

pub struct Preview<'a> {
    target: Binding<'a>,
    tool: Option<String>,
    state: State,
}

impl<'a> Preview<'a> {
    pub fn open(
        tasks: &'a RefCell<Collection>,
        task: &str,
        companion: &str,
        tool: Option<&str>,
    ) -> Option<Self> {
        Some(Self {
            target: Binding::open(tasks, task, companion)?,
            tool: tool.map(String::from),
            state: State::Loading,
        })
    }
    /// A closed or replaced account must not keep showing the previous answers.
    pub fn state(&self) -> Option<&State> {
        self.target.current().then_some(&self.state)
    }

    /// Drop the screen and its pending read on back navigation.
    pub async fn load(&mut self, source: &impl Source) {
        if self.target.current() && matches!(self.state, State::Loading) {
            self.state = self.fetch(source).await.map_or(State::Failed, State::Ready);
        }
    }

    async fn fetch(&self, source: &impl Source) -> Option<Record> {
        let path = format!(
            "/v1/observation-tools/mobile/tasks/{}/preview",
            self.target.task
        );
        let body = source.get(&path, false).await?;
        let submission = serde_json::from_str::<Option<Submission>>(&body)
            .ok()?
            .unwrap_or_default();
        if !self.target.current()
            || submission
                .task_id
                .as_deref()
                .is_some_and(|s| s != self.target.task)
            || submission
                .companion_id
                .as_deref()
                .is_some_and(|s| s != self.target.companion)
        {
            return None;
        }
        let key = submission
            .tool_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(self.tool.as_deref())
            .unwrap_or_default();
        let id = self.target.load_definition(source, key).await?;
        if !self.target.current() {
            return None;
        }
        let tasks = self.target.tasks.borrow();
        let definition = tasks.definition(&id);
        let title = definition.and_then(|v| v.name.as_deref());
        let name = submission
            .tool_name
            .as_deref()
            .or(submission.name.as_deref());
        let tool = submission.tool_id.as_deref().unwrap_or_default();
        let fallback = self.tool.as_deref().unwrap_or(tool);
        let label = title
            .or(name)
            .or_else(|| tasks.definition(fallback).and_then(|v| v.name.as_deref()))
            .unwrap_or_else(|| {
                OVERVIEWS
                    .iter()
                    .find(|v| v.id == fallback)
                    .map_or(fallback, |v| v.fallback)
            });
        let rows = submission
            .answers_preview
            .or(submission.answers)
            .map(Responses::rows)
            .unwrap_or_default()
            .into_iter()
            .map(|(key, value)| {
                let label = definition
                    .and_then(|def| def.labels.get(&key))
                    .cloned()
                    .unwrap_or_else(|| key.replace('_', " "));
                Row { key, label, value }
            })
            .collect();
        Some(Record {
            title: label.into(),
            subtitle: subtitle(
                source,
                submission.submitted_at.or(submission.created_at).as_deref(),
            ),
            summary: submission.summary.filter(|s| !s.is_empty()),
            overview: overview(tool, name.or(title).unwrap_or_default()),
            rows,
        })
    }
}
