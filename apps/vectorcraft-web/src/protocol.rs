//! The rules of the messages VectorCraft adds to the host contract (`host`, `channel`,
//! `docs/web-embed.md`), kept free of browser types so they are tested natively: what a
//! `vectorcraft:open`'s `title`, a `vectorcraft:configure`, a `vectorcraft:saved`, a
//! `vectorcraft:recoveryEntries`, a `vectorcraft:taskBar`, a `vectorcraft:panel`, a `vectorcraft:region`, a
//! `vectorcraft:masks` and a `vectorcraft:artboardBadges` must carry. The contract's own messages (who is heard, a file's
//! name and bytes) are `craft-web-host`'s.

use vectorcraft_ui_egui::host_badges::HostBadge;
use vectorcraft_ui_egui::host_panels::{HostButton, HostItem, HostListItem, HostPanel, HostPanelAnchor, Tone};
use vectorcraft_ui_egui::{HostTaskBarAction, HostTaskBarWhen};

/// The longest title a document's tab is given.
pub const MAX_TITLE_CHARS: usize = 200;

/// A title for a document's tab, shown in place of its file name: left out (or blank) for none,
/// else a string of at most [`MAX_TITLE_CHARS`]. Also `window.vectorcraft.openFile`'s `title`.
pub fn title(title: Field<String>) -> Result<Option<String>, String> {
    match title {
        Field::Absent => Ok(None),
        Field::Given(t) if t.chars().count() <= MAX_TITLE_CHARS => Ok(Some(t.trim().to_string()).filter(|t| !t.is_empty())),
        _ => Err(format!("`title` is a string of at most {MAX_TITLE_CHARS} characters")),
    }
}

/// Whether a message event came from the parent window we talk to: it came from `origin`, and its
/// source is that window (`source_is_parent`: `None` for an event with no source). The same decision,
/// line for line, as `craft-web-host`'s `same_source` (`web.rs`), which is private to it and so is
/// repeated for `Channel::listen`: the messages VectorCraft adds are heard under exactly the rule
/// the contract's are.
pub fn same_source(event_origin: &str, origin: &str, source_is_parent: Option<bool>) -> bool {
    event_origin == origin && source_is_parent.is_some_and(|is| is)
}

/// What the host said about its latest `vectorcraft:open`, for the open `craft-web-host`'s `Host`
/// delivers right after it (both hear one event, ours first). `Host` drops an open ours can't tell
/// it will (bytes that aren't an `ArrayBuffer` or `Uint8Array`, a `file` that isn't a `Blob`), so
/// an earlier entry can't be told from this one's: only the latest open is kept, replaced by every
/// open heard (one with nothing to deliver clears it), and taken by the open that follows it.
#[derive(Debug, Default)]
pub struct TitleSlot {
    latest: Option<(String, Result<Option<String>, ()>)>,
}

impl TitleSlot {
    /// An open for `name` was heard with `title` (`Err`: its title was refused, so it is not to be
    /// opened); `None` for a message `Host` will not deliver.
    pub fn heard(&mut self, open: Option<(String, Result<Option<String>, ()>)>) {
        self.latest = open;
    }

    /// The title of the open `Host` delivers under `name`: `Err` when that open was refused for its
    /// title. An open delivered with no entry of this name has no title.
    pub fn take(&mut self, name: &str) -> Result<Option<String>, ()> {
        match self.latest.take() {
            Some((heard, title)) if heard == name => title,
            _ => Ok(None),
        }
    }
}

/// The saves posted whose answers are waited for, and the ids given: a save is recorded BEFORE it
/// is posted, since a page host's listener may answer (`vectorcraft:saved`) or save again from
/// inside the dispatch that posts it; a post that fails is rolled back.
#[derive(Debug, Default)]
pub struct SaveLedger {
    last: u64,
    sent: std::collections::VecDeque<(u64, String)>,
}

impl SaveLedger {
    /// The saves whose answers are waited for, at most: the oldest are forgotten, and an answer to
    /// one of them changes nothing.
    pub const MAX_SENT: usize = 1_024;

    /// Record a save of `name` about to be posted → its id (the first is 1).
    pub fn begin(&mut self, name: &str) -> u64 {
        let id = self.last.saturating_add(1);
        self.last = id;
        if self.sent.len() >= Self::MAX_SENT {
            self.sent.pop_front();
        }
        self.sent.push_back((id, name.to_string()));
        id
    }

    /// The post of save `id` failed: nothing waits for its answer. Its id is not reused (a nested
    /// save may have taken the next).
    pub fn rollback(&mut self, id: u64) {
        self.sent.retain(|(i, _)| *i != id);
    }

    /// An answer to save `id` → the name it saved, once; `None` for one the app didn't make.
    pub fn answer(&mut self, id: u64) -> Option<String> {
        let at = self.sent.iter().position(|(i, _)| *i == id)?;
        self.sent.remove(at).map(|(_, name)| name)
    }
}

