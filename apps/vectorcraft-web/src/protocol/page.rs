//! The rules of the messages for the page's own buttons, panels and marks (docs/web-embed.md, "The page's own buttons
//! and marks").

use std::collections::HashSet;

use vectorcraft_ui_egui::host_page::badges::HostBadge;
use vectorcraft_ui_egui::host_page::panels::{HostButton, HostItem, HostListItem, HostPanel, HostPanelAnchor, Tone};
use vectorcraft_ui_egui::host_page::task_bar::{Action, When};

use super::Field;

/// The most actions a page puts on the Contextual Task Bar, and the longest id, label and icon name.
pub const MAX_TASK_BAR_ACTIONS: usize = 16;
pub const MAX_ACTION_ID_CHARS: usize = 100;
pub const MAX_ACTION_LABEL_CHARS: usize = 60;
pub const MAX_ACTION_ICON_CHARS: usize = 64;

/// A `vectorcraft:taskBar` action's fields as the page sent them. Fields it doesn't name are never
/// read.
#[derive(Debug, Default)]
pub struct TaskBarActionFields {
    pub id: Field<String>,
    pub label: Field<String>,
    pub icon: Field<String>,
    pub when: Field<String>,
    pub linked: Field<bool>,
    pub enabled: Field<bool>,
    pub panel: Field<String>,
}

/// Check a `vectorcraft:taskBar` the bridge accepted: `actions` is an array (`None`: not one, or
/// longer than [`MAX_TASK_BAR_ACTIONS`]) of `{ id, label, icon?, when, linked?, enabled? }`: `id`
/// 1 to [`MAX_ACTION_ID_CHARS`] characters and unique, `label` 1 to [`MAX_ACTION_LABEL_CHARS`],
/// `icon` at most [`MAX_ACTION_ICON_CHARS`], `when` `image` or `clipGroup`, `linked` (false) and
/// `enabled` (true) booleans. The list replaces the page's last whole; an empty one clears it. The
/// error is the text of the `vectorcraft:failed` reply, and nothing changes.
pub fn task_bar(actions: Option<Vec<TaskBarActionFields>>) -> Result<Vec<Action>, String> {
    let Some(actions) = actions.filter(|a| a.len() <= MAX_TASK_BAR_ACTIONS) else {
        return Err(format!(
            "vectorcraft:taskBar needs `actions`, an array of at most {MAX_TASK_BAR_ACTIONS} {{ id, label, icon?, when, linked?, enabled? }}"
        ));
    };
    let mut out: Vec<Action> = Vec::with_capacity(actions.len());
    for (i, f) in actions.into_iter().enumerate() {
        let text = |field: Field<String>, key: &str, max: usize| match field {
            Field::Given(v) if !v.trim().is_empty() && v.chars().count() <= max => Ok(v),
            _ => Err(format!("vectorcraft:taskBar's action {i} needs `{key}`, a string of 1 to {max} characters")),
        };
        let flag = |field: Field<bool>, key: &str, default: bool| match field {
            Field::Absent => Ok(default),
            Field::Given(b) => Ok(b),
            Field::Wrong => Err(format!("vectorcraft:taskBar's action {i}: `{key}` is a boolean")),
        };
        let id = text(f.id, "id", MAX_ACTION_ID_CHARS)?;
        if out.iter().any(|a| a.id == id) {
            return Err(format!("vectorcraft:taskBar's actions each need their own `id`: {id} is there twice"));
        }
        let icon = match f.icon {
            Field::Absent => None,
            Field::Given(v) if v.chars().count() <= MAX_ACTION_ICON_CHARS => Some(v).filter(|v| !v.trim().is_empty()),
            _ => return Err(format!("vectorcraft:taskBar's action {id}: `icon` is a string of at most {MAX_ACTION_ICON_CHARS} characters")),
        };
        let when = match f.when {
            Field::Given(w) if w == "image" => When::Image,
            Field::Given(w) if w == "clipGroup" => When::ClipGroup,
            _ => return Err(format!("vectorcraft:taskBar's action {id} needs `when`, `image` or `clipGroup`")),
        };
        let label = text(f.label, "label", MAX_ACTION_LABEL_CHARS)?;
        let linked = flag(f.linked, "linked", false)?;
        let enabled = flag(f.enabled, "enabled", true)?;
        let panel = match f.panel {
            Field::Absent => None,
            Field::Given(v) if !v.trim().is_empty() && v.chars().count() <= MAX_ACTION_ID_CHARS => Some(v),
            _ => return Err(format!("vectorcraft:taskBar's action {id}: `panel` is a host panel's id, 1 to {MAX_ACTION_ID_CHARS} characters")),
        };
        out.push(Action { id, label, icon, when, linked, enabled, panel });
    }
    Ok(out)
}

/// What the bridge last told the page, so it tells it again only when it changes (the selection,
/// `vectorcraft:selection`).
#[derive(Debug, Default)]
pub struct Reported<T>(Option<T>);

