//! The rules of the messages VectorCraft adds to the host contract (`host`, `channel`,
//! `docs/web-embed.md`), kept free of browser types so they are tested natively: what a
//! `vectorcraft:open`'s `title`, a `vectorcraft:configure`, a `vectorcraft:saved`, a
//! `vectorcraft:recoveryEntries` and a `vectorcraft:taskBar` must carry. The contract's own messages (who is heard, a file's
//! name and bytes) are `craft-web-host`'s.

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
        return Err(format!("vectorcraft:recoveryEntries needs `entries`, an array of at most {MAX_RECOVERY_ENTRIES} {{ name, bytes }}"));
    };
    let named = |n: &str| {
        n.chars().count() <= MAX_ENTRY_NAME_CHARS
            && n.split_once('/').is_some_and(|(area, entry)| !area.trim().is_empty() && !entry.trim().is_empty() && !entry.contains('/'))
    };
    entries
        .into_iter()
        .enumerate()
        .map(|(i, (name, bytes))| match (name.filter(|n| named(n)), bytes) {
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
        out.push(HostTaskBarAction { id, label, icon, when, linked, enabled });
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

#[cfg(test)]
mod tests {
    use super::*;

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
                    enabled: true
                },
                HostTaskBarAction {
                    id: "expand".into(),
                    label: "Do expand".into(),
                    icon: None,
                    when: HostTaskBarWhen::ClipGroup,
                    linked: false,
                    enabled: false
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
}
