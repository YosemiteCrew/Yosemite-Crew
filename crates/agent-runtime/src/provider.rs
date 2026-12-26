use super::*;
use Code::*;
use url::Url;
pub const MANAGED: &str = "managed-session";
pub const MODEL: &str = "model-tool";
const TURNS: usize = 12;

pub struct Config {
    pub provider: String,
    pub base_url: String,
    pub model: String,
    pub required: Vec<String>,
    pub data_egress_acknowledged: bool,
    pub max_tool_calls: usize,
    pub max_cost_usd: Option<f64>,
}
impl Config {
    pub fn validate(&self) -> Result<()> {
        let url = Url::parse(&self.base_url).map_err(|_| ConfigurationInvalid)?;
        if blank(&self.provider)
            || blank(&self.model)
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !self.data_egress_acknowledged
            || self.max_tool_calls == 0
            || !(url.scheme() == "https"
                || (url.scheme() == "http" && url.host_str() == Some("localhost")))
        {
            return Err(ConfigurationInvalid.into());
        }
        Ok(())
    }
}

/// Resolve per request. The transport owns serialization and status handling.
/// Do not log headers or forward them to another origin on redirect.
pub trait Transport: Send + Sync {
    fn credential(&self) -> Result<String>;
    fn send(&self, request: Request) -> Result<Value>;
}
pub struct Request {
    pub method: &'static str,
    pub path: String,
    pub headers: Value,
    pub body: Option<Value>,
}
pub fn transport_error(status: Option<u16>) -> Error {
    match status {
        Some(401) => CredentialExpired,
        Some(403) => CredentialRevoked,
        _ => ProviderUnavailable,
    }
    .into()
}

pub trait Hooks {
    fn session(&mut self, id: &str);
    fn progress(&mut self, step: &str);
    fn stopped(&self) -> bool;
    fn call(&mut self, name: &str, input: &Value) -> std::result::Result<Value, ToolError>;
}
pub enum ToolError {
    Runtime(Code),
    Failed,
}
impl ToolError {
    fn label(self) -> Value {
        match self {
            Self::Runtime(code) => json!(code),
            Self::Failed => json!("tool-failed"),
        }
    }
}
pub struct Outcome {
    pub output: Option<Value>,
    pub usage: Option<Usage>,
}

/// An empty report is distinct from a missing report.
#[derive(Debug, PartialEq)]
pub struct Usage {
    pub input_units: Option<f64>,
    pub output_units: Option<f64>,
    pub cost_usd: Option<f64>,
}
pub trait Provider: Send + Sync {
    fn name(&self) -> &str;
    fn supports(&self) -> &[&str];
    /// A private session is supplied only for native resume. Other providers
    /// restart from the product's refreshed checkpoint.
    fn run(
        &self,
        checkpoint: &Checkpoint,
        restart: bool,
        session: Option<&str>,
        hooks: &mut dyn Hooks,
    ) -> Result<Outcome>;
    fn cancel(&self, session: &str) -> Result<()>;
}
pub fn missing_capabilities(provider: &dyn Provider, required: &[String]) -> Vec<String> {
    required
        .iter()
        .filter(|s| !provider.supports().contains(&s.as_str()))
        .cloned()
        .collect()
}

struct Adapter<T> {
    managed: bool,
    base: Url,
    model: String,
    transport: T,
}
/// Build the configured wire adapter without resolving a credential.
pub fn create_provider(
    config: &Config,
    transport: impl Transport + 'static,
) -> Result<Box<dyn Provider>> {
    select(config, |config| default_provider(config, transport))
}

pub(crate) fn select(
    config: &Config,
    registry: impl FnOnce(&Config) -> Result<Box<dyn Provider>>,
) -> Result<Box<dyn Provider>> {
    config.validate()?;
    let provider = registry(config)?;
    if !missing_capabilities(provider.as_ref(), &config.required).is_empty() {
        return Err(CapabilityUnsupported.into());
    }
    Ok(provider)
}

pub(crate) fn default_provider(
    config: &Config,
    transport: impl Transport + 'static,
) -> Result<Box<dyn Provider>> {
    let managed = match config.provider.as_str() {
        MANAGED => true,
        MODEL => false,
        _ => return Err(ConfigurationInvalid.into()),
    };
    Ok(Box::new(Adapter {
        managed,
        base: Url::parse(&config.base_url).map_err(|_| ConfigurationInvalid)?,
        model: config.model.clone(),
        transport,
    }))
}

fn text(v: &Value) -> Result<&str> {
    Ok(v.as_str().ok_or(MalformedOutput)?)
}
fn tool(hooks: &mut dyn Hooks, name: &str, fields: &Value) -> std::result::Result<Value, Value> {
    hooks.progress(&format!("tool:{name}"));
    let empty = json!({});
    hooks
        .call(name, if fields.is_object() { fields } else { &empty })
        .map_err(ToolError::label)
}
impl<T: Transport> Adapter<T> {
    // URL segments escape literal percent, separators and non-ASCII bytes.
    // Dot segments would instead be interpreted as navigation by URL parsers.
    fn endpoint(&self, segments: &[&str]) -> Result<Url> {
        let mut endpoint = self.base.clone();
        if segments
            .iter()
            .any(|s| matches!(*s, "" | "." | "..") || s.chars().any(char::is_control))
        {
            return Err(MalformedOutput.into());
        }
        endpoint
            .path_segments_mut()
            .map_err(|_| ConfigurationInvalid)?
            .pop_if_empty()
            .extend(segments);
        Ok(endpoint)
    }

