//! The `postMessage` bridge to a same-origin parent page (`?host=parent`), for pages that embed
//! VectorCraft in an `<iframe>` (such as a Nextcloud app). The protocol is described for host
//! authors in `docs/web-embed.md`; its rules are in `protocol` (tested natively). Messages are plain
//! objects with a `type`:
//!
//! - `vectorcraft:ready` (to the parent): `{ version }`, the app is listening; send a file now.
//! - `vectorcraft:open` (from the parent): `{ name, bytes, title? }`, bytes an `ArrayBuffer` or
//!   `Uint8Array`. It opens like a file picked with File › Open; its tab shows `title`, when given,
//!   in place of `name`. Without a `name` or `bytes`, or with a `title` that isn't a short string,
//!   it is refused with `vectorcraft:failed`.
//! - `vectorcraft:save` (to the parent): `{ id, name, bytes }` (a transferred `ArrayBuffer`) for
//!   every file VectorCraft would otherwise download (`Services::download`): Save, Save As, Save a
//!   Copy and exports. `id` numbers the saves of the page's life. The parent stores it and reports
//!   failures itself.
//! - `vectorcraft:saved` (from the parent): `{ id, name, ok, error? }`, the parent stored save
//!   `id` of `name` (`ok: true`) or couldn't. With `saveOnClose`, closing a modified document saves
//!   it and closes it only on this answer (`vectorcraft_ui_egui::unsaved::host_saved`); any other
//!   answer changes nothing. A malformed one is refused with `vectorcraft:failed`.
//! - `vectorcraft:dirty` (to the parent): `{ dirty }` whenever unsaved changes appear or go away.
//! - `vectorcraft:configure` (from the parent): `{ hide, hideMenus, hideMark, emptyMessage,
//!   emptyLink, saveOnClose, saveRecoveredInPlace }`. `hide` lists command ids (or prefixes ending in `*`) the user isn't offered: they
//!   leave the menus, the command palette and their buttons, and their shortcuts do nothing; the
//!   parent's own control requests still run them. `hideMenus` lists menu bar menus (English
//!   titles) to leave out, their commands still running; `hideMark` hides the brand mark.
//!   `emptyMessage` is what the window says while no document is open, in place of the Home
//!   screen, and `emptyLink` a link after it. `saveOnClose` saves a modified document on closing
//!   instead of asking Save Changes, closing it once the parent answers `vectorcraft:saved`. Each
//!   replaces the last whole; a malformed one is refused with `vectorcraft:failed`.
//! - `vectorcraft:emptyLink` (to the parent): `{}`, the user clicked the empty window's link.
//! - With `&recovery=parent`, Data Recovery keeps its copies with the parent (`parent_store`):
//!   `vectorcraft:recoveryWrite` (to the parent) `{ name, bytes }` (a transferred `ArrayBuffer`)
//!   creates or replaces an entry and `vectorcraft:recoveryRemove` `{ name }` deletes one;
//!   `vectorcraft:recoveryEntries` (from the parent) `{ entries: [{ name, bytes }] }` gives the
//!   entries it keeps (those of earlier pages), which join the ones held, and the copies a crash
//!   left behind among them are offered (Recover Documents). A malformed one is refused with
//!   `vectorcraft:failed`, and none of it is taken.
//! - `vectorcraft:taskBar` (from the parent, host-only): `{ actions: [{ id, label, icon?, when,
//!   linked?, enabled? }] }`, the page's own buttons on the Contextual Task Bar for the selections
//!   `when` names (`image`, `clipGroup`), replacing the last list whole (`protocol::task_bar`).
//! - `vectorcraft:taskBarAction` (to the parent): `{ id, selection }`, one of the page's actions
//!   clicked, with the objects selected when it was.
//! - `vectorcraft:selection` (to the parent): `{ ids }` whenever the selected objects change.
//! - `vectorcraft:panel` (from the parent, host-only): `{ id, title, anchor, content }`, a panel the
//!   page fills (a popover from its task bar action, or a docked `host:<id>` panel), or `{ id,
//!   close: true }` (`protocol::panel`, `vectorcraft_ui_egui::host_panels`).
//! - `vectorcraft:panelEvent` (to the parent): `{ panel, id, kind, selection | value }`, a click or a
//!   change in one of the page's panels.
//! - `vectorcraft:region` (from the parent, host-only): `{ image, rect, overlay?, editable? }`, a box
//!   (and a picture over the image) on one image, or `{ clear: true }` (`protocol::region`,
//!   `vectorcraft_ui_egui::host_region`).
//! - `vectorcraft:regionChanged` (to the parent): `{ image, rect }`, where the user let the box go.
//! - `vectorcraft:masks` (from the parent, host-only): `{ image }`, that image's opacity mask
//!   shown as two tints (its white art red, the rest green), or `{ clear: true }`
//!   (`protocol::masks`, `vectorcraft_ui_egui::host_region`).
//! - `vectorcraft:fonts` (from the parent): `{ indexes: [{ bytes } | { url, sha256 }] }`, font
//!   indexes in craft-font-index format the app lists at once and fetches faces from when type
//!   uses them (RFC-0034), in craft-web-host's `fonts` shape and bounds (`protocol::fonts`). Each
//!   message gives the host's whole set, in place of the one before: a host adds an index by
//!   sending its set again with it, and one it leaves out is gone. The `n`th index is the host's
//!   index `page` (`page-2`, … after it). The last message wins, however long its fetches take. A
//!   list the bridge refuses, or one whose indexes the app can't fetch or read (refused whole,
//!   logged and said on the status line), is answered with `vectorcraft:failed`, and so
//!   is one a later message replaced before the app took it (`protocol::FONTS_REPLACED`): every
//!   message gets one answer.
//! - `vectorcraft:fontsListed` (to the parent): `{ families }`, the answer to a `vectorcraft:fonts`
//!   the app took: the families its indexes list now.
//! - `vectorcraft:failed` (to the parent): `{ error }`. The last message from the parent was
//!   refused, its `error` beginning with that message's `type` (the app keeps running); the
//!   listener is up from the start, so this may come before `ready` too. Before `ready`, any other
//!   `error` says the app couldn't start.
//!
//! Only the parent window on the page's own origin is heard or answered: a page framed by another
//! origin, or with an opaque origin (`null`), has no bridge. The parent guards leaving the page
//! with unsaved changes.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use vectorcraft_ui_egui::{Services, VectorcraftApp};
use wasm_bindgen::JsCast as _;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;

