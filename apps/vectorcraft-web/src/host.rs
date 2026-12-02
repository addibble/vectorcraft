//! Host modes: a page that runs VectorCraft (in an `<iframe>`, or in its own document) opens files
//! in it and stores what it saves instead of the browser downloading them. The messages and the
//! two transports are `craft-web-host`'s (storytold/craft-libs#358), the contract every Craft app's
//! web build speaks, with the `vectorcraft:` prefix; this module is VectorCraft's part of it. The
//! protocol for page authors is `docs/web-embed.md`.
//!
//! - `?host=parent` (an `<iframe>`) talks to the same-origin parent over `postMessage`;
//!   `data-host="page"` on the canvas (the page's own document) uses `CustomEvent`s on the canvas.
//!   With no parent, or a parent on another origin, there is no bridge: the normal app, with
//!   downloads.
//! - `vectorcraft:ready` once the app runs: send a file now. VectorCraft reads bytes, so it says
//!   `file: false`.
//! - `vectorcraft:open` (from the host) opens the file as `window.vectorcraft.openFile` does: as the
//!   page's script, so what needs the person (installing a plug-in) still waits for them. One with
//!   no name, over [`MAX_OPEN_BYTES`], or passed as a `File` rather than `bytes` is refused with
//!   `vectorcraft:failed` before it is copied, and so is one the app hasn't the memory to copy or
//!   whose bytes it couldn't read (`craft_web_host`'s `FileData::bytes`). An `ArrayBuffer` the
//!   page had already transferred away isn't heard at all.
//! - `vectorcraft:save` (to the host) carries every file VectorCraft would otherwise download
//!   (Save, Save As, exports), each under its own name; a save is done once it is posted. The
//!   shell's downloads and the file service's page saves (`BrowserFiles::page_saves`) both send it
//!   through `web::page_save`, where the page's own `window.vectorcraft.captureDownloads(true)`
//!   still takes them first.
//! - `vectorcraft:dirty` whenever unsaved changes appear or go away; `vectorcraft:failed` when the
//!   app couldn't start or gave up on its graphics, or a message from the host was refused.
//!   A refusal's `error` begins with the refused message's `type`; the listener is up from the
//!   start, so one may come before `ready`.
//!
//! VectorCraft adds to the contract what a host that stores the app's files needs (`channel`
//! carries it on the same transport, `protocol` holds its rules):
//!
//! - `vectorcraft:open`'s optional `title`: what the document's tab shows in place of `name`. The
//!   file opens under the host's name for it, which is its path ([`OpenArrival::hosted`]).
//! - Every `vectorcraft:save` carries an `id` (a decimal string). A host that answers
//!   `vectorcraft:saved {id}` says it stored the file, and `ok: false` with an `error` that it
//!   couldn't. With `saveOnClose` (below), closing a modified document saves it and closes it
//!   only on that answer (`vectorcraft_ui_egui::unsaved::host_saved`).
//! - `vectorcraft:configure` (from the host): `{ hide, hideMenus, hideMark, emptyMessage,
//!   emptyLink, saveOnClose, saveRecoveredInPlace }`: the commands, menus and brand mark the user
//!   isn't offered, the empty window's message and link, and how saving works for the host. Each
//!   message replaces the last whole.
//! - `vectorcraft:emptyLink` (to the host): the user clicked the empty window's link.
//! - With `&recovery=parent`, Data Recovery keeps its copies with the host (`parent_store`):
//!   `vectorcraft:recoveryWrite {name, bytes}` and `vectorcraft:recoveryRemove {name}` to the
//!   host, and `vectorcraft:recoveryEntries {entries}` from it, giving the entries it keeps.
//! - `vectorcraft:taskBar` (from the host, host-only): `{ actions: [{ id, label, icon?, when,
//!   linked?, enabled? }] }`, the page's own buttons on the Contextual Task Bar for the selections
//!   `when` names (`image`, `clipGroup`), replacing the last list whole (`protocol::task_bar`).
//! - `vectorcraft:panel` (from the host, host-only): `{ id, title, anchor, content }`, a panel the
//!   page fills (a popover from its task bar action, or a docked `host:<id>` panel), or `{ id,
//!   close: true }` (`protocol::panel`, `vectorcraft_ui_egui::host_panels`).
//! - `vectorcraft:panelEvent` (to the host): `{ panel, id, kind, selection | value }`, a click or a
//!   change in one of the page's panels.
//! - `vectorcraft:region` (from the host, host-only): `{ image, rect, overlay?, editable? }`, a box
//!   (and a picture over the image) on one image, or `{ clear: true }` (`protocol::region`,
//!   `vectorcraft_ui_egui::host_region`).
//! - `vectorcraft:regionChanged` (to the host): `{ image, rect }`, where the user let the box go.
//! - `vectorcraft:masks` (from the host, host-only): `{ image }`, that image's opacity mask shown as
//!   two tints (its white art red, the rest green), or `{ clear: true }` (`protocol::masks`,
//!   `vectorcraft_ui_egui::host_region`).
//! - `vectorcraft:taskBarAction` (to the host): `{ id, selection }`, one of the page's actions
//!   clicked, with the objects selected when it was.
//! - `vectorcraft:selection` (to the host): `{ ids }` whenever the selected objects change.

