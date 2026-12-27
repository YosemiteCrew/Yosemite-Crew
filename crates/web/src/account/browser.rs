use super::{Failure, Operation, Scope};
use crate::guard::{Lease, Screen};
use js_sys::{Function, Promise};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, future_to_promise};
use web_sys::AbortController;

struct Host {
    read: Function,
    send: Function,
    pause: Function,
    entropy: Function,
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
            send,
            pause,
            entropy,
            reads: RefCell::default(),
        }))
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
        let shared = !matches!(op, Operation::Handoff(_) | Operation::Status);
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
        let req = self.op.request(&origin.origin())?;
        let wire = serde_json::to_string(&req).map_err(|_| Failure::Malformed)?;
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
            let answer = settle(host.send.call3(
                &JsValue::UNDEFINED,
                &JsValue::from_str(&wire),
                &signal,
                &scope,
            ))
            .await;
            self.check(host)?;
            let r: Response = serde_json::from_str(&answer?.as_string().ok_or(Failure::Malformed)?)
                .map_err(|_| Failure::Malformed)?;
            if r.replay_blocked {
                return Err(Failure::Unsaved);
            }
            if matches!(r.status, Some(200..=299)) {
                return self.op.decode(r.body).map(|v| v.for_view());
            }
            let delay = |seed| {
                self.op
                    .retry(attempt, r.status, r.timeout, &r.retry_after, seed)
            };
            delay(0).ok_or(Failure::Transport)?;
            let entropy = host
                .entropy
                .call0(&JsValue::UNDEFINED)
                .ok()
                .and_then(|v| v.as_f64())
                .filter(|x| (0.0..=u32::MAX as f64).contains(x))
                .ok_or(Failure::Transport)?;
            let ms = delay(entropy as u32).ok_or(Failure::Transport)?;
            self.check(host)?;
            settle(host.pause.call2(&JsValue::UNDEFINED, &ms.into(), &signal)).await?;
            attempt += 1;
        }
    }
}