use crate::parent_store::{Change, ParentStore};
use crate::protocol;

use vectorcraft_ui_egui::{Inbox, OpenArrival};

#[derive(Clone)]
pub struct Bridge {
    window: web_sys::Window,
    parent: web_sys::Window,
    origin: String,
    /// The unsaved-changes state last reported to the parent.
    reported: Rc<Cell<Option<bool>>>,
    /// The last `vectorcraft:configure` heard, until the next frame applies it ([`Bridge::configure`]).
    configured: Rc<RefCell<Option<protocol::Configure>>>,
    /// The last save's `id` (the first is 1).
    last_save: Rc<Cell<u64>>,
    /// The saves posted since the app last heard of them, each with its id, name and the document
    /// it saved ([`Bridge::follow_saves`]).
    posted: Rc<RefCell<Vec<vectorcraft_ui_egui::unsaved::PostedSave>>>,
    /// The `vectorcraft:saved` answers heard, until the next frame applies them.
    answers: Rc<RefCell<Vec<protocol::Saved>>>,
    /// Data Recovery's store when the parent keeps the copies (`&recovery=parent`).
    recovery: Option<Arc<ParentStore>>,
    /// The parent gave recovery entries the app hasn't offered yet.
    offer: Rc<Cell<bool>>,
    /// The last `vectorcraft:taskBar` heard, until the next frame applies it.
    task_bar: Rc<RefCell<Option<Vec<vectorcraft_ui_egui::HostTaskBarAction>>>>,
    /// The document in front when the selection was last reported: the same ids in another
    /// document are another selection.
    selection_doc: Rc<Cell<Option<u64>>>,
    /// The selection last reported to the parent (`vectorcraft:selection`).
    selection: Rc<RefCell<protocol::Reported<Vec<u64>>>>,
    /// The `vectorcraft:panel` messages heard, until the next frame applies them in order.
    panels: Rc<RefCell<Vec<protocol::PanelMessage>>>,
    /// The last `vectorcraft:region` heard, until the next frame applies it.
    region: Rc<RefCell<Option<protocol::RegionMessage>>>,
    /// The last `vectorcraft:masks` heard, until the next frame applies it.
    masks: Rc<RefCell<Option<protocol::MasksMessage>>>,
    /// The last `vectorcraft:fonts` heard, until the next frame gives it to the app: each replaces
    /// the set before it, so one waiting is replaced by a later one.
    fonts: Rc<RefCell<protocol::FontsInbox>>,
}