impl<T: PartialEq> Reported<T> {
    /// `now` when it differs from what was last reported (and is taken as reported), else nothing.
    pub fn changed(&mut self, now: T) -> Option<&T> {
        if self.0.as_ref() == Some(&now) {
            return None;
        }
        self.0 = Some(now);
        self.0.as_ref()
    }
}

/// The selection `ids` of document `doc` when it is to be told to the page (`vectorcraft:selection`):
/// when it differs from what was last told, or another document is in front (`last_doc`, the one
/// it was told of), though its ids are the same.
pub fn selection_changed<'a>(
    reported: &'a mut Reported<Vec<u64>>,
    last_doc: &std::cell::Cell<Option<u64>>,
    doc: Option<u64>,
    ids: Vec<u64>,
) -> Option<&'a Vec<u64>> {
    if last_doc.replace(doc) != doc {
        *reported = Reported::default();
    }
    reported.changed(ids)
}

/// The most panels a page fills, items in one, rows in its lists, and the longest id, label or title,
/// text, and text area limit.
pub const MAX_PANELS: usize = 8;
pub const MAX_PANEL_ITEMS: usize = 64;
pub const MAX_LIST_ITEMS: usize = 200;
pub const MAX_PANEL_ID_CHARS: usize = 100;
pub const MAX_PANEL_LABEL_CHARS: usize = 100;
pub const MAX_PANEL_TEXT_CHARS: usize = 2_000;
pub const MAX_TEXT_AREA_CHARS: usize = 4_000;
/// The most bytes a `vectorcraft:panel` may be as JSON (the per-layer bounds above multiply: this is
/// their total), checked before it is parsed; and the most panel messages that wait for a frame.
pub const MAX_PANEL_JSON_BYTES: usize = 1 << 20;
pub const MAX_QUEUED_PANELS: usize = 64;

/// A `vectorcraft:panel` as the JSON the bridge made of it, parsed only if it is within
/// [`MAX_PANEL_JSON_BYTES`].
pub fn panel_json(text: &str) -> Result<Json, String> {
    if text.len() > MAX_PANEL_JSON_BYTES {
        return Err(format!("vectorcraft:panel is at most {MAX_PANEL_JSON_BYTES} bytes as JSON"));
    }
    serde_json::from_str(text).map_err(|_| "vectorcraft:panel is a plain object".to_string())
}

/// Whether one more panel message may wait for the next frame, `queued` already do.
pub fn room_in_panel_queue(queued: usize) -> Result<(), String> {
    if queued < MAX_QUEUED_PANELS { Ok(()) } else { Err(format!("vectorcraft:panel: at most {MAX_QUEUED_PANELS} messages before a frame")) }
}

/// A `vectorcraft:panel`: a panel to show (in place of the one of its id), or the id of one to close.
#[derive(Debug, PartialEq)]
pub enum PanelMessage {
    Show(HostPanel),
    Close(String),
}

type Json = serde_json::Value;

/// A string field of a panel's JSON: `needed` ones non-blank, every one at most `max` characters.
fn panel_text(v: &Json, key: &str, max: usize, needed: bool) -> Result<String, String> {
    match v.get(key) {
        None | Some(Json::Null) if !needed => Ok(String::new()),
        Some(Json::String(s)) if s.chars().count() <= max && (!needed || !s.trim().is_empty()) => Ok(s.clone()),
        _ => Err(format!("vectorcraft:panel: `{key}` is a string of {} to {max} characters", u8::from(needed))),
    }
}

/// A boolean field of a panel's JSON, `default` when left out.
fn panel_flag(v: &Json, key: &str, default: bool) -> Result<bool, String> {
    match v.get(key) {
        None | Some(Json::Null) => Ok(default),
        Some(Json::Bool(b)) => Ok(*b),
        _ => Err(format!("vectorcraft:panel: `{key}` is a boolean")),
    }
}

fn panel_tone(v: &Json) -> Result<Tone, String> {
    match v.get("tone") {
        None | Some(Json::Null) => Ok(Tone::Plain),
        Some(t) if t.as_str() == Some("hint") => Ok(Tone::Hint),
        Some(t) if t.as_str() == Some("error") => Ok(Tone::Error),
        _ => Err("vectorcraft:panel: `tone` is `hint` or `error`".to_string()),
    }
}

fn panel_button(b: &Json) -> Result<HostButton, String> {
    if b.get("kind").is_some_and(|k| k != "button") {
        return Err("vectorcraft:panel: a row or a list holds buttons only".to_string());
    }
    Ok(HostButton {
        id: panel_text(b, "id", MAX_PANEL_ID_CHARS, true)?,
        label: panel_text(b, "label", MAX_PANEL_LABEL_CHARS, true)?,
        primary: panel_flag(b, "primary", false)?,
        enabled: panel_flag(b, "enabled", true)?,
        icon: match b.get("icon") {
            None | Some(Json::Null) => None,
            Some(Json::String(s)) if !s.is_empty() && s.chars().count() <= MAX_ACTION_ICON_CHARS => Some(s.clone()),
            _ => return Err(format!("vectorcraft:panel: a button's `icon` is a string of at most {MAX_ACTION_ICON_CHARS} characters")),
        },
    })
}

