//! What a page that runs the app has asked of it (docs/web-embed.md): the commands, menus and marks it hides, what the
//! empty window says, the titles of the documents it opened, and the saves it has yet to say are stored.
//!
//! A page that stores the app's files may confirm each save (`confirmsSaves`). A save of a document to its own file is
//! then written once the page has answered: until it does, the document stays unsaved, and a close of it waits as it
//! waits for a file written in the background ([`crate::background::Background::writes_for`]).

use std::cell::RefCell;
use std::hash::{Hash as _, Hasher as _};
use std::rc::Rc;

use serde_json::Value;
use vectorcraft_engine::DocState;

use craft::ui::buttons::Link;
use craft::ui::contract::{Show as _, clicked};
use craft::ui::display::Text;

use crate::VectorcraftApp;

pub mod badges;
pub mod masks;
pub mod panels;
pub mod task_bar;

/// The page's settings, and what it has yet to hear.
#[derive(Default)]
pub struct HostPage {
    /// Commands hidden from the user: ids, or prefixes of ids ending in `*` ([`hides`]).
    pub hidden: Vec<String>,
    /// The in-window menu bar's menus that are left out, by their English titles. Their commands still run.
    pub hidden_menus: Vec<String>,
    /// The title bar shows no brand marks.
    pub hide_mark: bool,
    /// What the window says while no document is open, in place of the Home screen, in the user's language.
    pub empty_message: Option<String>,
    /// A link after that message.
    pub empty_link: Option<String>,
    /// The link was clicked since the page last heard of it.
    pub empty_link_clicked: bool,
    /// A close saves a modified document in place of asking Save Changes.
    pub save_on_close: bool,
    /// The titles of the documents the page opened.
    titles: Vec<Title>,
    /// The files the page sent that are still to be opened, by name, with their titles.
    arriving: Vec<(String, Option<String>)>,
    /// The saves handed to the page, shared with the code that posts them.
    pub saves: Saves,
    /// The page's buttons on the Contextual Task Bar.
    pub task_bar: Vec<task_bar::Action>,
    /// The clicks on them that the page has yet to hear of.
    pub task_bar_clicked: Vec<task_bar::Click>,
    /// The panels the page fills.
    pub panels: panels::HostPanels,
    /// The image whose opacity mask shows as tints, after its document's uid ([`masks`]).
    pub masks: Option<(u64, vectorcraft_doc::NodeId)>,
    /// The badges on artboards.
    pub badges: badges::HostBadges,
    /// The documents whose last save the page could not store, by uid, and why.
    refused: std::collections::HashMap<u64, String>,
}

/// A title for the tab of document `uid` in place of its name, while its name is still `name`. A project's name can
/// stand in for `Project v5.vectorcraft`; saves, exports, Document Info and the questions about the file keep the name.
struct Title {
    uid: u64,
    name: String,
    title: String,
}

/// The saves handed to the page that hosts the app. Clones share them: the app keeps one, and the code that posts files
/// to the page another.
#[derive(Clone, Default)]
pub struct Saves(Rc<RefCell<SaveLog>>);

#[derive(Default)]
struct SaveLog {
    /// The id of the last file posted. The first is 1.
    last: u64,
    /// The page says when each is stored.
    confirmed: bool,
    /// Files up to this id no longer need an answer. Keep answers heard before
    /// confirmations turned off, even when the page turns them back on in the same frame.
    released: u64,
    /// Its answers since the app last read them.
    answers: Vec<(u64, Result<(), String>)>,
    /// The files posted that no document's save waits for (exports and copies) and that the page has yet to answer:
    /// their ids and names, at most [`MAX_UNANSWERED`], the newest.
    alone: std::collections::VecDeque<(u64, String)>,
}

/// The most files kept to name when the page could not store one: a page that never answers does not grow the list.
const MAX_UNANSWERED: usize = 1000;

impl Saves {
    /// The id of file `name`, about to be posted to the page. It is taken first, since a page can answer while it is
    /// posted.
    pub fn next_id(&self, name: &str) -> u64 {
        let mut log = self.0.borrow_mut();
        log.last += 1;
        let id = log.last;
        if log.confirmed {
            log.alone.truncate(MAX_UNANSWERED - 1);
            log.alone.push_front((id, name.to_owned()));
        } else {
            log.released = id;
        }
        id
    }

