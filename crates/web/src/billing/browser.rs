use super::{Action, Billing, CONTACT, PATH};
use crate::account::{
    Operation,
    browser::{AccountClient, Bound},
};
use crate::guard::{Cleanup, Lease, Screen, browser};
use js_sys::{Array, Date, Function, Intl::NumberFormat, Object, Promise, Reflect};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Element, Event};

fn date(raw: &str) -> String {
    let d = Date::new(&raw.into());
    if d.get_time().is_nan() {
        return "—".into();
    }
    String::from(d.to_iso_string()).chars().take(10).collect()
}
fn count(n: u64) -> String {
    NumberFormat::new(&Array::new(), &Object::new())
        .format()
        .call1(&JsValue::UNDEFINED, &JsValue::from_f64(n as f64))
        .ok()
        .and_then(|x| x.as_string())
        .unwrap_or_else(|| n.to_string())
}
fn promise(value: Result<JsValue, JsValue>) -> Option<JsFuture> {
    Some(JsFuture::from(value.ok()?.dyn_into::<Promise>().ok()?))
}
async fn settled(p: Option<JsFuture>) -> Option<String> {
    p?.await.ok()?.as_string()
}
fn control(e: &Element) -> Option<String> {
    e.get_attribute("data-billing")
}

enum Source {
    Legacy(Function),
    Account(Bound),
}
struct View {
    root: Element,
    lease: Lease,
    state: RefCell<Billing>,
    request: Source,
    navigate: Function,
}
impl View {
    fn active(&self) -> bool {
        self.lease.active(Screen::Developer)
            && match &self.request {
                Source::Legacy(_) => true,
                Source::Account(c) => c.active(),
            }
            && web_sys::window()
                .and_then(|w| w.location().pathname().ok())
                .as_deref()
                == Some(PATH)
    }
    fn draw(&self) {
        let focus = self
            .root
            .owner_document()
            .and_then(|d| d.active_element())
            .filter(|e| self.root.contains(Some(e)))
            .and_then(|e| control(&e));
        let html = self.state.borrow().render(date, count);
        if !self.active() {
            return;
        }
        self.root.set_inner_html(&html);
        if let Some(key) = focus
            && matches!(key.as_str(), "enterprise" | "portal" | "pro")
            && let Ok(Some(el)) = self
                .root
                .query_selector(&format!("button[data-billing={key}]:enabled"))
            && let Ok(f) = Reflect::get(&el, &"focus".into()).and_then(|v| v.dyn_into::<Function>())
        {
            let _ = f.call0(&el);
        }
    }
    fn read(&self, name: &str) -> Option<JsFuture> {
        if !self.active() {
            return None;
        }
        match &self.request {
            Source::Legacy(f) => promise(f.call1(&JsValue::UNDEFINED, &name.into())),
            Source::Account(c) => c.request(match name {
                "getSubscription" => Operation::Subscription,
                "getUsage" => Operation::Usage(None),
                _ => return None,
            }),
        }
    }
    fn load(self: &Rc<Self>) {
        let subscription = self.read("getSubscription");
        let usage = self.read("getUsage");
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let sub = settled(subscription).await;
            let calls = settled(usage).await;
            if let Some(v) = weak.upgrade().filter(|v| v.active()) {
                v.state
                    .borrow_mut()
                    .settle(sub.as_deref(), calls.as_deref());
                v.draw();
            }
        });
    }
    fn click(self: &Rc<Self>, key: &str) {
        if !self.active() {
            return;
        }
        let action = match key {
            "enterprise" if self.state.borrow().can_contact() => {
                let _ = self.navigate.call1(&JsValue::UNDEFINED, &CONTACT.into());
                return;
            }
            "pro" => Action::Checkout,
            "portal" => Action::Portal,
            _ => return,
        };
        let Some(origin) = web_sys::window().and_then(|w| w.location().origin().ok()) else {
            return;
        };
        let Some(payload) = self.state.borrow_mut().begin(action, &origin) else {
            return;
        };
        self.draw();
        if !self.active() {
            return;
        }
        let reply = match &self.request {
            Source::Account(c) => c.request(Operation::Handoff(action)),
            Source::Legacy(f) => promise(f.call2(
                &JsValue::UNDEFINED,
                &action.operation().into(),
                &payload.to_string().into(),
            )),
        };
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let destination = settled(reply).await.and_then(|s| action.destination(&s));
            let Some(v) = weak.upgrade().filter(|v| v.active()) else {
                return;
            };
            if let Some(url) = destination
                && v.navigate
                    .call1(&JsValue::UNDEFINED, &url.into())
                    .is_ok_and(|x| x.as_bool() == Some(true))
            {
                return;
            }
            if v.active() {
                v.state.borrow_mut().failed(action);
                v.draw()
            }
        });
    }
}
fn mount(
    root: Element,
    lease: Lease,
    request: Source,
    navigate: Function,
) -> Result<Cleanup, JsValue> {
    let view = Rc::new(View {
        root,
        lease,
        state: RefCell::default(),
        request,
        navigate,
    });
    if !view.active() {
        return Err(JsValue::NULL);
    }
    let weak = Rc::downgrade(&view);
    let click = Closure::<dyn Fn(Event)>::new(move |e: Event| {
        if let Some(v) = weak.upgrade()
            && let Some(button) = e
                .target()
                .and_then(|x| x.dyn_into::<Element>().ok())
                .and_then(|x| x.closest("button[data-billing]:enabled").ok().flatten())
            && v.root.contains(Some(&button))
            && let Some(key) = control(&button)
        {
            v.click(&key);
        }
    });
    view.root
        .add_event_listener_with_callback("click", click.as_ref().unchecked_ref())?;
    view.draw();
    view.load();
    Ok(Box::new(move || {
        let _ = view
            .root
            .remove_event_listener_with_callback("click", click.as_ref().unchecked_ref());
    }))
}

/// The account-bound request returns promises of JSON for reads and session URLs
/// for actions. Navigation returns true when the host accepts the handoff.
#[wasm_bindgen]
pub fn mount_billing(
    root: Element,
    read: Function,
    subscribe: Function,
    sign_out: Function,
    push: Function,
    request: Function,
    navigate: Function,
) -> Result<browser::Portal, JsValue> {
    browser::bind(root, read, subscribe, sign_out, push, move |root, lease| {
        mount(
            root,
            lease,
            Source::Legacy(request.clone()),
            navigate.clone(),
        )
    })
}

#[wasm_bindgen]
pub fn mount_account_billing(
    root: Element,
    client: &AccountClient,
    subscribe: Function,
    sign_out: Function,
    push: Function,
    navigate: Function,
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
            mount(root, lease, Source::Account(bound), navigate.clone())
        },
    )
}
