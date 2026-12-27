//! Accessible documentation search, mounted once per documentation shell.
use js_sys::{Array, JsString, Object};
use std::cell::RefCell;
use std::cmp::Ordering;
use std::rc::Rc;
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortController, Document, Element, Event, EventTarget, Headers, HtmlElement, HtmlInputElement,
    KeyboardEvent, RequestInit, RequestRedirect, Response, Window,
};
use yc_docs_search::combobox::{DEBOUNCE_MS, Key, SearchBox, State};

fn compare(a: &str, b: &str) -> Ordering {
    JsString::from(a)
        .locale_compare(b, &Array::new(), &Object::new())
        .cmp(&0)
}

fn node(doc: &Document, kind: &str, class: &str, text: &str) -> Result<Element, JsValue> {
    let element = doc.create_element(kind)?;
    element.set_class_name(class);
    element.set_text_content(Some(text));
    Ok(element)
}

async fn fetch(
    window: Window,
    cancel: AbortController,
    query: Option<String>,
) -> Result<String, JsValue> {
    let init = RequestInit::new();
    init.set_signal(Some(&cancel.signal()));
    init.set_redirect(RequestRedirect::Error);
    let path = if let Some(query) = query {
        let headers = Headers::new()?;
        headers.set("Content-Type", "application/json")?;
        init.set_headers_headers(&headers);
        init.set_method("POST");
        init.set_body_opt_str(Some(&serde_json::json!({"query":query}).to_string()));
        "/api/docs/rerank"
    } else {
        "/docs/search-index.json"
    };
    let url = format!("{}{path}", window.location().origin()?);
    let response: Response = JsFuture::from(window.fetch_with_str_and_init(&url, &init))
        .await?
        .dyn_into()?;
    if !response.ok() {
        return Err(JsValue::NULL);
    }
    JsFuture::from(response.text()?)
        .await?
        .as_string()
        .ok_or(JsValue::NULL)
}

struct Pending {
    id: i32,
    cancel: AbortController,
    _run: Closure<dyn Fn()>,
}

struct View {
    window: Window,
    doc: Document,
    root: Element,
    input: HtmlInputElement,
    panel: Element,
    search: RefCell<SearchBox>,
    load: RefCell<Option<AbortController>>,
    pending: RefCell<Option<Pending>>,
}

impl View {
    fn cancel(&self) {
        if let Some(pending) = self.pending.take() {
            self.window.clear_timeout_with_handle(pending.id);
            pending.cancel.abort();
        }
    }

    fn focus(self: &Rc<Self>) -> Result<(), JsValue> {
        let mut search = self.search.borrow_mut();
        let was_open = search.expanded();
        let load = search.focus();
        drop(search);
        self.render()?;
        if !load {
            if !was_open {
                self.schedule()?;
            }
            return Ok(());
        }
        let cancel = AbortController::new()?;
        self.load.replace(Some(cancel.clone()));
        let weak = Rc::downgrade(self);
        let window = self.window.clone();
        spawn_local(async move {
            let data = fetch(window, cancel, None).await.unwrap_or_default();
            if let Some(view) = weak.upgrade() {
                view.load.take();
                view.search.borrow_mut().load(data.as_bytes(), compare);
                view.render().unwrap_throw();
                view.schedule().unwrap_throw();
            }
        });
        Ok(())
    }

    fn schedule(self: &Rc<Self>) -> Result<(), JsValue> {
        self.cancel();
        let search = self.search.borrow();
        let Some((generation, query)) = search.request() else {
            return Ok(());
        };
        let query = query.to_owned();
        let cancel = AbortController::new()?;
        let handle = cancel.clone();
        let weak = Rc::downgrade(self);
        let window = self.window.clone();
        let run = Closure::<dyn Fn()>::new(move || {
            let weak = weak.clone();
            let request = fetch(window.clone(), handle.clone(), Some(query.clone()));
            spawn_local(async move {
                let Ok(data) = request.await else { return };
                let Some(view) = weak.upgrade() else { return };
                let updated = view
                    .search
                    .borrow_mut()
                    .order(generation, data.as_bytes(), compare);
                if updated {
                    view.render().unwrap_throw();
                }
            });
        });
        let id = self
            .window
            .set_timeout_with_callback_and_timeout_and_arguments_0(
                run.as_ref().unchecked_ref(),
                DEBOUNCE_MS,
            )?;
        self.pending.replace(Some(Pending {
            id,
            cancel,
            _run: run,
        }));
        Ok(())
    }

    fn close(&self) -> Result<(), JsValue> {
        self.cancel();
        self.search.borrow_mut().close();
        self.render()
    }

