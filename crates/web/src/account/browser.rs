use super::{Endpoint, Failure, Operation, Scope};
mod transport;
use crate::guard::{Lease, Screen};
use js_sys::{Function, Promise};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};
use transport::Transport;
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, future_to_promise};
use web_sys::AbortController;

struct Host {
    read: Function,
    transport: Transport,
    reads: RefCell<Vec<Weak<Flight>>>,
}
impl Host {
    fn scope(&self) -> Option<Scope> {
        Scope::current(&self.read.call0(&JsValue::UNDEFINED).ok()?.as_string()?)
    }
}

/// Share one client per trusted store. Read returns session JSON with userId,
/// practiceId and epoch. Notify on every identity change with a fresh epoch.
/// Send(request JSON, signal, scope JSON) must verify scope, enforce timeout,
/// reject redirects and use the fixed API or same-origin status path. Only
/// safe reads may be replayed after refresh. Resolve HTTP results as JSON
/// with status and body. Report refresh blocks, timeouts and retryAfter.
/// Pause(ms, signal) and send must settle promptly on abort.
#[wasm_bindgen]
#[derive(Clone)]
pub struct AccountClient(Rc<Host>);
#[wasm_bindgen]
impl AccountClient {
    #[wasm_bindgen(constructor)]
    pub fn new(read: Function, send: Function, pause: Function, entropy: Function) -> Self {
        Self(Rc::new(Host {
            read,
            transport: Transport::Supplied {
                send,
                pause,
                entropy,
            },
            reads: RefCell::default(),
        }))
    }

    /// Fetch must use the current session, check the supplied scope before
    /// sending and never replay a write. Expired checks the same scope before
    /// clearing a lost session and returning the reader to sign-in.
    #[wasm_bindgen(js_name = fromSession)]
    pub fn from_session(
        read: Function,
        base: &str,
        session_origin: &str,
        fetch: Function,
        expired: Function,
    ) -> Result<AccountClient, JsValue> {
        let endpoint =
            Endpoint::new(base, session_origin).map_err(|e| JsValue::from_str(e.message()))?;
        Ok(Self(Rc::new(Host {
            read,
            transport: Transport::Browser {
                endpoint,
                fetch,
                expired,
            },
            reads: RefCell::default(),
        })))
    }
}
impl AccountClient {
    pub(crate) fn read(&self) -> Function {
        self.0.read.clone()
    }
    pub(crate) fn bind(&self, lease: Lease) -> Result<Bound, JsValue> {
        let scope = self.0.scope().ok_or(JsValue::NULL)?;
        if !lease.active(Screen::Developer) {
            return Err(JsValue::NULL);
        }
        Ok(Bound {
            host: self.0.clone(),
            scope,
            lease,
            work: RefCell::default(),
        })
    }
}
pub(crate) struct Bound {
    host: Rc<Host>,
    scope: Scope,
    lease: Lease,
    work: RefCell<Vec<Weak<Flight>>>,
}
impl Bound {
    pub(crate) fn active(&self) -> bool {
        self.lease.active(Screen::Developer)
            && self.host.scope().as_ref() == Some(&self.scope)
            && self.lease.active(Screen::Developer)
    }
    pub(crate) fn request(&self, op: Operation) -> Option<JsFuture> {
        if !self.active() {
            return None;
        }
        // A post-write table refresh must never attach to an older list read.
        let shared = op.replayable() && op != Operation::KeyTable;
        let mut reads = self.host.reads.borrow_mut();
        reads.retain(|w| w.strong_count() > 0);
        let prior = reads
            .iter()
            .filter_map(Weak::upgrade)
            .find(|f| f.op == op && f.scope == self.scope && !f.abort.signal().aborted());
        let flight = if let Some(f) = prior {
            f.views.borrow_mut().push(self.lease.clone());
            f
        } else {
            let f = Rc::new(Flight {
                op,
                scope: self.scope.clone(),
                views: RefCell::new(vec![self.lease.clone()]),
                abort: AbortController::new().ok()?,
                result: RefCell::default(),
            });
            if shared {
                reads.push(Rc::downgrade(&f))
            }
            let task = f.clone();
            let host = self.host.clone();
            let p = future_to_promise(async move {
                let answer = task.run(&host).await;
                task.result.borrow_mut().take();
                answer
                    .map(JsValue::from)
                    .map_err(|e| JsValue::from_str(e.message()))
            });
            f.result.replace(Some(p));
            f
        };
        let mut work = self.work.borrow_mut();
        work.retain(|w| w.strong_count() > 0);
        work.push(Rc::downgrade(&flight));
        let result = flight.result.borrow().clone()?;
        Some(JsFuture::from(result))
    }
}
impl Drop for Bound {
    fn drop(&mut self) {
        for f in self.work.get_mut().iter().filter_map(Weak::upgrade) {
            if !f.live() {
                f.abort.abort()
            }
        }
    }
}

struct Flight {
    op: Operation,
    scope: Scope,
    views: RefCell<Vec<Lease>>,
    abort: AbortController,
    result: RefCell<Option<Promise>>,
}
#[derive(serde::Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Response {
    status: Option<u16>,
    body: serde_json::Value,
    timeout: bool,
    retry_after: String,
    replay_blocked: bool,
}
async fn settle(p: Result<JsValue, JsValue>) -> Result<JsValue, Failure> {
    let promise = p
        .and_then(JsCast::dyn_into::<Promise>)
        .map_err(|_| Failure::Transport)?;
    JsFuture::from(promise)
        .await
        .map_err(|_| Failure::Transport)
}
impl Flight {
    fn live(&self) -> bool {
        self.views
            .borrow()
            .iter()
            .any(|lease| lease.active(Screen::Developer))
    }
    fn check(&self, host: &Host) -> Result<(), Failure> {
        if !self.abort.signal().aborted()
            && host.scope().as_ref() == Some(&self.scope)
            && self.live()
        {
            Ok(())
        } else {
            Err(Failure::Denied)
        }
    }
    async fn run(&self, host: &Host) -> Result<String, Failure> {
        let origin = web_sys::window()
            .and_then(|w| w.location().origin().ok())
            .and_then(|s| url::Url::parse(&s).ok())
            .ok_or(Failure::Denied)?;
        let origin = origin.origin();
        let scope = if self.op == Operation::Status {
            JsValue::NULL
        } else {
            serde_json::to_string(&self.scope)
                .map_err(|_| Failure::Malformed)?
                .into()
        };
        let signal = self.abort.signal();
        let mut attempt = 0;
        loop {
            self.check(host)?;
            let answer = host.transport.send(self, &origin, &signal, &scope).await;
            self.check(host)?;
            let r = answer?;
            if r.replay_blocked {
                return Err(Failure::Unsaved);
            }
            if r.status == Some(429) && matches!(self.op, Operation::Issue(_)) {
                return Err(Failure::KeyLimit);
            }
            if r.status == Some(401)
                && self.op != Operation::Status
                && let Transport::Browser { expired, .. } = &host.transport
            {
                settle(expired.call1(&JsValue::UNDEFINED, &scope)).await?;
                return Err(Failure::Denied);
            }
            if matches!(r.status, Some(200..=299)) {
                return self.op.decode(r.body).map(|v| v.for_view());
            }
            let delay = |seed| {
                self.op
                    .retry(attempt, r.status, r.timeout, &r.retry_after, seed)
            };
            delay(0).ok_or(Failure::Transport)?;
            let ms = delay(host.transport.entropy()?).ok_or(Failure::Transport)?;
            self.check(host)?;
            host.transport.pause(ms, &signal).await?;
            attempt += 1;
        }
    }
}
