use super::configuration;
use js_sys::{Function, JsString, Promise, Reflect};
use std::{cell::Cell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Element, Event, HtmlInputElement, HtmlTemplateElement};

fn child(root: &Element, selector: &str) -> Result<Element, JsValue> {
    root.query_selector(selector)?
        .ok_or_else(|| JsValue::from_str("Missing setup control"))
}

fn selected(section: &Element, target: usize, base: &str) -> Result<(), JsValue> {
    let output =
        configuration(target, base).ok_or_else(|| JsValue::from_str("Invalid configuration"))?;
    child(section, ".MCPExportSubtitle")?.set_text_content(Some(output.label));
    child(section, ".MCPExportPre")?.set_text_content(Some(&output.text));
    child(section, ".MCPExportNote")?.toggle_attribute_with_force("hidden", !output.needs_key())?;
    for index in 0..super::LABELS.len() {
        let button = child(section, &format!("button[data-option=\"{index}\"]"))?;
        let active = index == target;
        button.set_attribute("aria-selected", if active { "true" } else { "false" })?;
        button.class_list().toggle_with_force("is-active", active)?;
    }
    Ok(())
}

struct View {
    root: Element,
    field: HtmlInputElement,
    base: String,
    option: Cell<usize>,
    empty_hint: Element,
    filled_hint: Element,
    panel: HtmlTemplateElement,
}

impl View {
    fn refresh(&self) -> Result<(), JsValue> {
        let value =
            Reflect::get(&self.field, &JsValue::from_str("value"))?.dyn_into::<JsString>()?;
        let panel = self.root.query_selector(".MCPExport")?;
        if (value.length() > 0) == panel.is_some() {
            return Ok(());
        }
        if let Some(panel) = panel {
            panel.remove();
            self.filled_hint
                .replace_with_with_node_1(&self.empty_hint)?;
        } else {
            let copy = self.panel.content().clone_node_with_deep(true)?;
            let panel = copy
                .first_child()
                .ok_or_else(|| JsValue::from_str("Missing setup panel"))?
                .dyn_into::<Element>()?;
            selected(&panel, 0, &self.base)?;
            self.option.set(0);
            self.empty_hint
                .replace_with_with_node_1(&self.filled_hint)?;
            child(&self.root, ".MCPField")?.after_with_node_1(&panel)?;
        }
        Ok(())
    }

    fn click(&self, event: Event) -> Result<(), JsValue> {
        let Some(target) = event.target().and_then(|e| e.dyn_into::<Element>().ok()) else {
            return Ok(());
        };
        let Some(button) = target.closest("button")? else {
            return Ok(());
        };
        let Some(panel) = button.closest(".MCPExport")? else {
            return Ok(());
        };
        if let Some(index) = button
            .get_attribute("data-option")
            .and_then(|i| i.parse::<usize>().ok())
        {
            selected(&panel, index, &self.base)?;
            self.option.set(index);
            return Ok(());
        }
        if button.class_list().contains("MCPExportCopy") {
            let text = configuration(self.option.get(), &self.base)
                .ok_or_else(|| JsValue::from_str("Invalid configuration"))?
                .text;
            let caption = child(&button, "span")?;
            spawn_local(async move {
                let _ = copy(&text, caption).await;
            });
        }
        Ok(())
    }
}

async fn copy(text: &str, caption: Element) -> Result<(), JsValue> {
    let window = web_sys::window().ok_or(JsValue::NULL)?;
    let clipboard = Reflect::get(&window.navigator(), &"clipboard".into())?;
    let write = Reflect::get(&clipboard, &"writeText".into())?.dyn_into::<Function>()?;
    let promise = write
        .call1(&clipboard, &JsValue::from_str(text))?
        .dyn_into::<Promise>()?;
    JsFuture::from(promise).await?;
    if !caption.is_connected() {
        return Ok(());
    }
    let reset = caption.clone();
    let callback = Closure::once_into_js(move || reset.set_text_content(Some("Copy")));
    window.set_timeout_with_callback_and_timeout_and_arguments_0(callback.unchecked_ref(), 1500)?;
    caption.set_text_content(Some("Copied"));
    Ok(())
}

#[wasm_bindgen]
pub struct McpBindings {
    view: Rc<View>,
    input: Closure<dyn FnMut(Event)>,
    click: Closure<dyn FnMut(Event)>,
}

/// Attach to the portal's existing labelled page after access is granted.
#[wasm_bindgen]
pub fn mount_mcp(root: Element, base: String) -> Result<McpBindings, JsValue> {
    let base = super::portal_address(option_env!("NEXT_PUBLIC_BASE_URL").unwrap_or(""), &base)
        .ok_or_else(|| JsValue::from_str("Invalid portal API address"))?
        .to_owned();
    let panel = child(&root, "template")?.dyn_into::<HtmlTemplateElement>()?;
    let hint = child(&root, "template + template")?.dyn_into::<HtmlTemplateElement>()?;
    let filled_hint = hint
        .content()
        .first_element_child()
        .ok_or_else(|| JsValue::from_str("Missing setup hint"))?;
    let view = Rc::new(View {
        field: child(&root, ".MCPInput")?.dyn_into::<HtmlInputElement>()?,
        empty_hint: child(&root, ".MCPText--hint")?,
        option: Cell::new(0),
        root,
        base,
        panel,
        filled_hint,
    });
    view.refresh()?;
    let edit = Rc::clone(&view);
    let input = Closure::<dyn FnMut(Event)>::new(move |_| {
        let _ = edit.refresh();
    });
    let action = Rc::clone(&view);
    let click = Closure::<dyn FnMut(Event)>::new(move |e| {
        let _ = action.click(e);
    });
    let bindings = McpBindings { view, input, click };
    bindings
        .view
        .field
        .add_event_listener_with_callback("input", bindings.input.as_ref().unchecked_ref())?;
    bindings
        .view
        .root
        .add_event_listener_with_callback("click", bindings.click.as_ref().unchecked_ref())?;
    Ok(bindings)
}

impl Drop for McpBindings {
    fn drop(&mut self) {
        let _ = self
            .view
            .field
            .remove_event_listener_with_callback("input", self.input.as_ref().unchecked_ref());
        let _ = self
            .view
            .root
            .remove_event_listener_with_callback("click", self.click.as_ref().unchecked_ref());
        self.view.field.set_value("");
        let _ = self.view.refresh();
    }
}
