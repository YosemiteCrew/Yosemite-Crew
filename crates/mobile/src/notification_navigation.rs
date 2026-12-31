//! Notification navigation decisions only. All references belong to one
//! owner. The host must validate the current owner, session, access, link
//! and destination before any I/O. No request conveys authorization.
//! Deliver completions after the current call returns, in settlement order.

use std::rc::{Rc, Weak};

// Distinct, opaque host aliases. Deliberately no Debug for payloads or IDs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Notification(pub u64);
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ActionId(pub u64);
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Link(pub u64);
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RawParams(pub u64);
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct JsonValue(pub u64);
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Blob(pub u64);
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RouteName(pub u64);
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Record(pub u64);

/// None means nullish. An empty field still wins a nullish coalescing chain.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Text<T> {
    Empty,
    Value(T),
}

/// A borrowed projection. The record alias preserves the full normalized
/// record, including fields outside this projection, for serialization.
#[derive(Clone, Copy, Default)]
pub struct Data<'a> {
    pub record: Record,
    pub deep_link: Option<Text<Link>>,
    pub deeplink: Option<Text<Link>>,
    pub url: Option<Text<Link>>,
    pub navigation_id: Option<&'a str>,
    pub root: Option<&'a str>,
    pub tab: Option<&'a str>,
    pub screen: Option<&'a str>,
    pub params: Option<Text<RawParams>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Json {
    Null,
    Value(JsonValue),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Params {
    #[default]
    Undefined,
    Parsed(Json),
    /// The object with a single "value" property holding the source text.
    Wrapped {
        value: RawParams,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failed;

pub trait Codec {
    fn parse_params(&self, raw: RawParams) -> Result<Json, Failed>;
    fn serialize(&self, data: Data<'_>) -> Result<Blob, Failed>;
    fn parse_record(&self, stored: Blob) -> Result<Data<'_>, Failed>;
}

/// Owned only for the root's deferred slot. Links and parameters remain aliases.
#[derive(Default, PartialEq, Eq)]
pub struct Intent {
    pub deep_link: Option<Link>,
    pub root: Option<String>,
    pub tab: Option<String>,
    pub stack_screen: Option<String>,
    pub params: Params,
}

fn lookup(id: Option<&str>) -> Option<(&'static str, &'static str)> {
    Some(match id? {
        "notifications" => ("HomeStack", "Notifications"),
        "tasks" => ("Tasks", "TasksMain"),
        "task_detail" => ("Tasks", "TaskView"),
        "appointments" => ("Appointments", "MyAppointments"),
        "documents" => ("Documents", "DocumentsMain"),
        "home" => ("HomeStack", "Home"),
        _ => return None,
    })
}

fn truthy(value: Option<&str>) -> Option<&str> {
    value.filter(|s| !s.is_empty())
}

pub fn build(data: Data<'_>, codec: &impl Codec) -> Option<Intent> {
    let link = data.deep_link.or(data.deeplink).or(data.url);
    let inferred = lookup(data.navigation_id);
    let screen = data.screen.or(inferred.map(|(_, screen)| screen));
    let tab = data.tab.or(inferred.map(|(tab, _)| tab));
    let params = match data.params {
        Some(Text::Value(raw)) => match codec.parse_params(raw) {
            Ok(json) => Params::Parsed(json),
            Err(_) => Params::Wrapped { value: raw },
        },
        _ => Params::Undefined,
    };
    if let Some(Text::Value(link)) = link {
        return Some(Intent {
            deep_link: Some(link),
            params,
            ..Intent::default()
        });
    }
    if truthy(screen).is_none() && truthy(tab).is_none() {
        return None;
    }
    Some(Intent {
        deep_link: None,
        root: Some(data.root.unwrap_or("Main").to_owned()),
        tab: tab.map(str::to_owned),
        stack_screen: Some(screen.unwrap_or("Home").to_owned()),
        params,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TabParams<'a> {
    Direct(Params),
    Nested { screen: &'a str, params: Params },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Destination<'a> {
    /// navigate({name}) with no params.
    Root { name: &'a str },
    /// navigate("Main", {screen, params}).
    Main {
        screen: &'a str,
        params: TabParams<'a>,
    },
}

impl Intent {
    fn destination(&self) -> Option<Destination<'_>> {
        if let Some(name) = truthy(self.root.as_deref()).filter(|name| *name != "Main") {
            return Some(Destination::Root { name });
        }
        let params = self.params;
        let screen = self.stack_screen.as_deref();
        if let Some(tab) = truthy(self.tab.as_deref()) {
            return Some(Destination::Main {
                screen: tab,
                params: match screen {
                    Some(screen) => TabParams::Nested { screen, params },
                    None => TabParams::Direct(params),
                },
            });
        }
        Some(Destination::Main {
            screen: "HomeStack",
            params: TabParams::Nested {
                screen: truthy(screen)?,
                params,
            },
        })
    }
}

pub enum Tap {
    Press,
    Dismissed,
    ActionPress(Option<ActionId>),
    Other,
}

pub enum Event<'a> {
    /// The host maps a missing or empty notification id to None.
    Tap {
        kind: Tap,
        notification: Option<Notification>,
        data: Option<Data<'a>>,
    },
    Process(Data<'a>),
    Store(Data<'a>),
    Flush,
    /// Handler availability is independent of root readiness.
    Handler(bool),
    Navigate(Intent),
    Ready,
    StateChange,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Warning {
    Persist,
    Flush,
    Link,
    ReadyObservation,
    ChangeObservation,
}

/// Non-owning identity. Stale callbacks cannot retain or recreate an owner.
#[derive(Clone)]
pub struct Binding(Weak<()>);

impl Binding {
    pub fn is_live(&self) -> bool {
        self.0.strong_count() != 0
    }
}

enum After {
    Remove(Blob),
    Cancel,
    Warn(Warning),
}

/// Single-use continuations. Keep the opaque blob alive through removal.
pub struct Reply {
    binding: Binding,
    after: After,
}

impl Reply {
    pub fn binding(&self) -> &Binding {
        &self.binding
    }
}

pub struct Read(Binding);

impl Read {
    pub fn binding(&self) -> &Binding {
        &self.0
    }
}

pub enum Request {
    Set(Blob, Reply),
    Get(Read),
    Remove(Reply),
    Cancel(Notification, Reply),
    Link(Link, Reply),
    Observe(RouteName, Reply),
}

pub trait Host {
    fn is_ready(&mut self) -> bool;
    /// Stable equality by route name. Missing and empty names map to None.
    fn current_route(&mut self) -> Option<RouteName>;
    fn navigate(&mut self, target: Destination<'_>) -> Result<(), Failed>;
    /// Err means a synchronous throw. Otherwise return the supplied
    /// continuation to read or complete exactly once, including on failure.
    fn request(&mut self, request: Request) -> Result<(), Failed>;
    fn warn(&mut self, category: Warning);
}

pub struct Router {
    owner: Option<Rc<()>>,
    binding: Binding,
    mark_as_read: ActionId,
    handler: bool,
    pending: Option<Intent>,
    observed: Option<RouteName>,
}

impl Router {
    /// Bind the alias for exactly "mark-as-read". Replace this router on
    /// owner change, even if the new host uses identical numeric aliases.
    pub fn mount(mark_as_read: ActionId, handler: bool) -> (Self, Binding) {
        let owner = Rc::new(());
        let binding = Binding(Rc::downgrade(&owner));
        (
            Self {
                owner: Some(owner),
                binding: binding.clone(),
                mark_as_read,
                handler,
                pending: None,
                observed: None,
            },
            binding,
        )
    }

    pub fn dispose(&mut self) {
        self.owner = None;
        self.pending = None;
        self.observed = None;
    }

    pub fn pending(&self) -> Option<&Intent> {
        self.pending.as_ref()
    }

    fn accepts(&self, binding: &Binding) -> bool {
        self.owner.is_some() && self.binding.0.ptr_eq(&binding.0)
    }

    fn reply(&self, after: After) -> Reply {
        Reply {
            binding: self.binding.clone(),
            after,
        }
    }

    fn store(&self, data: Data<'_>, codec: &impl Codec, host: &mut impl Host) {
        let result = codec.serialize(data).and_then(|blob| {
            host.request(Request::Set(
                blob,
                self.reply(After::Warn(Warning::Persist)),
            ))
        });
        if result.is_err() {
            host.warn(Warning::Persist);
        }
    }

    fn process(
        &mut self,
        data: Data<'_>,
        codec: &impl Codec,
        host: &mut impl Host,
    ) -> Result<(), Failed> {
        if !self.handler {
            self.store(data, codec, host);
        } else if let Some(intent) = build(data, codec) {
            self.navigate(intent, host)?;
        }
        Ok(())
    }

    fn navigate(&mut self, intent: Intent, host: &mut impl Host) -> Result<(), Failed> {
        if host.is_ready() {
            self.dispatch(&intent, host)
        } else {
            self.pending = Some(intent);
            Ok(())
        }
    }

    fn dispatch(&self, intent: &Intent, host: &mut impl Host) -> Result<(), Failed> {
        if host.is_ready() {
            if let Some(link) = intent.deep_link {
                host.request(Request::Link(link, self.reply(After::Warn(Warning::Link))))?;
            } else if let Some(target) = intent.destination() {
                host.navigate(target)?;
            }
        }
        Ok(())
    }

    fn observe(&mut self, warning: Warning, host: &mut impl Host) -> Result<(), Failed> {
        if let Some(name) = host.current_route()
            && self.observed != Some(name)
        {
            self.observed = Some(name);
            host.request(Request::Observe(name, self.reply(After::Warn(warning))))?;
        }
        Ok(())
    }

    pub fn handle(
        &mut self,
        binding: &Binding,
        event: Event<'_>,
        codec: &impl Codec,
        host: &mut impl Host,
    ) -> Result<(), Failed> {
        if !self.accepts(binding) {
            return Ok(());
        }
        match event {
            Event::Tap {
                kind,
                notification,
                data,
            } => {
                let press = matches!(kind, Tap::Press);
                let marked = matches!(kind, Tap::ActionPress(Some(id)) if id == self.mark_as_read);
                if (press || marked)
                    && let Some(data) = data
                {
                    self.process(data, codec, host)?;
                }
                if (press || matches!(kind, Tap::Dismissed))
                    && let Some(id) = notification
                {
                    host.request(Request::Cancel(id, self.reply(After::Cancel)))?;
                }
            }
            Event::Process(data) => self.process(data, codec, host)?,
            Event::Store(data) => self.store(data, codec, host),
            Event::Flush => {
                if host
                    .request(Request::Get(Read(self.binding.clone())))
                    .is_err()
                {
                    host.warn(Warning::Flush);
                }
            }
            Event::Handler(present) => self.handler = present,
            Event::Navigate(intent) => self.navigate(intent, host)?,
            Event::Ready => {
                if let Some(intent) = &self.pending
                    && host.is_ready()
                {
                    self.dispatch(intent, host)?;
                    self.pending = None;
                }
                self.observe(Warning::ReadyObservation, host)?;
            }
            Event::StateChange => self.observe(Warning::ChangeObservation, host)?,
        }
        Ok(())
    }

    pub fn read(
        &self,
        read: Read,
        result: Result<Option<Text<Blob>>, Failed>,
        host: &mut impl Host,
    ) {
        if !self.accepts(&read.0) {
            return;
        }
        let result = result.and_then(|stored| match stored {
            Some(Text::Value(blob)) => {
                host.request(Request::Remove(self.reply(After::Remove(blob))))
            }
            _ => Ok(()),
        });
        if result.is_err() {
            host.warn(Warning::Flush);
        }
    }

    /// Cancellation failure propagates to the tap caller. Other rejections
    /// report only a category and never cause a retry.
    pub fn complete(
        &mut self,
        reply: Reply,
        result: Result<(), Failed>,
        codec: &impl Codec,
        host: &mut impl Host,
    ) -> Result<(), Failed> {
        if !self.accepts(&reply.binding) {
            return Ok(());
        }
        match reply.after {
            After::Cancel => return result,
            After::Warn(warning) => {
                if result.is_err() {
                    host.warn(warning);
                }
            }
            After::Remove(blob) => {
                let flushed = result
                    .and_then(|()| codec.parse_record(blob))
                    .and_then(|data| self.process(data, codec, host));
                if flushed.is_err() {
                    host.warn(Warning::Flush);
                }
            }
        }
        Ok(())
    }
}
