//! Panels the page fills (`vectorcraft:panel`, docs/web-embed.md): the page says
//! what a panel holds in a small vocabulary of items (text, buttons, a row of buttons, a text area,
//! a checkbox, a separator, a list), VectorCraft draws them with its own widgets, and every click
//! and change goes back to the page (`vectorcraft:panelEvent`). Nothing here runs a command.
//!
//! A panel is shown one of two ways:
//! - `taskBar`: a popover under the Contextual Task Bar, opened and closed by the page's task bar
//!   action that names it ([`super::task_bar::Action::panel`]), as Shape Properties opens.
//! - `dock`: a panel of the docking system, `host:<id>`, which floats, tabs, docks and closes as any
//!   other; `window.panel {panel: "host:<id>"}` shows it.

use std::collections::HashMap;
use std::sync::Arc;

use craft::behavior::IconId;
use craft::theme::Variant;
use craft::theme::variant::Tone as Paint;
use craft::ui::buttons::{Button, IconButton};
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::{Divider, Shade, Text};
use craft::ui::popover::Popover;
use craft::ui::primitives::IconSpec;
use craft::ui::text::TextField;
use egui::Ui;
use serde_json::{Value, json};

use crate::VectorcraftApp;

/// What every docked host panel's id starts with.
pub const PREFIX: &str = "host:";

/// A panel the host page filled.
#[derive(Clone, Debug, PartialEq)]
pub struct HostPanel {
    /// The page's name for it, unique among its panels.
    pub id: String,
    /// Its tab's title, already in the user's language.
    pub title: String,
    pub anchor: HostPanelAnchor,
    pub content: Vec<HostItem>,
}

/// Where a host panel shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostPanelAnchor {
    /// A popover under the Contextual Task Bar, from the page's action naming it.
    TaskBar,
    /// A panel of the docking system, `host:<id>`.
    Dock,
}

/// How a text reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Plain,
    Hint,
    Error,
}

/// A button of a host panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostButton {
    pub id: String,
    pub label: String,
    pub primary: bool,
    pub enabled: bool,
    /// One of the app's icons, drawn in place of the label (which becomes its tooltip and its
    /// name to a screen reader); none, or one the app doesn't have, and the label is shown.
    pub icon: Option<String>,
}

/// A row of a host panel's list, with its buttons.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostListItem {
    pub id: String,
    pub text: String,
    pub tone: Tone,
    pub buttons: Vec<HostButton>,
}

/// One item of a host panel, top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub enum HostItem {
    Text { text: String, tone: Tone },
    Button(HostButton),
    Row(Vec<HostButton>),
    TextArea { id: String, label: String, value: String, placeholder: String, max_chars: usize },
    Checkbox { id: String, label: String, checked: bool, enabled: bool },
    Separator,
    List(Vec<HostListItem>),
}

/// What the page hears from its panels: a click (with the objects selected then) or a change.
#[derive(Clone, Debug, PartialEq)]
pub enum HostPanelEvent {
    Click { panel: String, id: String, selection: Vec<vectorcraft_doc::NodeId> },
    Change { panel: String, id: String, value: Value },
}

/// The host panels' state that lives between frames: the text each text area holds while the user
/// edits it (by `<panel>/<field>`), the field that has the keyboard, and the events not yet heard.
#[derive(Clone, Debug, Default)]
pub struct HostPanels {
    /// The dock, the task bar and its cached inputs share each definition until the page replaces it.
    pub panels: Vec<Arc<HostPanel>>,
    pub texts: HashMap<String, String>,
    pub focused: Option<String>,
    /// The field that has the keyboard as its panel and item ids, and the pass that last drew it:
    /// a field not drawn by the end of a pass has let go of the keyboard ([`end_stale_focus`]).
    pub focus_drawn: Option<(String, String, u64)>,
    pub events: Vec<HostPanelEvent>,
    /// The task bar popover open, by its panel's id. Kept here, not by the frame it was last drawn
    /// in, so a step that selects something else for a moment (the page's own, run on the
    /// selection) doesn't close it: only its button, Escape or a click outside it does.
    pub open: Option<String>,
}

/// The key of field `field` of panel `panel` in [`HostPanels::texts`]: the panel's id with its `%`
/// and `/` escaped, so a panel id holding a `/` never names another panel's field.
fn key(panel: &str, field: &str) -> String {
    format!("{}{field}", key_prefix(panel))
}