    fn render(&self) -> Result<(), JsValue> {
        let search = self.search.borrow();
        self.input.remove_attribute("aria-activedescendant")?;
        self.panel.set_text_content(None);
        if !search.expanded() {
            self.panel.remove();
            self.input.set_attribute("aria-expanded", "false")?;
            return Ok(());
        }
        self.input.set_attribute("aria-expanded", "true")?;
        let empty = |tag, text| node(&self.doc, tag, "DocsSearchEmpty", text);
        let message = match search.state() {
            State::Unavailable => {
                let row = empty("div", "")?;
                let hint = self.doc.create_element("span")?;
                hint.set_text_content(Some(
                    "Search is unavailable right now. Use the sidebar to browse.",
                ));
                row.append_child(&hint)?;
                let retry = node(&self.doc, "button", "DocsSearchRetry", "Retry")?;
                retry.set_attribute("type", "button")?;
                row.append_child(&retry)?;
                Some(row)
            }
            State::Idle | State::Loading => Some(empty("p", "Loading…")?),
            State::Ready if search.suggestions().len() == 0 => Some(empty(
                "p",
                &format!("No matches for “{}”.", search.query()),
            )?),
            State::Ready => None,
        };
        if let Some(row) = message {
            self.panel.append_child(&row)?;
        }
        for (i, suggestion) in search.suggestions().enumerate() {
            let link = node(&self.doc, "a", "DocsSearchResult", "")?;
            let id = format!("{}-option-{i}", self.panel.id());
            let selected = search.active() == Some(i);
            link.set_id(&id);
            link.set_attribute("role", "option")?;
            link.set_attribute("aria-selected", if selected { "true" } else { "false" })?;
            link.set_attribute("href", suggestion.href)?;
            for (class, text) in [
                ("DocsSearchResultTitle", suggestion.title),
                ("DocsSearchResultSection", suggestion.section),
            ] {
                let span = node(&self.doc, "span", class, text)?;
                link.append_child(&span)?;
            }
            if selected {
                self.input.set_attribute("aria-activedescendant", &id)?;
            }
            self.panel.append_child(&link)?;
        }
        if self.panel.parent_node().is_none() {
            self.root.append_child(&self.panel)?;
        }
        Ok(())
    }

    fn handle(self: &Rc<Self>, event: Event) -> Result<(), JsValue> {
        match event.type_().as_str() {
            "focus" => self.focus()?,
            "input" => {
                self.search.borrow_mut().input(self.input.value(), compare);
                self.render()?;
                self.schedule()?;
            }
            "keydown" => {
                let key = event.dyn_ref::<KeyboardEvent>().ok_or(JsValue::NULL)?.key();
                let action = self.search.borrow_mut().key(&key);
                match action {
                    Key::Ignore => {}
                    Key::Update => {
                        self.cancel();
                        self.render()?;
                    }
                    Key::Select => {
                        event.prevent_default();
                        self.render()?;
                    }
                    Key::Follow(i) => {
                        event.prevent_default();
                        if let Some(link) = self
                            .doc
                            .get_element_by_id(&format!("{}-option-{i}", self.panel.id()))
                            && self.panel.contains(Some(&link))
                        {
                            link.dyn_into::<HtmlElement>()?.click();
                        }
                    }
                }
            }
            "mousedown" => {
                if self.search.borrow().expanded()
                    && !self
                        .root
                        .contains(event.target().as_ref().and_then(|t| t.dyn_ref()))
                {
                    self.close()?;
                }
            }
            "click" => {
                let Some(target) = event.target().and_then(|v| v.dyn_into::<Element>().ok()) else {
                    return Ok(());
                };
                if target.closest(".DocsSearchRetry")?.is_some() {
                    self.focus()?;
                } else if target.closest("a.DocsSearchResult")?.is_some() {
                    self.close()?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

#[wasm_bindgen]
pub struct DocsSearch {
    view: Rc<View>,
    listener: Closure<dyn Fn(Event)>,
    events: Vec<(EventTarget, &'static str)>,
}

impl Drop for DocsSearch {
    fn drop(&mut self) {
        for (target, name) in &self.events {
            let _ = target
                .remove_event_listener_with_callback(name, self.listener.as_ref().unchecked_ref());
        }
        self.view.cancel();
        if let Some(load) = self.view.load.take() {
            load.abort();
        }
        self.view.root.remove();
    }
}

/// Supply a unique list ID for this shell. Free the handle when navigating away.
#[wasm_bindgen]
pub fn mount_docs_search(slot: Element, list_id: &str) -> Result<DocsSearch, JsValue> {
    let doc = slot.owner_document().ok_or(JsValue::NULL)?;
    if list_id.is_empty()
        || list_id.contains(char::is_whitespace)
        || doc.get_element_by_id(list_id).is_some()
    {
        return Err(JsValue::from_str("Expected a unique search list ID"));
    }
    let window = doc.default_view().ok_or(JsValue::NULL)?;
    let root = node(&doc, "div", "DocsSearch", "")?;
    let input = node(&doc, "input", "DocsSearchInput", "")?.dyn_into::<HtmlInputElement>()?;
    input.set_type("search");
    input.set_placeholder("Search the docs");
    input.set_attribute("aria-label", "Search the documentation")?;
    input.set_attribute("aria-controls", list_id)?;
    input.set_attribute("aria-expanded", "false")?;
    input.set_attribute("role", "combobox")?;
    root.append_child(&input)?;
    let panel = node(&doc, "div", "DocsSearchPanel", "")?;
    panel.set_id(list_id);
    panel.set_attribute("role", "listbox")?;
    let events = vec![
        (input.clone().into(), "focus"),
        (input.clone().into(), "input"),
        (input.clone().into(), "keydown"),
        (panel.clone().into(), "click"),
        (doc.clone().into(), "mousedown"),
    ];
    let view = Rc::new(View {
        window,
        doc,
        root,
        input,
        panel,
        search: RefCell::default(),
        load: RefCell::default(),
        pending: RefCell::default(),
    });
    let weak = Rc::downgrade(&view);
    let listener = Closure::<dyn Fn(Event)>::new(move |event| {
        if let Some(view) = weak.upgrade() {
            view.handle(event).unwrap_throw();
        }
    });
    let mounted = DocsSearch {
        view,
        listener,
        events,
    };
    for (target, name) in &mounted.events {
        target.add_event_listener_with_callback(name, mounted.listener.as_ref().unchecked_ref())?;
    }
    slot.append_child(&mounted.view.root)?;
    Ok(mounted)
}