/// The app id in the host messages (`vectorcraft:ready`).
#[cfg(target_arch = "wasm32")]
const APP: &str = "vectorcraft";

/// The largest file taken from the host page, refused before it is copied into the app's memory.
pub(crate) const MAX_OPEN_BYTES: usize = 512 << 20;

/// Why a file the host sent wasn't opened.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Refusal {
    /// Sent as a `File` or `Blob`, which VectorCraft doesn't read.
    NotBytes,
    /// Longer than [`MAX_OPEN_BYTES`]: `size` bytes.
    TooLarge { size: f64 },
    /// The app's memory can't hold its `size` bytes.
    NoMemory { size: usize },
    /// Its bytes couldn't be read: a view whose buffer was transferred away or shrank past it.
    Unreadable,
}

/// What the host is told when `name` wasn't opened. It starts with fixed text: a file name may
/// start `fonts:`, which the host contract keeps for a refused font list.
pub(crate) fn refused_text(name: &str, why: Refusal) -> String {
    let why = match why {
        Refusal::NotBytes => "VectorCraft opens a file sent as `bytes`, not as `file`".to_string(),
        Refusal::TooLarge { size } => format!("its {size} bytes are over the {} MiB a host can open", MAX_OPEN_BYTES >> 20),
        Refusal::NoMemory { size } => format!("VectorCraft hasn't the memory for its {size} bytes"),
        Refusal::Unreadable => "VectorCraft couldn't read its `bytes`".to_string(),
    };
    format!("vectorcraft:open {name}: {why}")
}

#[cfg(target_arch = "wasm32")]
pub(crate) use bridge::{Bridge, page_save, post_recovery};

#[cfg(target_arch = "wasm32")]
mod bridge {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::rc::Rc;
    use std::sync::Arc;

    use craft_web_host::web::{BytesRefused, FileData, Host, Message};
    use craft_web_host::{Mode, cleaned_name, file_name};
    use vectorcraft_ui_egui::unsaved::{HostAnswer, PostedSave};
    use vectorcraft_ui_egui::{HostTaskBarAction, OpenArrival, VectorcraftApp};
    use wasm_bindgen::JsValue;

    use super::{MAX_OPEN_BYTES, Refusal, refused_text};
    use crate::channel::{Channel, string};
    use crate::parent_store::{Change, ParentStore};
    use crate::protocol::{self, Field};
    use crate::web::Inbox;

    /// The saves whose answers are waited for, at most: the oldest are forgotten, and an answer
    /// to one of them changes nothing.
    const MAX_SENT: usize = 1_024;
    /// The opens whose `title` is waiting for the open itself, at most.
    const MAX_TITLES: usize = 256;

    thread_local! {
        /// The connected bridge, for the services that are plain functions: the saves
        /// ([`page_save`]) and Data Recovery's writes ([`post_recovery`]).
        static ACTIVE: RefCell<Option<Bridge>> = const { RefCell::new(None) };
    }

    /// What the host said about the open that `Host` delivers next under this name: its `title`, or
    /// that the open was refused for it and is not to be opened.
    struct Titled {
        name: String,
        title: Result<Option<String>, ()>,
    }