impl Bridge {
    /// `None` when the page isn't framed (there is no parent to talk to).
    pub fn new() -> Option<Self> {
        let window = web_sys::window()?;
        let parent = window.parent().ok().flatten()?;
        if js_sys::Object::is(&parent, &window) {
            return None;
        }
        // Reading a parent's location throws when it is on another origin.
        let (own, parent_origin) = (window.location().origin().ok()?, parent.location().origin().ok());
        if !protocol::hears_parent(&own, parent_origin.as_deref()) {
            log::warn!("?host=parent, but the framing page isn't on this page's origin ({own}): no bridge, saves download");
            return None;
        }
        let origin = window.location().origin().ok().filter(|o| !protocol::is_opaque(o))?;
        Some(Self {
            window,
            parent,
            origin,
            reported: Rc::default(),
            configured: Rc::default(),
            last_save: Rc::default(),
            posted: Rc::default(),
            answers: Rc::default(),
            recovery: None,
            offer: Rc::default(),
            task_bar: Rc::default(),
            selection_doc: Rc::default(),
            selection: Rc::default(),
            panels: Rc::default(),
            region: Rc::default(),
            masks: Rc::default(),
            fonts: Rc::default(),
        })
    }

    /// Data Recovery keeps its copies with the parent in `store`, which takes the entries it gives.
    pub fn keep_recovery(&mut self, store: Arc<ParentStore>) {
        self.recovery = Some(store);
    }

    /// Send what VectorCraft would download to the parent instead (each time the services are
    /// made, also after a graphics restart).
    pub fn connect(&self, services: &mut Services) {
        let bridge = self.clone();
        // A file the page couldn't be handed fails the save or export it is for, as a download
        // that couldn't be started does (#1693).
        services.download = Some(Box::new(move |name: &str, bytes: &[u8]| {
            bridge.post_save(name, bytes).map_err(|e| {
                let e = format!("couldn't hand {name} to the page: {e}");
                log::error!("{e}");
                e
            })
        }));
    }

    pub fn post_ready(&self) {
        self.send(&[("type", "vectorcraft:ready".into()), ("version", env!("CARGO_PKG_VERSION").into())]);
    }

    pub fn post_failed(&self, error: &str) {
        self.send(&[("type", "vectorcraft:failed".into()), ("error", error.into())]);
    }

    /// The answer to a `vectorcraft:fonts` the app took: the families its font indexes list now
    /// (`answer`, `{families}` as `set_font_indexes` gives it), so the page knows the set arrived.
    pub fn post_fonts_listed(&self, answer: &serde_json::Value) {
        let families = js_sys::Array::new();
        for family in protocol::listed_families(answer) {
            families.push(&JsValue::from_str(&family));
        }
        self.send(&[("type", "vectorcraft:fontsListed".into()), ("families", families.into())]);
    }

    /// Before each frame: what the parent last configured, if it said anything since, and its
    /// answers to saves.
    pub fn configure(&self, app: &mut VectorcraftApp) {
        if let Some(c) = self.configured.borrow_mut().take() {
            app.ui.host_hidden = c.hide;
            app.ui.host_hidden_menus = c.hide_menus;
            app.ui.host_hide_mark = c.hide_mark;
            app.ui.host_empty_message = c.empty_message;
            app.ui.host_empty_link = c.empty_link;
            app.ui.host_save_on_close = c.save_on_close;
            app.session.save_recovered_in_place = c.save_recovered_in_place;
        }
        if let Some(actions) = self.task_bar.borrow_mut().take() {
            app.ui.host_task_bar = actions;
        }
        let panels = std::mem::take(&mut *self.panels.borrow_mut());
        for message in panels {
            match message {
                protocol::PanelMessage::Show(panel) => {
                    let known = app.ui.host_panels.panels.iter().any(|p| p.id == panel.id);
                    match protocol::room_for_panel(known, app.ui.host_panels.panels.len()) {
                        Ok(()) => vectorcraft_ui_egui::host_panels::show_panel(app, panel),
                        Err(error) => self.post_failed(&error),
                    }
                }
                protocol::PanelMessage::Close(id) => vectorcraft_ui_egui::host_panels::close_panel(app, &id),
            }
        }
        let answers = std::mem::take(&mut *self.answers.borrow_mut());
        // The saves posted are heard before the answers to them, whichever pass of the frame
        // posted them: a hidden tab runs no UI pass, where they were heard before.
        let posted = std::mem::take(&mut *self.posted.borrow_mut());
        let answers = answers.into_iter().map(|a| vectorcraft_ui_egui::unsaved::HostAnswer { id: a.id, name: a.name, ok: a.ok, error: a.error });
        vectorcraft_ui_egui::unsaved::host_exchange(app, posted, answers);
        // The copies a crash left behind among the entries given, once no other dialog is up.
        if self.offer.get() && !app.asking_dialog_open() {
            self.offer.set(false);
            vectorcraft_ui_egui::recovery::offer(app);
        }
    }

