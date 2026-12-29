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
//! - `vectorcraft:fonts` (from the host) gives the font indexes of the fonts the page supplies
//!   (RFC-0034), its whole set in place of the last; `host_fonts` reads them and fetches their faces.
//!   A set refused changes nothing and is answered with `vectorcraft:failed`, its `error` starting `fonts:`.
//! - `vectorcraft:save` (to the host) carries every file VectorCraft would otherwise download (Save, Save As, exports), each
//!   under its own name and with an `id`. The shell's downloads and the file service's page saves
//!   (`BrowserFiles::page_saves`) both send it through `web::page_save`, where the page's own
//!   `window.vectorcraft.captureDownloads(true)` still takes them first.
//! - A save is done once it is posted, or for a page that said `confirmsSaves` in its `host` message, once it answers
//!   `vectorcraft:saved {id}`. `vectorcraft:save-failed {id, error}` leaves the document unsaved
//!   (`vectorcraft_ui_egui::host_page`).
//! - `vectorcraft:configure` (from the host) sets what the app hides and what its empty window says (`protocol::configure`).
//! - `vectorcraft:emptyLink` (to the host) when the user clicks the empty window's link.
//! - `vectorcraft:dirty` whenever unsaved changes appear or go away; `vectorcraft:failed` when the app couldn't start or
//!   gave up on its graphics, or a message from the host was refused.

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
pub(crate) use bridge::{Bridge, page_save};

