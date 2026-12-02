//! The messages VectorCraft adds to the host contract (`docs/web-embed.md`): kinds
//! `craft-web-host`'s `Host` has no variant for (`configure`, `recoveryEntries`, `emptyLink`, the
//! recovery writes), and the extra fields it leaves unread on the kinds it does have (`open`'s
//! `title`, `saved`'s `ok`). They travel as the contract's own messages do, on the transport
//! `Host::connect` chose: same-origin `postMessage` with the parent window (`?host=parent`), or
//! `CustomEvent`s on the canvas (`data-host="page"`), typed `vectorcraft:<kind>`.

use std::rc::Rc;

use craft_web_host::{Mode, message_type};
use wasm_bindgen::JsCast as _;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;

/// The app id in the messages' types.
const APP: &str = "vectorcraft";

/// The host's transport for VectorCraft's own messages.
#[derive(Clone)]
pub(crate) enum Channel {
    /// The same-origin parent window; only it is heard and answered.
    Parent { window: web_sys::Window, parent: web_sys::Window, origin: String },
    /// The app's canvas; messages are `CustomEvent`s on it.
    Page { canvas: web_sys::EventTarget },
}

impl Channel {
    /// The channel of the host `mode` on `canvas`, under the rules `Host::connect` applies: `None`
    /// with no framing parent, an opaque origin, or a parent on another origin.
    pub(crate) fn connect(mode: Mode, canvas: &web_sys::Element) -> Option<Self> {
        let window = web_sys::window()?;
        Some(match mode {
            Mode::Parent => {
                let parent = window.parent().ok().flatten()?;
                if js_sys::Object::is(&parent, &window) {
                    return None;
                }
                let origin = window.location().origin().ok()?;
                if origin == "null" || parent.location().origin().ok()? != origin {
                    return None;
                }
                Self::Parent { window, parent, origin }
            }
            Mode::Page => Self::Page { canvas: canvas.clone().into() },
        })
    }

    /// Hear the host's messages of `kinds` (the part of the type after `vectorcraft:`), each
    /// handed to `handler` with its kind and its fields. The listeners live as long as the page.
    /// `Fn`, as `Host::listen`'s are: a page host may dispatch a message while one is running.
    pub(crate) fn listen(&self, kinds: &'static [&'static str], handler: impl Fn(&'static str, &JsValue) + 'static) {
        let handler = Rc::new(handler);
        match self {
            Self::Parent { window, parent, origin } => {
                let (parent, origin) = (parent.clone(), origin.clone());
                let on_message = Closure::<dyn Fn(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
                    // `craft-web-host`'s own rule for who is heard (its `same_source` is private).
                    if !crate::protocol::same_source(&event.origin(), &origin, event.source().map(|s| js_sys::Object::is(&s, &parent))) {
                        return;
                    }
                    let data = event.data();
                    let Some(kind) = string(&data, "type").and_then(|t| kinds.iter().copied().find(|k| t == message_type(APP, k))) else { return };
                    handler(kind, &data);
                });
                if window.add_event_listener_with_callback("message", on_message.as_ref().unchecked_ref()).is_ok() {
                    on_message.forget();
                }
            }
            Self::Page { canvas } => {
                for &kind in kinds {
                    let handler = handler.clone();
                    let on_event = Closure::<dyn Fn(web_sys::CustomEvent)>::new(move |event: web_sys::CustomEvent| handler(kind, &event.detail()));
                    if canvas.add_event_listener_with_callback(&message_type(APP, kind), on_event.as_ref().unchecked_ref()).is_ok() {
                        on_event.forget();
                    }
                }
            }
        }
    }

    /// Post `vectorcraft:<kind>` with `fields` to the host; `transfer` is a buffer among them that
    /// goes as a transferred `ArrayBuffer` in parent mode.
    pub(crate) fn post(&self, kind: &str, fields: &[(&str, JsValue)], transfer: Option<&js_sys::ArrayBuffer>) -> Result<(), String> {
        let error = |e: JsValue| e.as_string().unwrap_or_else(|| format!("{e:?}"));
        let object = js_sys::Object::new();
        for (key, value) in fields {
            js_sys::Reflect::set(&object, &JsValue::from_str(key), value).map_err(error)?;
        }
        let message_type = message_type(APP, kind);
        match self {
            Self::Parent { parent, origin, .. } => {
                js_sys::Reflect::set(&object, &JsValue::from_str("type"), &message_type.as_str().into()).map_err(error)?;
                match transfer {
                    Some(buffer) => parent.post_message_with_transfer(&object, origin, &js_sys::Array::of1(buffer)),
                    None => parent.post_message(&object, origin),
                }
                .map_err(error)
            }
            Self::Page { canvas } => {
                let init = web_sys::CustomEventInit::new();
                init.set_detail(&object.into());
                let event = web_sys::CustomEvent::new_with_event_init_dict(&message_type, &init).map_err(error)?;
                canvas.dispatch_event(&event).map(|_| ()).map_err(error)
            }
        }
    }
}

/// `data`'s string field `key`.
pub(crate) fn string(data: &JsValue, key: &str) -> Option<String> {
    js_sys::Reflect::get(data, &JsValue::from_str(key)).ok()?.as_string()
}