    /// The last font index set the parent gave, to the app (`crate::fonts`, which fetches an index
    /// given by URL first, and keeps the last set given whatever order fetches end in): only the
    /// host gives them (RFC-0034 section 7).
    pub fn give_fonts(&self, ctx: &egui::Context) {
        if let Some(list) = self.fonts.borrow_mut().take() {
            let list = list
                .into_iter()
                .map(|index| match index {
                    protocol::FontIndex::Bytes(bytes) => crate::fonts::HostFontIndex::Bytes(bytes),
                    protocol::FontIndex::Url { url, sha256 } => crate::fonts::HostFontIndex::Url { url, sha256 },
                })
                .collect();
            // A set handed on earlier and replaced before the app took it is answered too.
            if crate::fonts::give_indexes(list, ctx) {
                self.post_failed(protocol::FONTS_REPLACED);
            }
        }
    }

    /// After the app's logic (once it has opened what came in): the parent's region and tinted
    /// mask, so one marked on a document the same messages opened lands on that document.
    pub fn mark(&self, app: &mut VectorcraftApp) {
        match self.region.borrow_mut().take() {
            Some(protocol::RegionMessage::Set { image, rect, overlay, editable }) => {
                if let Err(error) = vectorcraft_ui_egui::host_region::set_region(app, image, rect, overlay.as_deref(), editable) {
                    self.post_failed(&error);
                }
            }
            Some(protocol::RegionMessage::Clear) => vectorcraft_ui_egui::host_region::clear_region(app),
            None => {}
        }
        match self.masks.borrow_mut().take() {
            Some(protocol::MasksMessage::Show { image }) => {
                if let Err(error) = vectorcraft_ui_egui::host_region::set_masks(app, image) {
                    self.post_failed(&error);
                }
            }
            Some(protocol::MasksMessage::Clear) => vectorcraft_ui_egui::host_region::clear_masks(app),
            None => {}
        }
    }

    /// After each pass: the saves posted in it, so a close waiting for the parent to store a
    /// document waits for the last save of that document (the one the close made, or a later Save).
    pub fn follow_saves(&self, app: &mut VectorcraftApp) {
        let posted = std::mem::take(&mut *self.posted.borrow_mut());
        vectorcraft_ui_egui::unsaved::host_exchange(app, posted, []);
    }

    /// After each frame: tell the parent the user clicked the empty window's link.
    pub fn report_link(&self, app: &mut VectorcraftApp) {
        if std::mem::take(&mut app.ui.host_empty_link_clicked) {
            self.send(&[("type", "vectorcraft:emptyLink".into())]);
        }
    }

    /// After each frame: tell the parent which of its task bar actions were clicked, each with the
    /// objects selected when it was (`vectorcraft:taskBarAction`).
    pub fn report_task_bar(&self, app: &mut VectorcraftApp) {
        for (id, selected) in std::mem::take(&mut app.ui.host_task_bar_clicked) {
            let ids = js_sys::Array::new();
            for node in selected {
                // A JavaScript number holds the id exactly: ids never come near 2^53.
                ids.push(&JsValue::from_f64(node.0 as f64));
            }
            self.send(&[("type", "vectorcraft:taskBarAction".into()), ("id", id.into()), ("selection", ids.into())]);
        }
    }

    /// After each frame: tell the parent what was done in its panels: each click, with the objects
    /// selected when it was, and each change (`vectorcraft:panelEvent`).
    pub fn report_panels(&self, app: &mut VectorcraftApp) {
        use vectorcraft_ui_egui::host_panels::HostPanelEvent;
        for event in std::mem::take(&mut app.ui.host_panels.events) {
            match event {
                HostPanelEvent::Click { panel, id, selection } => {
                    let ids = js_sys::Array::new();
                    for node in selection {
                        ids.push(&JsValue::from_f64(node.0 as f64));
                    }
                    self.send(&[
                        ("type", "vectorcraft:panelEvent".into()),
                        ("panel", panel.into()),
                        ("id", id.into()),
                        ("kind", "click".into()),
                        ("selection", ids.into()),
                    ]);
                }
                HostPanelEvent::Change { panel, id, value } => {
                    let value = match value {
                        serde_json::Value::Bool(b) => JsValue::from_bool(b),
                        serde_json::Value::String(s) => JsValue::from_str(&s),
                        _ => JsValue::NULL,
                    };
                    self.send(&[
                        ("type", "vectorcraft:panelEvent".into()),
                        ("panel", panel.into()),
                        ("id", id.into()),
                        ("kind", "change".into()),
                        ("value", value),
                    ]);
                }
            }
        }
    }