/// The most commands (or menus) a page may hide, the longest id or title, and the longest message
/// or link: a page's message is untrusted input.
pub const MAX_HIDDEN: usize = 1_000;
pub const MAX_ID_CHARS: usize = 200;
pub const MAX_MESSAGE_CHARS: usize = 1_000;

/// What a `vectorcraft:configure` sets: the commands, menus and brand mark hidden from the user, and
/// the empty window's message and link. Each message replaces the last whole, so a field left out
/// is cleared.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Configure {
    /// Command ids, or id prefixes ending in `*` (`file.openRecent*`).
    pub hide: Vec<String>,
    /// The menu bar's menus, by their English titles (`File`, `Help`).
    pub hide_menus: Vec<String>,
    /// The application bar's brand mark is hidden.
    pub hide_mark: bool,
    /// Shown in the window while no document is open, in place of the Home screen.
    pub empty_message: Option<String>,
    /// A link after the message; a click on it is posted to the parent as `vectorcraft:emptyLink`.
    pub empty_link: Option<String>,
    /// Closing a modified document saves it and closes it once the parent answers
    /// `vectorcraft:saved`, in place of asking Save Changes.
    pub save_on_close: bool,
    /// Save writes a copy Data Recovery restored under its own name, as any document, rather than
    /// asking where: the host merges each save with what changed since.
    pub save_recovered_in_place: bool,
}

/// A field of a message: left out (or `null`), of the type it should be, or of another.
#[derive(Debug, Default)]
pub enum Field<T> {
    #[default]
    Absent,
    Given(T),
    Wrong,
}

/// A `vectorcraft:configure`'s fields as the page sent them (`hide`, `hideMenus`, `hideMark`,
/// `emptyMessage`, `emptyLink`, `saveOnClose`, `saveRecoveredInPlace`). Fields it doesn't name are
/// never read.
#[derive(Debug, Default)]
pub struct ConfigureFields {
    pub hide: Field<Vec<String>>,
    pub hide_menus: Field<Vec<String>>,
    pub hide_mark: Field<bool>,
    pub empty_message: Field<String>,
    pub empty_link: Field<String>,
    pub save_on_close: Field<bool>,
    pub save_recovered_in_place: Field<bool>,
}

/// Check a `vectorcraft:configure` the bridge accepted. `hide` is an array of strings, each a
/// command id or a prefix ending in `*`; `hideMenus` an array of menu titles; `hideMark` and
/// `saveOnClose` booleans; `emptyMessage` and `emptyLink` strings. The error is the text of the `vectorcraft:failed`
/// reply, and nothing changes.
pub fn configure(f: ConfigureFields) -> Result<Configure, String> {
    let names = |field: Field<Vec<String>>, key: &str, what: &str| match field {
        Field::Absent => Ok(Vec::new()),
        Field::Given(ids) if ids.len() <= MAX_HIDDEN && ids.iter().all(|id| !id.trim().is_empty() && id.chars().count() <= MAX_ID_CHARS) => Ok(ids),
        _ => Err(format!("vectorcraft:configure's `{key}` is an array of at most {MAX_HIDDEN} {what} (strings of 1 to {MAX_ID_CHARS} characters)")),
    };
    let text = |field: Field<String>, key: &str| match field {
        Field::Absent => Ok(None),
        Field::Given(m) if m.chars().count() <= MAX_MESSAGE_CHARS => Ok(Some(m).filter(|m| !m.trim().is_empty())),
        _ => Err(format!("vectorcraft:configure's `{key}` is a string of at most {MAX_MESSAGE_CHARS} characters")),
    };
    let flag = |field: Field<bool>, key: &str| match field {
        Field::Absent => Ok(false),
        Field::Given(b) => Ok(b),
        Field::Wrong => Err(format!("vectorcraft:configure's `{key}` is a boolean")),
    };
    Ok(Configure {
        hide: names(f.hide, "hide", "command ids (a prefix ends in `*`)")?,
        hide_menus: names(f.hide_menus, "hideMenus", "menu titles")?,
        hide_mark: flag(f.hide_mark, "hideMark")?,
        empty_message: text(f.empty_message, "emptyMessage")?,
        empty_link: text(f.empty_link, "emptyLink")?,
        save_on_close: flag(f.save_on_close, "saveOnClose")?,
        save_recovered_in_place: flag(f.save_recovered_in_place, "saveRecoveredInPlace")?,
    })
}

/// The largest save id: every integer up to it is exact in a JavaScript number.
pub const MAX_SAVE_ID: f64 = 9_007_199_254_740_991.0;

/// What a `vectorcraft:saved` says: whether the parent stored the `vectorcraft:save` it answers.
/// The contract's `saved {id}` says it did; VectorCraft's `ok: false` and `error` say it couldn't.
#[derive(Debug, PartialEq, Eq)]
pub struct Saved {
    /// The answered save's `id`.
    pub id: u64,
    /// Stored (`true`, also when `ok` is left out), or not.
    pub ok: bool,
    /// Why not, in the parent's words, for the status line.
    pub error: Option<String>,
}

