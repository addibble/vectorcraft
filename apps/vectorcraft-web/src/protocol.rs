//! The rules of the messages VectorCraft adds to the host contract (`host`, `channel`, `docs/web-embed.md`), kept free of
//! browser types so they are tested natively. The contract's own messages (who is heard, a file's name and bytes) are
//! `craft-web-host`'s.

pub mod page;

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
    /// Closing a modified document saves it, in place of asking Save Changes.
    pub save_on_close: bool,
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
/// `emptyMessage`, `emptyLink`, `saveOnClose`). Fields it doesn't name are
/// never read.
#[derive(Debug, Default)]
pub struct ConfigureFields {
    pub hide: Field<Vec<String>>,
    pub hide_menus: Field<Vec<String>>,
    pub hide_mark: Field<bool>,
    pub empty_message: Field<String>,
    pub empty_link: Field<String>,
    pub save_on_close: Field<bool>,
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
    })
}

/// The save that a `vectorcraft:saved` or `vectorcraft:save-failed` answers: its `id` as `vectorcraft:save` carried it, a
/// decimal string.
fn answered(kind: &str, id: Field<String>) -> Result<u64, String> {
    match id {
        Field::Given(text) => text.parse().ok().filter(|id: &u64| id.to_string() == text),
        _ => None,
    }
    .ok_or_else(|| format!("vectorcraft:{kind} needs the `id` of the save it answers, as vectorcraft:save gave it"))
}

/// Check a `vectorcraft:saved`: the page stored the save with this id.
pub fn saved(id: Field<String>) -> Result<u64, String> {
    answered("saved", id)
}

/// Check a `vectorcraft:save-failed`: the page could not store the save with this id, for the reason it gives, which the
/// user is shown.
pub fn save_failed(id: Field<String>, error: Field<String>) -> Result<(u64, String), String> {
    let id = answered("save-failed", id)?;
    match error {
        Field::Given(why) if !why.trim().is_empty() && why.chars().count() <= MAX_MESSAGE_CHARS => Ok((id, why)),
        _ => Err(format!("vectorcraft:save-failed needs an `error`, a string of 1 to {MAX_MESSAGE_CHARS} characters")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn configures_saving_on_close() {
        assert!(configure(ConfigureFields { save_on_close: Field::Given(true), ..Default::default() }).unwrap().save_on_close);
        // Left out, it is off: a host that never sets it is asked Save Changes as before.
        assert!(!configure(ConfigureFields::default()).unwrap().save_on_close);
    }

    #[test]
    fn an_answer_names_the_save_by_its_decimal_id() {
        assert_eq!(saved(Field::Given("7".into())), Ok(7));
        assert_eq!(save_failed(Field::Given("8".into()), Field::Given("offline".into())), Ok((8, "offline".to_string())));
        for wrong in ["", "-1", "07", "7.0", "1e3", " 7", "seven", "99999999999999999999999"] {
            assert!(saved(Field::Given(wrong.into())).unwrap_err().contains("`id`"), "{wrong:?}");
        }
        assert!(saved(Field::Absent).is_err());
        assert!(save_failed(Field::Wrong, Field::Given("offline".into())).unwrap_err().contains("`id`"));
    }

    #[test]
    fn a_failed_save_says_why() {
        for error in [Field::Absent, Field::Wrong, Field::Given(" ".into()), Field::Given("x".repeat(MAX_MESSAGE_CHARS + 1))] {
            assert!(save_failed(Field::Given("1".into()), error).unwrap_err().contains("`error`"));
        }
    }
}
