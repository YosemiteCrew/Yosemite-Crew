use super::{Draft, Dropdown, Environment, LIMIT_MESSAGE, Row};
use crate::{
    account::{
        Operation,
        browser::{AccountClient, Bound},
    },
    guard::{Cleanup, browser},
};
use js_sys::{Date, Function};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Element, Event, HtmlElement, HtmlInputElement, KeyboardEvent};

const OPTIONS: &str = r#"<div class="select-input-dropdown" role="listbox" aria-label="Environment" id="apiKeyEnvironment">
    <button class="select-input-dropdown-item" id="apiKey-live" type="button" data-action="live" role="option">Live</button>
    <button class="select-input-dropdown-item" id="apiKey-test" type="button" data-action="test" role="option">Test</button>
</div>"#;
const TABLE: &str = r#"<table class="DevApiKeys-table"><thead><tr>
<th>Name</th><th>Key</th><th>Env</th><th>Status</th><th>Expires</th><th>Last used</th><th>Created</th><th aria-label="Actions"></th>
</tr></thead><tbody></tbody></table>"#;
const REVOKE: &str = r#"<button type="button" data-action="revoke" style="max-width: 110px" class="min-h-10 px-[18px] text-[13.5px] gap-[7px] flex items-center justify-center rounded-full! transition-all duration-200 ease-out font-semibold text-center font-satoshi border border-[var(--danger-border)]! text-[var(--danger-text)]! hover:border-[var(--danger)]! hover:text-[var(--danger-text)]! hover:bg-[var(--danger-bg)]!">Revoke</button>"#;

fn find(root: &Element, selector: &str) -> Option<Element> {
    root.query_selector(selector).ok().flatten()
}

fn input(root: &Element, selector: &str) -> Option<HtmlInputElement> {
    find(root, selector)?.dyn_into().ok()
}

fn focus(el: &Element) {
    if let Some(html) = el.dyn_ref::<HtmlElement>() {
        let _ = html.focus();
    }
}

fn date(raw: Option<&str>) -> String {
    if let Some(text) = raw {
        let d = Date::new(&text.into());
        if d.get_time().is_finite() {
            return String::from(d.to_iso_string()).chars().take(10).collect();
        }
    }
    "—".into()
}

fn cell(row: &Element, tag: Option<&str>, value: &str) -> Result<Element, JsValue> {
    let doc = row.owner_document().ok_or(JsValue::NULL)?;
    let td = doc.create_element("td")?;
    row.append_child(&td)?;
    let target = if let Some(tag) = tag {
        let child = doc.create_element(tag)?;
        td.append_child(&child)?;
        child
    } else {
        td
    };
    target.set_text_content(Some(value));
    Ok(target)
}