#[cfg(target_arch = "wasm32")]
thread_local! {
    /// The files a page has sent since the app last looked, in order, with the title each one's tab shows.
    static ARRIVING: std::cell::RefCell<Vec<(String, Option<String>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The page sent file `name`, whose tab shows `title`: called with every file that goes to the page's inbox.
#[cfg(target_arch = "wasm32")]
pub(crate) fn arrives(name: &str, title: Option<String>) {
    ARRIVING.with_borrow_mut(|arriving| arriving.push((name.to_string(), title)));
}

/// Before the app opens the files in the page's inbox: their titles.
#[cfg(target_arch = "wasm32")]
pub(crate) fn give_titles(app: &mut vectorcraft_ui_egui::VectorcraftApp) {
    for (name, title) in ARRIVING.take() {
        app.host_page.title_arriving(name, title);
    }
}

#[cfg(target_arch = "wasm32")]
mod bridge {
    use std::cell::RefCell;
    use std::rc::Rc;

    use craft_web_host::web::{BytesRefused, FileData, FontIndexView, Host, Message};
    use craft_web_host::{FontsProblem, Mode, cleaned_name};
    use vectorcraft_ui_egui::VectorcraftApp;
    use vectorcraft_ui_egui::host_page::{self, Saves};
    use wasm_bindgen::JsValue;

    use super::{MAX_OPEN_BYTES, Refusal, refused_text};
    use crate::channel::{Channel, string};
    use crate::protocol::{self, Field};
    use crate::web::Inbox;

    mod page;

    thread_local! {
        /// The connected bridge, for the saves, whose service is a plain function ([`page_save`]).
        static ACTIVE: RefCell<Option<Bridge>> = const { RefCell::new(None) };
    }

    /// What the bridge holds between a message and the frame that applies it.
    #[derive(Default)]
    struct State {
        /// The last `vectorcraft:configure` heard, until the next frame applies it.
        configured: RefCell<Option<protocol::Configure>>,
        /// The saves handed to the page and its answers, which the app shares ([`Bridge::saves`]).
        saves: Saves,
        /// The `title` of the latest open heard, for the open `Host` delivers after it.
        titles: RefCell<protocol::TitleSlot>,
        /// The page's own buttons and marks.
        page: page::Page,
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

        fn host(&self) -> Host {
            self.host.borrow().clone()
        }

        fn channel(&self) -> Channel {
            self.channel.borrow().clone()
        }

        /// Whether the host is the page the canvas is in, not one that frames the app's own page.
        pub(crate) fn in_page(&self) -> bool {
            self.host().mode() == Mode::Page
        }

        fn listen(&self) {
            // VectorCraft's messages first: its read of `open` (the `title`) comes before the
            // contract's, which opens the file, since both hear the same event in this order.
            let bridge = self.clone();
            self.channel().listen(&["host", "open", "configure", "saved", "save-failed"], move |kind, data| bridge.hear(kind, data));
            let bridge = self.clone();
            self.channel().listen(&page::KINDS, move |kind, data| bridge.hear(kind, data));
            let bridge = self.clone();
            self.host().listen(move |message| match message {
                Message::Open { name, data } => bridge.open(name.as_deref(), &data),
                Message::AttachPdf { name, .. } => {
                    bridge.refuse(&format!("vectorcraft:attach-pdf {name}: VectorCraft opens a PDF with vectorcraft:open; it attaches no pages"))
                }
                Message::Fonts { indexes } => bridge.give_fonts(indexes),
                // VectorCraft hands nothing off. `host`, `saved` and `save-failed` are read with VectorCraft's own messages (`hear`).
                Message::Host { .. } | Message::Saved { .. } | Message::HandoffDone { .. } => {}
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

        /// A message of VectorCraft's own, or the fields that `Host` leaves unread of the contract's.
        fn hear(&self, kind: &'static str, data: &JsValue) {
            let heard = match kind {
                "host" => self.hear_host(data),
                "open" => self.hear_open(data),
                "configure" => self.hear_configure(data),
                "saved" => protocol::saved(field(data, "id")).map(|id| self.state.saves.answer(id, Ok(()))),
                "save-failed" => {
                    protocol::save_failed(field(data, "id"), field(data, "error")).map(|(id, why)| self.state.saves.answer(id, Err(why)))
                }
                _ => self.hear_page(kind, data),
            };
            match heard {
                Ok(()) => self.wake(),
                Err(error) => self.refuse(&error),
            }
        }

        /// What the page supports: whether it answers each save. A page that takes it back answers none any more.
        fn hear_host(&self, data: &JsValue) -> Result<(), String> {
            match boolean(data, "confirmsSaves") {
                Field::Wrong => return Err("vectorcraft:host's `confirmsSaves` is a boolean".into()),
                confirms => self.state.saves.set_confirmed(matches!(confirms, Field::Given(true))),
            }
            Ok(())
        }

        /// An `open`'s `title`, kept for the open `Host` delivers after this ([`Self::open`]): only
        /// the latest open is kept, so one `Host` won't deliver (no usable name, no bytes, bytes
        /// that aren't a buffer) leaves nothing for the next ([`protocol::TitleSlot`]).
        fn hear_open(&self, data: &JsValue) -> Result<(), String> {
            let given = |key: &str| js_sys::Reflect::get(data, &JsValue::from_str(key)).is_ok_and(|v| !v.is_undefined() && !v.is_null());
            let name = cleaned_name(string(data, "name").as_deref()).filter(|_| given("bytes") || given("file"));
            let Some(name) = name else {
                self.state.titles.borrow_mut().heard(None);
                return Ok(());
            };
            let title = protocol::title(field(data, "title")).map_err(|e| format!("vectorcraft:open {name}: {e}"));
            self.state.titles.borrow_mut().heard(Some((name, title.clone().map_err(|_| ()))));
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
            };
            *self.state.configured.borrow_mut() = Some(protocol::configure(fields)?);
            Ok(())
        }

        /// The contract's `open`: the file goes to the inbox as the page script's does, with the
        /// title its `vectorcraft:open` gave ([`Self::hear_open`]).
        fn open(&self, name: Option<&str>, data: &FileData) {
            let Some(name) = name else {
                self.refuse("vectorcraft:open needs the file's `name`: VectorCraft opens a file by its extension");
                return;
            };
            let title = self.state.titles.borrow_mut().take(name);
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
            self.inbox.lock().unwrap_or_else(|e| e.into_inner()).push((name.to_string(), bytes));
            super::arrives(name, title);
            self.wake();
        }

        /// A frame of the current runner, when there is one, to take what arrived.
        fn wake(&self) {
            if let Some(ctx) = &*self.ctx.borrow() {
                ctx.request_repaint();
            }
        }

        /// The host's font indexes, for the app's next frame to list once they are read; a list the
        /// contract refuses, or that can't be copied, leaves the installed catalog alone.
        fn give_fonts(&self, indexes: Result<Vec<FontIndexView>, FontsProblem>) {
            let list = indexes.and_then(|views| views.iter().map(FontIndexView::copy).collect::<Result<Vec<_>, _>>());
            let bridge = self.clone();
            if let Err(problem) = crate::host_fonts::give_indexes(list, move || bridge.wake()) {
                self.refuse(&problem.to_string());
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

        /// The saves handed to the page, for the app to share.
        pub(crate) fn saves(&self) -> Saves {
            self.state.saves.clone()
        }

        /// Before each frame: what the host last configured, if it said anything since, and its answers to saves.
        pub(crate) fn configure(&self, app: &mut VectorcraftApp) {
            if let Some(c) = self.state.configured.borrow_mut().take() {
                let page = &mut app.host_page;
                page.hidden = c.hide;
                page.hidden_menus = c.hide_menus;
                page.hide_mark = c.hide_mark;
                page.empty_message = c.empty_message;
                page.empty_link = c.empty_link;
                page.save_on_close = c.save_on_close;
            }
            self.apply_page(app);
            host_page::settle_saves(app);
        }

        /// After each frame: tell the host the user clicked the empty window's link.
        pub(crate) fn report_link(&self, app: &mut VectorcraftApp) {
            if std::mem::take(&mut app.host_page.empty_link_clicked)
                && let Err(e) = self.channel().post("emptyLink", &[])
            {
                log::error!("vectorcraft-web: couldn't tell the host about the empty window's link: {e}");
            }
        }

        /// Whether any open document has unsaved changes, as the window's close button asks (the
        /// crate posts only a change).
        pub(crate) fn report_dirty(&self, app: &VectorcraftApp) {
            self.host().post_dirty(vectorcraft_ui_egui::unsaved::any_dirty(app));
        }

        /// Hand the host a file the app would otherwise download, with the id its answer will carry.
        fn post_save(&self, name: &str, bytes: &[u8], save_as: bool) -> Result<(), String> {
            // Taken before the post: a page host answers, and may save again, from inside the dispatch.
            let id = self.state.saves.next_id(name).to_string();
            self.host().post_save(name, bytes, Some(&id), save_as)
        }
    }

    /// A file the app would download, handed to the page hosting it; `None` when none does.
    pub(crate) fn page_save(name: &str, bytes: &[u8], save_as: bool) -> Option<Result<(), String>> {
        let bridge = ACTIVE.with(|active| active.borrow().clone())?;
        Some(bridge.post_save(name, bytes, save_as).inspect_err(|e| log::error!("couldn't hand {name} to the page: {e}")))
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
