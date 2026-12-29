//! What a page that runs the app asks of it (docs/web-embed.md): saves it confirms, closes that save, and the commands,
//! menus, marks and messages it sets.

use std::cell::RefCell;
use std::rc::Rc;

use craft::quit::CloseAnswer;
use craft::ui::dialog::HostedUnsavedChangesDialog;
use egui::vec2;
use serde_json::{Value, json};
use vectorcraft_engine::Session;

use super::panel_harness::Panel;
use super::taskbar::offer;
use crate::host_page::task_bar::{self, Action, When};
use crate::host_page::{hides, settle_saves};
use crate::{Services, VectorcraftApp, canvas};

mod badges;
mod masks;
mod panels;

const SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><rect width="10" height="10"/></svg>"#;

/// The files handed to the page, each with the id it was posted under.
type Posted = Rc<RefCell<Vec<(u64, String)>>>;

/// An app whose files go to a page that confirms each save.
struct Hosted {
    app: VectorcraftApp,
    posted: Posted,
    page: crate::services::Inbox,
}

impl Hosted {
    fn new() -> Self {
        let (posted, page) = (Posted::default(), crate::services::Inbox::default());
        let mut app = VectorcraftApp::new(Session::new(), Services { page_inbox: Some(page.clone()), host_bridge: true, ..Default::default() });
        let (saves, to) = (app.host_page.saves.clone(), posted.clone());
        saves.set_confirmed(true);
        app.services.download = Some(Box::new(move |name: &str, _: &[u8]| {
            to.borrow_mut().push((saves.next_id(name), name.to_string()));
            Ok(())
        }));
        let mut app = crate::testing::windowed(app);
        app.now_override = Some(0.0);
        app.run("prefs.set", json!({"key": "hostSaveInPlace", "value": true})).unwrap();
        Hosted { app, posted, page }
    }

    /// Opens `name` from the page and changes it → the document's uid.
    fn modified(&mut self, name: &str) -> u64 {
        self.page.lock().unwrap().push((name.to_string(), SVG.to_vec()));
        self.app.drain_inbox();
        self.edit();
        self.app.session.active().unwrap().uid
    }

    fn edit(&mut self) {
        self.app.run("shape.rectangle", json!({"x": 20, "y": 0, "width": 10, "height": 10})).unwrap();
    }

    /// One frame, as the web build runs it: the page's answers first.
    fn frame(&mut self) {
        let ctx = self.app.ui_ctx.clone().unwrap();
        settle_saves(&mut self.app);
        crate::testing::app_frame(&mut self.app, &ctx, egui::RawInput::default());
    }

    /// The page answers save `id`, and the app goes on.
    fn answer(&mut self, id: u64, stored: Result<(), &str>) {
        self.app.host_page.saves.answer(id, stored.map_err(str::to_string));
        self.frame();
        self.frame();
    }

    /// The names of the files posted so far.
    fn names(&self) -> Vec<String> {
        self.posted.borrow().iter().map(|(_, name)| name.clone()).collect()
    }

    /// The id of the last file posted.
    fn last(&self) -> u64 {
        self.posted.borrow().last().expect("a file was posted").0
    }

    fn open(&self) -> Vec<u64> {
        self.app.session.documents().iter().map(|d| d.uid).collect()
    }

    fn dirty(&self, uid: u64) -> bool {
        self.app.session.documents().iter().find(|d| d.uid == uid).expect("the document is open").is_dirty()
    }

    fn asks(&self) -> bool {
        self.app.dialogs().unwrap().with(|h| h.is_open::<HostedUnsavedChangesDialog>())
    }

    /// Answers Save Changes.
    fn choose(&mut self, answer: CloseAnswer) {
        let ctx = self.app.ui_ctx.clone().unwrap();
        self.app.dialogs().unwrap().with(|h| {
            h.get_mut::<HostedUnsavedChangesDialog>().expect("the question is open").set_answer(answer);
            h.confirm::<HostedUnsavedChangesDialog>(&ctx);
        });
        self.frame();
    }

    /// Whether the open message names `file`.
    fn shows_message(&self, file: &str) -> bool {
        crate::dialogs::confirm::open_message(&self.app).is_some_and(|(message, _)| message.contains(file))
    }

    /// Whether anything told the user `why`: the status bar or a message.
    fn told(&self, why: &str) -> bool {
        self.app.ui.status.contains(why) || self.app.told.0.iter().any(|(message, detail)| message.contains(why) || detail.contains(why))
    }
}

#[test]
fn a_document_stays_unsaved_until_the_page_has_stored_its_save() {
    let mut host = Hosted::new();
    let doc = host.modified("a.svg");
    host.app.run("file.save", json!({})).unwrap();
    assert_eq!(host.names(), ["a.svg"]);
    host.frame();
    assert!(host.dirty(doc), "handed over, not stored");
    host.answer(host.last(), Ok(()));
    assert!(!host.dirty(doc));
    // Edits made while the page stores the file are not in it.
    host.edit();
    host.app.run("file.save", json!({})).unwrap();
    host.edit();
    host.answer(host.last(), Ok(()));
    assert!(host.dirty(doc), "edited since the save");
}

