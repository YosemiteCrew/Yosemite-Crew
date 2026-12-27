use super::{Counts, PATH, desktop, phone, status};
use crate::account::{
    Operation,
    browser::{AccountClient, Bound},
};
use crate::guard::{Cleanup, Lease, Screen, browser};
use js_sys::{Array, Date, Function, Intl::NumberFormat, Object, Promise};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Element, MediaQueryListEvent};

fn localize(n: &u64) -> String {
    NumberFormat::new(&Array::new(), &Object::new())
        .format()
        .call1(&JsValue::UNDEFINED, &JsValue::from_f64(*n as f64))
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_else(|| n.to_string())
}
fn decode(v: JsValue) -> Option<Value> {
    serde_json::from_str(&v.as_string()?).ok()
}

struct View {
    root: Element,
    lease: Lease,
    account: Option<Bound>,
    attributes: Value,
    read: Function,
    counts: RefCell<Counts>,
    phone: Cell<bool>,
    revision: Cell<u64>,
}
impl View {
    fn active(&self) -> bool {
        self.lease.active(Screen::Developer) && self.account.as_ref().is_none_or(Bound::active)
    }

    fn request(&self, name: &str) -> Option<JsFuture> {
        if !self.active() {
            return None;
        }
        if let Some(client) = &self.account {
            return client.request(match name {
                "listApiKeys" => Operation::Keys,
                "getUsage" => Operation::Usage(None),
                "platformStatus" => Operation::Status,
                _ => return None,
            });
        }
        let p = self
            .read
            .call1(&JsValue::UNDEFINED, &name.into())
            .ok()?
            .dyn_into::<Promise>()
            .ok()?;
        Some(JsFuture::from(p))
    }

    fn account(self: &Rc<Self>) {
        let keys = self.request("listApiKeys");
        let usage = self.request("getUsage");
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let keys = settle(keys).await;
            let usage = settle(usage).await;
            let Some(v) = weak.upgrade().filter(|v| v.active()) else {
                return;
            };
            let counts = Counts::settled(&keys, &usage, Date::now(), Date::parse);
            if !v.phone.get() {
                let (description, action) = counts.action();
                for (selector, value) in [
                    (".dev-hero-card li:nth-child(2) strong", counts.keys),
                    (".dev-hero-card li:nth-child(3) strong", counts.calls),
                ] {
                    if let Some(n) = value
                        && let Ok(Some(el)) = v.root.query_selector(selector)
                    {
                        el.set_text_content(Some(&localize(&n)));
                    }
                }
                if let Ok(Some(el)) = v.root.query_selector(".dev-plugin-desc") {
                    el.set_text_content(Some(description));
                }
                if let Ok(Some(el)) = v.root.query_selector(".dev-card-action")
                    && let Some(text) = el.first_child()
                {
                    text.set_node_value(Some(action));
                }
            }
            v.counts.replace(counts);
        });
    }

    fn layout(self: &Rc<Self>, small: bool) {
        if !self.active() || self.phone.replace(small) == small {
            return;
        }
        let revision = self.revision.get() + 1;
        self.revision.set(revision);
        if !small {
            self.root
                .set_inner_html(&desktop(&self.attributes, &self.counts.borrow(), localize));
            return;
        }
        self.root.set_inner_html(&phone(&self.attributes, ""));
        let pending = self.request("platformStatus");
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let data = settle(pending).await;
            if let Some(v) = weak.upgrade()
                && v.active()
                && v.revision.get() == revision
                && let Ok(Some(pill)) = v.root.query_selector(".dev-ph-status-live")
                && let Some(text) = pill.last_child()
            {
                let (tone, label) = status(data["status"].as_str().unwrap_or_default());
                pill.set_class_name(&format!("dev-ph-status-live dev-ph-status-live-{tone}"));
                text.set_node_value(Some(label));
            }
        });
    }
}
async fn settle(p: Option<JsFuture>) -> Value {
    if let Some(p) = p
        && let Ok(v) = p.await
        && let Some(value) = decode(v)
    {
        return value;
    }
    Value::Null
}

fn mount(
    root: Element,
    lease: Lease,
    read: Function,
    account: Option<Bound>,
) -> Result<Cleanup, JsValue> {
    let window = web_sys::window().ok_or(JsValue::NULL)?;
    if window.location().pathname()? != PATH || !lease.active(Screen::Developer) {
        return Err(JsValue::NULL);
    }
    let attributes = read
        .call1(&JsValue::UNDEFINED, &"attributes".into())
        .ok()
        .and_then(decode)
        .unwrap_or_default();
    let view = Rc::new(View {
        root,
        lease,
        attributes,
        account,
        read,
        counts: RefCell::default(),
        phone: Cell::new(false),
        revision: Cell::new(0),
    });
    if !view.active() {
        return Err(JsValue::NULL);
    }
    view.root
        .set_inner_html(&desktop(&view.attributes, &Counts::default(), localize));
    let media = window.match_media("(max-width: 767px)")?;
    let weak = Rc::downgrade(&view);
    let changed = Closure::<dyn Fn(MediaQueryListEvent)>::new(move |event: MediaQueryListEvent| {
        if let Some(v) = weak.upgrade() {
            v.layout(event.matches())
        }
    });
    if let Some(m) = &media {
        m.add_event_listener_with_callback("change", changed.as_ref().unchecked_ref())?;
    }
    view.account();
    if let Some(m) = &media {
        view.layout(m.matches())
    }
    Ok(Box::new(move || {
        if let Some(m) = media {
            let _ =
                m.remove_event_listener_with_callback("change", changed.as_ref().unchecked_ref());
        }
        drop(view)
    }))
}

/// The home reader returns attributes as JSON and promises of JSON for reads.
#[wasm_bindgen]
pub fn mount_home(
    root: Element,
    read: Function,
    subscribe: Function,
    sign_out: Function,
    push: Function,
    home: Function,
) -> Result<browser::Portal, JsValue> {
    browser::bind(root, read, subscribe, sign_out, push, move |root, lease| {
        mount(root, lease, home.clone(), None)
    })
}

#[wasm_bindgen]
pub fn mount_account_home(
    root: Element,
    client: &AccountClient,
    subscribe: Function,
    sign_out: Function,
    push: Function,
    attributes: Function,
) -> Result<browser::Portal, JsValue> {
    let client = client.clone();
    browser::bind(
        root,
        client.read(),
        subscribe,
        sign_out,
        push,
        move |root, lease| {
            let bound = client.bind(lease.clone())?;
            mount(root, lease, attributes.clone(), Some(bound))
        },
    )
}
