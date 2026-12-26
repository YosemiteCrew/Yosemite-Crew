use super::{Binding, Cleanup, Lease, REJECTION, SIGN_IN, Screen};
use js_sys::{Function, Promise, Reflect};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, Event};

#[wasm_bindgen]
pub struct Portal {
    _binding: Binding,
}

pub(crate) fn write_text(text: &str) -> Result<Promise, JsValue> {
    let window = web_sys::window().ok_or(JsValue::NULL)?;
    let clipboard = Reflect::get(&window.navigator(), &"clipboard".into())?;
    let write = Reflect::get(&clipboard, &"writeText".into())?.dyn_into::<Function>()?;
    write
        .call1(&clipboard, &JsValue::from_str(text))?
        .dyn_into()
}

fn rejected(root: Element, lease: Lease, sign_out: Function, push: Function) -> Cleanup {
    let action = Closure::<dyn Fn(Event)>::new(move |event: Event| {
        let Some(name) = event
            .target()
            .and_then(|t| t.dyn_into::<Element>().ok())
            .and_then(|e| e.closest("button[data-action]").ok().flatten())
            .and_then(|e| e.get_attribute("data-action"))
        else {
            return;
        };
        lease.action(
            &name,
            || sign_out.call0(&JsValue::UNDEFINED).is_ok(),
            |path| {
                let _ = push.call1(&JsValue::UNDEFINED, &path.into());
            },
        )
    });
    let _ = root.add_event_listener_with_callback("click", action.as_ref().unchecked_ref());
    Box::new(move || {
        let _ = root.remove_event_listener_with_callback("click", action.as_ref().unchecked_ref());
        root.set_text_content(None);
    })
}

/// Host store reads return JSON with epoch, status, role and roles.
/// Subscribe returns a disposer. Free the binding on route exit.
pub(crate) fn bind(
    root: Element,
    read: Function,
    subscribe: Function,
    sign_out: Function,
    push: Function,
    mount: impl Fn(Element, Lease) -> Result<Cleanup, JsValue> + 'static,
) -> Result<Portal, JsValue> {
    root.set_text_content(None);
    let binding = Binding::attach(
        move || serde_json::from_str(&read.call0(&JsValue::UNDEFINED).ok()?.as_string()?).ok(),
        move |notify| {
            let wake = Closure::<dyn Fn()>::new(move || notify());
            let stop = subscribe
                .call1(&JsValue::UNDEFINED, wake.as_ref())
                .ok()?
                .dyn_into::<Function>()
                .ok()?;
            Some(Box::new(move || {
                let _ = stop.call0(&JsValue::UNDEFINED);
                drop(wake);
            }))
        },
        move |screen, lease| {
            let slot = root.clone();
            match screen {
                Screen::Developer => {
                    if let Ok(dispose) = mount(slot.clone(), lease) {
                        return Box::new(move || {
                            dispose();
                            slot.set_text_content(None);
                        });
                    }
                    slot.set_text_content(None)
                }
                Screen::Rejected => {
                    slot.set_inner_html(REJECTION);
                    return rejected(slot, lease, sign_out.clone(), push.clone());
                }
                Screen::SignIn => {
                    let _ = push.call1(&JsValue::UNDEFINED, &SIGN_IN.into());
                }
                _ => {}
            }
            Box::new(move || slot.set_text_content(None))
        },
    )
    .ok_or_else(|| JsValue::from_str("Developer session unavailable"))?;
    Ok(Portal { _binding: binding })
}