    /// Whether the page says when a save is stored (`confirmsSaves`). A page that takes it back answers no save any more,
    /// so the saves it has not answered count as stored.
    pub fn set_confirmed(&self, on: bool) {
        let mut log = self.0.borrow_mut();
        log.confirmed = on;
        if !on {
            log.released = log.last;
        }
    }

    /// The page stored save `id`, or says why it did not. An answer to a save the app does not wait for changes nothing.
    pub fn answer(&self, id: u64, stored: Result<(), String>) {
        let mut log = self.0.borrow_mut();
        if log.confirmed && id > log.released && id <= log.last {
            log.answers.push((id, stored));
        }
    }

    fn last(&self) -> u64 {
        self.0.borrow().last
    }

    /// Whether any of these files went to a confirming page. The page can change
    /// its setting while handling the post, before the save is registered.
    fn asked_since(&self, before: u64) -> bool {
        self.0.borrow().alone.front().is_some_and(|(id, _)| *id > before)
    }
}

impl HostPage {
    pub(crate) fn begin_save(&mut self, uid: u64) {
        self.refused.remove(&uid);
    }

    pub(crate) fn retain_documents(&mut self, open: &[u64]) {
        self.refused.retain(|uid, _| open.contains(uid));
        self.titles.retain(|t| open.contains(&t.uid));
    }

    /// The page sent file `name`, which the app has yet to open; its tab shows `title`.
    pub fn title_arriving(&mut self, name: String, title: Option<String>) {
        self.arriving.push((name, title));
    }

    /// The title document `d` shows on its tab in place of its name.
    pub fn title_of(&self, d: &DocState) -> Option<&str> {
        self.titles.iter().find(|t| t.uid == d.uid && t.name == d.title()).map(|t| t.title.as_str())
    }

    /// Whether the page set what the empty window says.
    pub(crate) fn fills_empty_window(&self) -> bool {
        self.empty_message.is_some() || self.empty_link.is_some()
    }
}

/// Whether the page hides command `id` from the user: it leaves the menus, the command palette and the buttons that run
/// it, and its shortcut does nothing. The page's own control requests still run it.
pub fn hides(app: &VectorcraftApp, id: &str) -> bool {
    app.host_page.hidden.iter().any(|hidden| hidden.strip_suffix('*').map_or(hidden == id, |prefix| id.starts_with(prefix)))
}

/// [`hides`] for command `id` run with `params`: a panel is hidden by its result in the command palette too, such as
/// `panel:fonts`.
pub(crate) fn hides_run(app: &VectorcraftApp, id: &str, params: &Value) -> bool {
    if app.host_page.hidden.is_empty() {
        return false;
    }
    hides(app, id)
        || match id {
            "window.panel" => params.get("panel").and_then(Value::as_str).is_some_and(|panel| hides(app, &format!("panel:{panel}"))),
            "ui.menuDialog" | "ui.paramDialog" => params.get("command").and_then(Value::as_str).is_some_and(|command| hides(app, command)),
            "ui.links.embed" | "ui.links.unembed" | "ui.links.goTo" | "ui.links.update" => hides(app, &id[3..]),
            _ => false,
        }
}

/// The document buttons shared by the Control bar, Properties and Quick Actions.
pub(crate) fn document_actions(app: &VectorcraftApp) -> [bool; 2] {
    ["file.documentSetup", "edit.preferences"].map(|id| !hides(app, id))
}

/// What the page hides, as a number that tells a cached menu or palette to be built again.
pub(crate) fn hidden_key(app: &VectorcraftApp) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&app.host_page.hidden, &app.host_page.hidden_menus).hash(&mut h);
    h.finish()
}