    /// What the bridge holds between a message and the frame that applies it.
    #[derive(Default)]
    struct State {
        /// The last `vectorcraft:configure` heard, until the next frame applies it.
        configured: RefCell<Option<protocol::Configure>>,
        /// The last save's `id` (the first is 1).
        last_save: Cell<u64>,
        /// The saves posted since the app last heard of them, each with its id, name and the
        /// document it saved ([`Bridge::follow_saves`]).
        posted: RefCell<Vec<PostedSave>>,
        /// The saves posted whose answer hasn't come: id and name.
        sent: RefCell<VecDeque<(u64, String)>>,
        /// The `vectorcraft:saved` answers heard, until the next frame applies them.
        answers: RefCell<Vec<HostAnswer>>,
        /// The `title`s of the opens heard, in order, for the opens `Host` delivers.
        titles: RefCell<VecDeque<Titled>>,
        /// Data Recovery's store when the host keeps the copies (`&recovery=parent`).
        recovery: RefCell<Option<Arc<ParentStore>>>,
        /// The host gave recovery entries the app hasn't offered yet.
        offer: Cell<bool>,
        /// The last `vectorcraft:taskBar` heard, until the next frame applies it.
        task_bar: RefCell<Option<Vec<HostTaskBarAction>>>,
        /// The last `vectorcraft:region` heard, until the next frame applies it.
        region: RefCell<Option<protocol::RegionMessage>>,
        /// The last `vectorcraft:masks` heard, until the next frame applies it.
        masks: RefCell<Option<protocol::MasksMessage>>,
        /// The `vectorcraft:panel` messages heard, until the next frame applies them in order.
        panels: RefCell<Vec<protocol::PanelMessage>>,
        /// The document in front when the selection was last reported: the same ids in another
        /// document are another selection.
        selection_doc: Cell<Option<u64>>,
        /// The selection last reported to the host (`vectorcraft:selection`).
        selection: RefCell<protocol::Reported<Vec<u64>>>,
    }

    /// The page hosting VectorCraft, kept across graphics restarts.
    #[derive(Clone)]
    pub(crate) struct Bridge {
        /// Made again on the new canvas after a graphics restart, in page mode ([`Self::move_to`]).
        host: Rc<RefCell<Host>>,
        /// VectorCraft's own messages, on the same transport ([`Channel`]).
        channel: Rc<RefCell<Channel>>,
        /// Where the host's files go: the page script's inbox.
        inbox: Inbox,
        /// The current runner's context, woken when a message arrives (a restart makes a new one).
        ctx: Rc<RefCell<Option<egui::Context>>>,
        state: Rc<State>,
    }

    impl Bridge {
        /// The bridge for this page, hearing the host's files into `inbox`, or `None` when
        /// VectorCraft isn't hosted ([`Host::connect`]).
        pub(crate) fn connect(canvas: &web_sys::HtmlCanvasElement, inbox: Inbox) -> Option<Self> {
            let host = Host::connect(super::APP, canvas)?;
            let channel = Channel::connect(host.mode(), canvas)?;
            let bridge =
                Self { host: Rc::new(RefCell::new(host)), channel: Rc::new(RefCell::new(channel)), inbox, ctx: Rc::default(), state: Rc::default() };
            bridge.listen();
            ACTIVE.with(|active| *active.borrow_mut() = Some(bridge.clone()));
            Some(bridge)
        }

        /// Data Recovery keeps its copies with the host in `store`, which takes the entries it gives.
        pub(crate) fn keep_recovery(&self, store: Arc<ParentStore>) {
            *self.state.recovery.borrow_mut() = Some(store);
        }

        fn host(&self) -> Host {
            self.host.borrow().clone()
        }

        fn channel(&self) -> Channel {
            self.channel.borrow().clone()
        }

        fn listen(&self) {
            // VectorCraft's messages first: its read of `open` (the `title`) comes before the
            // contract's, which opens the file, since both hear the same event in this order.
            let bridge = self.clone();
            self.channel().listen(&["open", "configure", "saved", "recoveryEntries", "taskBar", "panel", "region", "masks"], move |kind, data| {
                bridge.hear(kind, data)
            });
            let bridge = self.clone();
            self.host().listen(move |message| match message {
                Message::Open { name, data } => bridge.open(name.as_deref(), &data),
                Message::AttachPdf { name, .. } => {
                    bridge.refuse(&format!("vectorcraft:attach-pdf {name}: VectorCraft opens a PDF with vectorcraft:open; it attaches no pages"))
                }
                // `host` (what the host supports) changes nothing, and the app hands nothing off.
                // `saved` is read with its `ok` and `error` (`hear`).
                Message::Host { .. } | Message::Fonts { .. } | Message::Saved { .. } | Message::HandoffDone { .. } => {}
            });
        }

        /// After a graphics restart the app runs on a new canvas (the old one's context is gone):
        /// in page mode, where the host's messages are events on the canvas, the bridge moves to it.
        pub(crate) fn move_to(&self, canvas: &web_sys::HtmlCanvasElement) {
            if self.host().mode() != Mode::Page {
                return;
            }
            let (Some(host), Some(channel)) = (Host::connect(super::APP, canvas), Channel::connect(Mode::Page, canvas)) else {
                log::warn!("vectorcraft-web: the new canvas isn't hosted (no data-host=\"page\"): the host page no longer hears the app");
                return;
            };
            *self.host.borrow_mut() = host;
            *self.channel.borrow_mut() = channel;
            self.listen();
        }