fn table(slot: &Element, rows: &[Row]) -> Result<(), JsValue> {
    if rows.is_empty() {
        slot.set_inner_html(r#"<p class="text-body-3 text-text-secondary" data-testid="api-keys-empty">You don't have any API keys yet.</p>"#);
        return Ok(());
    }
    let doc = slot.owner_document().ok_or(JsValue::NULL)?;
    slot.set_inner_html(TABLE);
    let body = find(slot, "tbody").ok_or(JsValue::NULL)?;
    let now = Date::now();
    for (index, row) in rows.iter().enumerate() {
        let tr = doc.create_element("tr")?;
        body.append_child(&tr)?;
        cell(&tr, None, &row.name)?;
        cell(&tr, Some("code"), &format!("{}…{}", row.prefix, row.last4))?;
        let env = row.environment.label().to_ascii_lowercase();
        let status = row.display_status(now, Date::parse);
        for value in [env.as_str(), status] {
            let span = cell(&tr, Some("span"), value)?;
            span.set_class_name("DevApiKeys-badge");
            if matches!(value, "active" | "expired" | "revoked" | "live" | "test") {
                span.class_list()
                    .add_1(&format!("DevApiKeys-badge--{value}"))?;
            }
        }
        for time in [
            row.expires_at.as_deref(),
            row.last_used_at.as_deref(),
            Some(row.created_at.as_str()),
        ] {
            cell(&tr, None, &date(time))?;
        }
        let action = cell(&tr, None, "")?;
        if row.revocable() {
            action.set_inner_html(REVOKE);
            action.set_attribute("data-index", &index.to_string())?;
        }
    }
    Ok(())
}

struct Page {
    root: Element,
    new_button: Element,
    bound: Bound,
    guided: bool,
    rows: RefCell<Vec<Row>>,
    menu: RefCell<Dropdown>,
    creating: Cell<bool>,
    revoking: RefCell<HashSet<String>>,
    revision: Cell<u64>,
    copies: Cell<u64>,
}

impl Page {
    fn slot(&self, name: &str) -> Option<Element> {
        find(&self.root, &format!("[data-slot={name}]"))
    }
    fn error(&self, text: Option<&str>) {
        if let Some(e) = self.slot("error") {
            e.set_text_content(None);
            if let Some(text) = text {
                e.set_inner_html(r#"<p class="text-body-3 DevApiKeys-error" role="alert"></p>"#);
                if let Some(p) = e.first_element_child() {
                    p.set_text_content(Some(text))
                }
            }
        }
    }
    fn clear_reveal(&self) {
        self.copies.set(self.copies.get() + 1);
        if let Some(el) = self.slot("reveal") {
            if let Some(code) = find(&el, "code") {
                code.set_text_content(None)
            }
            el.set_text_content(None)
        }
    }
    fn copy(self: &Rc<Self>) {
        let Some(value) =
            find(&self.root, "[data-testid=issued-secret]").and_then(|el| el.text_content())
        else {
            return;
        };
        let revision = self.copies.get() + 1;
        self.copies.set(revision);
        let work = browser::write_text(&value).map(JsFuture::from);
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let copied = match work {
                Ok(f) => f.await.is_ok(),
                Err(_) => false,
            };
            if let Some(p) = weak
                .upgrade()
                .filter(|p| p.bound.active() && p.copies.get() == revision)
                && let Some(control) = find(&p.root, "[data-action=copy]")
            {
                control.set_text_content(Some(if copied { "Copied" } else { "Copy" }))
            }
        })
    }

    fn load(self: &Rc<Self>) {
        let rev = self.revision.get() + 1;
        self.revision.set(rev);
        let work = self.bound.request(Operation::KeyTable);
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let next = match work {
                Some(f) => f
                    .await
                    .ok()
                    .and_then(|v| v.as_string())
                    .and_then(|s| serde_json::from_str::<Vec<Row>>(&s).ok()),
                None => None,
            };
            let Some(p) = weak
                .upgrade()
                .filter(|p| p.bound.active() && p.revision.get() == rev)
            else {
                return;
            };
            let Some(slot) = p.slot("list") else { return };
            p.rows.borrow_mut().clear();
            if let Some(next) = next
                && table(&slot, &next).is_ok()
            {
                p.rows.replace(next);
                p.error(None);
            } else {
                slot.set_text_content(None);
                p.error(Some("Could not load your API keys. Please try again."));
            }
        })
    }

    fn revoke(self: &Rc<Self>, button: &Element) {
        let Some(index) = button
            .parent_element()
            .and_then(|v| v.get_attribute("data-index"))
            .and_then(|n| n.parse::<usize>().ok())
        else {
            return;
        };
        let Some(id) = self
            .rows
            .borrow()
            .get(index)
            .filter(|r| r.revocable())
            .map(|r| r.id.clone())
        else {
            return;
        };
        if !self.revoking.borrow_mut().insert(id.clone()) {
            return;
        }
        self.error(None);
        let task = self.bound.request(Operation::Revoke(id.clone()));
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let success = match task {
                Some(f) => f.await.is_ok(),
                None => false,
            };
            if let Some(p) = weak.upgrade().filter(|p| p.bound.active()) {
                p.revoking.borrow_mut().remove(&id);
                if success {
                    p.load()
                } else {
                    p.error(Some("Could not revoke the API key. Please try again."))
                }
            }
        })
    }

    fn create(self: &Rc<Self>) {
        let Some(draft) = self.draft() else { return };
        if self.creating.replace(true) {
            return;
        }
        self.error(None);
        self.validate();
        let task = self.bound.request(Operation::Issue(draft));
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let result = match task {
                Some(f) => f.await,
                None => Err(JsValue::NULL),
            };
            let Some(p) = weak.upgrade().filter(|p| p.bound.active()) else {
                return;
            };
            p.creating.set(false);
            match result {
                Ok(value) => {
                    p.close_form();
                    p.clear_reveal();
                    if let Some(slot) = p.slot("reveal") {
                        slot.set_inner_html(include_str!("reveal.html"));
                        if let Some(code) = find(&slot, "code") {
                            code.set_text_content(value.as_string().as_deref())
                        }
                    }
                    p.load()
                }
                Err(e) => {
                    p.validate();
                    p.error(Some(if e.as_string().as_deref() == Some(LIMIT_MESSAGE) {
                        LIMIT_MESSAGE
                    } else {
                        "Could not create the API key. Please try again."
                    }));
                }
            }
        })
    }
}

