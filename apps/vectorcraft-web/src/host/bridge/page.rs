//! The page's own buttons, panels and marks on the bridge: `vectorcraft:taskBar`, `vectorcraft:panel`,
//! `vectorcraft:masks` and `vectorcraft:artboardBadges` heard, and `vectorcraft:taskBarAction`,
//! `vectorcraft:panelEvent` and `vectorcraft:selection` told (`crate::protocol::page`,
//! `vectorcraft_ui_egui::host_page`).

use std::cell::{Cell, RefCell};

use vectorcraft_ui_egui::host_page::panels::{self, HostPanelEvent};
use vectorcraft_ui_egui::host_page::task_bar::Action;
use vectorcraft_ui_egui::{VectorcraftApp, host_page};
use wasm_bindgen::{JsCast as _, JsValue};

use super::{Bridge, boolean, field};
use crate::protocol::Field;
use crate::protocol::page as rules;

/// The kinds of message [`Bridge::hear_page`] reads.
pub(super) const KINDS: [&str; 4] = ["taskBar", "panel", "masks", "artboardBadges"];

/// What the bridge holds of these messages until the next frame applies them, and what it last told the page.
#[derive(Default)]
pub(super) struct Page {
    task_bar: RefCell<Option<Vec<Action>>>,
    /// The panel messages heard, in order.
    panels: RefCell<Vec<rules::PanelMessage>>,
    masks: RefCell<Option<rules::MasksMessage>>,
    badges: RefCell<Option<rules::BadgesMessage>>,
    /// The document in front when the selection was last told: the same ids in another one are another selection.
    selection_doc: Cell<Option<u64>>,
    selection: RefCell<rules::Reported<Vec<u64>>>,
}

impl Bridge {
    pub(super) fn hear_page(&self, kind: &str, data: &JsValue) -> Result<(), String> {
        let page = &self.state.page;
        match kind {
            "panel" => self.hear_panel(data)?,
            "masks" => *page.masks.borrow_mut() = Some(rules::masks(boolean(data, "clear"), number(data, "image"))?),
            "artboardBadges" => *page.badges.borrow_mut() = Some(rules::artboard_badges(number(data, "uid"), badges(data))?),
            _ => *page.task_bar.borrow_mut() = Some(rules::task_bar(actions(data))?),
        }
        Ok(())
    }

    fn hear_panel(&self, data: &JsValue) -> Result<(), String> {
        rules::room_in_panel_queue(self.state.page.panels.borrow().len())?;
        // `content` is counted before the whole is made into text, which is then bounded in all
        // before it is parsed (`rules::panel_json`).
        let too_long = |key: &str| {
            js_sys::Reflect::get(data, &JsValue::from_str(key))
                .is_ok_and(|v| js_sys::Array::is_array(&v) && js_sys::Array::from(&v).length() as usize > rules::MAX_PANEL_ITEMS)
        };
        if too_long("content") {
            return Err(format!("vectorcraft:panel: `content` is an array of at most {} items", rules::MAX_PANEL_ITEMS));
        }
        // Its items nest: read as JSON, the rules in `rules::panel`.
        let text = js_sys::JSON::stringify(data).ok().and_then(|s| s.as_string());
        let message = text
            .ok_or_else(|| "vectorcraft:panel is a plain object".to_string())
            .and_then(|t| rules::panel_json(&t))
            .and_then(|v| rules::panel(&v))?;
        self.state.page.panels.borrow_mut().push(message);
        Ok(())
    }

    /// Before each frame: what the page sent since the last.
    pub(super) fn apply_page(&self, app: &mut VectorcraftApp) {
        if let Some(actions) = self.state.page.task_bar.borrow_mut().take() {
            app.host_page.task_bar = actions;
        }
        // Taken before the loop: a refusal posted in it may bring a message from the page, which adds to them.
        let messages = std::mem::take(&mut *self.state.page.panels.borrow_mut());
        for message in messages {
            match message {
                rules::PanelMessage::Show(panel) => {
                    let shown = &app.host_page.panels.panels;
                    match rules::room_for_panel(shown.iter().any(|p| p.id == panel.id), shown.len()) {
                        Ok(()) => panels::show_panel(app, panel),
                        Err(error) => self.post_failed(&error),
                    }
                }
                rules::PanelMessage::Close(id) => panels::close_panel(app, &id),
            }
        }
    }

    /// After the app opened what came in: the page's marks, so one for a document it sent with them lands on that one.
    pub(crate) fn mark(&self, app: &mut VectorcraftApp) {
        // Taken before anything is posted: a page may answer a refusal with another message at once.
        let masks = self.state.page.masks.borrow_mut().take();
        let badges = self.state.page.badges.borrow_mut().take();
        let masked = match masks {
            Some(rules::MasksMessage::Show { image }) => host_page::masks::set_masks(app, image),
            Some(rules::MasksMessage::Clear) => {
                host_page::masks::clear_masks(app);
                Ok(())
            }
            None => Ok(()),
        };
        let badged = badges.map_or(Ok(()), |message| host_page::badges::set_badges(app, message.uid, message.badges));
        for error in [masked, badged].into_iter().filter_map(Result::err) {
            self.post_failed(&error);
        }
    }