/// What every key of panel `panel`'s fields starts with ([`key`]).
fn key_prefix(panel: &str) -> String {
    format!("{}/", panel.replace('%', "%25").replace('/', "%2F"))
}

/// A panel the page sent, added or put in place of the one of its id. A text area's value the page
/// sent again is taken unless the user is editing that field, so the page can send the panel again
/// without undoing what is being typed. A docked panel keeps its place, and leaves the dock when it is sent for the
/// task bar.
pub fn show_panel(app: &mut VectorcraftApp, panel: HostPanel) {
    let state = &mut app.host_page.panels;
    // A text area the new content no longer has takes its value with it.
    let kept: Vec<String> =
        panel.content.iter().filter_map(|i| if let HostItem::TextArea { id, .. } = i { Some(key(&panel.id, id)) } else { None }).collect();
    let prefix = key_prefix(&panel.id);
    state.texts.retain(|k, _| !k.starts_with(&prefix) || kept.contains(k));
    // One that had the keyboard has let go of it; the page took it away, so it hears no more of it.
    if state.focused.as_ref().is_some_and(|k| k.starts_with(&prefix) && !kept.contains(k)) {
        state.focused = None;
    }
    if state.focus_drawn.as_ref().is_some_and(|(of, id, _)| *of == panel.id && !kept.contains(&key(of, id))) {
        state.focus_drawn = None;
    }
    for item in &panel.content {
        if let HostItem::TextArea { id, value, .. } = item {
            let k = key(&panel.id, id);
            if state.focused.as_deref() != Some(k.as_str()) {
                state.texts.insert(k, value.clone());
            }
        }
    }
    let panel = Arc::new(panel);
    match state.panels.iter_mut().find(|p| p.id == panel.id) {
        Some(p) => {
            let left = (p.anchor == HostPanelAnchor::Dock && panel.anchor != HostPanelAnchor::Dock).then(|| panel.id.clone());
            *p = panel;
            if let Some(id) = left {
                undock(app, &id);
            }
        }
        None => state.panels.push(panel),
    }
}

/// Take the page's panel `id` out of the dock as the user closes it. One never shown has no place to leave, so the
/// command's error says nothing to anyone.
fn undock(app: &mut VectorcraftApp, id: &str) {
    let _ = app.run("window.panel.close", json!({ "panel": format!("{PREFIX}{id}") }));
}

/// The page's panel `id` taken away (nothing when there is none); a docked one leaves the dock.
pub fn close_panel(app: &mut VectorcraftApp, id: &str) {
    let state = &mut app.host_page.panels;
    let was = state.panels.iter().position(|p| p.id == id).map(|i| state.panels.remove(i));
    let prefix = key_prefix(id);
    state.texts.retain(|k, _| !k.starts_with(&prefix));
    // Taken away, it no longer has the keyboard, and its popover opens again only from its action.
    if state.focus_drawn.as_ref().is_some_and(|(panel, ..)| panel == id) {
        state.focused = None;
        state.focus_drawn = None;
    }
    if state.open.as_deref() == Some(id) {
        state.open = None;
    }
    if was.is_some_and(|p| p.anchor == HostPanelAnchor::Dock) {
        undock(app, id);
    }
}

/// The page's panel `id` of a docked panel's id (`host:<id>`), when it has one.
pub fn docked(app: &VectorcraftApp, panel: &str) -> Option<Arc<HostPanel>> {
    let id = panel.strip_prefix(PREFIX)?;
    app.host_page.panels.panels.iter().find(|p| p.id == id && p.anchor == HostPanelAnchor::Dock).cloned()
}

/// Whether `panel` is a host panel's docking id (`host:<id>`).
pub fn is_host(panel: &str) -> bool {
    panel.strip_prefix(PREFIX).is_some_and(|id| !id.is_empty() && id.chars().count() <= 100)
}

/// Shows the page's panel `panel` in the dock where that differs from the app's own panels: it floats the first time,
/// tall enough for a form, and one in front of its window stays there, since the page shows it from a button that a
/// person presses again to see it. `None` for any other panel or place.
pub(crate) fn place(app: &mut VectorcraftApp, panel: &str, visible: bool) -> Option<Result<Value, String>> {
    use crate::panel_docking::{floating_window, layout_of};
    if !is_host(panel) {
        return None;
    }
    let layout = layout_of(&app.ui);
    if visible && floating_window(layout, panel).is_some() {
        return Some(app.run("window.panel.activate", json!({ "panel": panel })));
    }
    let known = layout.contains(&panel.to_owned()) || app.ui.dock_workspace.hidden().iter().any(|(hidden, _)| hidden == panel);
    (!known).then(|| app.run("window.panel.float", json!({ "panel": panel, "height": FLOAT_HEIGHT })))
}