fn panel_buttons(v: &Json, key: &str) -> Result<Vec<HostButton>, String> {
    match v.get(key) {
        None | Some(Json::Null) if key == "buttons" => Ok(vec![]),
        Some(Json::Array(a)) if a.len() <= MAX_PANEL_ITEMS => a.iter().map(panel_button).collect(),
        _ => Err(format!("vectorcraft:panel: `{key}` is an array of at most {MAX_PANEL_ITEMS} buttons")),
    }
}

/// The page distinguishes clicks by their final event ID alone.
#[derive(Default)]
struct PanelIds {
    items: HashSet<String>,
    clicks: HashSet<String>,
}

fn unique(id: String, ids: &mut HashSet<String>) -> Result<String, String> {
    if !ids.insert(id.clone()) {
        return Err(format!("vectorcraft:panel: each item needs its own `id`: {id} is there twice"));
    }
    Ok(id)
}

/// One item of a panel's `content`.
fn panel_item(item: &Json, panel: &mut PanelIds) -> Result<HostItem, String> {
    let PanelIds { items: ids, clicks } = panel;
    Ok(match item.get("kind").and_then(Json::as_str) {
        Some("text") => HostItem::Text { text: panel_text(item, "text", MAX_PANEL_TEXT_CHARS, true)?, tone: panel_tone(item)? },
        Some("button") => {
            let b = panel_button(item)?;
            unique(unique(b.id.clone(), ids)?, clicks)?;
            HostItem::Button(b)
        }
        Some("row") => {
            let row = panel_buttons(item, "items")?;
            for b in &row {
                unique(unique(b.id.clone(), ids)?, clicks)?;
            }
            HostItem::Row(row)
        }
        Some("textArea") => {
            let max_chars = match item.get("maxChars") {
                None | Some(Json::Null) => MAX_TEXT_AREA_CHARS,
                Some(n) => match n.as_u64().filter(|n| (1..=MAX_TEXT_AREA_CHARS as u64).contains(n)) {
                    Some(n) => n as usize,
                    None => return Err(format!("vectorcraft:panel: `maxChars` is a whole number from 1 to {MAX_TEXT_AREA_CHARS}")),
                },
            };
            HostItem::TextArea {
                id: unique(panel_text(item, "id", MAX_PANEL_ID_CHARS, true)?, ids)?,
                label: panel_text(item, "label", MAX_PANEL_LABEL_CHARS, true)?,
                value: panel_text(item, "value", MAX_TEXT_AREA_CHARS, false)?,
                placeholder: panel_text(item, "placeholder", MAX_PANEL_LABEL_CHARS, false)?,
                max_chars,
            }
        }
        Some("checkbox") => HostItem::Checkbox {
            id: unique(panel_text(item, "id", MAX_PANEL_ID_CHARS, true)?, ids)?,
            label: panel_text(item, "label", MAX_PANEL_LABEL_CHARS, true)?,
            checked: item.get("checked").and_then(Json::as_bool).ok_or("vectorcraft:panel: a checkbox needs `checked`, a boolean")?,
            enabled: panel_flag(item, "enabled", true)?,
        },
        Some("separator") => HostItem::Separator,
        Some("list") => {
            let rows = item
                .get("items")
                .and_then(Json::as_array)
                .filter(|a| a.len() <= MAX_LIST_ITEMS)
                .ok_or_else(|| format!("vectorcraft:panel: a list's `items` is an array of at most {MAX_LIST_ITEMS} rows"))?;
            let mut list = Vec::with_capacity(rows.len());
            for row in rows {
                let id = unique(panel_text(row, "id", MAX_PANEL_ID_CHARS, true)?, ids)?;
                let buttons = panel_buttons(row, "buttons")?;
                for b in &buttons {
                    unique(format!("{id}/{}", b.id), clicks)?;
                }
                list.push(HostListItem { id, text: panel_text(row, "text", MAX_PANEL_TEXT_CHARS, true)?, tone: panel_tone(row)?, buttons });
            }
            HostItem::List(list)
        }
        _ => return Err("vectorcraft:panel: an item's `kind` is text, button, row, textArea, checkbox, separator or list".to_string()),
    })
}