#[test]
fn waiting_for_the_page_to_confirm_a_save_releases_the_supplied_picture() {
    let mut host = Hosted::new();
    let uid = host.modified("picture.svg");
    let path = "posted.png";
    let png = |red| {
        let mut bytes = vec![];
        image::RgbImage::from_pixel(320, 160, image::Rgb([red, 70, 30]))
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        vectorcraft_format::base64_encode(&bytes)
    };
    let app = &mut host.app;
    app.run("file.place", json!({"name":path,"dataBase64":png(0),"link":false,"at":[20,20]})).unwrap();
    let key = app
        .session
        .edit("Linked preview", |d, _| {
            d.update_images(|_| true, |im| im.link = Some(vectorcraft_doc::LinkInfo::new(path)));
            let (key, blob) = d.images.iter_mut().next().unwrap();
            blob.proxy = Some(blob.bytes.clone());
            Ok(key.clone())
        })
        .unwrap();
    app.run("links.addSources", json!({"sources":[{"path":path,"url":"first"}]})).unwrap();
    app.run("links.supplySource", json!({"path":path,"dataBase64":png(200)})).unwrap();
    let file = std::sync::Arc::downgrade(&app.session.active().unwrap().doc.picture(&key).unwrap().bytes);
    app.run("file.save", json!({})).unwrap();
    app.run("links.addSources", json!({"sources":[{"path":path,"url":"next"}]})).unwrap();
    assert!(host.dirty(uid));
    assert_eq!(host.names(), ["picture.svg"]);
    assert!(file.upgrade().is_none(), "only the saved state needs to wait");
    host.answer(host.last(), Ok(()));
    assert!(!host.dirty(uid));
}

#[test]
fn a_page_that_confirms_no_saves_stores_each_as_it_is_posted() {
    let mut host = Hosted::new();
    host.app.host_page.saves.set_confirmed(false);
    let doc = host.modified("a.svg");
    host.app.run("file.save", json!({})).unwrap();
    assert!(!host.dirty(doc));
    // A page that stops confirming leaves no save waiting.
    host.app.host_page.saves.set_confirmed(true);
    host.edit();
    host.app.run("file.save", json!({})).unwrap();
    assert!(host.dirty(doc));
    host.app.host_page.saves.set_confirmed(false);
    host.frame();
    assert!(!host.dirty(doc));
}

#[test]
fn a_close_answered_with_save_waits_until_the_page_has_stored_it() {
    let mut host = Hosted::new();
    let doc = host.modified("a.svg");
    host.app.run("file.close", json!({})).unwrap();
    host.frame();
    assert!(host.asks());
    host.choose(CloseAnswer::Save);
    host.frame();
    assert_eq!(host.names(), ["a.svg"]);
    assert_eq!(host.open(), [doc], "the page has not stored it");
    // An answer to a file that was never posted closes nothing.
    host.answer(host.last() + 1, Ok(()));
    assert_eq!(host.open(), [doc]);
    host.answer(host.last(), Ok(()));
    assert!(host.open().is_empty());
}

#[test]
fn a_save_the_page_could_not_store_keeps_the_document_open_and_unsaved() {
    for save_on_close in [false, true] {
        let mut host = Hosted::new();
        host.app.host_page.save_on_close = save_on_close;
        let doc = host.modified("a.svg");
        host.app.run("file.close", json!({})).unwrap();
        host.frame();
        if !save_on_close {
            host.choose(CloseAnswer::Save);
        }
        host.answer(host.last(), Err("the server is offline"));
        assert_eq!(host.open(), [doc]);
        assert!(host.dirty(doc));
        assert!(host.told("the server is offline"), "{:?} {:?}", host.app.ui.status, host.app.told.0);
        // The close ends once the user has read the message, as after a file that could not be written.
        let ctx = host.app.ui_ctx.clone().unwrap();
        assert!(host.app.dialogs().unwrap().with(|h| h.is_open::<crate::dialogs::confirm::Message>()));
        host.app.dialogs().unwrap().with(|h| h.confirm::<crate::dialogs::confirm::Message>(&ctx));
        host.frame();
        host.frame();
        assert!(host.app.closing.is_none(), "the close is over");
        assert_eq!((host.open(), host.names().len()), (vec![doc], 1), "nothing saves it again");
    }
}

#[test]
fn answers_that_come_out_of_order_settle_the_save_they_name() {
    // The later save is stored first: the earlier one's answer, whatever it is, changes nothing.
    for earlier in [Ok(()), Err("too late")] {
        let mut host = Hosted::new();
        let doc = host.modified("a.svg");
        host.app.run("file.save", json!({})).unwrap();
        let first = host.last();
        host.edit();
        host.app.run("file.save", json!({})).unwrap();
        let second = host.last();
        assert_ne!(first, second);
        host.answer(second, Ok(()));
        assert!(!host.dirty(doc));
        host.answer(first, earlier);
        assert!(!host.dirty(doc) && !host.told("too late"));
    }
    // The earlier save's answer alone leaves the edits after it unsaved, and a close goes on waiting for the later one.
    let mut host = Hosted::new();
    host.app.host_page.save_on_close = true;
    let doc = host.modified("a.svg");
    host.app.run("file.save", json!({})).unwrap();
    let first = host.last();
    host.edit();
    host.app.run("file.save", json!({})).unwrap();
    let second = host.last();
    host.app.run("file.close", json!({})).unwrap();
    host.answer(first, Ok(()));
    assert_eq!(host.open(), [doc]);
    assert!(host.dirty(doc));
    host.answer(second, Ok(()));
    assert!(host.open().is_empty());
    // Two documents' saves, answered the other way round.
    let mut host = Hosted::new();
    let a = host.modified("a.svg");
    host.app.run("file.save", json!({})).unwrap();
    let save_a = host.last();
    let b = host.modified("b.svg");
    host.app.run("file.save", json!({})).unwrap();
    host.answer(host.last(), Ok(()));
    assert!(host.dirty(a) && !host.dirty(b));
    host.answer(save_a, Ok(()));
    assert!(!host.dirty(a));
}