    /// After each frame: tell the parent where the user let its region's box go
    /// (`vectorcraft:regionChanged`).
    pub fn report_region(&self, app: &mut VectorcraftApp) {
        for (image, [left, top, right, bottom]) in std::mem::take(&mut app.ui.host_region.changed) {
            let Some(rect) = message(&[("left", left.into()), ("top", top.into()), ("right", right.into()), ("bottom", bottom.into())]) else {
                continue;
            };
            self.send(&[("type", "vectorcraft:regionChanged".into()), ("image", JsValue::from_f64(image.0 as f64)), ("rect", rect.into())]);
        }
    }

    /// After each frame: tell the parent when the selected objects change, the active document's
    /// (none while no document is open), the first time after the first frame; another document
    /// in front is another selection, though its ids are the same.
    pub fn report_selection(&self, app: &VectorcraftApp) {
        let mut reported = self.selection.borrow_mut();
        let doc = app.session.active().map(|st| st.uid);
        if let Some(now) = protocol::selection_changed(&mut reported, &self.selection_doc, doc, app.selected_ids()) {
            let ids = js_sys::Array::new();
            for id in now {
                ids.push(&JsValue::from_f64(*id as f64));
            }
            self.send(&[("type", "vectorcraft:selection".into()), ("ids", ids.into())]);
        }
    }

    /// After each frame: tell the parent when unsaved changes appear or go away.
    pub fn report_dirty(&self, app: &VectorcraftApp) {
        let dirty = app.session.documents().iter().any(|d| d.is_dirty());
        if self.reported.get() != Some(dirty) && self.send(&[("type", "vectorcraft:dirty".into()), ("dirty", dirty.into())]) {
            self.reported.set(Some(dirty));
        }
    }

    fn post_save(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let id = self.last_save.get().saturating_add(1);
        let buffer = js_sys::Uint8Array::from(bytes).buffer();
        // A JavaScript number holds the id exactly: ids never come near 2^53.
        let message = message(&[
            ("type", "vectorcraft:save".into()),
            ("id", JsValue::from_f64(id as f64)),
            ("name", name.into()),
            ("bytes", buffer.clone().into()),
        ])
        .ok_or_else(|| "couldn't build the message".to_string())?;
        self.parent
            .post_message_with_transfer(&message, &self.origin, &js_sys::Array::of1(&buffer))
            .map_err(|e| e.as_string().unwrap_or_else(|| format!("{e:?}")))?;
        self.last_save.set(id);
        // The document whose own save (Save, Save As) this is, none for a copy or an export.
        let doc = vectorcraft_ui_egui::unsaved::saving_document();
        self.posted.borrow_mut().push(vectorcraft_ui_egui::unsaved::PostedSave { id, name: name.to_string(), doc });
        Ok(())
    }