/// The height a panel floats at the first time it shows, in points.
pub const FLOAT_HEIGHT: f64 = 560.0;

/// After every panel had its chance to draw in this pass: a text area that has the keyboard but
/// wasn't drawn (its panel closed, or not shown) has let go of it; the page hears its text once
/// more, as when it loses the keyboard while drawn, and a value the page sends is taken again.
pub fn end_stale_focus(app: &mut VectorcraftApp, ctx: &egui::Context) {
    let state = &mut app.host_page.panels;
    if state.focus_drawn.as_ref().is_none_or(|(.., pass)| *pass == ctx.cumulative_pass_nr()) {
        return;
    }
    end_focus(state);
}

/// A field can lose focus before it is drawn, when another field takes the keyboard.
fn end_focus(state: &mut HostPanels) {
    state.focused = None;
    if let Some((panel, id, _)) = state.focus_drawn.take()
        && let Some(text) = state.texts.get(&key(&panel, &id))
    {
        state.events.push(HostPanelEvent::Change { panel, id, value: Value::String(text.clone()) });
    }
}

/// A docked host panel's body, as a panel of the docking system draws it.
pub fn show_docked(app: &mut VectorcraftApp, ui: &mut Ui, panel: &str) {
    match docked(app, panel) {
        Some(p) => show(app, ui, &p),
        None => {
            Text::new(tl!("Nothing here.")).shade(Shade::Muted).show(ui);
        }
    }
}

/// Panel `p`'s items, drawn with VectorCraft's own widgets; what the user does is kept for the page.
pub fn show(app: &mut VectorcraftApp, ui: &mut Ui, p: &HostPanel) {
    let selection = app.session.active().map(|st| st.selection.objects.as_slice()).unwrap_or_default();
    let state = &mut app.host_page.panels;
    let click = |id: &str, events: &mut Vec<HostPanelEvent>| {
        events.push(HostPanelEvent::Click { panel: p.id.clone(), id: id.to_string(), selection: selection.to_vec() });
    };
    ui.set_min_width(240.0);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        for item in &p.content {
            match item {
                HostItem::Text { text, tone } => text_item(ui, text, *tone),
                HostItem::Button(b) => {
                    if button(ui, b) {
                        click(&b.id, &mut state.events);
                    }
                }
                HostItem::Row(buttons) => {
                    ui.horizontal_wrapped(|ui| {
                        for b in buttons {
                            if button(ui, b) {
                                click(&b.id, &mut state.events);
                            }
                        }
                    });
                }
                HostItem::TextArea { id, label, placeholder, max_chars, .. } => {
                    text_area(ui, state, &p.id, id, label, placeholder, *max_chars);
                }
                HostItem::Checkbox { id, label, checked, enabled } => {
                    let shown = Checkbox::new(Bind::given(*checked)).label(label.clone()).id_salt((&p.id, id)).enabled(*enabled).show(ui);
                    if let Some(now) = shown.value().copied().filter(|now| now != checked) {
                        state.events.push(HostPanelEvent::Change { panel: p.id.clone(), id: id.clone(), value: Value::Bool(now) });
                    }
                }
                HostItem::Separator => {
                    let _ = Divider::horizontal().show(ui);
                }
                HostItem::List(items) => {
                    // Each row's buttons keep their place at its right, and its text wraps in the
                    // width left beside them, so a long row never pushes a button out of the panel.
                    for it in items {
                        egui::Sides::new().shrink_left().wrap().show(
                            ui,
                            |ui| text_item(ui, &it.text, it.tone),
                            |ui| {
                                for b in it.buttons.iter().rev() {
                                    if button(ui, b) {
                                        click(&format!("{}/{}", it.id, b.id), &mut state.events);
                                    }
                                }
                            },
                        );
                    }
                }
            }
        }
    });
}

fn text_item(ui: &mut Ui, text: &str, tone: Tone) {
    let item = Text::new(text.to_string());
    match tone {
        Tone::Plain => item.show(ui),
        Tone::Hint => item.shade(Shade::Muted).show(ui),
        Tone::Error => item.tone(Paint::Bad).show(ui),
    };
}

