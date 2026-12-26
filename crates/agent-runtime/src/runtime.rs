use super::*;
use Code::*;
use std::{collections::HashMap, sync::Mutex};

pub struct Context {
    pub organisation_id: String,
    pub actor_id: String,
    pub permissions: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Checkpoint {
    pub run_id: String,
    pub workflow_id: String,
    pub input: Value,
    pub sources: Vec<Source>,
    pub completed_steps: Vec<String>,
}
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub run_id: String,
    pub workflow_id: String,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Briefing>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<Code>,
}
pub struct ToolResult {
    pub data: Value,
    pub sources: Vec<Source>,
}

/// Implementations must scope load, refresh and reads to the current actor
/// and organisation. Authorize the actual appointment in each tool handler.
/// IDs must be unique and timestamps UTC ISO-8601.
pub trait Product: Send + Sync {
    fn new_run_id(&self) -> String;
    fn now(&self) -> String;
    fn record(&self, event: Value);
    fn load(&self, id: &str, ctx: &Context) -> Result<Option<Checkpoint>>;
    fn save(&self, cp: &Checkpoint, ctx: &Context) -> Result<()>;
    fn refresh(&self, input: &Value, ctx: &Context) -> Result<Vec<Source>>;
    fn has_handler(&self, name: &str) -> bool;
    fn read(
        &self,
        name: &str,
        input: &Value,
        ctx: &Context,
    ) -> std::result::Result<ToolResult, ToolError>;
}
#[derive(Default)]
struct State {
    session: Option<String>,
    cancelled: bool,
    running: bool,
}
pub struct Runtime<P> {
    product: P,
    provider: Box<dyn Provider>,
    calls: usize,
    cost: Option<f64>,
    runs: Mutex<HashMap<String, State>>,
}
impl<P: Product> Runtime<P> {
    pub fn new(config: Config, product: P, transport: impl Transport + 'static) -> Result<Self> {
        Self::with_registry(config, product, |c| default_provider(c, transport))
    }

    pub fn with_registry(
        config: Config,
        product: P,
        registry: impl FnOnce(&Config) -> Result<Box<dyn Provider>>,
    ) -> Result<Self> {
        let provider = select(&config, registry)?;
        Ok(Self {
            product,
            provider,
            calls: config.max_tool_calls,
            cost: config.max_cost_usd,
            runs: Mutex::default(),
        })
    }

    pub fn start(&self, input: Value, ctx: &Context) -> Result<Record> {
        let cp = Checkpoint {
            run_id: self.product.new_run_id(),
            workflow_id: WORKFLOW.into(),
            input,
            sources: vec![],
            completed_steps: vec![],
        };
        self.execute(cp, false, ctx)
    }
    pub fn resume(&self, id: &str, ctx: &Context) -> Result<Record> {
        let mut cp = self
            .product
            .load(id, ctx)?
            .filter(|c| c.run_id == id && c.workflow_id == WORKFLOW)
            .ok_or(UnknownRun)?;
        cp.sources = self.product.refresh(&cp.input, ctx)?;
        self.execute(cp, true, ctx)
    }
    pub fn cancel(&self, id: &str) -> Result<()> {
        let session = {
            let mut runs = self.runs.lock().unwrap();
            let state = runs.get_mut(id).ok_or(UnknownRun)?;
            state.cancelled = true;
            state.session.clone()
        };
        if let Some(id) = session
            && self.provider.supports().contains(&"cancellation")
        {
            self.provider.cancel(&id)?;
        }
        Ok(())
    }

    fn execute(&self, cp: Checkpoint, restart: bool, ctx: &Context) -> Result<Record> {
        let id = cp.run_id.clone();
        let session = {
            let mut runs = self.runs.lock().unwrap();
            if !restart && runs.contains_key(&id) {
                return Err(ConfigurationInvalid.into());
            }
            let state = runs.entry(id.clone()).or_default();
            if state.running {
                return Err(ConfigurationInvalid.into());
            }
            state.running = true;
            state.cancelled = false;
            state
                .session
                .clone()
                .filter(|_| self.provider.supports().contains(&"provider-resume"))
        };
        let mut attempt = Attempt {
            runtime: self,
            cp,
            ctx,
            calls: 0,
            over: false,
        };
        let result = attempt.run(restart, session.as_deref());
        self.runs.lock().unwrap().get_mut(&id).unwrap().running = false;
        result
    }
}