#[test]
fn refusing_the_latest_save_settles_earlier_saves_of_the_document() {
    let mut host = Hosted::new();
    let doc = host.modified("a.svg");
    host.app.run("file.save", json!({})).unwrap();
    let first = host.last();
    host.edit();
    host.app.run("file.save", json!({})).unwrap();
    assert_ne!(first, host.last());
    host.answer(host.last(), Err("the server is offline"));
    assert!(host.dirty(doc));
    assert!(!host.app.background.writes_for(doc), "a close cannot wait for the superseded save");
    host.answer(first, Ok(()));
    assert_eq!(crate::host_page::refusal(&host.app, doc).as_deref(), Some("the server is offline"));
}

#[test]
fn turning_confirmations_back_on_waits_only_for_new_saves() {
    let mut host = Hosted::new();
    let a = host.modified("a.svg");
    host.app.run("file.save", json!({})).unwrap();
    let first = host.last();
    host.app.host_page.saves.set_confirmed(false);
    host.app.host_page.saves.set_confirmed(true);
    let b = host.modified("b.svg");
    host.app.run("file.save", json!({})).unwrap();
    host.frame();
    assert!(!host.dirty(a), "turning off confirmations accepted the first save");
    assert!(host.dirty(b), "the next save still needs an answer");
    host.answer(first, Err("too late"));
    assert!(!host.told("too late"));
    host.answer(host.last(), Ok(()));
    assert!(!host.dirty(b));
}

#[test]
fn turning_confirmations_off_respects_answers_in_message_order() {
    let mut host = Hosted::new();
    let a = host.modified("a.svg");
    host.app.run("file.save", json!({})).unwrap();
    let first = host.last();
    let b = host.modified("b.svg");
    host.app.run("file.save", json!({})).unwrap();
    let saves = host.app.host_page.saves.clone();
    saves.answer(first, Err("no space".into()));
    saves.set_confirmed(false);
    saves.answer(host.last(), Err("too late".into()));
    host.frame();
    assert!(host.dirty(a) && host.told("no space"));
    assert!(!host.dirty(b) && !host.told("too late"));
}

#[test]
fn a_refusal_before_confirmations_end_counts_even_while_posting() {
    let mut host = Hosted::new();
    let saves = host.app.host_page.saves.clone();
    host.app.services.download = Some(Box::new(move |name: &str, _: &[u8]| {
        saves.answer(saves.next_id(name), Err("no space".into()));
        saves.set_confirmed(false);
        Ok(())
    }));
    let doc = host.modified("a.svg");
    host.app.run("file.save", json!({})).unwrap();
    host.frame();
    assert!(host.dirty(doc));
    assert!(host.told("no space"));
}

#[test]
fn an_answer_that_comes_while_the_file_is_posted_counts() {
    let mut host = Hosted::new();
    let saves = host.app.host_page.saves.clone();
    host.app.services.download = Some(Box::new(move |name: &str, _: &[u8]| {
        saves.answer(saves.next_id(name), Ok(()));
        Ok(())
    }));
    let doc = host.modified("a.svg");
    host.app.run("file.save", json!({})).unwrap();
    host.frame();
    assert!(!host.dirty(doc));
}

#[test]
fn with_save_on_close_a_modified_document_is_saved_without_a_question() {
    let mut host = Hosted::new();
    host.app.host_page.save_on_close = true;
    let doc = host.modified("a.svg");
    host.app.ui.answering_control = true;
    let reply = host.app.run("file.close", json!({})).unwrap();
    host.app.ui.answering_control = false;
    assert_eq!(reply, json!({"pending": "saving"}));
    host.frame();
    assert!(!host.asks());
    assert_eq!((host.names(), host.open()), (vec!["a.svg".to_string()], vec![doc]));
    // Edited while the page stores it: the close saves it again.
    host.edit();
    host.answer(host.last(), Ok(()));
    assert_eq!((host.names().len(), host.open()), (2, vec![doc]));
    host.answer(host.last(), Ok(()));
    assert!(host.open().is_empty());
    // A document with nothing unsaved closes at once.
    host.modified("b.svg");
    host.app.run("file.save", json!({})).unwrap();
    host.answer(host.last(), Ok(()));
    let posted = host.names().len();
    host.app.run("file.close", json!({})).unwrap();
    assert!(host.open().is_empty() && host.names().len() == posted);
}

#[test]
fn with_save_on_close_close_all_and_quit_save_each_modified_document() {
    for command in ["file.closeAll", "app.quit"] {
        let mut host = Hosted::new();
        host.app.host_page.save_on_close = true;
        host.app.run("file.new", json!({"width": 10, "height": 10})).unwrap();
        host.modified("a.svg");
        host.modified("b.svg");
        host.app.run(command, json!({})).unwrap();
        host.frame();
        assert!(!host.asks());
        while host.app.closing.is_some() {
            let (id, answered) = (host.last(), host.names().len());
            host.answer(id, Ok(()));
            assert!(host.app.closing.is_none() || host.names().len() > answered, "{command} goes on after each answer");
        }
        host.frame();
        assert_eq!(host.names(), ["a.svg", "b.svg"], "{command}");
        assert_eq!(host.app.quits(), command == "app.quit");
        assert!(host.app.quits() || host.open().is_empty());
    }
    // A save the page could not store stops a Quit.
    let mut host = Hosted::new();
    host.app.host_page.save_on_close = true;
    let doc = host.modified("a.svg");
    host.app.run("app.quit", json!({})).unwrap();
    host.answer(host.last(), Err("the server is offline"));
    assert!(!host.app.quits());
    assert_eq!(host.open(), [doc]);
}