impl Page {
    fn open_form(&self) {
        let Some(slot) = self.slot("form") else {
            return;
        };
        self.new_button.remove();
        let (menu, scope) = Dropdown::open_form(self.guided);
        self.menu.replace(menu);
        slot.set_inner_html(include_str!("form.html"));
        if let Some(scopes) = input(&slot, "#apiKeyScopes") {
            scopes.set_value(scope)
        }
        self.update_menu();
        self.validate();
    }

    fn close_form(&self) {
        if let Some(slot) = self.slot("form") {
            slot.set_text_content(None)
        }
        self.menu.replace(Dropdown::default());
        if let Some(title) = find(&self.root, ".TitleContainer") {
            let _ = title.append_child(&self.new_button);
        }
    }

    fn draft(&self) -> Option<Draft> {
        Draft::new(
            &input(&self.root, "#apiKeyName")?.value(),
            self.menu.borrow().selected,
            &input(&self.root, "#apiKeyScopes")?.value(),
        )
    }

    fn validate(&self) {
        let Some(button) = find(&self.root, "[type=submit]") else {
            return;
        };
        let creating = self.creating.get();
        let disabled = creating || self.draft().is_none();
        let _ = button.toggle_attribute_with_force("disabled", disabled);
        for class in ["pointer-events-none", "opacity-60"] {
            let _ = button.class_list().toggle_with_force(class, disabled);
        }
        button.set_text_content(Some(if creating { "Creating…" } else { "Create" }));
    }

    fn close_menu(&self) {
        let open = self.menu.borrow_mut().highlighted.take().is_some();
        if open {
            self.update_menu()
        }
    }

    fn update_menu(&self) {
        let Some(button) = find(&self.root, "[data-action=toggle]") else {
            return;
        };
        let menu = self.menu.borrow();
        let label = menu.selected.label();
        if let Some(name) = button.first_element_child() {
            name.set_text_content(Some(label))
        }
        let _ = button.set_attribute("aria-label", &format!("Environment: {label}"));
        let open = menu.highlighted.is_some();
        let _ = button.set_attribute("aria-expanded", if open { "true" } else { "false" });
        if let Some(parent) = button.parent_element() {
            let _ = parent.class_list().toggle_with_force("select-open", open);
        }
        let Some(slot) = self.slot("options") else {
            return;
        };
        let Some(highlighted) = menu.highlighted else {
            slot.set_text_content(None);
            let _ = button.remove_attribute("aria-activedescendant");
            return;
        };
        if slot.first_element_child().is_none() {
            slot.set_inner_html(OPTIONS)
        }
        for value in [Environment::Live, Environment::Test] {
            let id = format!("apiKey-{}", value.label().to_ascii_lowercase());
            if let Some(option) = find(&slot, &format!("#{id}")) {
                let _ = option.set_attribute(
                    "aria-selected",
                    if menu.selected == value {
                        "true"
                    } else {
                        "false"
                    },
                );
                let active = value == highlighted;
                let _ = option
                    .class_list()
                    .toggle_with_force("select-input-dropdown-item-active", active);
                if active {
                    let _ = button.set_attribute("aria-activedescendant", &id);
                }
            }
        }
    }