struct Attempt<'a, P> {
    runtime: &'a Runtime<P>,
    cp: Checkpoint,
    ctx: &'a Context,
    calls: usize,
    over: bool,
}
impl<P: Product> Attempt<'_, P> {
    fn emit(&self, kind: &str, mut event: Value) {
        event["type"] = json!(kind);
        event["runId"] = json!(self.cp.run_id);
        event["at"] = json!(self.runtime.product.now());
        self.runtime.product.record(event)
    }

    fn run(&mut self, restart: bool, session: Option<&str>) -> Result<Record> {
        let rt = self.runtime;
        if restart {
            rt.product.save(&self.cp, self.ctx)?;
            self.emit("step", json!({"step":"sources-refreshed"}))
        } else {
            self.emit("run-started", json!({}))
        }
        // Borrowing the hooks for this call prevents progress after termination.
        let outcome = rt.provider.run(&self.cp.clone(), restart, session, self);
        let checked = outcome.and_then(|o| {
            if self.over {
                return Err(BudgetExceeded.into());
            }
            if self.stopped() {
                return Err(Cancelled.into());
            }
            if let (Some(limit), Some(cost)) = (rt.cost, o.usage.and_then(|u| u.cost_usd))
                && cost > limit
            {
                return Err(BudgetExceeded.into());
            }
            validate(o.output.ok_or(MalformedOutput)?)
        });
        // A failed completion write follows the same failure-checkpoint path
        // as a provider error. Never report completion before durable save.
        let checked = checked.and_then(|briefing| {
            rt.product.save(&self.cp, self.ctx)?;
            Ok(briefing)
        });
        if checked.is_err() {
            rt.product.save(&self.cp, self.ctx)?;
        }
        let (status, result, error_code) = match checked {
            Ok(briefing) => {
                self.emit("run-completed", json!({}));
                ("completed", Some(briefing), None)
            }
            Err(e) if e.code == Cancelled && !self.over => {
                self.emit("run-cancelled", json!({}));
                ("cancelled", None, Some(Cancelled))
            }
            Err(e) => {
                let code = if self.over && e.code == Cancelled {
                    BudgetExceeded
                } else {
                    e.code
                };
                self.emit("run-failed", json!({"code":code}));
                ("failed", None, Some(code))
            }
        };
        Ok(Record {
            run_id: self.cp.run_id.clone(),
            workflow_id: WORKFLOW.into(),
            status,
            result,
            error_code,
        })
    }
}
impl<P: Product> Hooks for Attempt<'_, P> {
    fn session(&mut self, id: &str) {
        let mut runs = self.runtime.runs.lock().unwrap();
        let state = runs.get_mut(&self.cp.run_id).unwrap();
        state.session.get_or_insert_with(|| id.to_owned());
    }
    fn progress(&mut self, step: &str) {
        self.cp.completed_steps.push(step.into());
        self.emit("step", json!({"step":step}))
    }
    fn stopped(&self) -> bool {
        self.over || self.runtime.runs.lock().unwrap()[&self.cp.run_id].cancelled
    }
    fn call(&mut self, name: &str, input: &Value) -> std::result::Result<Value, ToolError> {
        if self.runtime.runs.lock().unwrap()[&self.cp.run_id].cancelled {
            return Err(ToolError::Runtime(Cancelled));
        }
        let host = &self.runtime.product;
        let denied = if self.calls >= self.runtime.calls {
            self.over = true;
            Some(BudgetExceeded)
        } else if !TOOLS.iter().any(|t| {
            t.name == name
                && host.has_handler(name)
                && self.ctx.permissions.iter().any(|p| p == t.permission)
        }) {
            Some(PermissionDenied)
        } else {
            None
        };
        self.emit(
            "tool-call",
            json!({"tool":name,"decision":if denied.is_some(){"denied"}else{"allowed"}}),
        );
        if let Some(code) = denied {
            return Err(ToolError::Runtime(code));
        }
        self.calls += 1;
        let result = host.read(name, input, self.ctx)?;
        self.cp.sources.extend(result.sources);
        Ok(result.data)
    }
}