    /// Hear files from the parent: they go to the open inbox, which outlives graphics restarts.
    /// `wake` asks the current runner for a frame. A `vectorcraft:open`, `vectorcraft:configure` or
    /// `vectorcraft:saved` that can't be read is answered with `vectorcraft:failed`; every other
    /// message is ignored (`protocol::accepts`).
    pub fn listen(&self, inbox: Inbox, wake: impl Fn() + 'static) {
        let bridge = self.clone();
        let on_message = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
            let from_parent = event.source().is_some_and(|s| js_sys::Object::is(&s, &bridge.parent));
            let data = event.data();
            if !protocol::accepts(&bridge.origin, &event.origin(), from_parent, string(&data, "type").as_deref()) {
                return;
            }
            if string(&data, "type").as_deref() == Some("vectorcraft:configure") {
                let fields = protocol::ConfigureFields {
                    hide: strings(&data, "hide"),
                    hide_menus: strings(&data, "hideMenus"),
                    hide_mark: boolean(&data, "hideMark"),
                    empty_message: field(&data, "emptyMessage"),
                    empty_link: field(&data, "emptyLink"),
                    save_on_close: boolean(&data, "saveOnClose"),
                    save_recovered_in_place: boolean(&data, "saveRecoveredInPlace"),
                };
                match protocol::configure(fields) {
                    Ok(configure) => {
                        *bridge.configured.borrow_mut() = Some(configure);
                        wake();
                    }
                    Err(error) => {
                        log::warn!("refused the page's configuration: {error}");
                        bridge.post_failed(&error);
                    }
                }
                return;
            }
            if string(&data, "type").as_deref() == Some("vectorcraft:fonts") {
                match protocol::fonts(font_indexes(&data)) {
                    Ok(list) => {
                        if bridge.fonts.borrow_mut().heard(list) {
                            bridge.post_failed(protocol::FONTS_REPLACED);
                        }
                        wake();
                    }
                    Err(error) => {
                        log::warn!("refused the page's fonts: {error}");
                        bridge.post_failed(&error);
                    }
                }
                return;
            }
            if string(&data, "type").as_deref() == Some("vectorcraft:masks") {
                match protocol::masks(boolean(&data, "clear"), number(&data, "image")) {
                    Ok(message) => {
                        *bridge.masks.borrow_mut() = Some(message);
                        wake();
                    }
                    Err(error) => {
                        log::warn!("refused the page's masks: {error}");
                        bridge.post_failed(&error);
                    }
                }
                return;
            }
            if string(&data, "type").as_deref() == Some("vectorcraft:region") {
                let rect = js_sys::Reflect::get(&data, &JsValue::from_str("rect")).ok().filter(|r| r.is_object());
                let fields = protocol::RegionFields {
                    clear: boolean(&data, "clear"),
                    image: number(&data, "image"),
                    rect: rect.map(|r| [number(&r, "left"), number(&r, "top"), number(&r, "right"), number(&r, "bottom")]),
                    overlay: match js_sys::Reflect::get(&data, &JsValue::from_str("overlay")) {
                        Ok(v) if v.is_undefined() || v.is_null() => protocol::Field::Absent,
                        // One past the most is refused without copying it into the app.
                        Ok(v) if byte_length(&v).is_some_and(|n| n > protocol::MAX_OVERLAY_BYTES) => protocol::Field::Wrong,
                        Ok(v) => buffer(&v).map_or(protocol::Field::Wrong, protocol::Field::Given),
                        Err(_) => protocol::Field::Wrong,
                    },
                    editable: boolean(&data, "editable"),
                };
                match protocol::region(fields) {
                    Ok(message) => {
                        *bridge.region.borrow_mut() = Some(message);
                        wake();
                    }
                    Err(error) => {
                        log::warn!("refused the page's region: {error}");
                        bridge.post_failed(&error);
                    }
                }
                return;
            }
            if string(&data, "type").as_deref() == Some("vectorcraft:panel") {
                // Its items nest: read as JSON, the rules in `protocol::panel`.
                let json = js_sys::JSON::stringify(&data).ok().and_then(|s| s.as_string()).and_then(|s| serde_json::from_str(&s).ok());
                match json.ok_or_else(|| "vectorcraft:panel is a plain object".to_string()).and_then(|v| protocol::panel(&v)) {
                    Ok(message) => {
                        bridge.panels.borrow_mut().push(message);
                        wake();
                    }
                    Err(error) => {
                        log::warn!("refused the page's panel: {error}");
                        bridge.post_failed(&error);
                    }
                }
                return;
            }
            if string(&data, "type").as_deref() == Some("vectorcraft:taskBar") {
                match protocol::task_bar(actions(&data)) {
                    Ok(actions) => {
                        *bridge.task_bar.borrow_mut() = Some(actions);
                        wake();
                    }
                    Err(error) => {
                        log::warn!("refused the page's task bar actions: {error}");
                        bridge.post_failed(&error);
                    }
                }
                return;
            }
            if string(&data, "type").as_deref() == Some("vectorcraft:recoveryEntries") {
                let Some(store) = &bridge.recovery else {
                    bridge.post_failed("vectorcraft:recoveryEntries needs Data Recovery kept by the page (`&recovery=parent`)");
                    return;
                };
                match protocol::recovery_entries(entries(&data)) {
                    Ok(entries) => {
                        store.give(entries);
                        bridge.offer.set(true);
                        wake();
                    }
                    Err(error) => {
                        log::warn!("refused the page's recovery entries: {error}");
                        bridge.post_failed(&error);
                    }
                }
                return;
            }
            if string(&data, "type").as_deref() == Some("vectorcraft:saved") {
                match protocol::saved(number(&data, "id"), field(&data, "name"), boolean(&data, "ok"), field(&data, "error")) {
                    Ok(saved) => {
                        bridge.answers.borrow_mut().push(saved);
                        wake();
                    }
                    Err(error) => {
                        log::warn!("refused the page's answer to a save: {error}");
                        bridge.post_failed(&error);
                    }
                }
                return;
            }
            match protocol::open(string(&data, "name"), bytes(&data), field(&data, "title")) {
                Ok(open) => {
                    let arrival = OpenArrival::hosted(open.name, open.bytes, open.title);
                    inbox.lock().unwrap_or_else(|e| e.into_inner()).push(arrival);
                    wake();
                }
                Err(error) => {
                    log::warn!("refused a file from the page: {error}");
                    bridge.post_failed(&error);
                }
            }
        });
        if self.window.add_event_listener_with_callback("message", on_message.as_ref().unchecked_ref()).is_ok() {
            // The listener lives as long as the page.
            on_message.forget();
        }
    }

    /// Post a message to the parent; false if it couldn't be sent.
    fn send(&self, fields: &[(&str, JsValue)]) -> bool {
        message(fields).is_some_and(|m| self.parent.post_message(&m, &self.origin).is_ok())
    }
}

