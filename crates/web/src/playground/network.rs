use super::View;
use crate::{Request, Response};
use js_sys::Promise;
use std::rc::Weak;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortController, Headers, ReferrerPolicy, RequestCache, RequestCredentials, RequestInit,
    RequestRedirect, Window,
};

fn fetch(
    window: &Window,
    request: &Request<'_>,
    controller: &AbortController,
) -> Result<Promise, JsValue> {
    let headers = Headers::new()?;
    headers.set("Authorization", request.authorization)?;
    if let Some(organisation) = request.organisation {
        headers.set("x-org-id", organisation)?;
    }
    let options = RequestInit::new();
    options.set_method(request.method);
    options.set_headers_headers(&headers);
    options.set_credentials(RequestCredentials::Omit);
    options.set_redirect(RequestRedirect::Error);
    options.set_cache(RequestCache::NoStore);
    options.set_referrer_policy(ReferrerPolicy::NoReferrer);
    options.set_signal(Some(&controller.signal()));
    Ok(window.fetch_with_str_and_init(request.url, &options))
}

struct Reply {
    status: u16,
    headers: Vec<(&'static str, String)>,
    text: String,
}

async fn read(promise: Result<Promise, JsValue>) -> Result<Reply, JsValue> {
    let response: web_sys::Response = JsFuture::from(promise?).await?.dyn_into()?;
    let fields = response.headers();
    let mut headers = Vec::new();
    for key in ["x-request-id", "x-correlation-id", "x-amzn-requestid"] {
        if let Some(value) = fields.get(key)? {
            headers.push((key, value));
        }
    }
    let text = JsFuture::from(response.text()?)
        .await?
        .as_string()
        .ok_or(JsValue::NULL)?;
    Ok(Reply {
        status: response.status(),
        headers,
        text,
    })
}

pub(super) fn start(view: Weak<View>, window: &Window, request: Request<'_>) -> Box<dyn FnOnce()> {
    let id = request.id;
    let controller = AbortController::new().ok();
    let pending = controller
        .as_ref()
        .ok_or(JsValue::NULL)
        .and_then(|abort| fetch(window, &request, abort));
    spawn_local(async move {
        let reply = read(pending).await.ok();
        let Some(view) = view.upgrade().filter(|v| v.active()) else {
            return;
        };
        let headers: Vec<_> = reply
            .iter()
            .flat_map(|r| &r.headers)
            .map(|(key, value)| (*key, value.as_str()))
            .collect();
        let response = reply.as_ref().map(|r| Response {
            status: r.status,
            headers: &headers,
            text: &r.text,
        });
        view.page
            .borrow_mut()
            .complete(id, view.time.now(), response);
        view.update();
    });
    Box::new(move || {
        if let Some(abort) = controller {
            abort.abort();
        }
    })
}