    /// After each frame: tell the page what was clicked, and the objects selected when they changed.
    pub(crate) fn report_page(&self, app: &mut VectorcraftApp) {
        for (id, selected) in std::mem::take(&mut app.host_page.task_bar_clicked) {
            self.tell("taskBarAction", &[("id", id.into()), ("selection", ids(selected.iter().map(|id| id.0)))]);
        }
        for event in std::mem::take(&mut app.host_page.panels.events) {
            let (panel, id, kind, what) = match event {
                HostPanelEvent::Click { panel, id, selection } => (panel, id, "click", ("selection", ids(selection.iter().map(|id| id.0)))),
                HostPanelEvent::Change { panel, id, value } => {
                    let value = match value {
                        serde_json::Value::Bool(b) => JsValue::from_bool(b),
                        serde_json::Value::String(s) => JsValue::from_str(&s),
                        _ => JsValue::NULL,
                    };
                    (panel, id, "change", ("value", value))
                }
            };
            self.tell("panelEvent", &[("panel", panel.into()), ("id", id.into()), ("kind", kind.into()), what]);
        }
        let st = app.session.active();
        let selected = st.map(|st| st.selection.objects.iter().map(|id| id.0).collect()).unwrap_or_default();
        let page = &self.state.page;
        let changed = rules::selection_changed(&mut page.selection.borrow_mut(), &page.selection_doc, st.map(|st| st.uid), selected)
            .map(|now| ids(now.iter().copied()));
        if let Some(now) = changed {
            self.tell("selection", &[("ids", now)]);
        }
    }

    fn tell(&self, kind: &str, fields: &[(&str, JsValue)]) {
        if let Err(e) = self.channel().post(kind, fields) {
            log::error!("vectorcraft-web: couldn't post vectorcraft:{kind}: {e}");
        }
    }
}

/// Objects' ids as an array. A JavaScript number holds each exactly.
fn ids(objects: impl Iterator<Item = u64>) -> JsValue {
    objects.map(|id| JsValue::from_f64(id as f64)).collect::<js_sys::Array>().into()
}

/// A `vectorcraft:taskBar`'s `actions`: each action's fields as far as they read (`None`: not an
/// array, or one too long to read: `rules::task_bar` refuses it).
fn actions(data: &JsValue) -> Option<Vec<rules::TaskBarActionFields>> {
    let v = js_sys::Reflect::get(data, &JsValue::from_str("actions")).ok()?;
    if !js_sys::Array::is_array(&v) {
        return None;
    }
    let array = js_sys::Array::from(&v);
    if array.length() as usize > rules::MAX_TASK_BAR_ACTIONS {
        return None;
    }
    Some(
        array
            .iter()
            .map(|a| rules::TaskBarActionFields {
                id: field(&a, "id"),
                label: field(&a, "label"),
                icon: field(&a, "icon"),
                when: field(&a, "when"),
                linked: boolean(&a, "linked"),
                enabled: boolean(&a, "enabled"),
                panel: field(&a, "panel"),
            })
            .collect(),
    )
}

/// A number field: left out (or `null`), a number, or something else.
fn number(data: &JsValue, key: &str) -> Field<f64> {
    match js_sys::Reflect::get(data, &JsValue::from_str(key)) {
        Ok(v) if v.is_undefined() || v.is_null() => Field::Absent,
        Ok(v) => v.as_f64().map_or(Field::Wrong, Field::Given),
        Err(_) => Field::Wrong,
    }
}

/// A `vectorcraft:artboardBadges` message's `badges`: none when it is no array, or one longer than
/// [`rules::MAX_BADGES`], which is then neither copied nor read.
fn badges(data: &JsValue) -> Option<Vec<rules::BadgeFields>> {
    let v = js_sys::Reflect::get(data, &JsValue::from_str("badges")).ok()?;
    if !js_sys::Array::is_array(&v) {
        return None;
    }
    // Read where it is: `Array::from` would copy a list of any length first.
    let array: &js_sys::Array = v.unchecked_ref();
    if array.length() as usize > rules::MAX_BADGES {
        return None;
    }
    Some(
        array
            .iter()
            .map(|b| rules::BadgeFields {
                artboard: number(&b, "artboard"),
                icon: bounded_field(&b, "icon", rules::MAX_ACTION_ICON_CHARS),
                tooltip: bounded_field(&b, "tooltip", rules::MAX_BADGE_TOOLTIP_CHARS),
            })
            .collect(),
    )
}

/// [`field`] for a string of at most `max_chars` characters: a longer one is `Wrong` by its
/// length, without a copy of it ([`rules::bounded_text`]).
fn bounded_field(data: &JsValue, key: &str, max_chars: usize) -> Field<String> {
    match js_sys::Reflect::get(data, &JsValue::from_str(key)) {
        Ok(v) if v.is_undefined() || v.is_null() => Field::Absent,
        Ok(v) => match v.dyn_ref::<js_sys::JsString>() {
            Some(text) => rules::bounded_text(text.length(), max_chars, || v.as_string()),
            None => Field::Wrong,
        },
        Err(_) => Field::Wrong,
    }
}
