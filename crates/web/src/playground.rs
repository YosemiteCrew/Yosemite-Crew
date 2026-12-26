//! Bind one authorized playground page to its browser controls.
mod dom;
mod network;

use crate::{
    Playground,
    guard::{Cleanup, Lease, Screen, browser},
};
use js_sys::Function;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use url::Url;
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Element, Event, HtmlInputElement, HtmlSelectElement, Performance, Window};

struct View {
    slot: Element,
    window: Window,
    time: Performance,
    lease: Lease,
    page: RefCell<Playground>,
    closed: Cell<bool>,
}

impl View {
    fn active(&self) -> bool {
        !self.closed.get() && self.lease.active(Screen::Developer)
    }

    fn close(&self) {
        if !self.closed.replace(true) {
            self.page.borrow_mut().cancel();
            dom::clear(&self.slot);
        }
    }

    fn update(&self) {
        if self.active() {
            let result = dom::render(&self.slot, &self.page.borrow(), self.time.now());
            if result.is_err() {
                self.close();
            }
        }
    }

    fn run(self: &Rc<Self>, next: bool) {
        let handle = Rc::downgrade(self);
        self.page
            .borrow_mut()
            .run(next, self.time.now(), |request| {
                network::start(handle, &self.window, request)
            });
    }

    fn copy(self: &Rc<Self>) {
        let Some((id, text)) = self.page.borrow_mut().copy() else {
            return;
        };
        let Ok(write) = browser::write_text(&text) else {
            return;
        };
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let success = JsFuture::from(write).await.is_ok();
            let Some(view) = weak.upgrade().filter(|v| v.active()) else {
                return;
            };
            view.page.borrow_mut().copied(id, success, view.time.now());
            view.update();
            if success {
                let expire = Closure::once_into_js(move || {
                    if let Some(view) = weak.upgrade() {
                        view.update();
                    }
                });
                let _ = view
                    .window
                    .set_timeout_with_callback_and_timeout_and_arguments_0(
                        expire.unchecked_ref(),
                        1501,
                    );
            }
        });
    }

    fn edit(&self, target: &Element, event: &str) {
        let Some(name) = target.get_attribute("data-field") else {
            return;
        };
        let mut page = self.page.borrow_mut();
        if let Some(input) = target.dyn_ref::<HtmlInputElement>() {
            if event == "input" {
                if name == "key" {
                    page.key_changed(&input.value());
                } else {
                    page.edit(&name, &input.value());
                }
            }
        } else if let Some(select) = target.dyn_ref::<HtmlSelectElement>()
            && event == "change"
        {
            if name == "operation" {
                page.select(&select.value());
            } else {
                page.edit(&name, &select.value());
            }
        }
    }

    fn click(self: &Rc<Self>, target: &Element) {
        let Ok(Some(button)) = target.closest("button[data-action],button[data-tab]") else {
            return;
        };
        if let Some(name) = button.get_attribute("data-tab") {
            self.page.borrow_mut().tab(&name);
            return;
        }
        match button.get_attribute("data-action").as_deref() {
            Some("cancel") => self.page.borrow_mut().cancel(),
            Some("clear") => self.page.borrow_mut().clear(),
            Some("next") => self.run(true),
            Some("copy") => self.copy(),
            _ => {}
        }
    }

    fn event(self: &Rc<Self>, event: Event) {
        let kind = event.type_();
        if kind == "submit" {
            event.prevent_default();
        }
        if !self.active() {
            return;
        }
        let Some(target) = event.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
            return;
        };
        match kind.as_str() {
            "submit" => self.run(false),
            "input" | "change" => self.edit(&target, &kind),
            "click" => self.click(&target),
            _ => return,
        }
        self.update();
    }
}

struct Mounted {
    view: Rc<View>,
    listener: Closure<dyn Fn(Event)>,
}

const EVENTS: [&str; 4] = ["input", "change", "submit", "click"];

impl Drop for Mounted {
    fn drop(&mut self) {
        for event in EVENTS {
            let _ = self
                .view
                .slot
                .remove_event_listener_with_callback(event, self.listener.as_ref().unchecked_ref());
        }
        self.view.close();
    }
}

fn mount(slot: Element, lease: Lease) -> Result<Cleanup, JsValue> {
    let window = web_sys::window().ok_or(JsValue::NULL)?;
    let location = Url::parse(&window.location().href()?).map_err(|_| JsValue::NULL)?;
    let params = location.query_pairs().collect::<Vec<_>>();
    let values = |name: &str| {
        params
            .iter()
            .filter(|(k, _)| k == name)
            .map(|(_, v)| v.as_ref())
            .collect::<Vec<_>>()
    };
    let endpoint = option_env!("NEXT_PUBLIC_BASE_URL").unwrap_or("");
    let origin = Url::parse(endpoint)
        .map(|u| u.origin().ascii_serialization())
        .unwrap_or_default();
    let page = Playground::mount(
        location.path(),
        || lease.active(Screen::Developer),
        &origin,
        endpoint,
        &values("operation"),
        &values("export"),
    )
    .ok_or(JsValue::NULL)?;
    let time = window.performance().ok_or(JsValue::NULL)?;
    let view = Rc::new(View {
        slot,
        window,
        time,
        lease,
        page: RefCell::new(page),
        closed: Cell::new(false),
    });
    let listen = Rc::downgrade(&view);
    let listener = Closure::<dyn Fn(Event)>::new(move |event| {
        if let Some(view) = listen.upgrade() {
            view.event(event);
        }
    });
    let binding = Mounted { view, listener };
    for event in EVENTS {
        binding
            .view
            .slot
            .add_event_listener_with_callback(event, binding.listener.as_ref().unchecked_ref())?;
    }
    binding.view.update();
    Ok(Box::new(move || drop(binding)))
}

#[wasm_bindgen]
pub fn mount_playground(
    root: Element,
    read: Function,
    subscribe: Function,
    sign_out: Function,
    push: Function,
) -> Result<browser::Portal, JsValue> {
    browser::bind(root, read, subscribe, sign_out, push, mount)
}