/// Check a `vectorcraft:panel` the bridge accepted, as JSON: `{ id, title, anchor: "taskBar" |
/// "dock", content: [...] }`, or `{ id, close: true }`. The items are `text {text, tone?}`, `button
/// {id, label, primary?, enabled?}`, `row {items: [buttons]}`, `textArea {id, label, value,
/// placeholder?, maxChars?}`, `checkbox {id, label, checked, enabled?}`, `separator` and `list
/// {items: [{id, text, tone?, buttons?}]}`; ids unique in the panel (a list's buttons in their
/// row). Fields it doesn't name are ignored. The error is the text of the `vectorcraft:failed`
/// reply, and nothing changes.
pub fn panel(v: &Json) -> Result<PanelMessage, String> {
    let id = panel_text(v, "id", MAX_PANEL_ID_CHARS, true)?;
    if panel_flag(v, "close", false)? {
        return Ok(PanelMessage::Close(id));
    }
    let title = panel_text(v, "title", MAX_PANEL_LABEL_CHARS, true)?;
    let anchor = match v.get("anchor").and_then(Json::as_str) {
        Some("taskBar") => HostPanelAnchor::TaskBar,
        Some("dock") => HostPanelAnchor::Dock,
        _ => return Err("vectorcraft:panel: `anchor` is `taskBar` or `dock`".to_string()),
    };
    let items = v
        .get("content")
        .and_then(Json::as_array)
        .filter(|a| a.len() <= MAX_PANEL_ITEMS)
        .ok_or_else(|| format!("vectorcraft:panel: `content` is an array of at most {MAX_PANEL_ITEMS} items"))?;
    let mut ids = PanelIds::default();
    let content = items.iter().map(|item| panel_item(item, &mut ids)).collect::<Result<Vec<_>, _>>()?;
    Ok(PanelMessage::Show(HostPanel { id, title, anchor, content }))
}

/// Whether a page with `count` panels may show one more: a panel it already has is always replaced.
pub fn room_for_panel(known: bool, count: usize) -> Result<(), String> {
    if known || count < MAX_PANELS { Ok(()) } else { Err(format!("vectorcraft:panel: at most {MAX_PANELS} panels; close one first")) }
}

/// The largest whole number a JavaScript number holds exactly: the most an id can be.
const MAX_ID: f64 = 9_007_199_254_740_991.0;

/// A `vectorcraft:masks`: one image's opacity mask shown tinted, or none.
#[derive(Debug, PartialEq)]
pub enum MasksMessage {
    Show { image: u64 },
    Clear,
}

/// Check a `vectorcraft:masks` the bridge accepted: `{ clear: true }`, or `{ image }`, an object's
/// id (a whole number). Whether `image` is an image is the app's to say. The error is the text of
/// the `vectorcraft:failed` reply, and nothing changes.
pub fn masks(clear: Field<bool>, image: Field<f64>) -> Result<MasksMessage, String> {
    match clear {
        Field::Given(true) => return Ok(MasksMessage::Clear),
        Field::Wrong => return Err("vectorcraft:masks's `clear` is a boolean".to_string()),
        _ => {}
    }
    match image {
        Field::Given(n) if n.is_finite() && n.fract() == 0.0 && (0.0..=MAX_ID).contains(&n) => Ok(MasksMessage::Show { image: n as u64 }),
        _ => Err("vectorcraft:masks needs `image`, an image's id (a whole number)".to_string()),
    }
}

/// The most badges a page puts on artboards (the most artboards a document has), and the longest
/// tooltip.
pub const MAX_BADGES: usize = 1000;
pub const MAX_BADGE_TOOLTIP_CHARS: usize = 500;

/// A `vectorcraft:artboardBadges` badge's fields as the page sent them.
#[derive(Debug, Default)]
pub struct BadgeFields {
    pub artboard: Field<f64>,
    pub icon: Field<String>,
    pub tooltip: Field<String>,
}

/// A string field of at most `max_chars` characters, `units` UTF-16 code units long in the page:
/// copied out of it only when it can be that short (a character is one unit or two), so a huge
/// one is refused without being copied. Its characters are the field's check to count.
pub fn bounded_text(units: u32, max_chars: usize, copy: impl FnOnce() -> Option<String>) -> Field<String> {
    if units as usize > max_chars.saturating_mul(2) {
        return Field::Wrong;
    }
    copy().map_or(Field::Wrong, Field::Given)
}

/// A `vectorcraft:artboardBadges`: the badges, and the document it names.
#[derive(Debug, PartialEq)]
pub struct BadgesMessage {
    /// The document's uid, as `document.inspect` gives it (`None`: the one in front).
    pub uid: Option<u64>,
    pub badges: Vec<HostBadge>,
}