    fn action(self: &Rc<Self>, control: &Element) {
        let action = control.get_attribute("data-action").unwrap_or_default();
        match action.as_str() {
            "new" => self.open_form(),
            "cancel" => self.close_form(),
            "copy" => self.copy(),
            "done" => self.clear_reveal(),
            "revoke" => self.revoke(control),
            "toggle" => {
                let mut menu = self.menu.borrow_mut();
                menu.highlighted = menu.highlighted.is_none().then_some(menu.selected);
                drop(menu);
                self.update_menu();
            }
            "live" | "test" => {
                self.menu.borrow_mut().choose(if action == "live" {
                    Environment::Live
                } else {
                    Environment::Test
                });
                self.update_menu();
                if let Some(trigger) = find(&self.root, "[data-action=toggle]") {
                    focus(&trigger)
                }
            }
            _ => {}
        }
    }

    fn event(self: &Rc<Self>, e: &Event) {
        if !self.bound.active() {
            return;
        }
        let Some(target) = e.target().and_then(|v| v.dyn_into::<Element>().ok()) else {
            return;
        };
        let within = self.root.contains(Some(&target));
        let in_menu = within && target.closest(".select-container").ok().flatten().is_some();
        if matches!(e.type_().as_str(), "click" | "focusin") && !in_menu {
            self.close_menu()
        }
        if !within {
            return;
        }
        match e.type_().as_str() {
            "submit" => {
                e.prevent_default();
                self.create()
            }
            "input" => self.validate(),
            "keydown" if in_menu => {
                if let Some(key) = e.dyn_ref::<KeyboardEvent>() {
                    let handled = self.menu.borrow_mut().key(&key.key());
                    if handled {
                        e.prevent_default();
                        self.update_menu();
                        if let Some(trigger) = find(&self.root, "[data-action=toggle]") {
                            focus(&trigger)
                        }
                    }
                }
            }
            "click" => {
                if let Some(control) = target.closest("button[data-action]:enabled").ok().flatten()
                    && self.root.contains(Some(&control))
                {
                    self.action(&control)
                }
            }
            "mouseover" if in_menu => {
                let value = match target.id().as_str() {
                    "apiKey-live" => Environment::Live,
                    "apiKey-test" => Environment::Test,
                    _ => return,
                };
                self.menu.borrow_mut().highlighted = Some(value);
                self.update_menu()
            }
            _ => {}
        }
    }
}

fn mount(root: Element, bound: Bound, guided: bool) -> Result<Cleanup, JsValue> {
    if !bound.active() {
        return Err(JsValue::NULL);
    }
    let doc = root.owner_document().ok_or(JsValue::NULL)?;
    root.set_inner_html(include_str!("page.html"));
    let new_button = find(&root, "[data-action=new]").ok_or(JsValue::NULL)?;
    let page = Rc::new(Page {
        root,
        new_button,
        bound,
        guided,
        menu: RefCell::default(),
        rows: RefCell::default(),
        creating: Cell::new(false),
        revoking: RefCell::default(),
        revision: Cell::new(0),
        copies: Cell::new(0),
    });
    let weak = Rc::downgrade(&page);
    let listener = Closure::<dyn Fn(Event)>::new(move |e: Event| {
        if let Some(p) = weak.upgrade() {
            p.event(&e)
        }
    });
    let callback = listener.as_ref().unchecked_ref::<Function>();
    const EVENTS: [&str; 6] = [
        "click",
        "focusin",
        "submit",
        "input",
        "keydown",
        "mouseover",
    ];
    for name in EVENTS {
        if let Err(e) = doc.add_event_listener_with_callback(name, callback) {
            for n in EVENTS {
                let _ = doc.remove_event_listener_with_callback(n, callback);
            }
            return Err(e);
        }
    }
    if guided {
        page.open_form()
    }
    page.load();
    Ok(Box::new(move || {
        for name in EVENTS {
            let _ =
                doc.remove_event_listener_with_callback(name, listener.as_ref().unchecked_ref());
        }
        page.clear_reveal();
        page.root.set_text_content(None);
    }))
}

/// Pass the route's unmodified setup parameter. Repeated values are arrays.
#[wasm_bindgen]
pub fn mount_account_keys(
    root: Element,
    client: &AccountClient,
    subscribe: Function,
    sign_out: Function,
    push: Function,
    setup: JsValue,
) -> Result<browser::Portal, JsValue> {
    let client = client.clone();
    let guided = setup.as_string().as_deref() == Some("appointment-test");
    browser::bind(
        root,
        client.read(),
        subscribe,
        sign_out,
        push,
        move |root, lease| mount(root, client.bind(lease)?, guided),
    )
}