        /// A message of VectorCraft's own, or the extra fields of the contract's `open` and `saved`.
        fn hear(&self, kind: &'static str, data: &JsValue) {
            let heard = match kind {
                "open" => self.hear_open(data),
                "configure" => self.hear_configure(data),
                "saved" => self.hear_saved(data),
                "taskBar" => self.hear_task_bar(data),
                "panel" => self.hear_panel(data),
                "region" => self.hear_region(data),
                "masks" => self.hear_masks(data),
                _ => self.hear_recovery_entries(data),
            };
            match heard {
                Ok(()) => self.wake(),
                Err(error) => self.refuse(&error),
            }
        }

        /// An `open`'s `title`, kept for the open `Host` delivers after this ([`Self::open`]). One
        /// that `Host` won't deliver (no usable name, no bytes) leaves its entry for the next open
        /// of that name to drop.
        fn hear_open(&self, data: &JsValue) -> Result<(), String> {
            let Some(name) = cleaned_name(string(data, "name").as_deref()) else { return Ok(()) };
            let given = |key: &str| js_sys::Reflect::get(data, &JsValue::from_str(key)).is_ok_and(|v| !v.is_undefined() && !v.is_null());
            if !(given("bytes") || given("file")) {
                return Ok(());
            }
            let title = protocol::title(field(data, "title")).map_err(|e| format!("vectorcraft:open {name}: {e}"));
            let mut titles = self.state.titles.borrow_mut();
            if titles.len() >= MAX_TITLES {
                titles.pop_front();
            }
            titles.push_back(Titled { name, title: title.clone().map_err(|_| ()) });
            title.map(|_| ())
        }

        fn hear_configure(&self, data: &JsValue) -> Result<(), String> {
            let fields = protocol::ConfigureFields {
                hide: strings(data, "hide"),
                hide_menus: strings(data, "hideMenus"),
                hide_mark: boolean(data, "hideMark"),
                empty_message: field(data, "emptyMessage"),
                empty_link: field(data, "emptyLink"),
                save_on_close: boolean(data, "saveOnClose"),
                save_recovered_in_place: boolean(data, "saveRecoveredInPlace"),
            };
            *self.state.configured.borrow_mut() = Some(protocol::configure(fields)?);
            Ok(())
        }

        fn hear_saved(&self, data: &JsValue) -> Result<(), String> {
            let id = match js_sys::Reflect::get(data, &JsValue::from_str("id")) {
                Ok(v) => match (v.as_f64(), v.as_string()) {
                    (Some(n), _) => Field::Given(n),
                    (None, Some(s)) => protocol::save_id(&s).map_or(Field::Wrong, Field::Given),
                    (None, None) if v.is_undefined() || v.is_null() => Field::Absent,
                    (None, None) => Field::Wrong,
                },
                Err(_) => Field::Wrong,
            };
            let saved = protocol::saved(id, boolean(data, "ok"), field(data, "error"))?;
            // The save it answers, by id: an answer to none the app made changes nothing.
            let mut sent = self.state.sent.borrow_mut();
            if let Some(at) = sent.iter().position(|(id, _)| *id == saved.id) {
                let name = sent.remove(at).map(|(_, name)| name).unwrap_or_default();
                self.state.answers.borrow_mut().push(HostAnswer { id: saved.id, name, ok: saved.ok, error: saved.error });
            }
            Ok(())
        }

        fn hear_task_bar(&self, data: &JsValue) -> Result<(), String> {
            *self.state.task_bar.borrow_mut() = Some(protocol::task_bar(actions(data))?);
            Ok(())
        }

        fn hear_panel(&self, data: &JsValue) -> Result<(), String> {
            // Its items nest: read as JSON, the rules in `protocol::panel`.
            let json = js_sys::JSON::stringify(data).ok().and_then(|s| s.as_string()).and_then(|s| serde_json::from_str(&s).ok());
            let message = json.ok_or_else(|| "vectorcraft:panel is a plain object".to_string()).and_then(|v| protocol::panel(&v))?;
            self.state.panels.borrow_mut().push(message);
            Ok(())
        }