/// The page's message in the empty window, centered in `full`, with its link after it in the same sentence. The page
/// follows the link itself: a click is noted for it.
pub(crate) fn show_empty_window(app: &mut VectorcraftApp, ui: &mut egui::Ui, full: egui::Rect) {
    let (message, link) = (app.host_page.empty_message.clone(), app.host_page.empty_link.clone());
    let body = |ui: &mut egui::Ui| match (&message, &link) {
        (message, Some(link)) => {
            let before = message.as_ref().map(|m| format!("{m} ")).unwrap_or_default();
            clicked(&Link::new(link.clone()).in_sentence(before, String::new()).show(ui))
        }
        (Some(message), None) => {
            Text::new(message.clone()).show(ui);
            false
        }
        (None, None) => false,
    };
    // Laid out unseen for its size, which follows the message, the room and the fonts, then drawn centered at it.
    let room = egui::Rect::from_min_size(full.min, egui::vec2((full.width() - 32.0).clamp(40.0, 560.0), full.height()));
    let mut sizing = ui.new_child(egui::UiBuilder::new().max_rect(room).id_salt("empty-window-sizing").sizing_pass().invisible());
    body(&mut sizing);
    let at = egui::Rect::from_center_size(full.center(), sizing.min_size());
    let mut shown = ui.new_child(egui::UiBuilder::new().max_rect(at).id_salt("empty-window").layout(egui::Layout::top_down(egui::Align::Min)));
    if body(&mut shown) {
        app.host_page.empty_link_clicked = true;
    }
}

/// The page's tints and badges over the art in one document window, under the selection's marks.
pub(crate) fn show_marks(app: &VectorcraftApp, ui: &mut egui::Ui, space: &craft::ui::canvas::CanvasSpace) {
    masks::draw(app, ui, ui.painter(), &space.view);
    if app.ui.screen_mode < 3 {
        badges::show(app, ui, space);
    }
}

/// Opens the file that arrived as `name` with `open`; the document it brings to the front takes the title given for it.
/// A file that asks for its import options first brings none yet, and shows its name once it opens.
pub(crate) fn open_titled(app: &mut VectorcraftApp, name: &str, open: impl FnOnce(&mut VectorcraftApp)) {
    let host = &mut app.host_page;
    let title = host.arriving.iter().position(|(arriving, _)| arriving == name).and_then(|at| host.arriving.remove(at).1);
    let front = app.session.active().map(|d| d.uid);
    open(app);
    let opened = app.session.active().filter(|d| Some(d.uid) != front).map(|d| (d.uid, d.title()));
    if let (Some(title), Some((uid, name))) = (title, opened) {
        let open: Vec<u64> = app.session.documents().iter().map(|d| d.uid).collect();
        app.host_page.titles.retain(|t| t.uid != uid && open.contains(&t.uid));
        app.host_page.titles.push(Title { uid, name, title });
    }
}

/// A document's save that the page has not said it stored ([`crate::background::Background::held`]).
pub(crate) struct HeldSave {
    /// The document it saves.
    pub(crate) doc: u64,
    /// When it was handed over ([`crate::export_progress::now`]).
    pub(crate) started: f64,
    /// The ids of its first and last file.
    files: (u64, u64),
    /// Those of its files that the page has not stored yet.
    left: Vec<u64>,
    /// Makes the document saved, or says why it is not.
    then: Then,
}

type Then = Box<dyn FnOnce(&mut VectorcraftApp, Result<Value, String>) -> Result<Value, String>>;

/// `then`, which ends a save of document `uid`, run once the page has stored the files that the save handed to it. Its
/// reply until then is that of a save written in the background. A copy (`own` is false), a save that posted nothing and
/// one that failed end at once, and so does every save for a page that confirms none.
pub(crate) fn once_stored(
    app: &VectorcraftApp,
    uid: u64,
    own: bool,
    then: impl FnOnce(&mut VectorcraftApp, Result<Value, String>) -> Result<Value, String> + 'static,
) -> impl FnOnce(&mut VectorcraftApp, Result<Value, String>) -> Result<Value, String> + 'static {
    let saves = app.host_page.saves.clone();
    let before = saves.last();
    move |app, written| {
        if own {
            app.host_page.begin_save(uid);
        }
        let files = (before + 1, saves.last());
        // A save that asks first is not written yet.
        let reply = written.as_ref().ok().filter(|reply| reply.get("replaces").is_none() && reply.get("cancelled").is_none());
        let Some(reply) = reply.filter(|_| own && files.0 <= files.1) else { return then(app, written) };
        if !saves.asked_since(before) {
            // The host can turn confirmations off between two posts in one frame.
            // This save is already stored, so older answers cannot change it.
            app.background.held.retain(|save| save.doc != uid);
            return then(app, written);
        }
        let mut reply = reply.clone();
        reply["background"] = true.into();
        let started = crate::export_progress::now(app);
        saves.0.borrow_mut().alone.retain(|(id, _)| !(files.0..=files.1).contains(id));
        let then: Then = Box::new(move |app, stored| then(app, stored.and(written)));
        app.background.held.push(HeldSave { doc: uid, started, files, left: (files.0..=files.1).collect(), then });
        Ok(reply)
    }
}

