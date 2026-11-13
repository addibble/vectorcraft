//! Closing documents with unsaved changes. File → Close / Close All, a tab's ×, Quit and the
//! window's close button first ask Save / Don't Save / Cancel for each document with unsaved edits (one
//! question per document); Cancel stops the whole operation and a cancelled Save As keeps the
//! document open.
//!
//! The question is the framework's `HostedUnsavedChangesDialog` on the dialog host, and a `CloseGuard`
//! (`VectorcraftApp::closing`) decides what comes next. Agents answer it like any other dialog:
//! `ui.dialog.set {field: "choice", value: "dontSave"}` then `ui.dialog.confirm`, or
//! `ui.dialog.cancel`. [`pump`] reads the answer each frame. `file.close {discard: true}` closes a
//! document without asking or saving ([`discard`]): no menu item or shortcut passes it, only a
//! caller of the command (an agent, or a page embedding the web build).
//!
//! A page that embeds the web build and stores its saves itself can ask for no question
//! (`UiState::host_save_on_close`, `docs/web-embed.md`): closing a modified document then saves it
//! as Save would and keeps it open until the page answers that it stored that save
//! ([`host_saved`]); only then does it close and the Close All or Quit go on. A save the page
//! couldn't store leaves the document open and modified, and so does no answer.

use craft::quit::{CloseAnswer, CloseGuard, CloseScope, GuardStep};
use craft::ui::dialog::{HostedUnsavedChangesDialog, UnsavedChangesDialog};
use serde_json::{Value, json};
use vectorcraft_engine::DocState;
use vectorcraft_engine::cmd::fileio::SaveMode;

use crate::{VectorcraftApp, io};

/// The `pending` value of the reply to a close that asks first (`{"pending": "saveChanges"}`); it
/// is not a dialog kind.
pub const KIND: &str = "saveChanges";

/// What continues after the asked document is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Then {
    /// File → Close or a tab's ×: only the asked document.
    Close,
    /// File → Close All.
    CloseAll,
    /// Quit or the window's close button.
    Quit,
}

impl Then {
    fn scope(self) -> CloseScope {
        if self == Then::Quit { CloseScope::Quit } else { CloseScope::Close }
    }

    /// The name [`close_all`] takes.
    fn name(self) -> &'static str {
        match self {
            Then::Close => "close",
            Then::CloseAll => "closeAll",
            Then::Quit => "quit",
        }
    }
}

/// A close operation that is asking: the guard over documents with unsaved edits (by [`DocState::uid`])
/// and what the operation does once they are answered.
pub(crate) struct Closing {
    guard: CloseGuard<u64>,
    /// For [`Then::Close`], the uid of the document that was in front before the question showed
    /// the asked one: once the asked document closes, that document is in front again while it is
    /// still open.
    front: Option<u64>,
    then: Then,
    /// The document whose save waits on a later frame (its Save As or a replace question).
    saving: Option<u64>,
}

/// Nothing closes while a file dialog's sheet is on the window (macOS): what asked for it runs
/// again when it answers. (Elsewhere the dialog is a window of its own, and closing goes on.)
pub(crate) fn refuse_while_picking(app: &VectorcraftApp) -> Result<(), String> {
    if app.file_sheet_open() { Err(crate::file_asks::busy().into()) } else { Ok(()) }
}

/// Finishes the work that decides whether there is anything left to save: the saves running in
/// the background, and an edit the active tool is computing on another thread (a Shape Builder
/// merge), which is applied.
pub fn finish_pending(app: &mut VectorcraftApp) {
    crate::background::wait_all(app);
    let r = app.session.finish_tool_edit();
    crate::canvas::apply_requests(app, r);
}

/// The drawing or its SVG Source editor has edits that still need saving.
pub(crate) fn has_unsaved_changes(app: &VectorcraftApp, doc: &DocState) -> bool {
    doc.is_dirty() || app.ui.svg_source_editor.dirty_for(doc.uid)
}

/// What `close` and friends answer while a document's save waits for the embedding page.
pub const HOST_SAVE: &str = "hostSave";

/// A close waiting for the embedding page to store the save it made (`saveOnClose`): the document
/// `uid`, saved as `name`, closes once the page answers that it stored save `save`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostClose {
    /// The document ([`vectorcraft_engine::DocState::uid`]).
    pub uid: u64,
    /// The file name the save handed to the page.
    pub name: String,
    /// What goes on once it closes: `close`, `closeAll` or `quit`.
    pub then: String,
    /// The page's id of the save it waits for, set by the host once it has posted it; a later save
    /// of the same document takes its place (and its `name`), since the page's answer to that one
    /// is what counts. A save of another document under the same file name never does.
    pub save: Option<u64>,
    /// For a single close (`then` = `close`) of a document that wasn't in front: the document in
    /// front before, in front again once this one closes, as after the Save Changes question.
    pub front: Option<u64>,
}

/// The most documents whose newest save to the embedding page is remembered ([`host_posted`]).
const MAX_HOST_SAVES: usize = 64;

/// A file the host handed to the embedding page (the web build's `vectorcraft:save`): the page's
/// id for it, its file name, and the document whose own save (Save, Save As) it was; none for a
/// copy or an export, whose answers mark no document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostedSave {
    pub id: u64,
    pub name: String,
    pub doc: Option<u64>,
}

/// The embedding page's answer to save `id` of the file `name` (`vectorcraft:saved`): stored
/// (`ok`), or not, with the page's `error`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostAnswer {
    pub id: u64,
    pub name: String,
    pub ok: bool,
    pub error: Option<String>,
}