        fn hear_region(&self, data: &JsValue) -> Result<(), String> {
            let rect = js_sys::Reflect::get(data, &JsValue::from_str("rect")).ok().filter(|r| r.is_object());
            let fields = protocol::RegionFields {
                clear: boolean(data, "clear"),
                image: number(data, "image"),
                rect: rect.map(|r| [number(&r, "left"), number(&r, "top"), number(&r, "right"), number(&r, "bottom")]),
                overlay: match js_sys::Reflect::get(data, &JsValue::from_str("overlay")) {
                    Ok(v) if v.is_undefined() || v.is_null() => Field::Absent,
                    // One past the most is refused without copying it into the app.
                    Ok(v) if byte_length(&v).is_some_and(|n| n > protocol::MAX_OVERLAY_BYTES) => Field::Wrong,
                    Ok(v) => buffer(&v).map_or(Field::Wrong, Field::Given),
                    Err(_) => Field::Wrong,
                },
                editable: boolean(data, "editable"),
            };
            *self.state.region.borrow_mut() = Some(protocol::region(fields)?);
            Ok(())
        }

        fn hear_masks(&self, data: &JsValue) -> Result<(), String> {
            *self.state.masks.borrow_mut() = Some(protocol::masks(boolean(data, "clear"), number(data, "image"))?);
            Ok(())
        }

        fn hear_recovery_entries(&self, data: &JsValue) -> Result<(), String> {
            let Some(store) = self.state.recovery.borrow().clone() else {
                return Err("vectorcraft:recoveryEntries needs Data Recovery kept by the page (`&recovery=parent`)".to_string());
            };
            let entries = protocol::recovery_entries(entries(data))?;
            store.give(entries);
            self.state.offer.set(true);
            Ok(())
        }

        /// The contract's `open`: the file goes to the inbox as the page script's does, with the
        /// title its `vectorcraft:open` gave ([`Self::hear_open`]).
        fn open(&self, name: Option<&str>, data: &FileData) {
            let Some(name) = name else {
                self.refuse("vectorcraft:open needs the file's `name`: VectorCraft opens a file by its extension");
                return;
            };
            let title = {
                let mut titles = self.state.titles.borrow_mut();
                // Entries before this one were opens that were never delivered.
                match titles.iter().position(|t| t.name == name) {
                    Some(at) => titles.drain(..=at).next_back().map_or(Ok(None), |t| t.title),
                    None => Ok(None),
                }
            };
            // Refused for its title when it was heard, which told the host.
            let Ok(title) = title else { return };
            // Copied before the inbox is locked: the lock is never held across a call into the page.
            let bytes = match data.bytes(MAX_OPEN_BYTES) {
                Ok(bytes) => bytes,
                Err(refused) => {
                    let why = match refused {
                        BytesRefused::NotBytes => Refusal::NotBytes,
                        BytesRefused::TooLarge { size } => Refusal::TooLarge { size },
                        BytesRefused::NoMemory { size } => Refusal::NoMemory { size },
                        // Unreadable, and any reason a later craft-web-host adds.
                        _ => Refusal::Unreadable,
                    };
                    self.refuse(&refused_text(name, why));
                    return;
                }
            };
            self.inbox.lock().unwrap_or_else(|e| e.into_inner()).push(OpenArrival::hosted(name, bytes, title));
            self.wake();
        }

        fn wake(&self) {
            if let Some(ctx) = &*self.ctx.borrow() {
                ctx.request_repaint();
            }
        }

        /// A message from the host that was refused: logged, and the host told.
        fn refuse(&self, why: &str) {
            log::warn!("vectorcraft-web: {why}");
            self.post_failed(why);
        }

        /// The context to wake for the messages that arrive from now on.
        pub(crate) fn set_context(&self, ctx: egui::Context) {
            *self.ctx.borrow_mut() = Some(ctx);
        }

        /// The app runs: the host can send a document.
        pub(crate) fn post_ready(&self) {
            if let Err(e) = self.host().post_ready(env!("CARGO_PKG_VERSION"), false) {
                log::error!("vectorcraft-web: couldn't tell the host the app is ready: {e}");
            }
        }

        /// The app couldn't start or gave up on its graphics, or a message from the host was
        /// refused.
        pub(crate) fn post_failed(&self, error: &str) {
            if let Err(e) = self.host().post_failed(error, None) {
                log::error!("vectorcraft-web: couldn't tell the host about {error}: {e}");
            }
        }

