//! The page's own buttons, panels and marks on the bridge: `vectorcraft:taskBar` heard, and `vectorcraft:taskBarAction`
//! and `vectorcraft:selection` told (`crate::protocol::page`, `vectorcraft_ui_egui::host_page`).

use std::cell::{Cell, RefCell};

use vectorcraft_ui_egui::VectorcraftApp;
use vectorcraft_ui_egui::host_page::task_bar::Action;
use wasm_bindgen::JsValue;

use super::{Bridge, boolean, field};
use crate::protocol::page as rules;

/// The kinds of message [`Bridge::hear_page`] reads.
pub(super) const KINDS: [&str; 1] = ["taskBar"];

/// What the bridge holds of these messages until the next frame applies them, and what it last told the page.
#[derive(Default)]
pub(super) struct Page {
    task_bar: RefCell<Option<Vec<Action>>>,
    /// The document in front when the selection was last told: the same ids in another one are another selection.
    selection_doc: Cell<Option<u64>>,
    selection: RefCell<rules::Reported<Vec<u64>>>,
}

impl Bridge {
    pub(super) fn hear_page(&self, _kind: &str, data: &JsValue) -> Result<(), String> {
        *self.state.page.task_bar.borrow_mut() = Some(rules::task_bar(actions(data))?);
        Ok(())
    }

    /// Before each frame: what the page sent since the last.
    pub(super) fn apply_page(&self, app: &mut VectorcraftApp) {
        if let Some(actions) = self.state.page.task_bar.borrow_mut().take() {
            app.host_page.task_bar = actions;
        }
    }

    /// After each frame: tell the page what was clicked, and the objects selected when they changed.
    pub(crate) fn report_page(&self, app: &mut VectorcraftApp) {
        for (id, selected) in std::mem::take(&mut app.host_page.task_bar_clicked) {
            self.tell("taskBarAction", &[("id", id.into()), ("selection", ids(selected.iter().map(|id| id.0)))]);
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
            })
            .collect(),
    )
}