thread_local! {
    /// The document whose own save is being written now ([`saving_document`]).
    static SAVING: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// The document ([`vectorcraft_engine::DocState::uid`]) whose own save (Save, Save As) is being
/// written while a host's download runs: a host that hands its files to a page asks, so the page's
/// answer goes to that document and no other of the same file name. None for a copy or an export.
pub fn saving_document() -> Option<u64> {
    SAVING.with(std::cell::Cell::get)
}

/// `f` run as the writing of document `uid`'s own save ([`saving_document`]).
pub(crate) fn writing_document<R>(uid: u64, f: impl FnOnce() -> R) -> R {
    let before = SAVING.with(|s| s.replace(Some(uid)));
    let r = f();
    SAVING.with(|s| s.set(before));
    r
}

/// While a document's save waits for the embedding page, nothing else that could close it does.
fn refuse_while_waiting(app: &VectorcraftApp) -> Result<(), String> {
    match &app.ui.host_closing {
        Some(c) => Err(format!("{} closes once the page has stored it", c.name)),
        None => Ok(()),
    }
}

/// File → Close (or a tab's ×) for document `i`.
pub fn close(app: &mut VectorcraftApp, i: usize) -> Result<Value, String> {
    refuse_while_picking(app)?;
    finish_pending(app);
    let doc = app.session.documents().get(i).ok_or("no such document")?;
    let (dirty, uid) = (has_unsaved_changes(app, doc), doc.uid);
    // Closed again while it waits for the page: saved again, and the close waits for that save
    // (the page may never answer the first).
    if app.ui.host_closing.as_ref().is_some_and(|c| c.uid == uid) {
        return save_for_host(app, i, Then::Close);
    }
    // Another document, saved and stored, may close while one waits; a modified one may not.
    if dirty {
        refuse_while_waiting(app)?;
    }
    if !dirty {
        close_now(app, i, None)
    } else if app.ui.host_save_on_close {
        save_for_host(app, i, Then::Close)
    } else {
        ask(app, i, Then::Close)
    }
}

/// `file.close {discard: true}`: close document `i` unsaved, without asking, though it has unsaved
/// changes. A close waiting for the page to store it goes with it, and so does a Save Changes
/// question about it: the close, Close All or Quit it belongs to goes on as after Don't Save (the
/// document in front before the question is in front again; Close All and Quit ask about the next
/// modified document), and one whose save of this document is under way ends there. Refused while
/// the question open is about another document: it is answered first.
pub fn discard(app: &mut VectorcraftApp, i: usize) -> Result<Value, String> {
    refuse_while_picking(app)?;
    let uid = app.session.documents().get(i).ok_or("no such document")?.uid;
    let closing = match app.closing.take() {
        Some(closing) if closing.saving.or_else(|| closing.guard.current().copied()) != Some(uid) => {
            app.closing = Some(closing);
            return Err("a Save Changes question about another document is open: answer it first".into());
        }
        closing => closing,
    };
    if closing.is_some()
        && let (Some(ctx), Some(dialogs)) = (app.ui_ctx.clone(), app.dialogs())
    {
        dialogs.with(|h| {
            h.cancel::<HostedUnsavedChangesDialog>(&ctx);
            // The question's Cancel answers no one: the discard answered it.
            let _ = h.take::<HostedUnsavedChangesDialog>();
        });
    }
    crate::background::wait_all(app);
    if app.ui.host_closing.as_ref().is_some_and(|c| c.uid == uid) {
        app.ui.host_closing = None;
    }
    let i = position(app, uid).ok_or("no such document")?;
    close_now(app, i, closing.as_ref().and_then(|c| c.front))?;
    // Asked about (not saving): the operation goes on as after Don't Save.
    if let Some(mut closing) = closing.filter(|c| c.saving.is_none()) {
        let step = closing.guard.discarded();
        advance(app, closing, step);
    }
    Ok(Value::Null)
}

/// File → Close All (`then` = `closeAll`) or Quit (`quit`): ask about documents with unsaved edits, or
/// finish once none is left.
pub fn close_all(app: &mut VectorcraftApp, then: &str) -> Result<Value, String> {
    refuse_while_picking(app)?;
    finish_pending(app);
    let then = if then == "quit" { Then::Quit } else { Then::CloseAll };
    // A document waiting for the page is saved again first, and the close waits for that save.
    if let Some(uid) = app.ui.host_closing.as_ref().map(|c| c.uid) {
        match position(app, uid) {
            Some(i) => return save_for_host(app, i, then),
            None => app.ui.host_closing = None,
        }
    }
    if let Some(i) = app.session.documents().iter().position(|d| has_unsaved_changes(app, d)) {
        return if app.ui.host_save_on_close { save_for_host(app, i, then) } else { ask(app, i, then) };
    }
    if then == Then::Quit {
        // Nothing unsaved is left: no recovery copies either.
        vectorcraft_engine::cmd::recovery::forget_all(&mut app.session);
        // The host closes the window.
        app.ui.status = "quit".into();
        return Ok(Value::Null);
    }
    if app.session.documents().is_empty() {
        return Ok(json!({ "closed": 0 }));
    }
    let r = app.session.execute("file.closeAll", &json!({})).map_err(|e| e.to_string());
    app.sync_views();
    r
}

/// Is any open document modified, or a save waiting for the embedding page (the window's close
/// button must ask first)?
pub fn any_dirty(app: &VectorcraftApp) -> bool {
    app.ui.host_closing.is_some() || app.session.documents().iter().any(|d| has_unsaved_changes(app, d))
}

/// Save document `i` for the embedding page as Save does, and keep it open until the page says it
/// stored the save ([`host_saved`]); `then` is what goes on after it closes.
fn save_for_host(app: &mut VectorcraftApp, i: usize, then: Then) -> Result<Value, String> {
    let uid = app.session.documents().get(i).ok_or("no such document")?.uid;
    // The document in front before: remembered by a close already waiting for this one.
    let front = match app.ui.host_closing.as_ref().filter(|c| c.uid == uid) {
        Some(c) => c.front,
        None => app.session.active().map(|d| d.uid).filter(|f| *f != uid),
    }
    .filter(|_| then == Then::Close);
    // The document in front before the save, put back when the close doesn't go on.
    let before = app.session.active().map(|d| d.uid);
    let restore = |app: &mut VectorcraftApp| {
        if let Some(j) = before.and_then(|uid| position(app, uid)) {
            app.session.set_active(j);
        }
    };
    app.session.set_active(i);
    let r = match io::save(app, SaveMode::Save, &json!({}), false) {
        Ok(r) => r,
        Err(e) => {
            restore(app);
            return Err(e);
        }
    };
    // A save that asks first keeps the document open; it closes when closed again.
    // Its question is confirmed only while its document is in front, so that stays in front.
    if r.get("pending").is_some() {
        return Ok(r);
    }
    if r["background"] == true {
        crate::background::wait_all(app);
    }
    let doc = app.session.documents().get(i).ok_or("no such document")?;
    if has_unsaved_changes(app, doc) {
        let e = format!("{}: not saved, so not closed", doc.title());
        restore(app);
        return Err(e);
    }
    let name = r["path"].as_str().map(vectorcraft_engine::cmd::fileio::file_name).unwrap_or_else(|| doc.title());
    app.ui.host_closing = Some(HostClose { uid: doc.uid, name: name.clone(), then: then.name().into(), save: None, front });
    app.status(format!("Saving {name}: it closes once the page has stored it"));
    Ok(json!({ "pending": HOST_SAVE, "name": name }))
}

/// The saves the host handed the page, then the page's answers, in that order: an answer counts
/// only once its save is known, so a host hears the saves it posted before the answers it heard,
/// whichever pass of a frame posted them (a hidden browser tab runs no UI pass).
pub fn host_exchange(app: &mut VectorcraftApp, posted: impl IntoIterator<Item = PostedSave>, answers: impl IntoIterator<Item = HostAnswer>) {
    for save in posted {
        host_posted(app, save);
    }
    for a in answers {
        host_saved(app, a.id, &a.name, a.ok, a.error.as_deref());
    }
}

/// The host handed the page `save`. A document's own save is that document's newest, whose answer
/// counts ([`host_saved`]), and a close waiting for that document waits for it from now on; a copy
/// or an export is not remembered.
pub fn host_posted(app: &mut VectorcraftApp, save: PostedSave) {
    let Some(doc) = save.doc else { return };
    let open: Vec<u64> = app.session.documents().iter().map(|d| d.uid).collect();
    let saves = &mut app.ui.host_saves;
    // One per document, and none of a closed one.
    saves.retain(|s| s.doc.is_some_and(|d| d != doc && open.contains(&d)));
    if saves.len() >= MAX_HOST_SAVES {
        saves.remove(0);
    }
    saves.push(save.clone());
    if let Some(c) = app.ui.host_closing.as_mut().filter(|c| c.uid == doc) {
        c.save = Some(save.id);
        c.name = save.name;
    }
}

/// The embedding page's answer to its save `id` of the file `name`: stored (`ok`), or not, with
/// the page's `error`. The answer to the save a close waits for closes the document and goes on
/// with Close All or Quit; if it wasn't stored, the document stays open, counts as modified again
/// and the status line says why. A document edited after the save stays open too. Any other
/// answer that a document's newest save wasn't stored marks that document modified again and says
/// why, as a close's would; the rest change nothing.
pub fn host_saved(app: &mut VectorcraftApp, id: u64, name: &str, ok: bool, error: Option<&str>) {
    let newest = app.ui.host_saves.iter().position(|s| s.id == id && s.name == name);
    let doc = newest.map(|at| app.ui.host_saves.remove(at)).and_then(|s| s.doc);
    if app.ui.host_closing.as_ref().is_none_or(|c| c.save != Some(id) || c.name != name) {
        if let Some(uid) = doc.filter(|_| !ok) {
            if let Some(d) = app.session.document_mut(uid).filter(|d| !d.is_dirty()) {
                d.mark_unsaved();
            }
            app.status(match error.map(str::trim).filter(|e| !e.is_empty()) {
                Some(e) => format!("The page couldn't store {name}: {e}"),
                None => format!("The page couldn't store {name}"),
            });
        }
        return;
    }
    let Some(c) = app.ui.host_closing.take() else { return };
    // Discarded or closed meanwhile: nothing left to close.
    let Some(i) = position(app, c.uid) else { return };
    if !ok {
        if let Some(d) = app.session.document_mut(c.uid).filter(|d| !d.is_dirty()) {
            d.mark_unsaved();
        }
        app.status(match error.map(str::trim).filter(|e| !e.is_empty()) {
            Some(e) => format!("The page couldn't store {name}, so it stays open: {e}"),
            None => format!("The page couldn't store {name}, so it stays open"),
        });
        return;
    }
    if app.session.documents().get(i).is_some_and(|d| has_unsaved_changes(app, d)) {
        app.status(format!("{name} changed after it was saved, so it stays open"));
        return;
    }
    // The document in front now stays there; one shown only to be saved gives way to the one
    // in front before it.
    let front = app.session.active().map(|d| d.uid).filter(|f| *f != c.uid).or(c.front);
    let r = close_now(app, i, front).and_then(|_| if c.then == "close" { Ok(Value::Null) } else { close_all(app, &c.then) });
    if let Err(e) = r {
        app.status(e);
    }
}

/// The index of the open document with `uid`: documents may close while a question is open.
fn position(app: &VectorcraftApp, uid: u64) -> Option<usize> {
    app.session.documents().iter().position(|d| d.uid == uid)
}

/// Starts the operation at document `i` and asks about it. A single close asks only about `i`;
/// Close All and Quit ask about every document with unsaved edits from `i` on.
fn ask(app: &mut VectorcraftApp, i: usize, then: Then) -> Result<Value, String> {
    let docs = app.session.documents();
    let uid = docs.get(i).ok_or("no such document")?.uid;
    let uids = if then == Then::Close { vec![uid] } else { docs.iter().skip(i).filter(|d| has_unsaved_changes(app, d)).map(|d| d.uid).collect() };
    let front = app.session.active().map(|d| d.uid).filter(|f| then == Then::Close && *f != uid);
    let guard = CloseGuard::new(then.scope(), uids);
    show_question(app, &guard, uid)?;
    app.closing = Some(Closing { guard, front, then, saving: None });
    Ok(json!({ "pending": KIND }))
}

/// Shows document `uid` and opens the question about it on the dialog host.
fn show_question(app: &mut VectorcraftApp, guard: &CloseGuard<u64>, uid: u64) -> Result<(), String> {
    let i = position(app, uid).ok_or("no such document")?;
    app.session.set_active(i);
    let name = app.session.documents().get(i).map(|d| d.title()).ok_or("no such document")?;
    let (scope, remaining) = (guard.scope(), guard.remaining());
    // PLAN: assumed `VectorcraftApp::dialogs() -> Option<handle>` whose `with(|host: &mut DialogHost| ..)` runs on the host (wg.S1).
    let dialogs = app.dialogs().ok_or("no window")?;
    dialogs.with(|h| {
        h.open(HostedUnsavedChangesDialog::new(UnsavedChangesDialog::new(scope, name).remaining(remaining)));
    });
    Ok(())
}

/// Close document `i` through the engine command; [`VectorcraftApp::sync_views`] drops its view.
/// When `front` names a document that is still open, that document is in front afterwards.
fn close_now(app: &mut VectorcraftApp, i: usize, front: Option<u64>) -> Result<Value, String> {
    let r = app.session.execute("file.close", &json!({ "index": i })).map_err(|e| e.to_string())?;
    if let Some(j) = front.and_then(|uid| position(app, uid)) {
        app.session.set_active(j);
    }
    app.sync_views();
    if app.session.tool_id() == "artboard"
        && let Some(n) = app.session.active().map(|d| d.doc.artboards.len())
    {
        // Closing recreates the tool; restore the surviving document's displayed board.
        let selected = crate::panels::artboards::selected(app, n);
        crate::panels::artboards::select(app, selected);
    }
    Ok(r)
}

/// Saves document `i` and closes it. `false` when the save asked first (replacing a file that
/// would lose what opening it left out): the document stays open and the guard waits.
fn save_then_close(app: &mut VectorcraftApp, i: usize, front: Option<u64>) -> Result<bool, String> {
    app.session.set_active(i);
    let r = io::save(app, SaveMode::Save, &json!({}), false)?;
    close_if_saved(app, i, front, &r)
}

/// Closes document `i` after the save that replied `r`, once its file is written. `false` while the
/// save waits on a dialog. A background save is waited for first. If drawing edits or a source
/// draft remain unsaved, the document stays open and this returns an error.
fn close_if_saved(app: &mut VectorcraftApp, i: usize, front: Option<u64>, r: &Value) -> Result<bool, String> {
    if r.get("pending").is_some() {
        return Ok(false);
    }
    if r["background"] == true {
        crate::background::wait_all(app);
    }
    if let Some(doc) = app.session.documents().get(i).filter(|d| has_unsaved_changes(app, d)) {
        return Err(unsaved_close_status(app, doc));
    }
    close_now(app, i, front)?;
    Ok(true)
}

fn unsaved_close_status(app: &VectorcraftApp, doc: &DocState) -> String {
    if app.ui.svg_source_editor.dirty_for(doc.uid) {
        return tl!("The document is still open because its SVG Source draft is unsaved. Open SVG Source to review the draft.").to_owned();
    }
    format!("{}: not saved, so not closed", doc.title())
}

/// Reads the answer to the open question and carries the operation on. An error stops the
/// operation (the document stays open) and is reported in the status line.
pub(crate) fn pump(app: &mut VectorcraftApp, ctx: &egui::Context) {
    if app.closing.is_none() {
        return;
    }
    if let Some(uid) = app.closing.as_ref().and_then(|c| c.saving) {
        finish_save(app, uid);
        ctx.request_repaint();
        return;
    }
    let Some(result) = app.dialogs().and_then(|d| d.with(|h| h.take::<HostedUnsavedChangesDialog>())) else { return };
    let Some(mut closing) = app.closing.take() else { return };
    // Closed from outside: the same as Cancel.
    let (answer, all) = result.ok().map_or((CloseAnswer::Cancel, false), |a| (a.answer, a.apply_to_all));
    let step = if all { closing.guard.answer_all(answer) } else { closing.guard.answer(answer) };
    advance(app, closing, step);
    ctx.request_repaint();
}

/// The save of document `uid` that a Save answer started and that waited on a later frame: once the
/// document is saved it closes and the operation goes on; while its dialog, the comparison of its
/// file or its write is still running it waits; given up (its Save As cancelled) the document stays
/// open and the operation stops.
fn finish_save(app: &mut VectorcraftApp, uid: u64) {
    let doc = app.session.documents().iter().find(|d| d.uid == uid);
    let unsaved = doc.filter(|d| has_unsaved_changes(app, d));
    let asking = app.dialogs().is_some_and(|d| d.with(|h| !h.open_dialogs().is_empty()));
    if unsaved.is_some() && (app.file_dialog_open() || asking || app.background.busy_with(uid) || io::save::checking(app, uid)) {
        return;
    }
    let failure = unsaved.map(|d| unsaved_close_status(app, d));
    let Some(mut closing) = app.closing.take() else { return };
    closing.saving = None;
    let step = match (position(app, uid), failure) {
        (Some(i), None) => match close_now(app, i, closing.front) {
            Ok(_) => closing.guard.saved(),
            Err(e) => {
                app.status(e);
                return;
            }
        },
        (None, _) => closing.guard.saved(),
        (Some(_), Some(status)) => {
            app.status(status);
            closing.guard.save_failed()
        }
    };
    advance(app, closing, step);
}

/// Acts on `step` until the guard asks a question again, waits, or stops.
fn advance(app: &mut VectorcraftApp, mut closing: Closing, mut step: GuardStep<u64>) {
    loop {
        step = match step {
            GuardStep::Cancelled => return,
            GuardStep::Finished => {
                if closing.then != Then::Close
                    && let Err(e) = close_all(app, closing.then.name())
                {
                    app.status(e);
                }
                return;
            }
            GuardStep::Ask(uid) => match position(app, uid) {
                // Closed meanwhile: there is nothing to ask about.
                None => closing.guard.discarded(),
                Some(_) => {
                    if let Err(e) = show_question(app, &closing.guard, uid) {
                        app.status(e);
                        return;
                    }
                    app.closing = Some(closing);
                    return;
                }
            },
            GuardStep::Discard(uid) => {
                if let Some(i) = position(app, uid)
                    && let Err(e) = close_now(app, i, closing.front)
                {
                    app.status(e);
                    return;
                }
                closing.guard.discarded()
            }
            GuardStep::Save(uid) => match position(app, uid) {
                None => closing.guard.saved(),
                Some(i) => match save_then_close(app, i, closing.front) {
                    Ok(true) => closing.guard.saved(),
                    // Save As or the replace-file question is open: the guard stays in `saving`.
                    Ok(false) => {
                        closing.saving = Some(uid);
                        app.closing = Some(closing);
                        return;
                    }
                    Err(e) => {
                        app.status(e);
                        return;
                    }
                },
            },
        };
    }
}

/// One frame of the app, so it has its dialog host.
#[cfg(test)]
pub(crate) fn ready_for_test(app: &mut VectorcraftApp) -> egui::Context {
    let ctx = crate::testing::ui_context();
    crate::testing::app_frame(app, &ctx, egui::RawInput::default());
    ctx
}

/// Close of document `uid` answered with Save, and the save already started on its own (as the OK
/// of the import-loss question starts it): the operation waits for that save.
#[cfg(test)]
pub(crate) fn saving_for_test(app: &mut VectorcraftApp, uid: u64) {
    let mut guard = CloseGuard::new(Then::Close.scope(), vec![uid]);
    let _ = guard.answer(CloseAnswer::Save);
    app.closing = Some(Closing { guard, front: None, then: Then::Close, saving: Some(uid) });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::svg_source::stage_draft_for_test;
    use crate::tests_picks::{Picker, poll, scripted};
    use std::sync::{Arc, Mutex};
    use vectorcraft_engine::Session;

    fn app() -> VectorcraftApp {
        VectorcraftApp::new(Session::new(), crate::Services::default())
    }

    /// The window's first frame, then a file service whose picks the test answers and a writer that
    /// records the paths written.
    fn ready_with_picks(app: &mut VectorcraftApp) -> (egui::Context, Picker) {
        let ctx = ready_for_test(app);
        let picker = scripted(app);
        (ctx, picker)
    }

    /// Save As picks `out.vectorcraft`, and what it asked runs.
    fn save_as_out(app: &mut VectorcraftApp, ctx: &egui::Context, picker: &Picker) {
        picker.answer_saved("out.vectorcraft", None);
        poll(app, ctx);
        pump(app, ctx);
    }

    fn new_doc(app: &mut VectorcraftApp, dirty: bool) {
        app.run("file.new", json!({ "width": 100, "height": 100 })).unwrap();
        if dirty {
            app.run("shape.rectangle", json!({ "x": 0, "y": 0, "width": 10, "height": 10 })).unwrap();
        }
    }

    fn docs(app: &VectorcraftApp) -> usize {
        app.session.documents().len()
    }

    /// The index of the document the open question asks about.
    fn pending(app: &VectorcraftApp) -> Option<usize> {
        let uid = *app.closing.as_ref()?.guard.current()?;
        position(app, uid)
    }

    fn question_open(app: &VectorcraftApp) -> bool {
        app.dialogs().is_some_and(|d| d.with(|h| h.is_open::<HostedUnsavedChangesDialog>()))
    }

    /// Answers the open question on the host as its button would, then runs the pump.
    fn answer(app: &mut VectorcraftApp, ctx: &egui::Context, answer: CloseAnswer) {
        app.dialogs().unwrap().with(|h| {
            h.get_mut::<HostedUnsavedChangesDialog>().unwrap().set_answer(answer);
            assert!(h.confirm::<HostedUnsavedChangesDialog>(ctx), "a question is open");
        });
        pump(app, ctx);
    }

    /// Three documents, A clean, B modified and C clean, with A in front: their uids.
    fn front_and_modified_background_tab(app: &mut VectorcraftApp) -> [u64; 3] {
        new_doc(app, false);
        new_doc(app, true);
        new_doc(app, false);
        app.session.set_active(0);
        let uids: Vec<u64> = app.session.documents().iter().map(|d| d.uid).collect();
        [uids[0], uids[1], uids[2]]
    }

    fn front_uid(app: &VectorcraftApp) -> Option<u64> {
        app.session.active().map(|d| d.uid)
    }

    #[test]
    fn svg_source_close_guards_clean_documents_with_current_and_parked_drafts() {
        for command in ["file.close", "file.closeAll", "app.quit", "window close"] {
            let mut app = app();
            new_doc(&mut app, false);
            let ctx = ready_for_test(&mut app);
            let uid = front_uid(&app).unwrap();
            stage_draft_for_test(&mut app, |source| format!("{source}<unfinished"));
            new_doc(&mut app, false);
            let other = front_uid(&app).unwrap();
            if command != "file.close" {
                // The second draft parks the first. Close All and Quit must queue both.
                stage_draft_for_test(&mut app, |source| format!("{source}<unfinished"));
            }
            assert!(app.session.documents().iter().all(|d| !d.is_dirty()));
            if command == "window close" {
                assert!(matches!(app.close_decision(), craft::ui::shell::embed::CloseDecision::Hold));
            } else {
                let params = if command == "file.close" { json!({"index":0}) } else { json!({}) };
                assert_eq!(app.run(command, params).unwrap(), json!({"pending":KIND}), "{command}");
            }
            assert_eq!(front_uid(&app), Some(uid), "{command}");
            answer(&mut app, &ctx, CloseAnswer::Cancel);
            assert_eq!(docs(&app), 2);
            assert!(app.ui.svg_source_editor.dirty_for(uid));
            if command != "file.close" {
                close_all(&mut app, if command == "file.closeAll" { "closeAll" } else { "quit" }).unwrap();
                answer(&mut app, &ctx, CloseAnswer::DontSave);
                assert_eq!(front_uid(&app), Some(other));
                assert!(question_open(&app), "{command} must ask about the second draft");
                answer(&mut app, &ctx, CloseAnswer::DontSave);
                assert_eq!(docs(&app), 0);
            }
        }
    }

    #[test]
    fn svg_source_close_releases_only_the_closed_documents_draft() {
        let mut app = app();
        new_doc(&mut app, false);
        let ctx = ready_for_test(&mut app);
        let first = front_uid(&app).unwrap();
        stage_draft_for_test(&mut app, |source| format!("{source}<first"));
        new_doc(&mut app, false);
        let second = front_uid(&app).unwrap();
        stage_draft_for_test(&mut app, |source| format!("{source}<second"));
        new_doc(&mut app, false);
        let third = front_uid(&app).unwrap();
        stage_draft_for_test(&mut app, |source| format!("{source}<third"));
        assert!(close_now(&mut app, 3, None).is_err());
        assert!(app.ui.svg_source_editor.dirty_for(first));
        assert!(app.ui.svg_source_editor.dirty_for(second));
        assert!(app.ui.svg_source_editor.dirty_for(third));

        app.run("file.close", json!({"index":0})).unwrap();
        answer(&mut app, &ctx, CloseAnswer::DontSave);
        assert_eq!(front_uid(&app), Some(third));
        assert!(!app.ui.svg_source_editor.dirty_for(first));
        assert!(app.ui.svg_source_editor.dirty_for(second));
        app.run("file.close", json!({})).unwrap();
        answer(&mut app, &ctx, CloseAnswer::DontSave);
        assert!(!app.ui.svg_source_editor.dirty_for(third));
        assert_eq!(front_uid(&app), Some(second));
        let saved = app.run("document.save", json!({"pdfCompatible":false})).unwrap();
        assert!(crate::io::notes_of(&saved).iter().any(|note| note.contains("SVG Source draft")));
        assert!(app.ui.svg_source_editor.dirty_for(second));
        app.run("file.close", json!({})).unwrap();
        answer(&mut app, &ctx, CloseAnswer::DontSave);
        assert_eq!(docs(&app), 0);
        assert!(!app.ui.svg_source_editor.dirty_for(second));
    }

    #[test]
    fn svg_source_close_after_synchronous_and_deferred_saves_keeps_omitted_drafts() {
        for named in [true, false] {
            let mut app = app();
            new_doc(&mut app, true);
            let (ctx, picker) = ready_with_picks(&mut app);
            app.session.prefs.background_save = false;
            if named {
                app.run("file.saveAs", json!({"path":"named.vectorcraft"})).unwrap();
                app.run("path.create", json!({"d":"M10 10 L50 10"})).unwrap();
            }
            stage_draft_for_test(&mut app, |source| format!("{source}<unfinished"));
            let uid = front_uid(&app).unwrap();
            assert_eq!(app.run("file.close", json!({})).unwrap(), json!({"pending":KIND}));
            answer(&mut app, &ctx, CloseAnswer::Save);
            if !named {
                save_as_out(&mut app, &ctx, &picker);
            }
            assert_eq!(docs(&app), 1, "the omitted draft must keep the tab open after Save");
            assert!(!app.session.active().unwrap().is_dirty());
            assert!(app.ui.svg_source_editor.dirty_for(uid));
            assert!(app.closing.is_none());
            assert!(app.ui.status.contains("SVG Source draft"), "{}", app.ui.status);
            assert!(picker.written().iter().any(|path| path == if named { "named.vectorcraft" } else { "out.vectorcraft" }));
        }
    }

    #[test]
    fn svg_source_close_saves_a_valid_pending_draft() {
        let mut app = app();
        new_doc(&mut app, false);
        app.run("path.create", json!({"d":"M10 10 L50 10"})).unwrap();
        let (ctx, picker) = ready_with_picks(&mut app);
        app.run("file.saveAs", json!({"path":"named.vectorcraft"})).unwrap();
        stage_draft_for_test(&mut app, |source| source.replace("L50 10", "L70 10"));

        assert_eq!(app.run("file.close", json!({})).unwrap(), json!({"pending":KIND}));
        answer(&mut app, &ctx, CloseAnswer::Save);
        assert_eq!(docs(&app), 0);
        assert_eq!(picker.written().iter().filter(|p| p.as_str() == "named.vectorcraft").count(), 2);
    }

    #[test]
    fn clean_documents_close_at_once_keeping_views_aligned() {
        let mut app = app();
        for _ in 0..3 {
            new_doc(&mut app, false);
        }
        let _ctx = ready_for_test(&mut app);
        assert!(!any_dirty(&app));
        app.views[0].zoom = 2.0;
        app.views[2].zoom = 3.0;
        close(&mut app, 1).unwrap();
        assert_eq!(docs(&app), 2);
        assert_eq!(app.views.iter().map(|v| v.zoom).collect::<Vec<_>>(), vec![2.0, 3.0]);
        assert_eq!(app.run("file.close", json!({})).unwrap(), Value::Null);
        assert_eq!(docs(&app), 1);
        assert!(!question_open(&app));
    }

    #[test]
    fn closing_a_modified_document_asks_and_cancel_keeps_it() {
        let mut app = app();
        new_doc(&mut app, true);
        new_doc(&mut app, false);
        let (ctx, picker) = ready_with_picks(&mut app);
        assert!(any_dirty(&app));
        assert_eq!(app.run("file.close", json!({ "index": 0 })).unwrap(), json!({ "pending": KIND }));
        assert_eq!((docs(&app), pending(&app), app.session.active_index()), (2, Some(0), Some(0)));
        assert!(question_open(&app));
        answer(&mut app, &ctx, CloseAnswer::Cancel);
        assert_eq!(docs(&app), 2);
        assert!(app.closing.is_none() && !question_open(&app));
        // Save writes the file (Save As for an untitled document), then closes it.
        app.run("file.close", json!({ "index": 0 })).unwrap();
        answer(&mut app, &ctx, CloseAnswer::Save);
        save_as_out(&mut app, &ctx, &picker);
        assert_eq!(picker.written(), vec!["out.vectorcraft".to_string()]);
        assert_eq!((docs(&app), app.views.len()), (1, 1));
    }

    const CONTROL_DONT_SAVE: &str = r#"`ui.dialog.set {field: "choice", value: "dontSave"}` then confirm"#;
    const CONTROL_APPLY_TO_ALL: &str = r#"`ui.dialog.set {field: "applyToAll", value: true}` before confirm"#;
    const CONTROL_ONE_REQUEST: &str = r#"`ui.dialog.set {fields: [{field: "choice", value: "dontSave"}], action: "confirm"}`"#;
    const MCP_DONT_SAVE: &str = r#"`{set: [{field: "choice", value: "dontSave"}]}` followed by a second call with `{action: "confirm"}`"#;
    const MCP_APPLY_TO_ALL: &str = r#"adding `{field: "applyToAll", value: true}` to `set`"#;

    /// Each documented Don't Save sequence closes the requested documents without writing a file,
    /// including Apply to All for multiple modified documents. The documented requests are read
    /// from the lines describing the `{"pending": "saveChanges"}` reply.
    #[test]
    fn the_documented_dont_save_answer_closes_without_saving() {
        for (name, text, snippets) in [
            (
                "docs/control-protocol.md",
                include_str!("../../../docs/control-protocol.md"),
                &[CONTROL_DONT_SAVE, CONTROL_APPLY_TO_ALL, CONTROL_ONE_REQUEST][..],
            ),
            ("docs/mcp.md", include_str!("../../../docs/mcp.md"), &[MCP_DONT_SAVE, MCP_APPLY_TO_ALL][..]),
        ] {
            // Check the requests on every line describing the pending Save Changes reply.
            let lines: Vec<_> = text.lines().filter(|line| line.contains(r#"{"pending": "saveChanges"}"#)).collect();
            assert!(!lines.is_empty(), "{name}: missing a line describing the pending Save Changes reply");
            for line in lines {
                for snippet in snippets {
                    assert!(line.contains(snippet), "{name}: missing {snippet}; the test's requests must be updated with the docs");
                }
                assert!(!line.contains("\"discard\""), "{name}: saveChanges must use choice instead of discard: {line}");
            }
        }

        let control = |app: &mut VectorcraftApp, ctx: &egui::Context, method: &str, params: Value| {
            let (req, _) = craft::automation::ControlRequest::new(method, params);
            let craft::automation::Reply::Done(r) = crate::control::handle(app, ctx, &req) else { panic!("{method} answers at once") };
            r
        };
        for (name, apply_to_all, requests) in [
            (
                "control protocol Don't Save",
                false,
                vec![("ui.dialog.set", json!({ "field": "choice", "value": "dontSave" })), ("ui.dialog.confirm", json!({}))],
            ),
            (
                "control protocol applyToAll",
                true,
                vec![
                    ("ui.dialog.set", json!({ "field": "choice", "value": "dontSave" })),
                    ("ui.dialog.set", json!({ "field": "applyToAll", "value": true })),
                    ("ui.dialog.confirm", json!({})),
                ],
            ),
            (
                "control protocol one request",
                false,
                vec![("ui.dialog.set", json!({ "fields": [{ "field": "choice", "value": "dontSave" }], "action": "confirm" }))],
            ),
            (
                "control protocol one request applyToAll",
                true,
                vec![(
                    "ui.dialog.set",
                    json!({ "fields": [{ "field": "choice", "value": "dontSave" }, { "field": "applyToAll", "value": true }], "action": "confirm" }),
                )],
            ),
            (
                "MCP Don't Save",
                false,
                vec![("ui.dialog.set", json!({ "fields": [{ "field": "choice", "value": "dontSave" }] })), ("ui.dialog.confirm", json!({}))],
            ),
            (
                "MCP applyToAll",
                true,
                vec![
                    ("ui.dialog.set", json!({ "fields": [{ "field": "choice", "value": "dontSave" }, { "field": "applyToAll", "value": true }] })),
                    ("ui.dialog.confirm", json!({})),
                ],
            ),
        ] {
            let mut app = app();
            new_doc(&mut app, true);
            new_doc(&mut app, apply_to_all);
            let (ctx, picker) = ready_with_picks(&mut app);
            let (method, params) = if apply_to_all { ("file.closeAll", json!({})) } else { ("file.close", json!({ "index": 0 })) };
            assert_eq!(app.run(method, params).unwrap(), json!({ "pending": KIND }), "{name}: closing asks first");
            for (method, params) in requests {
                let r = control(&mut app, &ctx, method, params.clone());
                assert!(r.get("error").is_none_or(Value::is_null), "{name}: {method} {params} is refused: {r}");
            }
            pump(&mut app, &ctx);
            assert_eq!(docs(&app), if apply_to_all { 0 } else { 1 }, "{name}: the requested documents close");
            assert!(picker.written().is_empty(), "{name}: no file is written");
            assert!(app.closing.is_none() && !question_open(&app), "{name}: no question remains open");
        }
    }

    #[test]
    fn closing_a_modified_background_tab_keeps_the_front_document_after_dont_save() {
        let mut app = app();
        let [a, _, c] = front_and_modified_background_tab(&mut app);
        let (ctx, picker) = ready_with_picks(&mut app);
        assert_eq!(app.run("file.close", json!({ "index": 1 })).unwrap(), json!({ "pending": KIND }));
        // The question shows the document it asks about.
        assert_eq!((pending(&app), app.session.active_index()), (Some(1), Some(1)));
        answer(&mut app, &ctx, CloseAnswer::DontSave);
        let uids: Vec<u64> = app.session.documents().iter().map(|d| d.uid).collect();
        assert_eq!((uids, front_uid(&app), app.views.len()), (vec![a, c], Some(a), 2));
        assert!(picker.written().is_empty());
    }

    #[test]
    fn closing_a_modified_background_tab_keeps_the_front_document_after_save() {
        let mut app = app();
        let [a, _, c] = front_and_modified_background_tab(&mut app);
        let (ctx, picker) = ready_with_picks(&mut app);
        close(&mut app, 1).unwrap();
        answer(&mut app, &ctx, CloseAnswer::Save);
        save_as_out(&mut app, &ctx, &picker);
        assert_eq!(picker.written(), vec!["out.vectorcraft".to_string()]);
        let uids: Vec<u64> = app.session.documents().iter().map(|d| d.uid).collect();
        assert_eq!((uids, front_uid(&app)), (vec![a, c], Some(a)));
    }

    /// Showing the question about a background tab switches to it, which ends Draw Inside. Once the
    /// tab closes, after Don't Save or Save, the document in front before comes back with Draw
    /// Inside drawing into the same object, and new art goes inside it. Draw Inside stays off when
    /// the object was deleted meanwhile.
    #[test]
    fn closing_a_modified_background_tab_keeps_draw_inside_in_the_front_document() {
        use vectorcraft_doc::{NodeId, NodeKind};
        use vectorcraft_engine::DrawMode;
        for (name, answer_with, delete) in
            [("don't save", CloseAnswer::DontSave, false), ("save", CloseAnswer::Save, false), ("object deleted", CloseAnswer::DontSave, true)]
        {
            let mut app = app();
            let [a, _, c] = front_and_modified_background_tab(&mut app);
            let (ctx, picker) = ready_with_picks(&mut app);
            let target =
                app.session.execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 100, "height": 100})).unwrap()["id"].as_u64().unwrap();
            app.session.execute("select.set", &json!({"ids": [target]})).unwrap();
            app.session.execute("view.drawMode", &json!({"mode": "inside"})).unwrap();
            if delete {
                // The object goes from the document while Draw Inside still names it.
                app.session.execute("edit.clear", &json!({})).unwrap();
                assert_eq!(app.session.draw_inside, Some(NodeId(target)));
            }
            close(&mut app, 1).unwrap();
            assert_eq!((app.session.draw_mode, app.session.draw_inside), (DrawMode::Normal, None), "{name}: the question's tab draws normally");
            answer(&mut app, &ctx, answer_with);
            if answer_with == CloseAnswer::Save {
                save_as_out(&mut app, &ctx, &picker);
            }
            let uids: Vec<u64> = app.session.documents().iter().map(|d| d.uid).collect();
            assert_eq!((uids, front_uid(&app)), (vec![a, c], Some(a)), "{name}");
            if delete {
                assert_eq!((app.session.draw_mode, app.session.draw_inside), (DrawMode::Normal, None), "{name}");
                continue;
            }
            assert_eq!((app.session.draw_mode, app.session.draw_inside), (DrawMode::Inside, Some(NodeId(target))), "{name}");
            let e = app.session.execute("shape.ellipse", &json!({"x": 20, "y": 20, "width": 40, "height": 40})).unwrap()["id"].as_u64().unwrap();
            let d = &app.session.doc().unwrap().doc;
            let parent = d.parent_of(NodeId(e)).unwrap();
            assert_eq!(d.parent_of(NodeId(target)), Some(parent), "{name}: the new art and target share a parent");
            assert!(matches!(d.node(parent).unwrap().kind, NodeKind::Group { clip: true, .. }), "{name}: the parent is a clip group");
        }
    }

    #[test]
    fn cancel_keeps_the_asked_background_tab_in_front() {
        let mut app = app();
        let [_, b, _] = front_and_modified_background_tab(&mut app);
        let ctx = ready_for_test(&mut app);
        close(&mut app, 1).unwrap();
        answer(&mut app, &ctx, CloseAnswer::Cancel);
        assert_eq!((docs(&app), front_uid(&app)), (3, Some(b)));
        // A later close of the tab in front brings its neighbor to the front.
        close(&mut app, 1).unwrap();
        answer(&mut app, &ctx, CloseAnswer::DontSave);
        assert_eq!((docs(&app), app.session.active_index()), (2, Some(1)));
    }

    /// The document in front before the question is remembered by its uid: when it closed while
    /// the question was open, the closed document's neighbor comes to the front as before.
    #[test]
    fn a_front_document_closed_meanwhile_is_not_brought_back() {
        let mut app = app();
        let [a, _, c] = front_and_modified_background_tab(&mut app);
        let ctx = ready_for_test(&mut app);
        close(&mut app, 1).unwrap();
        assert_eq!(app.closing.as_ref().and_then(|c| c.front), Some(a));
        close(&mut app, 0).unwrap();
        answer(&mut app, &ctx, CloseAnswer::DontSave);
        assert_eq!((docs(&app), front_uid(&app)), (1, Some(c)));
    }

    #[test]
    fn close_all_does_not_remember_a_front_document() {
        let mut app = app();
        front_and_modified_background_tab(&mut app);
        let ctx = ready_for_test(&mut app);
        app.run("file.closeAll", json!({})).unwrap();
        assert!(question_open(&app) && app.closing.as_ref().is_some_and(|c| c.front.is_none()));
        answer(&mut app, &ctx, CloseAnswer::DontSave);
        assert_eq!((docs(&app), app.views.len()), (0, 0));
        assert!(app.closing.is_none());
    }

    #[test]
    fn a_cancelled_save_as_keeps_the_document_open() {
        let mut app = app();
        new_doc(&mut app, true);
        let (ctx, picker) = ready_with_picks(&mut app);
        close(&mut app, 0).unwrap();
        answer(&mut app, &ctx, CloseAnswer::Save);
        picker.cancel();
        poll(&mut app, &ctx);
        pump(&mut app, &ctx);
        assert_eq!(docs(&app), 1);
        assert!(app.closing.is_none() && !question_open(&app));
        assert!(!app.ui.status.is_empty(), "the failure is reported");
    }

    #[test]
    fn close_all_and_quit_ask_once_per_modified_document() {
        let mut app = app();
        new_doc(&mut app, false);
        new_doc(&mut app, true);
        new_doc(&mut app, true);
        let (ctx, picker) = ready_with_picks(&mut app);
        // Close All: asks about each modified document in turn, then closes the rest.
        app.run("file.closeAll", json!({})).unwrap();
        assert_eq!(pending(&app), Some(1));
        answer(&mut app, &ctx, CloseAnswer::DontSave);
        assert_eq!((docs(&app), pending(&app)), (2, Some(1)));
        answer(&mut app, &ctx, CloseAnswer::DontSave);
        assert_eq!((docs(&app), app.views.len(), question_open(&app)), (0, 0, false));
        assert!(picker.written().is_empty());
        // Quit: nothing modified quits at once; otherwise only after every answer.
        new_doc(&mut app, true);
        app.run("app.quit", json!({})).unwrap();
        assert_ne!(app.ui.status, "quit");
        assert_eq!(pending(&app), Some(0));
        answer(&mut app, &ctx, CloseAnswer::Save);
        save_as_out(&mut app, &ctx, &picker);
        assert_eq!(app.ui.status, "quit");
        app.ui.status.clear();
        app.run("app.quit", json!({})).unwrap();
        assert_eq!(app.ui.status, "quit");
    }

    /// What the page was handed: each file's name and the document whose own save it was, as the
    /// web build's bridge posts them.
    type Handed = Arc<Mutex<Vec<(String, Option<u64>)>>>;

    /// An app embedded by a page that stores its saves (`saveOnClose`): every save is handed over
    /// by name, as the web build's downloads are, with the document it saved.
    fn hosted() -> (VectorcraftApp, Handed) {
        let handed: Handed = Arc::new(Mutex::new(vec![]));
        let h = handed.clone();
        let download: crate::DownloadFn = Box::new(move |name: &str, _: &[u8]| {
            h.lock().unwrap().push((name.to_string(), saving_document()));
            Ok(())
        });
        let mut app = VectorcraftApp::new(Session::new(), crate::Services { download: Some(download), ..Default::default() });
        let _ = ready_for_test(&mut app);
        app.ui.host_save_on_close = true;
        (app, handed)
    }

    /// A modified document saved before as `name`.
    fn named_doc(app: &mut VectorcraftApp, name: &str) {
        new_doc(app, false);
        app.run("file.save", json!({ "path": format!("/docs/{name}") })).unwrap();
        app.run("shape.rectangle", json!({ "x": 0, "y": 0, "width": 10, "height": 10 })).unwrap();
    }

    /// The names of the files handed over.
    fn names(handed: &Handed) -> Vec<String> {
        handed.lock().unwrap().iter().map(|(n, _)| n.clone()).collect()
    }

    /// What the host does once it has posted the save a close made: the save's id, with its file
    /// name and document.
    fn posted(app: &mut VectorcraftApp, id: u64) {
        let c = app.ui.host_closing.as_ref().unwrap();
        let save = PostedSave { id, name: c.name.clone(), doc: Some(c.uid) };
        host_posted(app, save);
    }

    /// What the host does once it has posted the last file handed over: save `id`, as the bridge
    /// posts it.
    fn post_last(app: &mut VectorcraftApp, handed: &Handed, id: u64) {
        let (name, doc) = handed.lock().unwrap().last().cloned().unwrap();
        host_posted(app, PostedSave { id, name, doc });
    }

    #[test]
    fn with_save_on_close_a_modified_document_closes_once_the_page_stored_its_save() {
        let (mut app, handed) = hosted();
        named_doc(&mut app, "Logo.vectorcraft");
        handed.lock().unwrap().clear();
        // No question: the document is saved as Save saves it, and stays open.
        assert_eq!(app.run("file.close", json!({})).unwrap(), json!({ "pending": HOST_SAVE, "name": "Logo.vectorcraft" }));
        assert_eq!(names(&handed), ["Logo.vectorcraft"]);
        assert!(app.closing.is_none(), "no Save Changes question");
        assert_eq!(docs(&app), 1);
        assert!(app.ui.status.contains("closes once the page has stored it"), "{}", app.ui.status);
        posted(&mut app, 4);
        // Answers to other saves, or of another file, close nothing; nor does a save of another file.
        host_saved(&mut app, 3, "Logo.vectorcraft", true, None);
        host_saved(&mut app, 4, "Other.vectorcraft", true, None);
        host_posted(&mut app, PostedSave { id: 5, name: "Other.png".into(), doc: None });
        assert_eq!(docs(&app), 1);
        // A later Save of the document is the one waited for.
        app.run("file.save", json!({})).unwrap();
        post_last(&mut app, &handed, 6);
        host_saved(&mut app, 4, "Logo.vectorcraft", true, None);
        assert_eq!(docs(&app), 1);
        host_saved(&mut app, 6, "Logo.vectorcraft", true, None);
        assert_eq!((docs(&app), app.views.len(), app.ui.host_closing.is_none()), (0, 0, true));
    }

    #[test]
    fn with_save_on_close_a_save_the_page_could_not_store_keeps_the_document_open_and_modified() {
        let (mut app, handed) = hosted();
        named_doc(&mut app, "Logo.vectorcraft");
        app.run("file.close", json!({})).unwrap();
        // The save counts as done once handed over, as a download does…
        assert!(!any_dirty_document(&app));
        posted(&mut app, 2);
        host_saved(&mut app, 2, "Logo.vectorcraft", false, Some("the server is offline"));
        // …until the page says it wasn't stored.
        assert_eq!(docs(&app), 1);
        assert!(app.session.documents()[0].is_dirty());
        assert!(app.ui.status.contains("couldn't store Logo.vectorcraft") && app.ui.status.contains("the server is offline"), "{}", app.ui.status);
        // No answer at all leaves it open just the same; closing again saves again.
        handed.lock().unwrap().clear();
        app.run("file.close", json!({})).unwrap();
        assert_eq!((docs(&app), handed.lock().unwrap().len()), (1, 1));
    }

    #[test]
    fn with_save_on_close_a_document_edited_after_its_save_stays_open() {
        let (mut app, _) = hosted();
        named_doc(&mut app, "Logo.vectorcraft");
        app.run("file.close", json!({})).unwrap();
        posted(&mut app, 1);
        app.run("shape.rectangle", json!({ "x": 20, "y": 0, "width": 10, "height": 10 })).unwrap();
        host_saved(&mut app, 1, "Logo.vectorcraft", true, None);
        assert_eq!(docs(&app), 1);
        assert!(app.session.documents()[0].is_dirty());
        assert!(app.ui.status.contains("changed after it was saved"), "{}", app.ui.status);
    }

    #[test]
    fn while_a_save_waits_for_the_page_nothing_else_closes_that_document() {
        let (mut app, handed) = hosted();
        new_doc(&mut app, false);
        named_doc(&mut app, "Logo.vectorcraft");
        named_doc(&mut app, "Other.vectorcraft");
        app.run("file.close", json!({ "index": 1 })).unwrap();
        handed.lock().unwrap().clear();
        // Saved and handed over, but not stored yet: another modified document waits, and the
        // window's close button asks.
        assert!(app.run("file.close", json!({ "index": 2 })).unwrap_err().contains("closes once the page has stored it"));
        assert!(any_dirty(&app));
        assert!(handed.lock().unwrap().is_empty());
        app.run("file.close", json!({ "index": 2, "discard": true })).unwrap();
        // Another document with nothing unsaved closes.
        app.run("file.close", json!({ "index": 0 })).unwrap();
        assert_eq!(docs(&app), 1);
        // Discarding it ends the wait: a late answer finds nothing to close.
        app.run("file.close", json!({ "discard": true })).unwrap();
        assert_eq!((docs(&app), app.ui.host_closing.is_none()), (0, true));
        host_saved(&mut app, 1, "Logo.vectorcraft", true, None);
    }

    #[test]
    fn with_save_on_close_close_all_and_quit_save_each_modified_document_in_turn() {
        let (mut app, handed) = hosted();
        new_doc(&mut app, false);
        named_doc(&mut app, "A.vectorcraft");
        named_doc(&mut app, "B.vectorcraft");
        handed.lock().unwrap().clear();
        app.run("file.closeAll", json!({})).unwrap();
        assert_eq!((names(&handed), docs(&app)), (vec!["A.vectorcraft".to_string()], 3));
        posted(&mut app, 1);
        host_saved(&mut app, 1, "A.vectorcraft", true, None);
        // A closed; then B is saved and waited for.
        assert_eq!((handed.lock().unwrap().len(), docs(&app)), (2, 2));
        posted(&mut app, 2);
        host_saved(&mut app, 2, "B.vectorcraft", true, None);
        // Then the rest, which has nothing unsaved, closes.
        assert_eq!(docs(&app), 0);
        // Quit: a save the page couldn't store stops it.
        named_doc(&mut app, "C.vectorcraft");
        app.run("app.quit", json!({})).unwrap();
        posted(&mut app, 3);
        host_saved(&mut app, 3, "C.vectorcraft", false, None);
        assert_ne!(app.ui.status, "quit");
        assert_eq!(docs(&app), 1);
        app.run("app.quit", json!({})).unwrap();
        posted(&mut app, 4);
        host_saved(&mut app, 4, "C.vectorcraft", true, None);
        assert_eq!((docs(&app), app.ui.status.as_str()), (0, "quit"));
    }

    /// A close that doesn't go on (the save for the page failed) leaves the document in front that
    /// was in front, not the one it tried to close.
    #[test]
    fn a_save_on_close_that_fails_leaves_the_front_document_in_front() {
        let (mut app, _) = hosted();
        named_doc(&mut app, "A.vectorcraft");
        new_doc(&mut app, false);
        let download: crate::DownloadFn = Box::new(|_: &str, _: &[u8]| Err("the page is gone".into()));
        app.services.download = Some(download);
        assert!(app.run("file.close", json!({ "index": 0 })).is_err());
        assert_eq!((docs(&app), app.session.active_index()), (2, Some(1)));
    }

    #[test]
    fn discard_closes_a_modified_document_unsaved_without_asking() {
        let mut app = app();
        new_doc(&mut app, true);
        new_doc(&mut app, true);
        let (ctx, _picker) = ready_with_picks(&mut app);
        // While a Save Changes question about another document is open, it is answered first; one
        // about the document discarded ends with it.
        app.run("file.close", json!({ "index": 1 })).unwrap();
        assert_eq!(pending(&app), Some(1));
        assert!(app.run("file.close", json!({ "index": 0, "discard": true })).unwrap_err().contains("answer it first"));
        assert_eq!(app.run("file.close", json!({ "index": 1, "discard": true })).unwrap(), Value::Null);
        assert_eq!((docs(&app), question_open(&app), app.closing.is_none()), (1, false, true));
        crate::testing::app_frame(&mut app, &ctx, egui::RawInput::default());
        assert_eq!(docs(&app), 1, "the ended question closes nothing more");
        // From the control channel, as a host or an agent sends it.
        let execute = |app: &mut VectorcraftApp, params: Value| {
            let (req, _rx) = craft::automation::ControlRequest::new("engine.execute", json!({ "command": "file.close", "params": params }));
            let craft::automation::Reply::Done(r) = crate::control::handle(app, &ctx, &req) else { panic!("not done") };
            r
        };
        assert_eq!(execute(&mut app, json!({ "discard": "yes" }))["ok"], false);
        assert_eq!(execute(&mut app, json!({ "discard": true })), json!({ "ok": true, "result": null }));
        assert_eq!(docs(&app), 0);
        // `discard: false` asks as before.
        new_doc(&mut app, true);
        assert_eq!(app.run("file.close", json!({ "discard": false })).unwrap(), json!({ "pending": KIND }));
    }

    /// Discarding the document a Close All or Quit question is about goes on as Don't Save does: the
    /// next modified document is asked about, and once none is left the operation finishes.
    #[test]
    fn discarding_the_asked_document_goes_on_with_close_all_and_quit() {
        for then in ["file.closeAll", "app.quit"] {
            let mut app = app();
            new_doc(&mut app, true);
            new_doc(&mut app, true);
            let (_ctx, _picker) = ready_with_picks(&mut app);
            app.run(then, json!({})).unwrap();
            let asked = pending(&app).expect(then);
            app.run("file.close", json!({ "index": asked, "discard": true })).unwrap();
            assert_eq!((docs(&app), question_open(&app), pending(&app)), (1, true, Some(0)), "{then}");
            app.run("file.close", json!({ "index": 0, "discard": true })).unwrap();
            assert_eq!((docs(&app), question_open(&app), app.closing.is_none()), (0, false, true), "{then}");
        }
    }

    /// Discarding a background tab its question is about puts back the document that was in front.
    #[test]
    fn discarding_the_asked_background_tab_puts_the_front_document_back() {
        let mut app = app();
        let [a, ..] = front_and_modified_background_tab(&mut app);
        let (_ctx, _picker) = ready_with_picks(&mut app);
        app.run("file.close", json!({ "index": 1 })).unwrap();
        assert_eq!(pending(&app), Some(1));
        app.run("file.close", json!({ "index": 1, "discard": true })).unwrap();
        assert_eq!((docs(&app), app.session.active().map(|d| d.uid)), (2, Some(a)));
    }

    /// A plain Save the page couldn't store leaves the document modified, as a close's does: only
    /// the answer to the newest save of the file counts, and a failed export marks no document.
    #[test]
    fn a_plain_save_the_page_could_not_store_leaves_the_document_modified() {
        let (mut app, handed) = hosted();
        named_doc(&mut app, "Logo.vectorcraft");
        app.run("file.save", json!({})).unwrap();
        post_last(&mut app, &handed, 1);
        assert!(!any_dirty_document(&app));
        // A later save of the file is the one whose answer counts.
        app.run("file.save", json!({})).unwrap();
        post_last(&mut app, &handed, 2);
        host_saved(&mut app, 1, "Logo.vectorcraft", false, Some("stale"));
        assert!(!any_dirty_document(&app), "an older save's answer changes nothing");
        host_posted(&mut app, PostedSave { id: 3, name: "Logo.png".into(), doc: None });
        host_saved(&mut app, 3, "Logo.png", false, None);
        assert!(!any_dirty_document(&app), "a failed export marks no document");
        host_saved(&mut app, 2, "Logo.vectorcraft", false, Some("the server is offline"));
        assert!(app.session.documents()[0].is_dirty());
        assert!(app.ui.status.contains("couldn't store Logo.vectorcraft") && app.ui.status.contains("the server is offline"), "{}", app.ui.status);
        // Stored: nothing changes.
        app.run("file.save", json!({})).unwrap();
        post_last(&mut app, &handed, 4);
        host_saved(&mut app, 4, "Logo.vectorcraft", true, None);
        assert!(!any_dirty_document(&app));
    }

    /// A save the page heard of and answered between two passes of the app (a hidden tab's, which
    /// run no UI pass): the save is heard first, so its answer counts.
    #[test]
    fn a_save_answered_before_the_app_heard_it_was_posted_still_counts() {
        let (mut app, handed) = hosted();
        named_doc(&mut app, "Logo.vectorcraft");
        app.run("file.close", json!({})).unwrap();
        let (name, doc) = handed.lock().unwrap().last().cloned().unwrap();
        let answer = HostAnswer { id: 1, name: name.clone(), ok: true, error: None };
        host_exchange(&mut app, [PostedSave { id: 1, name, doc }], [answer]);
        assert_eq!((docs(&app), app.ui.host_closing.is_none()), (0, true));
        // A plain Save that failed, heard the same way, leaves its document modified.
        named_doc(&mut app, "Logo.vectorcraft");
        app.run("file.save", json!({})).unwrap();
        let (name, doc) = handed.lock().unwrap().last().cloned().unwrap();
        let answer = HostAnswer { id: 2, name: name.clone(), ok: false, error: None };
        host_exchange(&mut app, [PostedSave { id: 2, name, doc }], [answer]);
        assert!(any_dirty_document(&app));
    }

    /// Two documents saved under one file name (from two folders): the answer to one document's
    /// save never closes or marks the other.
    #[test]
    fn a_save_of_another_document_with_the_same_name_is_not_the_one_waited_for() {
        let (mut app, handed) = hosted();
        new_doc(&mut app, false);
        app.run("file.save", json!({ "path": "/a/Logo.vectorcraft" })).unwrap();
        app.run("shape.rectangle", json!({ "x": 0, "y": 0, "width": 10, "height": 10 })).unwrap();
        new_doc(&mut app, false);
        let uids: Vec<u64> = app.session.documents().iter().map(|d| d.uid).collect();
        // The first closes: saved and handed over, waiting for the page.
        app.run("file.close", json!({ "index": 0 })).unwrap();
        assert_eq!(handed.lock().unwrap().last().cloned().unwrap(), ("Logo.vectorcraft".to_string(), Some(uids[0])));
        post_last(&mut app, &handed, 1);
        // Give the other document the same name only after the first save was posted.
        // An automatic Save with a name already in use asks for another name instead.
        app.session.set_active(1);
        app.run("file.save", json!({ "path": "/b/Logo.vectorcraft" })).unwrap();
        assert_eq!(handed.lock().unwrap().last().cloned().unwrap(), ("Logo.vectorcraft".to_string(), Some(uids[1])));
        post_last(&mut app, &handed, 2);
        host_saved(&mut app, 2, "Logo.vectorcraft", true, None);
        assert_eq!(docs(&app), 2, "the other document's save closes nothing");
        // Its own answer closes it.
        host_saved(&mut app, 1, "Logo.vectorcraft", true, None);
        let left: Vec<u64> = app.session.documents().iter().map(|d| d.uid).collect();
        assert_eq!(left, vec![uids[1]]);
        // A failed save of the one left marks it alone.
        app.run("file.save", json!({})).unwrap();
        post_last(&mut app, &handed, 3);
        host_saved(&mut app, 3, "Logo.vectorcraft", false, None);
        assert!(app.session.documents()[0].is_dirty());
    }

    /// Many exports handed to the page (Export for Screens' files) don't push a document's save out
    /// of what is remembered: a failed save is still heard.
    #[test]
    fn many_exports_leave_a_documents_save_remembered() {
        let (mut app, handed) = hosted();
        named_doc(&mut app, "Logo.vectorcraft");
        app.run("file.save", json!({})).unwrap();
        post_last(&mut app, &handed, 1);
        for id in 2..200 {
            host_posted(&mut app, PostedSave { id, name: format!("Logo-{id}.png"), doc: None });
        }
        host_saved(&mut app, 1, "Logo.vectorcraft", false, Some("the server is offline"));
        assert!(app.session.documents()[0].is_dirty());
    }

    /// A page that never answers doesn't hold the document open for good: closing it again saves
    /// it again and waits for that save; Close All and Quit do the same.
    #[test]
    fn closing_again_while_the_page_has_not_answered_saves_again() {
        let (mut app, handed) = hosted();
        named_doc(&mut app, "Logo.vectorcraft");
        app.run("file.close", json!({})).unwrap();
        posted(&mut app, 1);
        handed.lock().unwrap().clear();
        assert_eq!(app.run("file.close", json!({})).unwrap()["pending"], HOST_SAVE);
        assert_eq!(handed.lock().unwrap().len(), 1, "saved again");
        posted(&mut app, 2);
        host_saved(&mut app, 1, "Logo.vectorcraft", true, None);
        assert_eq!(docs(&app), 1, "the first save's answer no longer counts");
        app.run("app.quit", json!({})).unwrap();
        assert_eq!(handed.lock().unwrap().len(), 2, "Quit saves it again too");
        posted(&mut app, 3);
        host_saved(&mut app, 3, "Logo.vectorcraft", true, None);
        assert_eq!((docs(&app), app.ui.status.as_str()), (0, "quit"));
    }

    /// Closing a modified background tab with `saveOnClose` keeps the document in front, as the
    /// Save Changes question does.
    #[test]
    fn with_save_on_close_closing_a_background_tab_keeps_the_front_document() {
        let (mut app, _) = hosted();
        new_doc(&mut app, false);
        named_doc(&mut app, "B.vectorcraft");
        new_doc(&mut app, false);
        app.session.set_active(0);
        let uids: Vec<u64> = app.session.documents().iter().map(|d| d.uid).collect();
        app.run("file.close", json!({ "index": 1 })).unwrap();
        posted(&mut app, 1);
        host_saved(&mut app, 1, "B.vectorcraft", true, None);
        let left: Vec<u64> = app.session.documents().iter().map(|d| d.uid).collect();
        assert_eq!((left, front_uid(&app)), (vec![uids[0], uids[2]], Some(uids[0])));
    }

    fn any_dirty_document(app: &VectorcraftApp) -> bool {
        app.session.documents().iter().any(|d| has_unsaved_changes(app, d))
    }

    #[test]
    fn the_control_channels_quit_says_when_it_asks_first() {
        // #830: it answered null at once, before the question.
        let mut app = app();
        new_doc(&mut app, true);
        let (ctx, _picker) = ready_with_picks(&mut app);
        let quit = |app: &mut VectorcraftApp| {
            let (req, _rx) = craft::automation::ControlRequest::new("app.quit", json!({}));
            let craft::automation::Reply::Done(r) = crate::control::handle(app, &ctx, &req) else { panic!("not done") };
            r
        };
        assert_eq!(quit(&mut app), json!({"ok": true, "result": {"pending": KIND}}));
        assert_eq!((pending(&app), app.ui.status.as_str()), (Some(0), ""));
        app.closing = None;
        app.run("file.save", json!({"path": "/docs/saved.vectorcraft"})).unwrap();
        assert_eq!(quit(&mut app), json!({"ok": true, "result": null}));
        assert_eq!(app.ui.status, "quit");
    }

    /// #11305: a Save that replied as written but left the document modified closed it, and closing
    /// removed its recovery copy.
    #[test]
    fn a_save_that_leaves_the_document_modified_keeps_it_open_with_its_recovery_copy() {
        use std::sync::Arc;
        use vectorcraft_engine::cmd::recovery::{MemoryStore, RecoveryStore};
        let store = Arc::new(MemoryStore::default());
        let services = crate::Services {
            recovery_store: Some(store.clone()),
            write: Some(Box::new(|_: &str, _: &[u8]| Ok(()))),
            write_shared: Some(Arc::new(|_: &str, _: &[u8]| Ok(()))),
            ..Default::default()
        };
        let mut app = VectorcraftApp::new(Session::new(), services);
        new_doc(&mut app, true);
        app.run("file.recovery.save", json!({})).unwrap();
        let copies = |store: &MemoryStore| store.list().unwrap().iter().filter(|n| n.ends_with(".vectorcraft")).count();
        assert_eq!(copies(&store), 1);
        let written = json!({ "path": "/docs/a.vectorcraft", "format": "vectorcraft" });
        let e = close_if_saved(&mut app, 0, None, &written).unwrap_err();
        assert_eq!(e, "Untitled-1: not saved, so not closed");
        assert_eq!((docs(&app), copies(&store)), (1, 1));
        // Once the file is written, the same reply closes it.
        app.run("file.save", json!({ "path": "/docs/a.vectorcraft" })).unwrap();
        crate::background::wait_all(&mut app);
        assert_eq!(close_if_saved(&mut app, 0, None, &written), Ok(true));
        assert_eq!(docs(&app), 0);
    }

    /// Quit answered with Save: a save that fails keeps the document open with its recovery copy,
    /// and the quit stops with the other modified document still open.
    #[test]
    fn quit_stops_when_the_save_answer_leaves_the_document_modified() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        use vectorcraft_engine::cmd::recovery::{MemoryStore, RecoveryStore};
        for background in [false, true] {
            let store = Arc::new(MemoryStore::default());
            let failing = Arc::new(AtomicBool::new(false));
            let fail = failing.clone();
            let write = move |_: &str, _: &[u8]| if fail.load(Ordering::SeqCst) { Err("disk full".to_string()) } else { Ok(()) };
            let services = crate::Services {
                recovery_store: Some(store.clone()),
                write: Some(Box::new(write.clone())),
                write_shared: Some(Arc::new(write)),
                ..Default::default()
            };
            let mut app = VectorcraftApp::new(Session::new(), services);
            app.session.prefs.background_save = background;
            for path in ["/docs/a.vectorcraft", "/docs/b.vectorcraft"] {
                new_doc(&mut app, false);
                app.run("file.save", json!({ "path": path })).unwrap();
                crate::background::wait_all(&mut app);
                app.run("shape.rectangle", json!({ "x": 0, "y": 0, "width": 10, "height": 10 })).unwrap();
            }
            app.run("file.recovery.save", json!({})).unwrap();
            let copies = |store: &MemoryStore| store.list().unwrap().iter().filter(|n| n.ends_with(".vectorcraft")).count();
            assert_eq!(copies(&store), 2);
            let ctx = ready_for_test(&mut app);
            failing.store(true, Ordering::SeqCst);
            assert_eq!(app.run("app.quit", json!({})).unwrap(), json!({ "pending": KIND }));
            answer(&mut app, &ctx, CloseAnswer::Save);
            assert_eq!((docs(&app), copies(&store)), (2, 2));
            let dirty: Vec<bool> = app.session.documents().iter().map(|d| d.is_dirty()).collect();
            assert_eq!(dirty, vec![true, true]);
            assert!(app.closing.is_none() && !question_open(&app));
            if background {
                assert!(app.ui.status.ends_with(": not saved, so not closed"), "{}", app.ui.status);
            } else {
                assert_eq!(app.ui.status, "disk full");
            }
        }
    }
}