        /// Before each frame: what the host last configured, if it said anything since, and its
        /// answers to saves.
        pub(crate) fn configure(&self, app: &mut VectorcraftApp) {
            if let Some(c) = self.state.configured.borrow_mut().take() {
                app.ui.host_hidden = c.hide;
                app.ui.host_hidden_menus = c.hide_menus;
                app.ui.host_hide_mark = c.hide_mark;
                app.ui.host_empty_message = c.empty_message;
                app.ui.host_empty_link = c.empty_link;
                app.ui.host_save_on_close = c.save_on_close;
                app.session.save_recovered_in_place = c.save_recovered_in_place;
            }
            if let Some(actions) = self.state.task_bar.borrow_mut().take() {
                app.ui.host_task_bar = actions;
            }
            for message in std::mem::take(&mut *self.state.panels.borrow_mut()) {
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
            let answers = std::mem::take(&mut *self.state.answers.borrow_mut());
            // The saves posted are heard before the answers to them, whichever pass of the frame
            // posted them: a hidden tab runs no UI pass, where they were heard before.
            let posted = std::mem::take(&mut *self.state.posted.borrow_mut());
            vectorcraft_ui_egui::unsaved::host_exchange(app, posted, answers);
            // The copies a crash left behind among the entries given, once no other dialog is up.
            if self.state.offer.get() && !app.asking_dialog_open() {
                self.state.offer.set(false);
                vectorcraft_ui_egui::recovery::offer(app);
            }
        }

        /// After the app's logic (once it has opened what came in): the host's region and tinted
        /// mask, so one marked on a document the same messages opened lands on that document.
        pub(crate) fn mark(&self, app: &mut VectorcraftApp) {
            match self.state.region.borrow_mut().take() {
                Some(protocol::RegionMessage::Set { image, rect, overlay, editable }) => {
                    if let Err(error) = vectorcraft_ui_egui::host_region::set_region(app, image, rect, overlay.as_deref(), editable) {
                        self.post_failed(&error);
                    }
                }
                Some(protocol::RegionMessage::Clear) => vectorcraft_ui_egui::host_region::clear_region(app),
                None => {}
            }
            match self.state.masks.borrow_mut().take() {
                Some(protocol::MasksMessage::Show { image }) => {
                    if let Err(error) = vectorcraft_ui_egui::host_region::set_masks(app, image) {
                        self.post_failed(&error);
                    }
                }
                Some(protocol::MasksMessage::Clear) => vectorcraft_ui_egui::host_region::clear_masks(app),
                None => {}
            }
        }

        /// After each frame: tell the host where the user let its region's box go
        /// (`vectorcraft:regionChanged`).
        pub(crate) fn report_region(&self, app: &mut VectorcraftApp) {
            for (image, [left, top, right, bottom]) in std::mem::take(&mut app.ui.host_region.changed) {
                let rect = js_sys::Object::new();
                let set = |key: &str, value: f64| js_sys::Reflect::set(&rect, &JsValue::from_str(key), &JsValue::from_f64(value));
                if set("left", left).and(set("top", top)).and(set("right", right)).and(set("bottom", bottom)).is_err() {
                    continue;
                }
                if let Err(e) = self.channel().post("regionChanged", &[("image", JsValue::from_f64(image.0 as f64)), ("rect", rect.into())], None) {
                    log::error!("vectorcraft-web: couldn't tell the host where its region went: {e}");
                }
            }
        }

        /// After each pass: the saves posted in it, so a close waiting for the host to store a
        /// document waits for the last save of that document (the one the close made, or a later
        /// Save).
        pub(crate) fn follow_saves(&self, app: &mut VectorcraftApp) {
            let posted = std::mem::take(&mut *self.state.posted.borrow_mut());
            vectorcraft_ui_egui::unsaved::host_exchange(app, posted, []);
        }

        /// After each frame: tell the host the user clicked the empty window's link.
        pub(crate) fn report_link(&self, app: &mut VectorcraftApp) {
            if std::mem::take(&mut app.ui.host_empty_link_clicked)
                && let Err(e) = self.channel().post("emptyLink", &[], None)
            {
                log::error!("vectorcraft-web: couldn't tell the host about the empty window's link: {e}");
            }
        }

        /// After each frame: tell the host which of its task bar actions were clicked, each with the
        /// objects selected when it was (`vectorcraft:taskBarAction`).
        pub(crate) fn report_task_bar(&self, app: &mut VectorcraftApp) {
            for (id, selected) in std::mem::take(&mut app.ui.host_task_bar_clicked) {
                let ids = js_sys::Array::new();
                for node in selected {
                    // A JavaScript number holds the id exactly: ids never come near 2^53.
                    ids.push(&JsValue::from_f64(node.0 as f64));
                }
                if let Err(e) = self.channel().post("taskBarAction", &[("id", id.into()), ("selection", ids.into())], None) {
                    log::error!("vectorcraft-web: couldn't tell the host about a task bar action: {e}");
                }
            }
        }

        /// After each frame: tell the host what was done in its panels: each click, with the objects
        /// selected when it was, and each change (`vectorcraft:panelEvent`).
        pub(crate) fn report_panels(&self, app: &mut VectorcraftApp) {
            use vectorcraft_ui_egui::host_panels::HostPanelEvent;
            for event in std::mem::take(&mut app.ui.host_panels.events) {
                let posted = match event {
                    HostPanelEvent::Click { panel, id, selection } => {
                        let ids = js_sys::Array::new();
                        for node in selection {
                            ids.push(&JsValue::from_f64(node.0 as f64));
                        }
                        self.channel().post(
                            "panelEvent",
                            &[("panel", panel.into()), ("id", id.into()), ("kind", "click".into()), ("selection", ids.into())],
                            None,
                        )
                    }
                    HostPanelEvent::Change { panel, id, value } => {
                        let value = match value {
                            serde_json::Value::Bool(b) => JsValue::from_bool(b),
                            serde_json::Value::String(s) => JsValue::from_str(&s),
                            _ => JsValue::NULL,
                        };
                        self.channel().post(
                            "panelEvent",
                            &[("panel", panel.into()), ("id", id.into()), ("kind", "change".into()), ("value", value)],
                            None,
                        )
                    }
                };
                if let Err(e) = posted {
                    log::error!("vectorcraft-web: couldn't tell the host about an event in its panel: {e}");
                }
            }
        }

        /// After each frame: tell the host when the selected objects change, the active document's
        /// (none while no document is open), the first time after the first frame; another document
        /// in front is another selection, though its ids are the same.
        pub(crate) fn report_selection(&self, app: &VectorcraftApp) {
            let mut reported = self.state.selection.borrow_mut();
            let doc = app.session.active().map(|st| st.uid);
            if let Some(now) = protocol::selection_changed(&mut reported, &self.state.selection_doc, doc, app.selected_ids()) {
                let ids = js_sys::Array::new();
                for id in now {
                    ids.push(&JsValue::from_f64(*id as f64));
                }
                if let Err(e) = self.channel().post("selection", &[("ids", ids.into())], None) {
                    log::error!("vectorcraft-web: couldn't tell the host about the selection: {e}");
                }
            }
        }

        /// Whether any open document has unsaved changes, as the window's close button asks (the
        /// crate posts only a change).
        pub(crate) fn report_dirty(&self, app: &VectorcraftApp) {
            self.host().post_dirty(vectorcraft_ui_egui::unsaved::any_dirty(app));
        }

        /// Hand the host a file the app would otherwise download, with the id its answer will carry.
        fn post_save(&self, name: &str, bytes: &[u8], save_as: bool) -> Result<(), String> {
            let id = self.state.last_save.get().saturating_add(1);
            self.host().post_save(name, bytes, Some(&id.to_string()), save_as)?;
            self.state.last_save.set(id);
            // As the host was told it: a name it can't take is cleaned of folders and control characters.
            let name = file_name(Some(name), "document");
            let mut sent = self.state.sent.borrow_mut();
            if sent.len() >= MAX_SENT {
                sent.pop_front();
            }
            sent.push_back((id, name.clone()));
            // The document whose own save (Save, Save As) this is, none for a copy or an export.
            let doc = vectorcraft_ui_egui::unsaved::saving_document();
            self.state.posted.borrow_mut().push(PostedSave { id, name, doc });
            Ok(())
        }
    }

