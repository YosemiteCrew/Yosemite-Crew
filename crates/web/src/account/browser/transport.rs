use super::{Endpoint, Failure, Flight, Operation, Response, settle};
use crate::account::Outbound;
use js_sys::{Array, Function, Math, Promise};
use url::Origin;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    AbortController, AbortSignal, Headers, RequestCredentials, RequestInit, RequestRedirect, Window,
};

pub(super) enum Transport {
    Supplied {
        send: Function,
        pause: Function,
        entropy: Function,
    },
    Browser {
        endpoint: Endpoint,
        fetch: Function,
        expired: Function,
    },
}

impl Transport {
    pub(super) async fn send(
        &self,
        flight: &Flight,
        page: &Origin,
        signal: &AbortSignal,
        scope: &JsValue,
    ) -> Result<Response, Failure> {
        match self {
            Self::Supplied { send, .. } => {
                let request = flight.op.request(page)?;
                let wire = serde_json::to_string(&request).map_err(|_| Failure::Malformed)?;
                let answer =
                    settle(send.call3(&JsValue::UNDEFINED, &wire.into(), signal, scope)).await?;
                serde_json::from_str(&answer.as_string().ok_or(Failure::Malformed)?)
                    .map_err(|_| Failure::Malformed)
            }
            Self::Browser {
                endpoint, fetch, ..
            } => {
                let outbound = endpoint.prepare(page, &flight.scope, &flight.op)?;
                let timer = Timer::new(signal, outbound.request.timeout_ms)?;
                let abort = AbortController::new().map_err(|_| Failure::Transport)?;
                let response = receive(
                    &timer,
                    &outbound,
                    &abort,
                    fetch,
                    scope,
                    flight.op == Operation::Status,
                )
                .await;
                abort.abort();
                response.map(|value| {
                    value.unwrap_or_else(|| Response {
                        timeout: true,
                        ..Default::default()
                    })
                })
            }
        }
    }

    pub(super) fn entropy(&self) -> Result<u32, Failure> {
        match self {
            Self::Browser { .. } => Ok((Math::random() * 4294967296.) as u32),
            Self::Supplied { entropy, .. } => entropy
                .call0(&JsValue::UNDEFINED)
                .ok()
                .and_then(|v| v.as_f64())
                .filter(|x| (0.0..=u32::MAX as f64).contains(x))
                .map(|x| x as u32)
                .ok_or(Failure::Transport),
        }
    }

    pub(super) async fn pause(&self, ms: f64, signal: &AbortSignal) -> Result<(), Failure> {
        match self {
            Self::Supplied { pause, .. } => {
                settle(pause.call2(&JsValue::UNDEFINED, &ms.into(), signal)).await?;
            }
            Self::Browser { .. } => {
                let timer = Timer::new(signal, Some(ms as u32))?;
                JsFuture::from(timer.done.clone())
                    .await
                    .map_err(|_| Failure::Transport)?;
                timer.check()?;
            }
        }
        Ok(())
    }
}

fn options(
    outbound: &Outbound<'_>,
    abort: &AbortController,
    public: bool,
) -> Result<RequestInit, JsValue> {
    let init = RequestInit::new();
    init.set_method(outbound.request.method);
    init.set_redirect(RequestRedirect::Error);
    init.set_signal(Some(&abort.signal()));
    if public {
        init.set_credentials(RequestCredentials::SameOrigin);
        return Ok(init);
    }
    init.set_credentials(RequestCredentials::Include);
    let headers = Headers::new()?;
    headers.set("Content-Type", "application/json")?;
    headers.set("Accept", "application/json, text/plain, */*")?;
    if let Some(org) = outbound.practice {
        headers.set("x-org-id", org)?;
    }
    init.set_headers_headers(&headers);
    if let Some(body) = &outbound.request.body {
        init.set_body_opt_str(Some(&body.to_string()));
    }
    Ok(init)
}

async fn receive(
    timer: &Timer<'_>,
    outbound: &Outbound<'_>,
    abort: &AbortController,
    fetch: &Function,
    scope: &JsValue,
    public: bool,
) -> Result<Option<Response>, Failure> {
    let init = options(outbound, abort, public).map_err(|_| Failure::Transport)?;
    let pending = if public {
        timer.window.fetch_with_str_and_init(&outbound.url, &init)
    } else {
        fetch
            .call3(
                &JsValue::UNDEFINED,
                &JsValue::from_str(&outbound.url),
                &init,
                scope,
            )
            .and_then(JsCast::dyn_into::<Promise>)
            .map_err(|_| Failure::Transport)?
    };
    let Some(value) = timer.wait(pending).await? else {
        return Ok(None);
    };
    let response: web_sys::Response = value.dyn_into().map_err(|_| Failure::Malformed)?;
    if response.redirected() {
        return Err(Failure::Denied);
    }
    let field = |key| {
        response
            .headers()
            .get(key)
            .map(|s| s.unwrap_or_default())
            .map_err(|_| Failure::Transport)
    };
    let mut reply = Response {
        status: Some(response.status()),
        retry_after: field("Retry-After")?,
        replay_blocked: !public && field("x-yc-session-write-replay-blocked")? == "true",
        ..Default::default()
    };
    if response.ok() && !reply.replay_blocked && outbound.request.method != "DELETE" {
        let body = response.text().map_err(|_| Failure::Transport)?;
        let Some(text) = timer.wait(body).await? else {
            return Ok(None);
        };
        reply.body = serde_json::from_str(&text.as_string().ok_or(Failure::Malformed)?)
            .map_err(|_| Failure::Malformed)?;
    }
    Ok(Some(reply))
}

/// One deadline covers both the request and its response body. The browser
/// event or timer also wakes a view waiting on an unsettled provider promise.
struct Timer<'a> {
    window: Window,
    signal: &'a AbortSignal,
    wake: Function,
    done: Promise,
    handle: Option<i32>,
}

impl<'a> Timer<'a> {
    fn new(signal: &'a AbortSignal, ms: Option<u32>) -> Result<Self, Failure> {
        let window = web_sys::window().ok_or(Failure::Transport)?;
        let mut wake = None;
        let done = Promise::new(&mut |resolve, _| wake = Some(resolve));
        let wake = wake.ok_or(Failure::Transport)?;
        let mut timer = Self {
            window,
            signal,
            wake,
            done,
            handle: None,
        };
        timer.check()?;
        signal
            .add_event_listener_with_callback("abort", &timer.wake)
            .map_err(|_| Failure::Transport)?;
        if let Some(ms) = ms {
            timer.handle = Some(
                timer
                    .window
                    .set_timeout_with_callback_and_timeout_and_arguments_0(&timer.wake, ms as i32)
                    .map_err(|_| Failure::Transport)?,
            );
        }
        Ok(timer)
    }

    fn check(&self) -> Result<(), Failure> {
        if self.signal.aborted() {
            Err(Failure::Denied)
        } else {
            Ok(())
        }
    }

    async fn wait(&self, next: Promise) -> Result<Option<JsValue>, Failure> {
        let race = Promise::race(&Array::of2(&next, &self.done));
        let result = JsFuture::from(race).await.map_err(|_| Failure::Transport)?;
        self.check()?;
        Ok((!result.is_undefined()).then_some(result))
    }
}
impl Drop for Timer<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.handle {
            self.window.clear_timeout_with_handle(id);
        }
        let _ = self
            .signal
            .remove_event_listener_with_callback("abort", &self.wake);
    }
}