fn message(fields: &[(&str, JsValue)]) -> Option<js_sys::Object> {
    let m = js_sys::Object::new();
    for (key, value) in fields {
        js_sys::Reflect::set(&m, &JsValue::from_str(key), value).ok()?;
    }
    Some(m)
}

fn string(data: &JsValue, key: &str) -> Option<String> {
    js_sys::Reflect::get(data, &JsValue::from_str(key)).ok()?.as_string()
}

/// A string field: left out (or `null`), a string, or something else.
fn field(data: &JsValue, key: &str) -> protocol::Field<String> {
    match js_sys::Reflect::get(data, &JsValue::from_str(key)) {
        Ok(v) if v.is_undefined() || v.is_null() => protocol::Field::Absent,
        Ok(v) => v.as_string().map_or(protocol::Field::Wrong, protocol::Field::Given),
        Err(_) => protocol::Field::Wrong,
    }
}

/// A number field: left out (or `null`), a number, or something else.
fn number(data: &JsValue, key: &str) -> protocol::Field<f64> {
    match js_sys::Reflect::get(data, &JsValue::from_str(key)) {
        Ok(v) if v.is_undefined() || v.is_null() => protocol::Field::Absent,
        Ok(v) => v.as_f64().map_or(protocol::Field::Wrong, protocol::Field::Given),
        Err(_) => protocol::Field::Wrong,
    }
}

/// A boolean field: left out (or `null`), a boolean, or something else.
fn boolean(data: &JsValue, key: &str) -> protocol::Field<bool> {
    match js_sys::Reflect::get(data, &JsValue::from_str(key)) {
        Ok(v) if v.is_undefined() || v.is_null() => protocol::Field::Absent,
        Ok(v) => v.as_bool().map_or(protocol::Field::Wrong, protocol::Field::Given),
        Err(_) => protocol::Field::Wrong,
    }
}

/// An array-of-strings field: left out (or `null`), such an array (of at most
/// `protocol::MAX_HIDDEN` + 1 read, so a huge one is refused without copying it), or something else.
fn strings(data: &JsValue, key: &str) -> protocol::Field<Vec<String>> {
    let Ok(v) = js_sys::Reflect::get(data, &JsValue::from_str(key)) else { return protocol::Field::Wrong };
    if v.is_undefined() || v.is_null() {
        return protocol::Field::Absent;
    }
    if !js_sys::Array::is_array(&v) {
        return protocol::Field::Wrong;
    }
    let array = js_sys::Array::from(&v);
    let mut out = Vec::new();
    for item in array.iter().take(protocol::MAX_HIDDEN + 1) {
        let Some(s) = item.as_string() else { return protocol::Field::Wrong };
        out.push(s);
    }
    protocol::Field::Given(out)
}

/// Post a change to Data Recovery's entries to the parent (`ParentStore`'s post): from the
/// window itself, since the store holds no browser objects.
pub fn post_recovery(change: Change) -> Result<(), String> {
    let js = |e: JsValue| e.as_string().unwrap_or_else(|| format!("{e:?}"));
    let window = web_sys::window().ok_or("no window")?;
    let parent = window.parent().map_err(js)?.ok_or("no parent page")?;
    let origin = window.location().origin().map_err(js)?;
    match change {
        Change::Write { name, bytes } => {
            let buffer = js_sys::Uint8Array::from(bytes).buffer();
            let m = message(&[("type", "vectorcraft:recoveryWrite".into()), ("name", name.into()), ("bytes", buffer.clone().into())])
                .ok_or("couldn't build the message")?;
            parent.post_message_with_transfer(&m, &origin, &js_sys::Array::of1(&buffer)).map_err(js)
        }
        Change::Remove { name } => {
            let m = message(&[("type", "vectorcraft:recoveryRemove".into()), ("name", name.into())]).ok_or("couldn't build the message")?;
            parent.post_message(&m, &origin).map_err(js)
        }
    }
}