/// Close All that saves unasked fails on the second document: its reply says so, though the first closed.
#[test]
fn close_all_that_stops_on_a_later_document_replies_with_an_error() {
    let mut host = Hosted::new();
    host.app.host_page.saves.set_confirmed(false);
    host.app.host_page.save_on_close = true;
    let mut stored = 0;
    host.app.services.download = Some(Box::new(move |_: &str, _: &[u8]| {
        stored += 1;
        if stored == 1 { Ok(()) } else { Err("the server is offline".into()) }
    }));
    host.modified("a.svg");
    let b = host.modified("b.svg");
    host.app.ui.answering_control = true;
    let reply = host.app.run("file.closeAll", json!({}));
    host.app.ui.answering_control = false;
    assert_eq!(host.open(), [b]);
    assert!(reply.as_ref().is_err_and(|e| e.contains("the server is offline")), "{reply:?}");
}

/// The page could not store a file that no document waits for: the user is told which and why. One stored says nothing.
#[test]
fn a_copy_the_page_could_not_store_is_told_by_name() {
    let mut host = Hosted::new();
    let doc = host.modified("a.svg");
    for (name, stored) in [("kept.vectorcraft", Ok(())), ("lost.vectorcraft", Err("the server is offline"))] {
        host.app.run("file.saveCopy", json!({"path": name, "options": {}})).unwrap();
        assert_eq!(host.names().last().map(String::as_str), Some(name));
        host.answer(host.last(), stored);
        assert_eq!(host.shows_message("lost.vectorcraft"), stored.is_err(), "{name}");
    }
    assert!(host.dirty(doc), "a copy saves nothing");
}

#[test]
fn a_close_that_discards_neither_asks_nor_saves_nor_waits() {
    let mut host = Hosted::new();
    let a = host.modified("a.svg");
    let b = host.modified("b.svg");
    // A document whose save the page has not stored.
    host.app.run("file.save", json!({})).unwrap();
    let save = host.last();
    host.app.run("file.close", json!({"discard": true})).unwrap();
    assert_eq!(host.open(), [a]);
    host.answer(save, Err("too late"));
    assert!(!host.told("too late"), "nobody waits for {b}'s save");
    // `false` and `null` ask as a close without it does.
    for discard in [json!(false), Value::Null] {
        host.app.run("file.close", json!({"discard": discard})).unwrap();
        host.frame();
        assert!(host.asks());
        host.choose(CloseAnswer::Cancel);
        assert_eq!(host.open(), [a]);
    }
    assert!(host.app.run("file.close", json!({"discard": "yes"})).is_err());
    // Discarding the document that is asked about ends the question, and Close All goes on with the next.
    let c = host.modified("c.svg");
    host.app.run("file.closeAll", json!({})).unwrap();
    host.frame();
    assert!(host.asks());
    let index = host.app.session.documents().iter().position(|d| d.uid == a).unwrap();
    host.app.run("file.close", json!({"index": index, "discard": true})).unwrap();
    host.frame();
    assert_eq!(host.open(), [c]);
    assert!(host.asks(), "about the next one");
}

#[test]
fn a_tab_shows_the_title_given_with_its_file_while_the_name_is_unchanged() {
    let mut host = Hosted::new();
    host.app.host_page.title_arriving("Plain.svg".into(), None);
    host.modified("Plain.svg");
    host.app.host_page.title_arriving("Poster v5.svg".into(), Some("Poster".into()));
    host.modified("Poster v5.svg");
    let title = |app: &VectorcraftApp, i: usize| {
        let window = crate::doc_windows::docked_windows(app).into_iter().find(|w| w.0 == i).unwrap();
        crate::chrome::document_window_title(app, window).unwrap()
    };
    assert!(title(&host.app, 0).starts_with("Plain.svg*"), "{}", title(&host.app, 0));
    assert!(title(&host.app, 1).starts_with("Poster*"), "{}", title(&host.app, 1));
    // The document keeps its name, which its saves go by.
    assert_eq!(host.app.session.documents()[1].title(), "Poster v5.svg");
    host.app.session.doc_mut().unwrap().path = Some("Copy.svg".into());
    assert!(title(&host.app, 1).starts_with("Copy.svg"), "{}", title(&host.app, 1));
}

/// The canvas of `app` with no document, in a window `width` points wide.
fn empty_window(app: VectorcraftApp, width: f32) -> Panel {
    let mut window = Panel::new(app, canvas::show);
    window.room(vec2(width, 600.0));
    window.frame();
    window.frame();
    window
}

#[test]
fn a_hidden_command_leaves_the_menus_and_its_shortcut_and_still_runs_for_the_page() {
    let mut app = crate::testing::windowed(VectorcraftApp::new(Session::new(), Services::default()));
    let ctx = app.ui_ctx.clone().unwrap();
    let ids = ["file.newWithoutDialog", "file.newDialog", "file.reopenClosed*", "type.addSessionFonts", "panel:fonts", "app.home"];
    app.host_page.hidden = ids.map(String::from).to_vec();
    let shown = |app: &VectorcraftApp, id: &str, params: Value| crate::menus::shown_state(app, id, &params).is_some();
    assert!(!shown(&app, "file.newDialog", Value::Null) && shown(&app, "file.save", Value::Null));
    assert!(!shown(&app, "file.reopenClosed", Value::Null) && !shown(&app, "type.addSessionFonts", Value::Null));
    assert!(!shown(&app, "window.panel", json!({"panel": "fonts"})) && shown(&app, "window.panel", json!({"panel": "layers"})));
    assert!(hides(&app, "file.reopenClosed3") && !hides(&app, "file.reopen"));

    let press = |app: &mut VectorcraftApp| {
        super::synthetic::key_frame(app, &ctx, vec![]);
        let modifiers = egui::Modifiers::COMMAND | egui::Modifiers::ALT;
        let key = |pressed| egui::Event::Key { key: egui::Key::N, physical_key: None, pressed, repeat: false, modifiers };
        super::synthetic::key_frame(app, &ctx, vec![key(true), key(false)]);
    };
    press(&mut app);
    crate::menus::invoke(&mut app, "file.newWithoutDialog", json!({}));
    crate::menus::invoke(&mut app, "app.home", json!({}));
    assert!(app.session.active().is_none() && app.ui.home.is_none());
    crate::testing::control_reply(&mut app, "engine.execute", json!({"command": "file.newWithoutDialog"}));
    assert_eq!(app.session.documents().len(), 1, "the page's own request runs it");
    app.host_page.hidden.clear();
    press(&mut app);
    assert_eq!(app.session.documents().len(), 2, "the shortcut runs once the page shows the command again");
}