/// A button of a host panel, primary or secondary; true when clicked (never while disabled). One
/// of the app's icons is drawn in place of a secondary button's label, which names it.
fn button(ui: &mut Ui, b: &HostButton) -> bool {
    let icon = b.icon.clone().map(|name| IconId::from(std::borrow::Cow::Owned(name))).filter(craft::ui::primitives::has_icon);
    if let Some(icon) = icon.filter(|_| !b.primary) {
        return IconButton::new(IconSpec::svg(icon)).label(b.label.clone()).enabled(b.enabled).show(ui).clicked() && b.enabled;
    }
    let variant = if b.primary { Variant::PRIMARY } else { Variant::SECONDARY };
    Button::new(b.label.clone()).variant(variant).enabled(b.enabled).show(ui).clicked() && b.enabled
}

/// A text area holding what the user types (kept between frames by `<panel>/<field>`), at most
/// `max_chars` (0: no limit); each frame its text changed, and once more as it loses the keyboard,
/// the page hears the text.
fn text_area(ui: &mut Ui, state: &mut HostPanels, panel: &str, id: &str, label: &str, placeholder: &str, max_chars: usize) {
    let k = key(panel, id);
    let mut text = state.texts.get(&k).cloned().unwrap_or_default();
    let before = text.clone();
    let mut field = TextField::new(label.to_string(), Bind::bound(&mut text)).lines(3).id_salt(("host-panel", &k));
    if !placeholder.is_empty() {
        field = field.placeholder(placeholder.to_string());
    }
    if max_chars > 0 {
        field = field.limit(max_chars);
    }
    let out = field.show(ui);
    // The keyboard is the field's text part's, a widget inside the field's own.
    let ctx = ui.ctx();
    let in_field = ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)).is_some_and(|r| out.response.rect.contains_rect(r.rect));
    let focused = !out.text_lost_focus && (out.response.has_focus() || in_field);
    if focused && state.focused.as_ref() != Some(&k) {
        end_focus(state);
    }
    if text != before {
        state.events.push(HostPanelEvent::Change { panel: panel.to_string(), id: id.to_string(), value: Value::String(text.clone()) });
    }
    state.texts.insert(k.clone(), text);
    if focused {
        state.focused = Some(k);
        state.focus_drawn = Some((panel.to_string(), id.to_string(), ui.ctx().cumulative_pass_nr()));
    } else if state.focused.as_ref() == Some(&k) {
        end_focus(state);
    }
}

/// Panel `panel`'s popover under its task bar button `opener`, and whether it is open: opened and closed by the button (`toggle`),
/// closed by Escape or a press outside it, and otherwise kept open (by the panel's id, in
/// [`HostPanels::open`]), also through frames the button isn't drawn in.
pub(crate) fn task_bar_popover(app: &mut VectorcraftApp, ui: &mut Ui, opener: &egui::Response, toggle: bool, panel: &HostPanel) -> bool {
    let was = app.host_page.panels.open.as_deref() == Some(panel.id.as_str());
    let mut open = was != toggle;
    if open {
        let _ = Popover::new(panel.title.clone(), Bind::bound(&mut open)).opened_by(opener).show(ui, |ui, _| show(app, ui, panel));
    }
    let state = &mut app.host_page.panels;
    if open {
        state.open = Some(panel.id.clone());
    } else if was {
        state.open = None;
    }
    open
}

/// A task bar action's popover: panel `id` when the page has one anchored to the task bar.
pub(crate) fn task_bar_panel(app: &VectorcraftApp, id: &str) -> Option<Arc<HostPanel>> {
    app.host_page.panels.panels.iter().find(|p| p.id == id && p.anchor == HostPanelAnchor::TaskBar).cloned()
}

#[cfg(test)]
mod key_tests {
    use super::{HostPanels, key, key_prefix};

    /// A panel id holding a `/` names neither another panel's field nor its fields.
    #[test]
    fn a_slash_in_a_panel_id_names_no_other_panels_field() {
        assert_ne!(key("a/b", "c"), key("a", "b/c"));
        let mut state = HostPanels::default();
        state.texts.insert(key("a/b", "c"), "kept".into());
        state.texts.insert(key("a", "b/c"), "gone".into());
        let prefix = key_prefix("a");
        state.texts.retain(|k, _| !k.starts_with(&prefix));
        assert_eq!(state.texts.get(&key("a/b", "c")).map(String::as_str), Some("kept"));
        assert_eq!(state.texts.len(), 1);
    }
}