/// A `vectorcraft:recoveryEntries`' `entries`: each `{ name, bytes }` as far as it reads (`None`:
/// not an array, or one too long to read: `protocol::recovery_entries` refuses it).
fn entries(data: &JsValue) -> Option<Vec<protocol::EntryFields>> {
    let v = js_sys::Reflect::get(data, &JsValue::from_str("entries")).ok()?;
    if !js_sys::Array::is_array(&v) {
        return None;
    }
    let array = js_sys::Array::from(&v);
    if array.length() as usize > protocol::MAX_RECOVERY_ENTRIES {
        return None;
    }
    Some(array.iter().map(|e| (string(&e, "name"), bytes(&e))).collect())
}

/// A `vectorcraft:taskBar`'s `actions`: each action's fields as far as they read (`None`: not an
/// array, or one too long to read: `protocol::task_bar` refuses it).
fn actions(data: &JsValue) -> Option<Vec<protocol::TaskBarActionFields>> {
    let v = js_sys::Reflect::get(data, &JsValue::from_str("actions")).ok()?;
    if !js_sys::Array::is_array(&v) {
        return None;
    }
    let array = js_sys::Array::from(&v);
    if array.length() as usize > protocol::MAX_TASK_BAR_ACTIONS {
        return None;
    }
    Some(
        array
            .iter()
            .map(|a| protocol::TaskBarActionFields {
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

/// `bytes` as an `ArrayBuffer` or `Uint8Array`.
fn bytes(data: &JsValue) -> Option<Vec<u8>> {
    buffer(&js_sys::Reflect::get(data, &JsValue::from_str("bytes")).ok()?)
}

/// A `vectorcraft:fonts`'s `indexes`: how many entries it has and each one's fields (`None` when it
/// is no array). Past [`protocol::MAX_FONT_INDEXES`] no entry is read, and bytes past
/// [`protocol::MAX_FONT_INDEX_BYTES`] are not copied into the app.
fn font_indexes(data: &JsValue) -> Option<(usize, Vec<protocol::FontIndexFields>)> {
    let list = js_sys::Reflect::get(data, &JsValue::from_str("indexes")).ok()?.dyn_into::<js_sys::Array>().ok()?;
    let count = list.length() as usize;
    if count > protocol::MAX_FONT_INDEXES {
        return Some((count, vec![]));
    }
    let entries = list
        .iter()
        .map(|entry| protocol::FontIndexFields {
            not_object: !entry.is_object(),
            bytes: match js_sys::Reflect::get(&entry, &JsValue::from_str("bytes")) {
                Ok(v) if v.is_undefined() || v.is_null() => protocol::Field::Absent,
                Ok(v) if byte_length(&v).is_some_and(|n| n > protocol::MAX_FONT_INDEX_BYTES) => protocol::Field::Wrong,
                Ok(v) => buffer(&v).map_or(protocol::Field::Wrong, protocol::Field::Given),
                Err(_) => protocol::Field::Wrong,
            },
            url: field(&entry, "url"),
            sha256: field(&entry, "sha256"),
        })
        .collect();
    Some((count, entries))
}

/// A value's length in bytes when it is an `ArrayBuffer` or `Uint8Array`, read without copying it.
fn byte_length(bytes: &JsValue) -> Option<usize> {
    if let Some(array) = bytes.dyn_ref::<js_sys::Uint8Array>() {
        Some(array.byte_length() as usize)
    } else {
        bytes.dyn_ref::<js_sys::ArrayBuffer>().map(|b| b.byte_length() as usize)
    }
}

/// A value's bytes when it is an `ArrayBuffer` or `Uint8Array`.
fn buffer(bytes: &JsValue) -> Option<Vec<u8>> {
    if let Some(array) = bytes.dyn_ref::<js_sys::Uint8Array>() {
        Some(array.to_vec())
    } else if bytes.is_instance_of::<js_sys::ArrayBuffer>() {
        Some(js_sys::Uint8Array::new(bytes).to_vec())
    } else {
        None
    }
}