/// Home offers neither New nor Open, nor what they would do, where the page hides them.
#[test]
fn home_offers_no_command_the_page_hides() {
    let mut app = VectorcraftApp::new(Session::new(), Services::default());
    app.ui.recent_files.push("/art/Recent sample.vectorcraft".to_owned());
    let mut window = empty_window(app, 1000.0);
    window.room(vec2(1000.0, 2400.0));
    window.frame();
    window.frame();
    let offered = |window: &mut Panel| {
        ["New file", "More Settings", "Open", "Recent sample.vectorcraft"].map(|name| window.texts().iter().any(|(t, _)| t == name))
    };
    assert_eq!(offered(&mut window), [true; 4]);
    window.app().host_page.hidden = vec!["file.newDialog".into(), "file.open".into()];
    window.frame();
    window.frame();
    assert_eq!(offered(&mut window), [false; 4]);

    // The cards of the presets make a document with `file.new`; New file and More Settings ask first.
    let cards = |window: &mut Panel| window.texts().iter().filter(|(t, _)| t == "Letter").count();
    window.app().host_page.hidden.clear();
    window.frame();
    window.frame();
    assert!(cards(&mut window) > 0, "Home has a card for Letter");
    window.app().host_page.hidden = vec!["file.new".into()];
    window.frame();
    window.frame();
    assert_eq!((cards(&mut window), offered(&mut window)), (0, [true; 4]));
}

#[test]
fn home_links_follow_the_commands_the_page_hides() {
    crate::i18n::set_current(crate::i18n::Lang::EN);
    let mut window = empty_window(VectorcraftApp::new(Session::new(), Services::default()), 1200.0);
    window.room(vec2(1200.0, 3000.0));
    let links = |window: &mut Panel| {
        window.frame();
        window.frame();
        let tutorial = crate::panels::learn::catalog::SKILLS[0].tutorials[0].title;
        ["Join our Discord", "Quick skill guide", tutorial].map(|name| window.shows(name))
    };
    assert_eq!(links(&mut window), [true; 3]);
    window.app().host_page.hidden = vec!["help.discord".into(), "learn.show".into()];
    assert_eq!(links(&mut window), [false, true, false]);
    window.app().host_page.hidden = vec!["learn.skills".into()];
    assert_eq!(links(&mut window), [true, false, true]);
}

#[test]
fn the_task_bar_leaves_out_hidden_lock_and_tool_controls() {
    let dir = crate::tests_folder::Folder::new("ui-host-hidden-controls");
    let (mut app, [_, _, group, _]) = pictures(&dir);
    app.run("select.set", json!({"ids": [group]})).unwrap();
    let lock = |app: &mut VectorcraftApp| offer(app).unwrap().chips.contains(&canvas::task_bar::Chip::Lock);
    assert!(lock(&mut app));
    app.host_page.hidden = vec!["object.lock".into()];
    let hidden_lock = lock(&mut app);
    app.select_tool("freeTransform");
    let constrain = |app: &mut VectorcraftApp| offer(app).is_some_and(|o| o.actions.iter().any(|a| a.0 == "Constrain"));
    assert!(constrain(&mut app));
    app.host_page.hidden = vec!["tool.setOption".into()];
    assert_eq!([hidden_lock, constrain(&mut app)], [false; 2]);
}

#[test]
fn the_page_says_what_the_empty_window_shows() {
    let mut app = VectorcraftApp::new(Session::new(), Services::default());
    assert!(crate::menus::home_showing(&app));
    app.host_page.empty_message = Some("No file open.".into());
    app.host_page.empty_link = Some("Open one from the Files tab".into());
    assert!(!crate::menus::home_showing(&app), "the message stands in for the Home screen");
    let mut window = empty_window(app, 800.0);
    window.hover("Open one from the Files tab");
    assert!(!window.app().host_page.empty_link_clicked);
    window.click("Open one from the Files tab");
    assert!(window.app().host_page.empty_link_clicked, "a click is noted for the page");
    assert!(window.app().session.active().is_none());

    let long = "No file is open here. Files open from the Files tab, where each project is listed with its pictures and pages.";
    window.app().host_page.empty_message = Some(long.into());
    window.room(vec2(320.0, 600.0));
    window.frame();
    window.frame();
    let painted = window.texts();
    assert!(!painted.is_empty());
    for (text, r) in painted {
        assert!(r.left() >= 0.0 && r.right() <= 320.0, "{text:?} wraps inside the window: {r:?}");
    }
}