    fn send(&self, path: &Url, body: Option<Value>) -> Result<Value> {
        let token = self.transport.credential()?;
        let headers = if self.managed {
            json!({"authorization":format!("Bearer {token}"),"content-type":"application/json"})
        } else {
            json!({"x-api-key":token,"accept":"application/json"})
        };
        self.transport.send(Request {
            method: if body.is_some() { "POST" } else { "DELETE" },
            path: path.to_string(),
            headers,
            body,
        })
    }

    fn managed(
        &self,
        cp: &Checkpoint,
        session: Option<&str>,
        hooks: &mut dyn Hooks,
    ) -> Result<Outcome> {
        let (id, mut payload) = if let Some(id) = session {
            (id.to_owned(), json!({"resume":true,"input":cp.input}))
        } else {
            let tools = TOOLS.map(|t| {
                json!({
                    "name": t.name, "description": t.description,
                    "parameters": {"appointmentId":"string"}
                })
            });
            let body = json!({
                "model": self.model, "workflow": WORKFLOW,
                "instructions": INSTRUCTIONS, "tools": tools
            });
            let created = self.send(&self.endpoint(&["v1", "sessions"])?, Some(body))?;
            (
                text(&created["session_id"])?.to_owned(),
                json!({"input":cp.input}),
            )
        };
        let path = self.endpoint(&["v1", "sessions", &id, "advance"])?;
        hooks.session(&id);
        for _ in 0..TURNS {
            if hooks.stopped() {
                return Err(Cancelled.into());
            }
            let r = self.send(&path, Some(payload))?;
            match text(&r["status"])? {
                "in_progress" => {
                    hooks.progress(r["note"].as_str().unwrap_or("working"));
                    payload = json!({});
                }
                "requires_action" => {
                    // Validate the entire batch before the first tool can have side effects.
                    let actions = r["required_actions"]
                        .as_array()
                        .ok_or(MalformedOutput)?
                        .iter()
                        .map(|a| Ok((text(&a["call_id"])?, text(&a["tool"])?, &a["arguments"])))
                        .collect::<Result<Vec<_>>>()?;
                    let mut results = Vec::new();
                    for (id, name, args) in actions {
                        results.push(match tool(hooks, name, args) {
                            Ok(out) => json!({"call_id":id,"output":out}),
                            Err(e) => json!({"call_id":id,"error":e}),
                        });
                    }
                    payload = json!({"tool_results":results});
                }
                "completed" => {
                    let u = &r["usage"];
                    return Ok(Outcome {
                        output: r.get("output").cloned(),
                        usage: u.is_object().then(|| Usage {
                            input_units: u["input_tokens"].as_f64(),
                            output_units: u["output_tokens"].as_f64(),
                            cost_usd: u["cost_usd"].as_f64(),
                        }),
                    });
                }
                "failed" => {
                    return Err(match r["error"]["code"].as_str() {
                        Some("expired_token") => CredentialExpired,
                        Some("revoked_token") => CredentialRevoked,
                        _ => ProviderUnavailable,
                    }
                    .into());
                }
                _ => return Err(MalformedOutput.into()),
            }
        }
        Err(ProviderUnavailable.into())
    }

    fn generate(&self, cp: &Checkpoint, restart: bool, hooks: &mut dyn Hooks) -> Result<Outcome> {
        let mut transcript = Vec::new();
        if restart {
            transcript.push(
                json!({"from":"product","text":format!("resumed:{}",cp.completed_steps.join(","))}),
            );
        }
        let catalog = TOOLS.map(
            |t| json!({"id":t.name,"summary":t.description,"fields":{"appointmentId":"string"}}),
        );
        for _ in 0..TURNS {
            if hooks.stopped() {
                return Err(Cancelled.into());
            }
            let body = json!({
                "model": self.model, "system": INSTRUCTIONS, "workflow": WORKFLOW,
                "subject": cp.input, "transcript": transcript, "tool_catalog": catalog
            });
            let r = self.send(&self.endpoint(&["generate"])?, Some(body))?;
            let c = &r["completion"];
            match text(&c["kind"])? {
                "tool_request" => {
                    let name = text(&c["tool_id"])?;
                    let line = match tool(hooks, name, &c["fields"]) {
                        Ok(out) => format!("{name}={out}"),
                        Err(e) => format!("{name}!{}", text(&e)?),
                    };
                    transcript.push(json!({"from":"product","text":line}));
                }
                "final" => {
                    return Ok(Outcome {
                        output: c.get("document").cloned(),
                        usage: r["spend"].is_object().then(|| Usage {
                            input_units: None,
                            output_units: r["spend"]["units"].as_f64(),
                            cost_usd: r["spend"]["usd"].as_f64(),
                        }),
                    });
                }
                "refusal" => {
                    return Err(Error {
                        code: ProviderUnavailable,
                        retryable: false,
                    });
                }
                _ => return Err(MalformedOutput.into()),
            }
        }
        Err(ProviderUnavailable.into())
    }
}
impl<T: Transport> Provider for Adapter<T> {
    fn name(&self) -> &str {
        if self.managed { MANAGED } else { MODEL }
    }
    fn supports(&self) -> &[&str] {
        if self.managed {
            &[
                "cancellation",
                "progress-events",
                "provider-resume",
                "structured-output",
                "tool-calls",
            ]
        } else {
            &[
                "cancellation",
                "progress-events",
                "structured-output",
                "tool-calls",
            ]
        }
    }
    fn run(
        &self,
        cp: &Checkpoint,
        restart: bool,
        session: Option<&str>,
        hooks: &mut dyn Hooks,
    ) -> Result<Outcome> {
        if self.managed {
            self.managed(cp, session, hooks)
        } else {
            self.generate(cp, restart, hooks)
        }
    }
    fn cancel(&self, id: &str) -> Result<()> {
        if self.managed {
            self.send(&self.endpoint(&["v1", "sessions", id])?, None)?;
        }
        Ok(())
    }
}