    /// A file the app would download, handed to the page hosting it; `None` when none does.
    pub(crate) fn page_save(name: &str, bytes: &[u8], save_as: bool) -> Option<Result<(), String>> {
        let bridge = ACTIVE.with(|active| active.borrow().clone())?;
        Some(bridge.post_save(name, bytes, save_as).inspect_err(|e| log::error!("couldn't hand {name} to the page: {e}")))
    }

    /// Post a change to Data Recovery's entries to the host (`ParentStore`'s post): from a plain
    /// function, since the store holds no browser objects.
    pub(crate) fn post_recovery(change: Change) -> Result<(), String> {
        let channel = ACTIVE.with(|active| active.borrow().as_ref().map(Bridge::channel)).ok_or("no host page")?;
        match change {
            Change::Write { name, bytes } => {
                let buffer = js_sys::Uint8Array::from(bytes).buffer();
                channel.post("recoveryWrite", &[("name", name.into()), ("bytes", buffer.clone().into())], Some(&buffer))
            }
            Change::Remove { name } => channel.post("recoveryRemove", &[("name", name.into())], None),
        }
    }

    /// A string field: left out (or `null`), a string, or something else.
    fn field(data: &JsValue, key: &str) -> Field<String> {
        match js_sys::Reflect::get(data, &JsValue::from_str(key)) {
            Ok(v) if v.is_undefined() || v.is_null() => Field::Absent,
            Ok(v) => v.as_string().map_or(Field::Wrong, Field::Given),
            Err(_) => Field::Wrong,
        }
    }