/// Check a `vectorcraft:saved` the bridge heard: `id` is the answered save's (a whole number: the
/// contract's ids are strings, and VectorCraft's are decimal ones), `ok` a boolean (left out: the
/// save was stored, as the contract's `saved` says) and `error`, if given, a string of at most
/// [`MAX_MESSAGE_CHARS`]. The error is the text of the `vectorcraft:failed` reply.
pub fn saved(id: Field<f64>, ok: Field<bool>, error: Field<String>) -> Result<Saved, String> {
    let id = match id {
        Field::Given(n) if n.is_finite() && n.fract() == 0.0 && (0.0..=MAX_SAVE_ID).contains(&n) => n as u64,
        _ => return Err("vectorcraft:saved needs the answered save's `id` (a whole number)".to_string()),
    };
    let ok = match ok {
        Field::Absent => true,
        Field::Given(ok) => ok,
        Field::Wrong => return Err(format!("vectorcraft:saved of save {id} needs `ok` to be a boolean")),
    };
    let error = match error {
        Field::Absent => None,
        Field::Given(e) if e.chars().count() <= MAX_MESSAGE_CHARS => Some(e).filter(|e| !e.trim().is_empty()),
        _ => return Err(format!("vectorcraft:saved's `error` is a string of at most {MAX_MESSAGE_CHARS} characters")),
    };
    Ok(Saved { id, ok, error })
}

/// A save id as the contract carries it, a string: the whole number it spells, else `None`
/// (`"7"`, not `"07"` or `"7.0"`).
pub fn save_id(id: &str) -> Option<f64> {
    let n: u64 = id.parse().ok()?;
    (id == n.to_string() && n as f64 <= MAX_SAVE_ID).then_some(n as f64)
}

/// The most entries one `vectorcraft:recoveryEntries` gives, and the longest entry name.
pub const MAX_RECOVERY_ENTRIES: usize = 100_000;
pub const MAX_ENTRY_NAME_CHARS: usize = 300;
/// The most bytes one `vectorcraft:recoveryEntries` may hold in all, counted before they are copied.
pub const MAX_RECOVERY_BYTES: usize = 512 << 20;

/// Whether `n` names a Data Recovery entry: `<area>/<entry>`, no other `/`, at most
/// [`MAX_ENTRY_NAME_CHARS`].
pub fn entry_name_ok(n: &str) -> bool {
    n.chars().count() <= MAX_ENTRY_NAME_CHARS
        && n.split_once('/').is_some_and(|(area, entry)| !area.trim().is_empty() && !entry.trim().is_empty() && !entry.contains('/'))
}

/// Take `len` bytes of the `left` a message may still hold: whether there was room (`left` is then
/// reduced), so an entry past the total is refused before its bytes are copied.
pub fn take_budget(left: &mut usize, len: usize) -> bool {
    match left.checked_sub(len) {
        Some(rest) => {
            *left = rest;
            true
        }
        None => false,
    }
}

/// A `vectorcraft:recoveryEntries`' entry as the page sent it: its `name` and `bytes`, each if it
/// was of the right type.
pub type EntryFields = (Option<String>, Option<Vec<u8>>);

/// Check a `vectorcraft:recoveryEntries` the bridge accepted: `entries` is an array (`None`: not
/// one, or longer than [`MAX_RECOVERY_ENTRIES`]) of `{ name, bytes }`, each name a Data Recovery
/// entry's (`<area>/<entry>`, no other `/`, at most [`MAX_ENTRY_NAME_CHARS`]) and its bytes an
/// `ArrayBuffer` or `Uint8Array`. The error is the text of the `vectorcraft:failed` reply, and
/// none of them is taken.
pub fn recovery_entries(entries: Option<Vec<EntryFields>>) -> Result<Vec<(String, Vec<u8>)>, String> {
    let Some(entries) = entries.filter(|e| e.len() <= MAX_RECOVERY_ENTRIES) else {
        return Err(format!(
            "vectorcraft:recoveryEntries needs `entries`, an array of at most {MAX_RECOVERY_ENTRIES} {{ name, bytes }} holding at most {MAX_RECOVERY_BYTES} bytes"
        ));
    };
    entries
        .into_iter()
        .enumerate()
        .map(|(i, (name, bytes))| match (name.filter(|n| entry_name_ok(n)), bytes) {
            (Some(name), Some(bytes)) => Ok((name, bytes)),
            (None, _) => Err(format!(
                "vectorcraft:recoveryEntries' entry {i} needs `name`, a recovery entry's (`<area>/<entry>`, at most {MAX_ENTRY_NAME_CHARS} characters)"
            )),
            (Some(name), None) => Err(format!("vectorcraft:recoveryEntries' entry {name} needs `bytes`, an ArrayBuffer or Uint8Array")),
        })
        .collect()
}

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
pub fn task_bar(actions: Option<Vec<TaskBarActionFields>>) -> Result<Vec<HostTaskBarAction>, String> {
    let Some(actions) = actions.filter(|a| a.len() <= MAX_TASK_BAR_ACTIONS) else {
        return Err(format!(
            "vectorcraft:taskBar needs `actions`, an array of at most {MAX_TASK_BAR_ACTIONS} {{ id, label, icon?, when, linked?, enabled? }}"
        ));
    };
    let mut out: Vec<HostTaskBarAction> = Vec::with_capacity(actions.len());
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
            Field::Given(w) if w == "image" => HostTaskBarWhen::Image,
            Field::Given(w) if w == "clipGroup" => HostTaskBarWhen::ClipGroup,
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
        out.push(HostTaskBarAction { id, label, icon, when, linked, enabled, panel });
    }
    Ok(out)
}

