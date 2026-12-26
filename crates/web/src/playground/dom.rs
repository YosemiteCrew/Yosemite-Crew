//! Reuse live controls so edits, focus and selection survive result updates.
use crate::Playground;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlInputElement, HtmlSelectElement, HtmlTemplateElement, Node};

fn attributes(current: &Element, desired: &Element) -> Result<(), JsValue> {
    for name in current
        .get_attribute_names()
        .iter()
        .filter_map(|s| s.as_string())
    {
        if !desired.has_attribute(&name) {
            current.remove_attribute(&name)?;
        }
    }
    for name in desired
        .get_attribute_names()
        .iter()
        .filter_map(|s| s.as_string())
    {
        if let Some(value) = desired.get_attribute(&name)
            && current.get_attribute(&name).as_ref() != Some(&value)
        {
            current.set_attribute(&name, &value)?;
        }
    }
    Ok(())
}

fn reconcile(parent: &Node, desired: &Node) -> Result<(), JsValue> {
    let mut current = parent.first_child();
    let mut next = desired.first_child();
    while let Some(node) = next {
        next = node.next_sibling();
        let Some(live) = current.take() else {
            parent.append_child(&node)?;
            continue;
        };
        current = live.next_sibling();
        if live.is_equal_node(Some(&node)) {
            continue;
        }
        if live.node_name() != node.node_name() {
            parent.replace_child(&node, &live)?;
        } else if let (Some(a), Some(b)) = (live.dyn_ref::<Element>(), node.dyn_ref::<Element>()) {
            if a.id() != b.id() || a.get_attribute("data-field") != b.get_attribute("data-field") {
                parent.replace_child(&node, &live)?;
                continue;
            }
            attributes(a, b)?;
            let index = b
                .dyn_ref::<HtmlSelectElement>()
                .map(HtmlSelectElement::selected_index);
            reconcile(&live, &node)?;
            if let Some(input) = a.dyn_ref::<HtmlInputElement>()
                && input.type_() != "password"
            {
                let value = b.get_attribute("value").unwrap_or_default();
                if input.value() != value {
                    input.set_value(&value);
                }
            }
            if let (Some(select), Some(index)) = (a.dyn_ref::<HtmlSelectElement>(), index)
                && select.selected_index() != index
            {
                select.set_selected_index(index);
            }
        } else {
            live.set_node_value(node.node_value().as_deref());
        }
    }
    while let Some(extra) = current {
        current = extra.next_sibling();
        parent.remove_child(&extra)?;
    }
    Ok(())
}

pub(super) fn render(root: &Element, state: &Playground, now: f64) -> Result<(), JsValue> {
    let document = root.owner_document().ok_or(JsValue::NULL)?;
    let template = document
        .create_element("template")?
        .dyn_into::<HtmlTemplateElement>()?;
    template.set_inner_html(&state.render(now));
    reconcile(root, &template.content())
}

pub(super) fn clear(root: &Element) {
    if let Ok(Some(key)) = root.query_selector("#pg-key")
        && let Some(input) = key.dyn_ref::<HtmlInputElement>()
    {
        input.set_value("");
    }
    root.set_text_content(None);
}