#[test]
fn the_page_hides_menus_home_and_discord() {
    crate::i18n::set_current(crate::i18n::Lang::EN);
    let app = VectorcraftApp::new(Session::new(), Services::default());
    let mut bar = Panel::showing(app, |app, ui| app.ui(ui));
    bar.room(vec2(1600.0, 600.0));
    let titles = |bar: &mut Panel| -> Vec<String> {
        bar.frame();
        bar.frame();
        let ctx = bar.ctx().clone();
        let mut app = bar.app();
        crate::menus::model::refresh(&mut app, &ctx);
        app.menus.laid.menus.iter().map(|menu| menu.title.to_string()).collect()
    };
    let before = titles(&mut bar);
    assert!(["File", "Edit", "Help"].iter().all(|t| before.iter().any(|s| s == t)), "{before:?}");
    assert!(bar.shows("Home") && bar.shows("Discord"));
    bar.app().host_page.hidden_menus = vec!["File".into(), "Help".into()];
    bar.app().host_page.hidden = vec!["help.discord".into(), "app.home".into()];
    let after = titles(&mut bar);
    assert!(!after.iter().any(|t| t == "File" || t == "Help") && after.iter().any(|t| t == "Edit"), "{after:?}");
    assert!(!bar.shows("Home") && !bar.shows("Discord"));
    // The commands of a hidden menu still run.
    assert!(!hides(&bar.app(), "file.newDialog"));
}

/// A host that keeps no recovery copies still dates what is exported, by the clock it gives.
#[test]
fn exports_are_dated_by_the_host_s_clock_without_a_recovery_store() {
    let clock = || 1_023_235_200;
    let app = VectorcraftApp::new(Session::new(), Services { clock: Some(clock), ..Default::default() });
    // A reproducible build's date comes first, otherwise the supplied time wins.
    let expected = vectorcraft_doc::metadata::output_time_with_clock(|| Some(clock()));
    assert_eq!(vectorcraft_engine::font_export::export_time(&app.session), expected);
}

#[test]
fn hidden_commands_leave_the_task_bar_and_the_control_bar() {
    let mut app = VectorcraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("tool.select", json!({"tool": "selection"})).unwrap();
    let labels =
        |app: &mut VectorcraftApp| -> Vec<String> { offer(app).map(|o| o.actions.iter().map(|a| a.0.to_string()).collect()).unwrap_or_default() };
    let before = labels(&mut app);
    assert!(before.iter().any(|l| l == "Place Image"), "{before:?}");
    app.host_page.hidden = vec!["file.place".into()];
    let after = labels(&mut app);
    assert_eq!(after, before.iter().filter(|l| *l != "Place Image").cloned().collect::<Vec<_>>());

    let image_app = |hidden: &[&str]| {
        let mut app = VectorcraftApp::new(Session::new(), Services::default());
        app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
        let mut png = vec![];
        let img = image::RgbaImage::from_pixel(20, 20, image::Rgba([90, 120, 200, 255]));
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let place = json!({"name": "p.png", "dataBase64": vectorcraft_format::base64_encode(&png), "link": false, "at": [100, 100]});
        app.run("file.place", place).unwrap();
        app.select_tool("selection");
        app.host_page.hidden = hidden.iter().map(|id| id.to_string()).collect();
        app
    };
    let bar = |hidden: &[&str]| {
        let mut bar = Panel::showing(image_app(hidden), |app, ui| {
            ui.horizontal(|ui| crate::place::control_bar_details(app, ui));
        });
        bar.room(vec2(2000.0, 400.0));
        bar.frame();
        bar
    };
    let (before, after) = (bar(&[]), bar(&["ui.cropImage", "imageTrace.*"]));
    for name in ["Crop Image", "Image Trace"] {
        assert!(before.shows(name) && !after.shows(name), "{name}");
    }
}

/// A document with a linked and an embedded picture, each in a clip group too → the two pictures, then the two groups,
/// linked first.
fn pictures(dir: &crate::tests_folder::Folder) -> (VectorcraftApp, [u64; 4]) {
    let mut app = VectorcraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let mut png = vec![];
    let img = image::RgbaImage::from_pixel(20, 20, image::Rgba([90, 120, 200, 255]));
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let path = dir.file("linked.png", &png);
    let selected = |app: &VectorcraftApp| app.session.active().unwrap().selection.objects[0].0;
    let mut found = vec![];
    for (link, x) in [(true, 100), (false, 300)] {
        app.run("file.place", json!({"path": path, "link": link, "at": [x, 150]})).unwrap();
        let picture = selected(&app);
        let frame = app.run("shape.rectangle", json!({"x": x - 5, "y": 145, "width": 10, "height": 10})).unwrap()["id"].as_u64().unwrap();
        app.run("select.set", json!({"ids": [frame, picture]})).unwrap();
        app.run("object.clippingMask.make", json!({})).unwrap();
        found.push((picture, selected(&app)));
    }
    app.run("tool.select", json!({"tool": "selection"})).unwrap();
    (app, [found[0].0, found[1].0, found[0].1, found[1].1])
}

fn action(id: &str, when: When, linked: bool, enabled: bool) -> Action {
    Action { id: id.into(), label: format!("Do {id}"), icon: None, when, linked, enabled, panel: None }
}

#[test]
fn the_pages_task_bar_actions_show_for_the_selections_they_name() {
    let dir = crate::tests_folder::Folder::new("ui-host-page-task-bar");
    let (mut app, [linked, embedded, linked_group, embedded_group]) = pictures(&dir);
    app.host_page.task_bar =
        vec![action("crop", When::Image, false, true), action("subject", When::Image, true, true), action("frame", When::ClipGroup, true, true)];
    let shown = |app: &mut VectorcraftApp, ids: &[u64]| -> Vec<String> {
        app.run("select.set", json!({"ids": ids})).unwrap();
        task_bar::offered(app).into_iter().map(|a| a.id).collect()
    };
    assert_eq!(shown(&mut app, &[embedded]), ["crop"]);
    assert_eq!(shown(&mut app, &[linked]), ["crop", "subject"]);
    assert_eq!(shown(&mut app, &[linked_group]), ["frame"]);
    assert!(shown(&mut app, &[embedded_group]).is_empty(), "its picture is not linked");
    assert!(shown(&mut app, &[linked, embedded]).is_empty(), "two objects");
    let path = app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap()["id"].as_u64().unwrap();
    assert!(shown(&mut app, &[path]).is_empty());
    app.run("tool.select", json!({"tool": "artboard"})).unwrap();
    assert!(shown(&mut app, &[linked]).is_empty(), "the Artboard tool's bar is about artboards");
}