/// Check a `vectorcraft:artboardBadges` the bridge accepted: `uid`, when given, a document's (a
/// whole number), and `badges` an array (`None`: not one, or longer than [`MAX_BADGES`]) of
/// `{ artboard, icon?, tooltip }`: `artboard` an artboard's id, each named once, `icon` at most
/// [`MAX_ACTION_ICON_CHARS`] characters, `tooltip` 1 to [`MAX_BADGE_TOOLTIP_CHARS`]. The list
/// replaces the page's last whole; an empty one clears it. Whether `uid` is an open document's is
/// the app's to say. The error is the text of the `vectorcraft:failed` reply, and nothing changes.
pub fn artboard_badges(uid: Field<f64>, badges: Option<Vec<BadgeFields>>) -> Result<BadgesMessage, String> {
    let uid = match uid {
        Field::Absent => None,
        Field::Given(n) if n.is_finite() && n.fract() == 0.0 && (0.0..=MAX_ID).contains(&n) => Some(n as u64),
        _ => return Err("vectorcraft:artboardBadges' `uid` is a document's uid (a whole number)".to_string()),
    };
    let Some(badges) = badges.filter(|b| b.len() <= MAX_BADGES) else {
        return Err(format!("vectorcraft:artboardBadges needs `badges`, an array of at most {MAX_BADGES} {{ artboard, icon?, tooltip }}"));
    };
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(badges.len());
    for (i, f) in badges.into_iter().enumerate() {
        let artboard = match f.artboard {
            Field::Given(n) if n.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&n) => n as u32,
            _ => return Err(format!("vectorcraft:artboardBadges' badge {i} needs `artboard`, an artboard's id (a whole number)")),
        };
        if !seen.insert(artboard) {
            return Err(format!("vectorcraft:artboardBadges: artboard {artboard} is there twice"));
        }
        let icon = match f.icon {
            Field::Absent => None,
            Field::Given(v) if v.chars().count() <= MAX_ACTION_ICON_CHARS => Some(v).filter(|v| !v.trim().is_empty()),
            _ => return Err(format!("vectorcraft:artboardBadges' badge {i}: `icon` is a string of at most {MAX_ACTION_ICON_CHARS} characters")),
        };
        let tooltip = match f.tooltip {
            Field::Given(v) if !v.trim().is_empty() && v.chars().count() <= MAX_BADGE_TOOLTIP_CHARS => v,
            _ => return Err(format!("vectorcraft:artboardBadges' badge {i} needs `tooltip`, a string of 1 to {MAX_BADGE_TOOLTIP_CHARS} characters")),
        };
        out.push(HostBadge { artboard, icon, tooltip });
    }
    Ok(BadgesMessage { uid, badges: out })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(id: &str, when: &str) -> TaskBarActionFields {
        TaskBarActionFields {
            id: Field::Given(id.into()),
            label: Field::Given(format!("Do {id}")),
            when: Field::Given(when.into()),
            ..Default::default()
        }
    }

    #[test]
    fn reads_the_pages_task_bar_actions() {
        let mut crop = action("crop", "image");
        crop.icon = Field::Given("dc-pf-crop".into());
        crop.linked = Field::Given(true);
        let mut off = action("expand", "clipGroup");
        off.enabled = Field::Given(false);
        let actions = task_bar(Some(vec![crop, off])).unwrap();
        assert_eq!(
            actions,
            vec![
                Action {
                    id: "crop".into(),
                    label: "Do crop".into(),
                    icon: Some("dc-pf-crop".into()),
                    when: When::Image,
                    linked: true,
                    enabled: true,
                    panel: None
                },
                Action {
                    id: "expand".into(),
                    label: "Do expand".into(),
                    icon: None,
                    when: When::ClipGroup,
                    linked: false,
                    enabled: false,
                    panel: None
                },
            ]
        );
        // An empty list clears the page's actions; a blank icon is none.
        assert_eq!(task_bar(Some(vec![])).unwrap(), vec![]);
        let mut blank = action("a", "image");
        blank.icon = Field::Given(" ".into());
        assert_eq!(task_bar(Some(vec![blank])).unwrap()[0].icon, None);
    }

    #[test]
    fn refuses_a_task_bar_of_the_wrong_shape() {
        assert!(task_bar(None).unwrap_err().contains("`actions`"));
        assert!(task_bar(Some((0..=MAX_TASK_BAR_ACTIONS).map(|i| action(&i.to_string(), "image")).collect())).is_err());
        assert!(task_bar(Some((0..MAX_TASK_BAR_ACTIONS).map(|i| action(&i.to_string(), "image")).collect())).is_ok());
        let with = |change: &dyn Fn(&mut TaskBarActionFields)| {
            let mut a = action("a", "image");
            change(&mut a);
            task_bar(Some(vec![a]))
        };
        assert!(with(&|a| a.id = Field::Absent).unwrap_err().contains("`id`"));
        assert!(with(&|a| a.id = Field::Given(" ".into())).is_err());
        assert!(with(&|a| a.id = Field::Given("x".repeat(MAX_ACTION_ID_CHARS + 1))).is_err());
        assert!(with(&|a| a.id = Field::Given("x".repeat(MAX_ACTION_ID_CHARS))).is_ok());
        assert!(with(&|a| a.label = Field::Wrong).unwrap_err().contains("`label`"));
        assert!(with(&|a| a.label = Field::Given("x".repeat(MAX_ACTION_LABEL_CHARS + 1))).is_err());
        assert!(with(&|a| a.icon = Field::Wrong).unwrap_err().contains("`icon`"));
        assert!(with(&|a| a.icon = Field::Given("x".repeat(MAX_ACTION_ICON_CHARS + 1))).is_err());
        assert!(with(&|a| a.when = Field::Given("path".into())).unwrap_err().contains("`when`"));
        assert!(with(&|a| a.when = Field::Absent).is_err());
        assert!(with(&|a| a.linked = Field::Wrong).unwrap_err().contains("`linked`"));
        assert!(with(&|a| a.enabled = Field::Wrong).unwrap_err().contains("`enabled`"));
        assert!(task_bar(Some(vec![action("a", "image"), action("a", "clipGroup")])).unwrap_err().contains("twice"));
    }

    #[test]
    fn reports_again_only_what_changed() {
        let mut selection = Reported::default();
        assert_eq!(selection.changed(Vec::<u64>::new()), Some(&vec![]), "the first is always told");
        assert_eq!(selection.changed(vec![]), None);
        assert_eq!(selection.changed(vec![7]), Some(&vec![7]));
        assert_eq!(selection.changed(vec![7]), None);
        assert_eq!(selection.changed(vec![]), Some(&vec![]));
    }

    #[test]
    fn the_same_ids_in_another_document_are_told_again() {
        let (mut reported, doc) = (Reported::default(), std::cell::Cell::new(None));
        assert_eq!(selection_changed(&mut reported, &doc, None, vec![]), Some(&vec![]), "the first is always told");
        assert_eq!(selection_changed(&mut reported, &doc, Some(1), vec![7]), Some(&vec![7]));
        assert_eq!(selection_changed(&mut reported, &doc, Some(1), vec![7]), None);
        assert_eq!(selection_changed(&mut reported, &doc, Some(2), vec![7]), Some(&vec![7]), "another document in front");
        assert_eq!(selection_changed(&mut reported, &doc, Some(2), vec![7]), None);
    }

    #[test]
    fn a_panel_message_is_bounded_in_all_before_it_is_parsed() {
        assert!(panel_json(r#"{"id":"a"}"#).is_ok());
        assert!(panel_json("not json").is_err());
        // Over the total, though it is not even JSON: refused on length alone.
        let error = panel_json(&"x".repeat(MAX_PANEL_JSON_BYTES + 1)).unwrap_err();
        assert!(error.contains("bytes"), "{error}");
        assert!(room_in_panel_queue(MAX_QUEUED_PANELS - 1).is_ok());
        assert!(room_in_panel_queue(MAX_QUEUED_PANELS).is_err());
    }

    #[test]
    fn reads_a_panel_of_every_kind_of_item() {
        let v = serde_json::json!({
            "id": "fill", "title": "Generative Fill", "anchor": "taskBar", "unknown": 1,
            "content": [
                {"kind": "text", "text": "Paint black over what to replace.", "tone": "hint"},
                {"kind": "button", "id": "setup", "label": "Set Up", "primary": true},
                {"kind": "row", "items": [{"id": "paint", "label": "Paint Mask"}, {"id": "remove", "label": "Remove Setup", "enabled": false}]},
                {"kind": "textArea", "id": "instructions", "label": "Instructions", "value": "Keep her face", "placeholder": "What to make", "maxChars": 2000},
                {"kind": "checkbox", "id": "match", "label": "Color match", "checked": true},
                {"kind": "separator"},
                {"kind": "list", "items": [{"id": "sgr_1", "text": "Waiting", "tone": "error", "buttons": [{"id": "cancel", "label": "Cancel"}]}]}
            ]
        });
        let PanelMessage::Show(p) = panel(&v).unwrap() else { panic!("a panel") };
        assert_eq!((p.id.as_str(), p.title.as_str(), p.anchor), ("fill", "Generative Fill", HostPanelAnchor::TaskBar));
        assert_eq!(p.content.len(), 7);
        assert_eq!(p.content[0], HostItem::Text { text: "Paint black over what to replace.".into(), tone: Tone::Hint });
        assert_eq!(
            p.content[1],
            HostItem::Button(HostButton { id: "setup".into(), label: "Set Up".into(), primary: true, enabled: true, icon: None })
        );
        assert!(matches!(&p.content[2], HostItem::Row(r) if r.len() == 2 && !r[1].enabled));
        assert!(matches!(&p.content[3], HostItem::TextArea { max_chars: 2000, value, .. } if value == "Keep her face"));
        assert!(matches!(&p.content[4], HostItem::Checkbox { checked: true, enabled: true, .. }));
        assert_eq!(p.content[5], HostItem::Separator);
        assert!(matches!(&p.content[6], HostItem::List(l) if l[0].buttons[0].id == "cancel" && l[0].tone == Tone::Error));
        assert_eq!(panel(&serde_json::json!({"id": "fill", "close": true})).unwrap(), PanelMessage::Close("fill".into()));
    }

    #[test]
    fn refuses_a_panel_of_the_wrong_shape() {
        let with = |content: serde_json::Value| panel(&serde_json::json!({"id": "p", "title": "P", "anchor": "dock", "content": content}));
        assert!(with(serde_json::json!([])).is_ok());
        assert!(panel(&serde_json::json!({"title": "P", "anchor": "dock", "content": []})).unwrap_err().contains("`id`"));
        assert!(panel(&serde_json::json!({"id": "p", "anchor": "dock", "content": []})).unwrap_err().contains("`title`"));
        assert!(panel(&serde_json::json!({"id": "p", "title": "P", "anchor": "window", "content": []})).unwrap_err().contains("`anchor`"));
        assert!(panel(&serde_json::json!({"id": "x".repeat(MAX_PANEL_ID_CHARS + 1), "title": "P", "anchor": "dock", "content": []})).is_err());
        assert!(panel(&serde_json::json!({"id": "p", "title": "x".repeat(MAX_PANEL_LABEL_CHARS + 1), "anchor": "dock", "content": []})).is_err());
        assert!(with(serde_json::json!((0..=MAX_PANEL_ITEMS).map(|_| serde_json::json!({"kind": "separator"})).collect::<Vec<_>>())).is_err());
        assert!(with(serde_json::json!((0..MAX_PANEL_ITEMS).map(|_| serde_json::json!({"kind": "separator"})).collect::<Vec<_>>())).is_ok());
        assert!(with(serde_json::json!([{"kind": "slider"}])).unwrap_err().contains("`kind`"));
        assert!(with(serde_json::json!([{"kind": "text", "text": "x".repeat(MAX_PANEL_TEXT_CHARS + 1)}])).is_err());
        assert!(with(serde_json::json!([{"kind": "text", "text": "a", "tone": "loud"}])).unwrap_err().contains("`tone`"));
        assert!(with(serde_json::json!([{"kind": "button", "id": "a", "label": "A", "primary": "yes"}])).unwrap_err().contains("`primary`"));
        assert!(
            with(serde_json::json!([{"kind": "button", "id": "a", "label": "A"}, {"kind": "checkbox", "id": "a", "label": "B", "checked": false}]))
                .unwrap_err()
                .contains("twice")
        );
        assert!(with(serde_json::json!([{"kind": "row", "items": [{"kind": "text", "text": "a"}]}])).unwrap_err().contains("buttons only"));
        assert!(with(serde_json::json!([{"kind": "checkbox", "id": "c", "label": "C"}])).unwrap_err().contains("`checked`"));
        assert!(
            with(serde_json::json!([{"kind": "textArea", "id": "t", "label": "T", "maxChars": MAX_TEXT_AREA_CHARS + 1}]))
                .unwrap_err()
                .contains("`maxChars`")
        );
        assert!(with(serde_json::json!([{"kind": "textArea", "id": "t", "label": "T", "maxChars": 0}])).is_err());
        // Left out, it is the most a `value` may have: what is typed can always be sent back.
        let Ok(PanelMessage::Show(unlimited)) = with(serde_json::json!([{"kind": "textArea", "id": "t", "label": "T"}])) else { panic!("a panel") };
        assert!(matches!(&unlimited.content[0], HostItem::TextArea { max_chars: MAX_TEXT_AREA_CHARS, .. }));
        let rows = |n: usize| serde_json::json!([{"kind": "list", "items": (0..n).map(|i| serde_json::json!({"id": i.to_string(), "text": "r"})).collect::<Vec<_>>()}]);
        assert!(with(rows(MAX_LIST_ITEMS)).is_ok());
        assert!(with(rows(MAX_LIST_ITEMS + 1)).is_err());
        // A list's buttons are named by their row: the same button id in two rows is fine.
        let two = serde_json::json!([{"kind": "list", "items": [
            {"id": "r1", "text": "a", "buttons": [{"id": "cancel", "label": "Cancel"}]},
            {"id": "r2", "text": "b", "buttons": [{"id": "cancel", "label": "Cancel"}]}
        ]}]);
        assert!(with(two).is_ok());
    }

    #[test]
    fn a_row_needs_its_items_but_list_buttons_are_optional() {
        let with = |item: Json| panel(&serde_json::json!({"id":"p", "title":"P", "anchor":"dock", "content":[item]}));
        assert!(with(serde_json::json!({"kind":"list", "items":[{"id":"a", "text":"A"}]})).is_ok());
        assert!(with(serde_json::json!({"kind":"row"})).is_err());
    }

    #[test]
    fn a_nested_button_with_an_invalid_kind_is_refused() {
        let row = serde_json::json!({"kind":"row","items":[{"id":"remove", "label":"Remove", "kind":false}]});
        assert!(panel(&serde_json::json!({"id":"p", "title":"P", "anchor":"dock", "content":[row]})).is_err());
    }

    #[test]
    fn two_buttons_cannot_send_the_same_panel_event() {
        let row = serde_json::json!({"id":"file","text":"Photo","buttons":[{"id":"delete","label":"Delete"}]});
        let list = serde_json::json!({"kind":"list","items":[row]});
        let button = serde_json::json!({"kind":"button","id":"file/delete","label":"Remove all"});
        for content in [[list.clone(), button.clone()], [button, list]] {
            let message = serde_json::json!({"id":"p","title":"P","anchor":"dock","content":content});
            assert!(panel(&message).is_err());
        }
    }

    #[test]
    fn a_page_fills_at_most_eight_panels() {
        assert!(room_for_panel(false, MAX_PANELS - 1).is_ok());
        assert!(room_for_panel(false, MAX_PANELS).unwrap_err().contains("close one first"));
        assert!(room_for_panel(true, MAX_PANELS).is_ok(), "one it has is replaced");
    }

    #[test]
    fn reads_a_panel_buttons_icon() {
        let read = |icon: Json| panel_button(&serde_json::json!({"id": "remove", "label": "Remove", "icon": icon}));
        assert_eq!(read(Json::Null).unwrap().icon, None);
        assert_eq!(read(serde_json::json!("trash-2")).unwrap().icon.as_deref(), Some("trash-2"));
        assert!(read(serde_json::json!(3)).unwrap_err().contains("`icon`"));
        assert!(read(serde_json::json!("")).unwrap_err().contains("`icon`"));
    }

    #[test]
    fn reads_masks_and_refuses_the_wrong_shape() {
        assert_eq!(masks(Field::Given(true), Field::Absent), Ok(MasksMessage::Clear));
        assert_eq!(masks(Field::Absent, Field::Given(12.0)), Ok(MasksMessage::Show { image: 12 }));
        assert!(masks(Field::Wrong, Field::Given(12.0)).unwrap_err().contains("`clear`"));
        for image in [Field::Absent, Field::Wrong, Field::Given(1.5), Field::Given(-1.0), Field::Given(f64::NAN)] {
            assert!(masks(Field::Absent, image).unwrap_err().contains("`image`"));
        }
    }

    #[test]
    fn reads_artboard_badges_and_refuses_the_wrong_shape() {
        let badge = |artboard: Field<f64>, icon: Field<String>, tooltip: Field<String>| BadgeFields { artboard, icon, tooltip };
        let good = || badge(Field::Given(7.0), Field::Given("sparkles".into()), Field::Given("Queued".into()));
        let artboard_badges = |badges| artboard_badges(Field::Absent, badges).map(|m| m.badges);
        assert_eq!(artboard_badges(Some(vec![])), Ok(vec![]), "an empty list clears them");
        assert_eq!(artboard_badges(Some(vec![good()])), Ok(vec![HostBadge { artboard: 7, icon: Some("sparkles".into()), tooltip: "Queued".into() }]));
        assert!(artboard_badges(None).unwrap_err().contains("`badges`"));
        assert!(artboard_badges(Some((0..=MAX_BADGES).map(|_| good()).collect())).unwrap_err().contains("at most"));
        assert!(artboard_badges(Some(vec![good(), good()])).unwrap_err().contains("twice"));
        for n in [Field::Absent, Field::Wrong, Field::Given(1.5), Field::Given(-1.0), Field::Given(f64::NAN), Field::Given(f64::INFINITY)] {
            assert!(artboard_badges(Some(vec![badge(n, Field::Absent, Field::Given("Queued".into()))])).unwrap_err().contains("`artboard`"));
        }
        for icon in [Field::Wrong, Field::Given("i".repeat(MAX_ACTION_ICON_CHARS + 1))] {
            assert!(artboard_badges(Some(vec![badge(Field::Given(7.0), icon, Field::Given("Queued".into()))])).unwrap_err().contains("`icon`"));
        }
        for tip in [Field::Absent, Field::Wrong, Field::Given(" ".into()), Field::Given("t".repeat(MAX_BADGE_TOOLTIP_CHARS + 1))] {
            assert!(artboard_badges(Some(vec![badge(Field::Given(7.0), Field::Absent, tip)])).unwrap_err().contains("`tooltip`"));
        }
    }

    /// A string that can't be short enough is refused by its length in the page, never copied out
    /// of it; one that might be (a character is one UTF-16 unit or two) is copied.
    #[test]
    fn a_string_too_long_for_its_field_is_never_copied() {
        let copies = std::cell::Cell::new(0);
        let copy = || {
            copies.set(copies.get() + 1);
            Some("ab".to_string())
        };
        assert!(matches!(bounded_text(4, 2, copy), Field::Given(_)));
        for units in [5, u32::MAX] {
            assert!(matches!(bounded_text(units, 2, copy), Field::Wrong));
        }
        assert_eq!(copies.get(), 1);
    }

    /// A badges message may name its document by uid, a whole number; without one it is for the
    /// document in front.
    #[test]
    fn a_badges_message_may_name_its_document() {
        let uid = |field| artboard_badges(field, Some(vec![])).map(|m| m.uid);
        assert_eq!(uid(Field::Absent), Ok(None));
        assert_eq!(uid(Field::Given(3.0)), Ok(Some(3)));
        for wrong in [Field::Wrong, Field::Given(1.5), Field::Given(-1.0), Field::Given(f64::NAN)] {
            assert!(uid(wrong).unwrap_err().contains("`uid`"));
        }
    }
}