/// What the bridge last told the parent, so it tells it again only when it changes (the selection,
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

/// The selection `ids` of document `doc` when it is to be told to the parent (`vectorcraft:selection`):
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
    if b.get("kind").and_then(Json::as_str).is_some_and(|k| k != "button") {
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
        None | Some(Json::Null) => Ok(vec![]),
        Some(Json::Array(a)) if a.len() <= MAX_PANEL_ITEMS => a.iter().map(panel_button).collect(),
        _ => Err(format!("vectorcraft:panel: `{key}` is an array of at most {MAX_PANEL_ITEMS} buttons")),
    }
}

/// `id`, once in `ids` (the panel's, or a list row's buttons').
fn unique(id: String, ids: &mut Vec<String>) -> Result<String, String> {
    if ids.contains(&id) {
        return Err(format!("vectorcraft:panel: each item needs its own `id`: {id} is there twice"));
    }
    ids.push(id.clone());
    Ok(id)
}

/// One item of a panel's `content`.
fn panel_item(item: &Json, ids: &mut Vec<String>) -> Result<HostItem, String> {
    Ok(match item.get("kind").and_then(Json::as_str) {
        Some("text") => HostItem::Text { text: panel_text(item, "text", MAX_PANEL_TEXT_CHARS, true)?, tone: panel_tone(item)? },
        Some("button") => {
            let b = panel_button(item)?;
            unique(b.id.clone(), ids)?;
            HostItem::Button(b)
        }
        Some("row") => {
            let row = panel_buttons(item, "items")?;
            for b in &row {
                unique(b.id.clone(), ids)?;
            }
            HostItem::Row(row)
        }
        Some("textArea") => {
            let max_chars = match item.get("maxChars") {
                None | Some(Json::Null) => 0,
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
                let mut own = vec![];
                for b in &buttons {
                    unique(b.id.clone(), &mut own)?;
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
    let mut ids = vec![];
    let content = items.iter().map(|item| panel_item(item, &mut ids)).collect::<Result<Vec<_>, _>>()?;
    Ok(PanelMessage::Show(HostPanel { id, title, anchor, content }))
}

/// Whether a page with `count` panels may show one more: a panel it already has is always replaced.
pub fn room_for_panel(known: bool, count: usize) -> Result<(), String> {
    if known || count < MAX_PANELS { Ok(()) } else { Err(format!("vectorcraft:panel: at most {MAX_PANELS} panels; close one first")) }
}

/// A `vectorcraft:region`: a box (and optionally an overlay PNG) on an image, or none.
#[derive(Debug, PartialEq)]
pub enum RegionMessage {
    Set { image: u64, rect: [f64; 4], overlay: Option<Vec<u8>>, editable: bool },
    Clear,
}

/// The largest overlay a region carries, in bytes.
pub const MAX_OVERLAY_BYTES: usize = 8 << 20;

/// A `vectorcraft:region`'s fields as the page sent them.
#[derive(Debug, Default)]
pub struct RegionFields {
    pub clear: Field<bool>,
    pub image: Field<f64>,
    /// `rect`'s `left`, `top`, `right` and `bottom`, each if it was a number (`None`: no object).
    pub rect: Option<[Field<f64>; 4]>,
    /// `overlay`'s bytes (`Wrong`: not an ArrayBuffer or Uint8Array).
    pub overlay: Field<Vec<u8>>,
    pub editable: Field<bool>,
}

/// Check a `vectorcraft:region` the bridge accepted: `{ clear: true }`, or `{ image, rect: { left,
/// top, right, bottom }, overlay?, editable? }`: `image` an object's id (a whole number), `rect` in
/// the image's relative units (0 to 1, left before right, top before bottom), `overlay` a PNG of at
/// most [`MAX_OVERLAY_BYTES`], `editable` a boolean (false). Whether `image` is one is the app's to
/// say. The error is the text of the `vectorcraft:failed` reply, and nothing changes.
pub fn region(f: RegionFields) -> Result<RegionMessage, String> {
    match f.clear {
        Field::Given(true) => return Ok(RegionMessage::Clear),
        Field::Wrong => return Err("vectorcraft:region's `clear` is a boolean".to_string()),
        _ => {}
    }
    let image = match f.image {
        Field::Given(n) if n.is_finite() && n.fract() == 0.0 && (0.0..=MAX_SAVE_ID).contains(&n) => n as u64,
        _ => return Err("vectorcraft:region needs `image`, an image's id (a whole number)".to_string()),
    };
    let unit = |v: &Field<f64>| match v {
        Field::Given(n) if n.is_finite() && (0.0..=1.0).contains(n) => Some(*n),
        _ => None,
    };
    let rect =
        f.rect.as_ref().and_then(|r| Some([unit(&r[0])?, unit(&r[1])?, unit(&r[2])?, unit(&r[3])?])).filter(|r| r[0] < r[2] && r[1] < r[3]).ok_or(
            "vectorcraft:region needs `rect`, { left, top, right, bottom } from 0 to 1 of the image, left before right and top before bottom",
        )?;
    let overlay = match f.overlay {
        Field::Absent => None,
        Field::Given(b) if b.len() <= MAX_OVERLAY_BYTES && b.starts_with(b"\x89PNG\r\n\x1a\n") => Some(b),
        _ => return Err(format!("vectorcraft:region's `overlay` is a PNG of at most {} MB, an ArrayBuffer or Uint8Array", MAX_OVERLAY_BYTES >> 20)),
    };
    let editable = match f.editable {
        Field::Absent => false,
        Field::Given(b) => b,
        Field::Wrong => return Err("vectorcraft:region's `editable` is a boolean".to_string()),
    };
    Ok(RegionMessage::Set { image, rect, overlay, editable })
}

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
        Field::Given(n) if n.is_finite() && n.fract() == 0.0 && (0.0..=MAX_SAVE_ID).contains(&n) => Ok(MasksMessage::Show { image: n as u64 }),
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
        Field::Given(n) if n.is_finite() && n.fract() == 0.0 && (0.0..=MAX_SAVE_ID).contains(&n) => Some(n as u64),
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

/// The `vectorcraft:failed` error a `fonts` message replaced before the app took it is answered
/// with: waiting here ([`FontsInbox`]), or handed on and still fetching or read (`crate::fonts`).
/// It starts `fonts:`, as the contract's errors about a `fonts` message do.
#[cfg(target_arch = "wasm32")]
pub const FONTS_REPLACED: &str = "fonts: replaced by a later `fonts` message before it was read";

/// The `fonts` set waiting for the app's next frame: each message gives the host's whole set
/// (RFC-0034, craft-web-host's `fonts`), so a later one replaces one still waiting and the bridge
/// holds one set at most (`T`: the indexes as craft-web-host's bridge hands them over, not yet
/// copied into the app). The one replaced is answered `vectorcraft:failed` ([`FONTS_REPLACED`]), so
/// the host hears of every set it sent.
#[derive(Debug)]
pub struct FontsInbox<T>(Option<T>);

impl<T> Default for FontsInbox<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T> FontsInbox<T> {
    /// A set heard, in place of any still waiting. Returns whether one was waiting (and is dropped).
    pub fn heard(&mut self, list: T) -> bool {
        self.0.replace(list).is_some()
    }

    /// The set waiting, once.
    pub fn take(&mut self) -> Option<T> {
        self.0.take()
    }
}

/// The families `set_font_indexes` answers (`{families: [names]}`), for `vectorcraft:fontsListed`:
/// none when the answer lists none.
pub fn listed_families(answer: &serde_json::Value) -> Vec<String> {
    answer["families"].as_array().map(|names| names.iter().filter_map(|n| n.as_str().map(str::to_owned)).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_is_recorded_before_it_is_posted() {
        let mut ledger = SaveLedger::default();
        // The host answers from inside the post: the save is already waiting for it.
        let id = ledger.begin("a.vectorcraft");
        assert_eq!(ledger.answer(id), Some("a.vectorcraft".to_string()));
        // And once only.
        assert_eq!(ledger.answer(id), None);
        // A nested save (the host saves again inside the dispatch) takes the next id.
        let outer = ledger.begin("a.vectorcraft");
        let inner = ledger.begin("b.png");
        assert_ne!(outer, inner);
        assert_eq!(ledger.answer(inner), Some("b.png".to_string()));
        assert_eq!(ledger.answer(outer), Some("a.vectorcraft".to_string()));
    }

    #[test]
    fn a_post_that_failed_waits_for_no_answer_and_its_id_is_not_reused() {
        let mut ledger = SaveLedger::default();
        let id = ledger.begin("a.vectorcraft");
        ledger.rollback(id);
        assert_eq!(ledger.answer(id), None);
        assert_ne!(ledger.begin("a.vectorcraft"), id);
    }

    #[test]
    fn the_oldest_saves_are_forgotten_past_the_cap() {
        let mut ledger = SaveLedger::default();
        let first = ledger.begin("0");
        for i in 0..SaveLedger::MAX_SENT {
            ledger.begin(&i.to_string());
        }
        assert_eq!(ledger.answer(first), None);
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
    fn recovery_entries_are_bounded_before_their_bytes_are_copied() {
        assert!(entry_name_ok("1-1/a.json"));
        for bad in ["a", "/a", "a/", "a/b/c", &format!("a/{}", "x".repeat(MAX_ENTRY_NAME_CHARS))] {
            assert!(!entry_name_ok(bad), "{bad}");
        }
        let mut left = 10;
        assert!(take_budget(&mut left, 6));
        assert!(!take_budget(&mut left, 5));
        assert!(take_budget(&mut left, 4));
        assert_eq!(left, 0);
    }

    #[test]
    fn a_message_is_heard_only_from_the_parent_at_its_origin() {
        assert!(same_source("https://a.example", "https://a.example", Some(true)));
        // Another window, no source, or another origin: not heard.
        assert!(!same_source("https://a.example", "https://a.example", Some(false)));
        assert!(!same_source("https://a.example", "https://a.example", None));
        assert!(!same_source("https://b.example", "https://a.example", Some(true)));
    }

    fn heard(slot: &mut TitleSlot, name: &str, title: Result<Option<String>, ()>) {
        slot.heard(Some((name.to_string(), title)));
    }

    #[test]
    fn an_open_host_drops_leaves_no_title_for_the_next_open_of_its_name() {
        let mut slot = TitleSlot::default();
        // A heard a title, but `Host` dropped it (its bytes weren't a buffer): never taken.
        heard(&mut slot, "a.svg", Ok(Some("A".into())));
        // A later open of the same name has none.
        heard(&mut slot, "a.svg", Ok(None));
        assert_eq!(slot.take("a.svg"), Ok(None));
        // One with nothing to deliver clears the slot too.
        heard(&mut slot, "a.svg", Ok(Some("A".into())));
        slot.heard(None);
        assert_eq!(slot.take("a.svg"), Ok(None));
    }

    #[test]
    fn an_open_refused_for_its_title_and_dropped_does_not_swallow_a_valid_one() {
        let mut slot = TitleSlot::default();
        heard(&mut slot, "a.svg", Err(()));
        heard(&mut slot, "a.svg", Ok(Some("B".into())));
        assert_eq!(slot.take("a.svg"), Ok(Some("B".to_string())));
        // A refused title that is delivered stays refused.
        heard(&mut slot, "a.svg", Err(()));
        assert_eq!(slot.take("a.svg"), Err(()));
        // Each entry is taken once; another name has none.
        heard(&mut slot, "a.svg", Ok(Some("C".into())));
        assert_eq!(slot.take("b.svg"), Ok(None));
        assert_eq!(slot.take("a.svg"), Ok(None));
    }

    #[test]
    fn titles_a_tab_with_the_string_given() {
        assert_eq!(title(Field::Absent), Ok(None));
        assert_eq!(title(Field::Given(" Project ".into())), Ok(Some("Project".to_string())));
        // Blank is none: the tab shows the name.
        assert_eq!(title(Field::Given("  ".into())), Ok(None));
        for wrong in [Field::Wrong, Field::Given("x".repeat(MAX_TITLE_CHARS + 1))] {
            let error = title(wrong).unwrap_err();
            assert!(error.contains("`title`"), "{error}");
        }
    }

    fn fields(hide: Field<Vec<String>>, empty_message: Field<String>) -> ConfigureFields {
        ConfigureFields { hide, empty_message, ..Default::default() }
    }

    #[test]
    fn configures_hidden_commands_and_the_empty_message() {
        let c = configure(fields(
            Field::Given(vec!["file.new".into(), "file.openRecent*".into()]),
            Field::Given("Open a file from the Files app".into()),
        ))
        .unwrap();
        assert_eq!(c.hide, ["file.new", "file.openRecent*"]);
        assert_eq!(c.empty_message.as_deref(), Some("Open a file from the Files app"));
        // Left out, each is cleared; a blank message is none.
        assert_eq!(configure(fields(Field::Absent, Field::Given("  ".into()))).unwrap(), Configure::default());
    }

    #[test]
    fn configures_hidden_menus_the_mark_and_the_empty_link() {
        let c = configure(ConfigureFields {
            hide_menus: Field::Given(vec!["File".into(), "Help".into()]),
            hide_mark: Field::Given(true),
            empty_message: Field::Given("No file open.".into()),
            empty_link: Field::Given("Open one from Files".into()),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(c.hide_menus, ["File", "Help"]);
        assert!(c.hide_mark);
        assert_eq!(c.empty_link.as_deref(), Some("Open one from Files"));
        // A blank link is none, as a blank message is.
        assert_eq!(configure(ConfigureFields { empty_link: Field::Given(" ".into()), ..Default::default() }).unwrap().empty_link, None);
    }

    #[test]
    fn refuses_a_configure_of_the_wrong_shape() {
        assert!(configure(fields(Field::Wrong, Field::Absent)).unwrap_err().contains("`hide`"));
        assert!(configure(fields(Field::Given(vec![String::new()]), Field::Absent)).is_err());
        assert!(configure(fields(Field::Given(vec!["x".repeat(MAX_ID_CHARS + 1)]), Field::Absent)).is_err());
        assert!(configure(fields(Field::Given(vec!["file.new".into(); MAX_HIDDEN + 1]), Field::Absent)).is_err());
        assert!(configure(fields(Field::Absent, Field::Wrong)).unwrap_err().contains("`emptyMessage`"));
        assert!(configure(fields(Field::Absent, Field::Given("x".repeat(MAX_MESSAGE_CHARS + 1)))).is_err());
        assert!(configure(ConfigureFields { hide_menus: Field::Wrong, ..Default::default() }).unwrap_err().contains("`hideMenus`"));
        assert!(configure(ConfigureFields { hide_menus: Field::Given(vec![" ".into()]), ..Default::default() }).is_err());
        assert!(configure(ConfigureFields { hide_mark: Field::Wrong, ..Default::default() }).unwrap_err().contains("`hideMark`"));
        assert!(configure(ConfigureFields { empty_link: Field::Wrong, ..Default::default() }).unwrap_err().contains("`emptyLink`"));
        assert!(configure(ConfigureFields { empty_link: Field::Given("x".repeat(MAX_MESSAGE_CHARS + 1)), ..Default::default() }).is_err());
        assert!(configure(ConfigureFields { save_on_close: Field::Wrong, ..Default::default() }).unwrap_err().contains("`saveOnClose`"));
    }

    #[test]
    fn configures_saving_a_recovered_copy_in_place() {
        assert!(configure(ConfigureFields { save_recovered_in_place: Field::Given(true), ..Default::default() }).unwrap().save_recovered_in_place);
        // Left out, a recovered copy is saved as, as before.
        assert!(!configure(ConfigureFields::default()).unwrap().save_recovered_in_place);
        let wrong = ConfigureFields { save_recovered_in_place: Field::Wrong, ..Default::default() };
        assert!(configure(wrong).unwrap_err().contains("`saveRecoveredInPlace`"));
    }

    #[test]
    fn configures_saving_on_close() {
        assert!(configure(ConfigureFields { save_on_close: Field::Given(true), ..Default::default() }).unwrap().save_on_close);
        // Left out, it is off: a host that never sets it is asked Save Changes as before.
        assert!(!configure(ConfigureFields::default()).unwrap().save_on_close);
    }

    #[test]
    fn reads_a_saved_answer() {
        // The contract's `saved {id}` says the save is stored.
        assert_eq!(saved(Field::Given(7.0), Field::Absent, Field::Absent), Ok(Saved { id: 7, ok: true, error: None }));
        assert_eq!(saved(Field::Given(7.0), Field::Given(true), Field::Absent), Ok(Saved { id: 7, ok: true, error: None }));
        let failed = saved(Field::Given(8.0), Field::Given(false), Field::Given("The server is offline".into())).unwrap();
        assert_eq!((failed.ok, failed.error.as_deref()), (false, Some("The server is offline")));
        // A blank reason is none.
        assert_eq!(saved(Field::Given(8.0), Field::Given(false), Field::Given(" ".into())).unwrap().error, None);
    }

    #[test]
    fn refuses_a_saved_answer_of_the_wrong_shape() {
        for id in [
            Field::Absent,
            Field::Wrong,
            Field::Given(-1.0),
            Field::Given(1.5),
            Field::Given(f64::NAN),
            Field::Given(f64::INFINITY),
            Field::Given(MAX_SAVE_ID * 2.0),
        ] {
            assert!(saved(id, Field::Given(true), Field::Absent).unwrap_err().contains("`id`"));
        }
        assert!(saved(Field::Given(1.0), Field::Wrong, Field::Absent).unwrap_err().contains("`ok`"));
        assert!(saved(Field::Given(1.0), Field::Given(false), Field::Wrong).unwrap_err().contains("`error`"));
        assert!(saved(Field::Given(1.0), Field::Given(false), Field::Given("x".repeat(MAX_MESSAGE_CHARS + 1))).is_err());
    }

    #[test]
    fn save_ids_travel_as_decimal_strings() {
        assert_eq!(save_id("7"), Some(7.0));
        assert_eq!(save_id("0"), Some(0.0));
        for wrong in ["", "-1", "07", "7.0", "1e3", " 7", "seven", "9007199254740992", "99999999999999999999999"] {
            assert_eq!(save_id(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn reads_recovery_entries() {
        let entry = |n: &str, b: &[u8]| (Some(n.to_string()), Some(b.to_vec()));
        assert_eq!(
            recovery_entries(Some(vec![entry("1-1/Deck-1.json", b"{}"), entry("1-1/heartbeat", b"1")])),
            Ok(vec![("1-1/Deck-1.json".to_string(), b"{}".to_vec()), ("1-1/heartbeat".to_string(), b"1".to_vec())])
        );
        assert_eq!(recovery_entries(Some(vec![])), Ok(vec![]));
    }

    #[test]
    fn refuses_recovery_entries_of_the_wrong_shape() {
        assert!(recovery_entries(None).unwrap_err().contains("`entries`"));
        assert!(recovery_entries(Some(vec![(None, None); MAX_RECOVERY_ENTRIES + 1])).unwrap_err().contains("`entries`"));
        for name in ["", "no-area", "/entry", "area/", "a/b/c", " /x"] {
            let error = recovery_entries(Some(vec![(Some(name.to_string()), Some(vec![]))])).unwrap_err();
            assert!(error.contains("`name`"), "{name}: {error}");
        }
        let long = format!("a/{}", "x".repeat(MAX_ENTRY_NAME_CHARS));
        assert!(recovery_entries(Some(vec![(Some(long), Some(vec![]))])).unwrap_err().contains("`name`"));
        assert!(recovery_entries(Some(vec![(Some("a/b".into()), None)])).unwrap_err().contains("`bytes`"));
    }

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
                HostTaskBarAction {
                    id: "crop".into(),
                    label: "Do crop".into(),
                    icon: Some("dc-pf-crop".into()),
                    when: HostTaskBarWhen::Image,
                    linked: true,
                    enabled: true,
                    panel: None
                },
                HostTaskBarAction {
                    id: "expand".into(),
                    label: "Do expand".into(),
                    icon: None,
                    when: HostTaskBarWhen::ClipGroup,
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
                {"kind": "list", "items": [{"id": "sgr_1", "text": "Waiting for an Agent", "tone": "error", "buttons": [{"id": "cancel", "label": "Cancel"}]}]}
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

    fn region_fields(rect: [f64; 4]) -> RegionFields {
        RegionFields { image: Field::Given(12.0), rect: Some(rect.map(Field::Given)), ..Default::default() }
    }

    #[test]
    fn reads_a_region_on_an_image() {
        let png = b"\x89PNG\r\n\x1a\nrest".to_vec();
        let mut f = region_fields([0.1, 0.2, 0.5, 0.6]);
        f.overlay = Field::Given(png.clone());
        f.editable = Field::Given(true);
        assert_eq!(region(f).unwrap(), RegionMessage::Set { image: 12, rect: [0.1, 0.2, 0.5, 0.6], overlay: Some(png), editable: true });
        assert_eq!(
            region(region_fields([0.0, 0.0, 1.0, 1.0])).unwrap(),
            RegionMessage::Set { image: 12, rect: [0.0, 0.0, 1.0, 1.0], overlay: None, editable: false }
        );
        assert_eq!(region(RegionFields { clear: Field::Given(true), ..Default::default() }).unwrap(), RegionMessage::Clear);
    }

    #[test]
    fn refuses_a_region_of_the_wrong_shape() {
        assert!(region(RegionFields { rect: Some([0.0, 0.0, 1.0, 1.0].map(Field::Given)), ..Default::default() }).unwrap_err().contains("`image`"));
        assert!(region(RegionFields { image: Field::Given(1.5), ..region_fields([0.0, 0.0, 1.0, 1.0]) }).is_err());
        assert!(region(RegionFields { image: Field::Given(3.0), rect: None, ..Default::default() }).unwrap_err().contains("`rect`"));
        assert!(region(region_fields([0.5, 0.0, 0.5, 1.0])).is_err(), "no width");
        assert!(region(region_fields([0.0, 0.6, 1.0, 0.2])).is_err(), "top below bottom");
        assert!(region(region_fields([-0.1, 0.0, 1.0, 1.0])).is_err());
        assert!(region(region_fields([0.0, 0.0, 1.1, 1.0])).is_err());
        assert!(region(region_fields([0.0, 0.0, f64::NAN, 1.0])).is_err());
        let with_overlay = |o: Field<Vec<u8>>| region(RegionFields { overlay: o, ..region_fields([0.0, 0.0, 1.0, 1.0]) });
        assert!(with_overlay(Field::Given(b"GIF89a".to_vec())).unwrap_err().contains("PNG"));
        assert!(with_overlay(Field::Wrong).is_err());
        let mut big = b"\x89PNG\r\n\x1a\n".to_vec();
        big.resize(MAX_OVERLAY_BYTES + 1, 0);
        assert!(with_overlay(Field::Given(big)).is_err());
        assert!(region(RegionFields { editable: Field::Wrong, ..region_fields([0.0, 0.0, 1.0, 1.0]) }).unwrap_err().contains("`editable`"));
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

    /// The bridge keeps only the last `fonts` message heard: it replaces one still waiting.
    #[test]
    fn a_later_fonts_message_replaces_one_still_waiting() {
        let mut inbox = FontsInbox::default();
        assert!(!inbox.heard(vec![b"first".to_vec()]), "nothing was waiting");
        assert!(inbox.heard(vec![b"second".to_vec()]), "the first is dropped, to be answered");
        assert_eq!(inbox.take(), Some(vec![b"second".to_vec()]));
        assert_eq!(inbox.take(), None, "taken once");
    }

    /// `vectorcraft:fontsListed` names the families the app's answer lists, and none from an answer
    /// that lists none.
    #[test]
    fn fonts_listed_names_the_answers_families() {
        let answer = serde_json::json!({ "families": ["Source Serif 4", "Playfair Display"] });
        assert_eq!(listed_families(&answer), ["Source Serif 4", "Playfair Display"]);
        assert!(listed_families(&serde_json::json!({})).is_empty());
    }
}