/// Ends the saves that the page has answered since the last frame. The answer to a document's save settles the document's
/// earlier ones too: once a later save is answered, theirs change nothing. One the page could not store leaves the document
/// unsaved, and says why unless a later save of the document still waits. An export or a copy that the page could not
/// store is told to the user by its name.
pub fn settle_saves(app: &mut VectorcraftApp) {
    let saves = app.host_page.saves.clone();
    let (answers, released) = {
        let mut log = saves.0.borrow_mut();
        // A script's document stays as the script left it.
        if (log.answers.is_empty() && log.released == 0) || app.session.script_running() || app.session.plugin_calls_open() {
            return;
        }
        (std::mem::take(&mut log.answers), std::mem::take(&mut log.released))
    };
    for (id, stored) in answers {
        let alone = {
            let mut log = saves.0.borrow_mut();
            log.alone.iter().position(|(file, _)| *file == id).and_then(|at| log.alone.remove(at))
        };
        if let Some((_, name)) = alone {
            if let Err(why) = stored {
                crate::io::save::report_write_error(app, false, &name, &why);
            }
            continue;
        }
        let held = &mut app.background.held;
        let Some(at) = held.iter().position(|save| save.left.contains(&id)) else { continue };
        if stored.is_ok() {
            held[at].left.retain(|file| *file != id);
            if !held[at].left.is_empty() {
                continue;
            }
        }
        let save = held.remove(at);
        held.retain(|other| other.doc != save.doc || other.files > save.files);
        if stored.is_err() && held.iter().any(|other| other.doc == save.doc) {
            continue;
        }
        end(app, save, stored);
    }
    if released > 0 {
        saves.0.borrow_mut().alone.retain(|(id, _)| *id > released);
        let done = app
            .background
            .held
            .extract_if(.., |save| {
                save.left.retain(|id| *id > released);
                save.left.is_empty()
            })
            .collect::<Vec<_>>();
        for save in done {
            end(app, save, Ok(()));
        }
    }
}

fn end(app: &mut VectorcraftApp, save: HeldSave, stored: Result<(), String>) {
    match &stored {
        Ok(()) => app.host_page.refused.remove(&save.doc),
        Err(why) => app.host_page.refused.insert(save.doc, why.clone()),
    };
    let sets = app.ui.status_sets;
    if let Err(why) = (save.then)(app, stored.map(|()| Value::Null))
        && app.ui.status_sets == sets
    {
        // The request that asked for the save had its reply before the page answered.
        app.status(why);
    }
}

/// Why the page could not store document `uid`'s last save.
pub(crate) fn refusal(app: &VectorcraftApp, uid: u64) -> Option<String> {
    app.host_page.refused.get(&uid).cloned()
}

/// Keep the same commands in a panel menu and in search, including commands inside submenus.
pub(crate) fn offered_rows(app: &VectorcraftApp, mut rows: Vec<craft::ui::menu::PanelRow>) -> Vec<craft::ui::menu::PanelRow> {
    use craft::ui::menu::PanelRow;
    fn offered(app: &VectorcraftApp, row: &mut PanelRow) -> bool {
        let hidden = |c: &craft::keymap::CommandRef| hides_run(app, &c.id, &c.params);
        match row {
            PanelRow::Keyed(_, inner) | PanelRow::Tinted(_, inner) | PanelRow::Hidden(inner) => offered(app, inner),
            PanelRow::Submenu(_, children) | PanelRow::SubmenuEnabled(_, _, children) => {
                let empty = children.is_empty();
                children.retain_mut(|r| offered(app, r));
                empty || !children.is_empty()
            }
            PanelRow::Alternated(c, alt) if hidden(&alt.command) => {
                let show = !hidden(c);
                *row = PanelRow::Command(c.clone());
                show
            }
            PanelRow::Command(c) | PanelRow::Alternated(c, _) | PanelRow::Labelled(_, c) | PanelRow::Shortcut(c, _) => !hidden(c),
            _ => true,
        }
    }
    if !app.host_page.hidden.is_empty() {
        rows.retain_mut(|r| offered(app, r));
    }
    rows
}