    /// A boolean field: left out (or `null`), a boolean, or something else.
    fn boolean(data: &JsValue, key: &str) -> Field<bool> {
        match js_sys::Reflect::get(data, &JsValue::from_str(key)) {
            Ok(v) if v.is_undefined() || v.is_null() => Field::Absent,
            Ok(v) => v.as_bool().map_or(Field::Wrong, Field::Given),
            Err(_) => Field::Wrong,
        }
    }

    /// A number field: left out (or `null`), a number, or something else.
    fn number(data: &JsValue, key: &str) -> Field<f64> {
        match js_sys::Reflect::get(data, &JsValue::from_str(key)) {
            Ok(v) if v.is_undefined() || v.is_null() => Field::Absent,
            Ok(v) => v.as_f64().map_or(Field::Wrong, Field::Given),
            Err(_) => Field::Wrong,
        }
    }

    /// An array-of-strings field: left out (or `null`), such an array (of at most
    /// `protocol::MAX_HIDDEN` + 1 read, so a huge one is refused without copying it), or something else.
    fn strings(data: &JsValue, key: &str) -> Field<Vec<String>> {
        let Ok(v) = js_sys::Reflect::get(data, &JsValue::from_str(key)) else { return Field::Wrong };
        if v.is_undefined() || v.is_null() {
            return Field::Absent;
        }
        if !js_sys::Array::is_array(&v) {
            return Field::Wrong;
        }
        let array = js_sys::Array::from(&v);
        let mut out = Vec::new();
        for item in array.iter().take(protocol::MAX_HIDDEN + 1) {
            let Some(s) = item.as_string() else { return Field::Wrong };
            out.push(s);
        }
        Field::Given(out)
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

    /// A value's length in bytes when it is an `ArrayBuffer` or `Uint8Array`, read without copying it.
    fn byte_length(bytes: &JsValue) -> Option<usize> {
        use wasm_bindgen::JsCast as _;
        if let Some(array) = bytes.dyn_ref::<js_sys::Uint8Array>() {
            Some(array.byte_length() as usize)
        } else {
            bytes.dyn_ref::<js_sys::ArrayBuffer>().map(|b| b.byte_length() as usize)
        }
    }

    /// A value's bytes when it is an `ArrayBuffer` or `Uint8Array`.
    fn buffer(bytes: &JsValue) -> Option<Vec<u8>> {
        use wasm_bindgen::JsCast as _;
        if let Some(array) = bytes.dyn_ref::<js_sys::Uint8Array>() {
            Some(array.to_vec())
        } else if bytes.is_instance_of::<js_sys::ArrayBuffer>() {
            Some(js_sys::Uint8Array::new(bytes).to_vec())
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_open_names_the_file_and_the_reason() {
        let refused = |why| {
            let text = refused_text("a.svg", why);
            assert!(text.starts_with("vectorcraft:open a.svg: "), "{text}");
            text
        };
        let not_bytes = refused(Refusal::NotBytes);
        assert!(not_bytes.contains("`file`"), "{not_bytes}");
        let unreadable = refused(Refusal::Unreadable);
        assert!(unreadable.contains("couldn't read"), "{unreadable}");
        let too_large = refused(Refusal::TooLarge { size: 987_654_321.0 });
        assert!(too_large.contains("987654321") && too_large.contains(&format!("{} MiB", MAX_OPEN_BYTES >> 20)), "{too_large}");
        let no_memory = refused(Refusal::NoMemory { size: 7_654_321 });
        assert!(no_memory.contains("memory") && no_memory.contains("7654321"), "{no_memory}");
    }

    #[test]
    fn a_file_named_like_a_font_refusal_is_not_reported_as_one() {
        assert!(!refused_text("fonts: x.svg", Refusal::Unreadable).starts_with("fonts:"));
    }
}