#[test]
fn a_click_on_the_pages_action_is_noted_with_the_selection_and_runs_nothing() {
    let dir = crate::tests_folder::Folder::new("ui-host-page-task-bar-click");
    let (mut app, [linked, ..]) = pictures(&dir);
    app.run("select.set", json!({"ids": [linked]})).unwrap();
    let revision = app.session.active().unwrap().revision;
    super::taskbar::on_canvas(&mut app, |rig| {
        assert!(rig.target("Do crop").is_none());
        // Sent while the bar shows: the bar draws it at once.
        rig.app().host_page.task_bar = vec![action("off", When::Image, false, false), action("crop", When::Image, false, true)];
        let off = rig.target("Do off").expect("a disabled action is drawn");
        assert!(rig.fx.tree().is_disabled_key(off.node));
        rig.click("Do crop");
    });
    assert_eq!(app.host_page.task_bar_clicked, [("crop".to_string(), vec![vectorcraft_doc::NodeId(linked)])]);
    assert_eq!(app.session.active().unwrap().revision, revision);
}

/// The page's reason for refusing one document's save outlives another document's good save.
#[test]
fn a_refusal_outlives_another_documents_save() {
    let mut host = Hosted::new();
    let mut saved = |name: &str| {
        let doc = host.modified(name);
        host.app.run("file.save", json!({})).unwrap();
        (doc, host.last())
    };
    let ((a, first), (b, second)) = (saved("a.svg"), saved("b.svg"));
    host.answer(second, Err("storage is full"));
    host.answer(first, Ok(()));
    assert_eq!(crate::host_page::refusal(&host.app, b).as_deref(), Some("storage is full"));
    assert_eq!(crate::host_page::refusal(&host.app, a), None);
}

/// Continue in Background was the answer about an earlier close: a later one that saves unasked waits
/// in view again, as one that asks does.
#[test]
fn with_save_on_close_a_later_close_waits_in_view_again() {
    for save_on_close in [false, true] {
        let mut host = Hosted::new();
        host.app.host_page.save_on_close = save_on_close;
        let doc = host.modified("a.svg");
        host.app.close_waits.hide_for_test(doc);
        host.app.run("file.close", json!({})).unwrap();
        assert!(!host.app.close_waits.hides_for_test(doc), "saveOnClose: {save_on_close}");
    }
}

/// Why the page could not store a save is the reason only of the close that waited for it, not of a later one.
#[test]
fn a_close_that_stops_does_not_give_an_earlier_save_s_reason() {
    let mut host = Hosted::new();
    let doc = host.modified("a.svg");
    host.app.run("file.save", json!({})).unwrap();
    host.answer(host.last(), Err("the disk is full"));
    assert!(host.told("the disk is full"));
    let ctx = host.app.ui_ctx.clone().unwrap();
    host.app.dialogs().unwrap().with(|h| h.confirm::<crate::dialogs::confirm::Message>(&ctx));
    host.frame();
    host.app.status("");
    host.app.told.0.clear();
    // The close was answered with Save, and its Save As given up.
    crate::unsaved::saving_for_test(&mut host.app, doc);
    host.frame();
    host.frame();
    assert!(host.app.closing.is_none(), "the close is over");
    assert!(!host.told("the disk is full") && !host.app.ui.status.is_empty(), "{:?}", host.app.ui.status);
    assert_eq!(host.open(), [doc]);
}

#[test]
fn an_immediate_save_supersedes_the_previous_confirmed_save() {
    for answer in [None, Some(Err("earlier save failed".to_string()))] {
        let mut host = Hosted::new();
        let doc = host.modified("a.svg");
        host.app.run("file.save", json!({})).unwrap();
        if let Some(answer) = answer {
            host.app.host_page.saves.answer(host.last(), answer);
        }
        host.edit();
        host.app.host_page.saves.set_confirmed(false);
        host.app.run("file.save", json!({})).unwrap();
        assert!(!host.dirty(doc));
        host.frame();
        assert!(!host.dirty(doc), "the latest save was stored");
        assert!(crate::host_page::refusal(&host.app, doc).is_none());
        assert!(!host.told("earlier save failed"));
    }
}

#[test]
fn hidden_commands_leave_context_and_panel_menus() {
    use craft::ui::menu::PanelRow;
    let mut app = VectorcraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    let offers = |app: &VectorcraftApp| {
        let context = crate::menus::context_items(app);
        let panel = crate::panels::panel_rows(app, "links");
        [
            context.iter().any(|n| matches!(n, craft::menu::Node::Item(i) if i.command.id == "edit.undo")),
            panel.iter().any(|r| matches!(r, PanelRow::Command(c) if c.id == "ui.relinkDialog")),
        ]
    };
    assert_eq!(offers(&app), [true; 2]);
    app.host_page.hidden = vec!["edit.*".into(), "ui.relinkDialog".into()];
    assert_eq!(offers(&app), [false; 2]);
}

#[test]
fn the_host_can_hide_image_actions() {
    crate::i18n::set_current(crate::i18n::Lang::EN);
    let dir = crate::tests_folder::Folder::new("ui-host-hidden-link");
    let (mut app, [linked, ..]) = pictures(&dir);
    app.run("select.set", json!({"ids": [linked]})).unwrap();
    let mut bar = Panel::showing(app, |app, ui| {
        ui.horizontal(|ui| crate::place::control_bar_details(app, ui));
    });
    bar.room(vec2(2200.0, 400.0));
    bar.frame();
    assert!(bar.shows("Embed"));
    bar.app().host_page.hidden = vec!["links.*".into()];
    bar.frame();
    assert!(!bar.shows("Embed"));
}

#[test]
fn hiding_help_also_hides_its_title_bar_buttons() {
    crate::i18n::set_current(crate::i18n::Lang::EN);
    let app = VectorcraftApp::new(Session::new(), Services::default());
    let mut bar = Panel::showing(app, |app, ui| app.ui(ui));
    bar.room(vec2(2000.0, 600.0));
    let buttons = |bar: &mut Panel| {
        bar.frame();
        bar.frame();
        ["About VectorCraft", "Search commands"].map(|name| bar.shows(name))
    };
    assert_eq!(buttons(&mut bar), [true; 2]);
    bar.app().host_page.hidden = vec!["help.*".into()];
    assert_eq!(buttons(&mut bar), [false; 2]);
}

#[test]
fn host_hidden_preferences_have_no_mac_fallback_shortcut() {
    let mut app = VectorcraftApp::new(Session::new(), Services::default());
    let ctx = egui::Context::default();
    ctx.set_os(egui::os::OperatingSystem::Mac);
    let press = |app: &mut VectorcraftApp| {
        let key =
            |pressed| egui::Event::Key { key: egui::Key::Comma, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
        let input = egui::RawInput { events: vec![key(true), key(false)], ..Default::default() };
        ctx.run_ui(input, |ui| crate::shortcuts::settings_on_a_mac(app, ui.ctx())).drop_without_applying_deltas();
    };
    app.host_page.hidden = vec!["edit.preferences".into()];
    press(&mut app);
    assert!(app.prefs.is_none());
    app.host_page.hidden.clear();
    press(&mut app);
    assert!(app.prefs.is_some());
}

#[test]
fn host_hidden_document_actions_leave_both_bars_and_properties() {
    use crate::panels::properties;
    let check = |show: fn(&mut VectorcraftApp, &mut egui::Ui)| {
        let mut app = VectorcraftApp::new(Session::new(), Services::default());
        app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
        app.select_tool("selection");
        let mut bar = Panel::showing(app, show);
        bar.room(vec2(2800., 1400.)).frame();
        let actions = |bar: &Panel| ["Document Setup", "Preferences"].map(|label| bar.shows_role(label, craft::ui::contract::Role::BUTTON));
        assert_eq!(actions(&bar), [true; 2]);
        bar.app().host_page.hidden = vec!["file.documentSetup".into(), "edit.preferences".into()];
        bar.frame();
        actions(&bar)
    };
    let left = [check(crate::chrome::control_bar), check(properties::show_quick_actions), check(properties::show)];
    assert_eq!(left, [[false; 2]; 3]);
}

#[test]
fn host_hidden_actions_stay_out_of_more_and_return_in_place() {
    let mut app = VectorcraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
    let list = |app: &mut VectorcraftApp| app.run("ui.quickActions.list", json!({})).unwrap();
    let before = list(&mut app);
    let command = "object.path.offsetPath";
    let offered = |items: &Value| items.as_array().unwrap().iter().any(|action| action["command"] == command);
    assert!(offered(&before["actions"]));
    app.host_page.hidden = vec![command.into()];
    let during = list(&mut app);
    let listed = offered(&during["actions"]);
    let mut bar = Panel::showing(app, crate::panels::properties::show_quick_actions);
    bar.room(vec2(600., 900.)).frame();
    bar.click("More Quick Actions");
    assert_eq!([listed, bar.shows("Offset Path")], [false; 2]);
    bar.app().host_page.hidden.clear();
    assert_eq!(list(&mut bar.app()), before);
}

#[test]
fn host_hidden_selection_buttons_leave_the_control_bar() {
    let mut app = VectorcraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
    app.run("paint.setFill", json!({"color":"#118822"})).unwrap();
    let mut bar = Panel::showing(app, crate::chrome::control_bar);
    bar.room(vec2(4000., 600.)).frame();
    let shown = |bar: &Panel| ["Recolor Artwork", "Select Similar Objects", "Global Edit Options"].map(|s| bar.shows(s));
    assert_eq!(shown(&bar), [true; 3]);
    bar.app().host_page.hidden = vec!["ui.recolorDialog".into(), "select.similar".into(), "select.globalEdit".into()];
    bar.frame();
    assert_eq!(shown(&bar), [false; 3]);
}

#[test]
fn host_hidden_artboard_dialog_leaves_the_panel_menu_and_quick_actions() {
    let mut app = VectorcraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    app.run("artboard.new", json!({"x":300,"y":0,"width":200,"height":200})).unwrap();
    app.select_tool("artboard");
    let mut bar = Panel::showing(app, crate::panels::properties::show_quick_actions);
    bar.room(vec2(550., 600.)).frame();
    let offered = |bar: &Panel| {
        let menu = crate::panels::panel_rows(&bar.app(), "artboards");
        let dialog = menu.iter().any(|row| matches!(row, craft::ui::menu::PanelRow::Command(c) if c.params["command"]=="artboard.rearrange"));
        [dialog, bar.shows("Rearrange All")]
    };
    assert_eq!(offered(&bar), [true; 2]);
    bar.app().host_page.hidden = vec!["artboard.rearrange".into()];
    bar.frame();
    assert_eq!(offered(&bar), [false; 2]);
}
