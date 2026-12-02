//! Craft-fonts faces served beside the wasm (`fonts/<sha16>/…`, copied by
//! `cargo xtask web-fonts`) instead of embedded: [`load_startup_fonts`] fetches the `startup`
//! ones before the app starts and [`spawn_background_fonts`] the `background` ones once it runs,
//! both into the document font database. The interface's own faces are fetched by the font stack
//! through [`BrowserFetcher`]. The browser checks each file against its SHA-256 (Subresource
//! Integrity). A face that fails is logged and skipped: the app runs without it. With `WEB_FONTS`
//! empty (built without craft-fonts) these do nothing.
//!
//! Fonts a host supplies (RFC-0034): the host gives font indexes in craft-font-index format
//! through the hosting contract's `fonts` message ([`give_indexes`]), each as its bytes or as an
//! https URL with the index's SHA-256, each message the host's whole set. [`fetch_requested`]
//! fetches each face type has asked for (`FontDb::take_face_requests`) from the index's URLs, the
//! best first, with Subresource Integrity, no referrer and credentials to the page's own origin
//! only (section 2.4); [`take_fetched`] hands its bytes to the app's next frame, which checks the
//! face against its entry (`FontDb::settle`). At most [`BACKGROUND_PARALLEL`] are fetched at once.

use std::cell::Cell;
use std::rc::Rc;

use craft::ui::fonts::{FetchDone, FetchWake, FontFetcher};
use vectorcraft_text::{FontDb, WEB_FONTS, WebFont};
use vectorcraft_ui_egui::font_reasons;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::closure::Closure;
use wasm_bindgen_futures::JsFuture;

/// Per startup face: the page shows its loading text meanwhile.
const STARTUP_TIMEOUT_MS: i32 = 20_000;
/// Per background face.
const BACKGROUND_TIMEOUT_MS: i32 = 120_000;
/// Background fetches at once, leaving the connection to the app's own requests.
const BACKGROUND_PARALLEL: usize = 4;

/// The most indexes one `fonts` message may give, as the hosting contract bounds them.
pub const MAX_FONT_INDEXES: usize = 16;

/// A set of font indexes the host gave, read (each `(id, bytes)`), or why it couldn't be.
pub type IndexList = Result<Vec<(String, Vec<u8>)>, String>;

thread_local! {
    /// The background fetch runs once per page, though a graphics restart creates the app again.
    static BACKGROUND_STARTED: Cell<bool> = const { Cell::new(false) };
    /// Host faces whose fetch ended and that the app hasn't settled yet ([`take_fetched`]).
    static FETCHED: std::cell::RefCell<Vec<crate::settle::Fetched>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The latest index set the host gave, once read, for the app's next frame ([`take_indexes`]).
    static INDEXES: std::cell::RefCell<crate::latest::Latest<IndexList>> = std::cell::RefCell::new(crate::latest::Latest::default());
    /// Host faces being fetched now (at most [`BACKGROUND_PARALLEL`]).
    static IN_FLIGHT: Cell<usize> = const { Cell::new(0) };
    /// The host faces being fetched now, each with the abort of its fetch from the URL it is at
    /// ([`abort_unwanted`]).
    static FETCHING: std::cell::RefCell<Vec<(vectorcraft_text::FaceRequest, web_sys::AbortController)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Fetch, in the background, the host faces type has asked for: at most [`BACKGROUND_PARALLEL`] at
/// once, taken from the font database's queue only as fetches are free (each fetch's end asks `ctx`
/// for a frame, whose call here takes the next). A fetch's end waits for [`take_fetched`].
pub fn fetch_requested(ctx: &egui::Context) {
    let free = BACKGROUND_PARALLEL.saturating_sub(IN_FLIGHT.get());
    for src in FontDb::global().take_face_requests(free) {
        IN_FLIGHT.set(IN_FLIGHT.get() + 1);
        let ctx = ctx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let (integrity, size) = (sha256_integrity(&src.file.sha256), usize::try_from(src.file.size).unwrap_or(usize::MAX));
            let mut last = if integrity.is_some() { font_reasons::no_face_url() } else { font_reasons::face_sha256_malformed() };
            let mut fetched = None;
            // The index's URLs, the best first: the next after any failure, while the face is
            // still wanted.
            for (url, integrity) in src.urls.iter().filter_map(|url| Some((url, integrity.as_deref()?))) {
                if !FontDb::global().is_current_fetch(&src) {
                    break;
                }
                let Ok(abort) = web_sys::AbortController::new() else {
                    last = font_reasons::not_fetched(url);
                    break;
                };
                FETCHING.with(|f| {
                    let mut f = f.borrow_mut();
                    f.retain(|(s, _)| *s != src);
                    f.push((src.clone(), abort.clone()));
                });
                match fetch_at_most(url, integrity, BACKGROUND_TIMEOUT_MS, Some(size), Privacy::Host, abort).await {
                    Ok(bytes) => {
                        fetched = Some(bytes);
                        break;
                    }
                    Err(e) => last = e,
                }
            }
            FETCHING.with(|f| f.borrow_mut().retain(|(s, _)| *s != src));
            FETCHED.with(|f| f.borrow_mut().push((src, fetched.ok_or(last))));
            IN_FLIGHT.set(IN_FLIGHT.get().saturating_sub(1));
            ctx.request_repaint();
        });
    }
}

/// Stops the fetches of host faces no longer wanted ([`FontDb::is_current_fetch`]): those the host's
/// newer index set leaves out. Each ends as it would have, quietly ([`crate::settle`]).
pub fn abort_unwanted() {
    let db = FontDb::global();
    FETCHING.with(|f| {
        for (_, abort) in f.borrow().iter().filter(|(src, _)| !db.is_current_fetch(src)) {
            abort.abort();
        }
    });
}

/// Whether the shell asks for another frame to take the faces type queued: only while a fetch is
/// free. While every fetch is busy, the one that ends asks for the frame itself, so the page doesn't
/// repaint every frame meanwhile.
pub fn wants_frame() -> bool {
    IN_FLIGHT.get() < BACKGROUND_PARALLEL && FontDb::global().has_face_requests()
}

/// The host faces whose fetch ended since the last call, for [`crate::settle::settle_fetches`].
pub fn take_fetched() -> Vec<crate::settle::Fetched> {
    FETCHED.with(|f| std::mem::take(&mut *f.borrow_mut()))
}

/// One font index a host gives (the hosting contract's `fonts` message): its bytes, or an https URL
/// and the SHA-256 of the file there.
#[allow(dead_code, reason = "the hosting contract's fonts message builds them: the embedding bridge, which a build without one lacks")]
pub enum HostFontIndex {
    Bytes(Vec<u8>),
    Url { url: String, sha256: String },
}

/// The font indexes a host gives (RFC-0034 section 1), its whole set in place of the one it gave
/// before, read for the app's next frame ([`take_indexes`]), all or nothing: an index given by URL is
/// fetched (https only, checked against its SHA-256 by the browser and again here), and one that
/// can't be fetched gives nothing of the set. The `n`th index of a set is the host's index `page`
/// (`page-2`, … after it). The last set given wins: answers whether this set replaced one given
/// earlier that was never taken (still fetching, or read and waiting), which is dropped. Only the
/// hosting contract calls this (section 7).
#[allow(dead_code, reason = "the hosting contract's fonts message calls it: the embedding bridge, which a build without one lacks")]
pub fn give_indexes(list: Vec<HostFontIndex>, ctx: &egui::Context) -> bool {
    let (generation, replaced) = INDEXES.with(|q| q.borrow_mut().start());
    // The contract refuses an empty `fonts` list before it gets here (a host withdraws an index by
    // sending its set again without it).
    if list.len() > MAX_FONT_INDEXES {
        INDEXES.with(|q| q.borrow_mut().finish_and_wake(generation, Err(font_reasons::too_many_indexes(MAX_FONT_INDEXES)), ctx));
        return replaced;
    }
    let ctx = ctx.clone();
    wasm_bindgen_futures::spawn_local(async move {
        let mut read = Vec::with_capacity(list.len());
        let mut failed = None;
        for (i, index) in list.into_iter().enumerate() {
            let id = if i == 0 { "page".to_string() } else { format!("page-{}", i + 1) };
            let bytes = match index {
                HostFontIndex::Bytes(bytes) => Ok(bytes),
                HostFontIndex::Url { url, sha256 } => fetch_index(&url, &sha256).await,
            };
            match bytes {
                Ok(bytes) => read.push((id, bytes)),
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        INDEXES.with(|q| q.borrow_mut().finish_and_wake(generation, failed.map_or(Ok(read), Err), &ctx));
    });
    replaced
}

/// The Subresource Integrity value, `sha256-<base64>`, of a file whose SHA-256 is `sha256` (64
/// lowercase hex digits, as font indexes and the hosting contract give it), for a fetch the browser
/// checks too. `None` for anything else.
fn sha256_integrity(sha256: &str) -> Option<String> {
    if sha256.len() != 64 || !sha256.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let digest: Vec<u8> = (0..32).filter_map(|i| u8::from_str_radix(sha256.get(2 * i..2 * i + 2)?, 16).ok()).collect();
    Some(format!("sha256-{}", vectorcraft_format::base64_encode(&digest)))
}

/// The index at `url`, an https URL, whose file must have the SHA-256 `sha256` (64 lowercase hex digits).
async fn fetch_index(url: &str, sha256: &str) -> Result<Vec<u8>, String> {
    if !url.starts_with("https://") {
        return Err(font_reasons::index_not_https(url));
    }
    let integrity = sha256_integrity(sha256).ok_or_else(|| font_reasons::index_sha256_malformed(url))?;
    let abort = web_sys::AbortController::new().map_err(js)?;
    let bytes = fetch_at_most(url, &integrity, BACKGROUND_TIMEOUT_MS, Some(craft_font_store::MAX_INDEX_BYTES), Privacy::Host, abort).await?;
    if craft_font_store::sha256_hex(&bytes) != sha256 {
        return Err(font_reasons::index_sha256_differs(url));
    }
    Ok(bytes)
}

/// The latest index set the host gave ([`give_indexes`]), once it is read, or why it couldn't be.
pub fn take_indexes() -> Option<IndexList> {
    INDEXES.with(|q| q.borrow_mut().take())
}

/// Fetches the interface font stack's served faces with the browser's `fetch`, and keeps its time.
pub struct BrowserFetcher;

impl FontFetcher for BrowserFetcher {
    fn fetch(&self, url: &'static str, integrity: &'static str, done: FetchDone) {
        wasm_bindgen_futures::spawn_local(async move {
            let result = fetch(url, integrity, BACKGROUND_TIMEOUT_MS).await;
            // The interface stops offering a language while the face it needs fails to load.
            vectorcraft_ui_egui::i18n::note_served_face(url, result.is_ok());
            done(result)
        });
    }

    fn now(&self) -> f64 {
        craft::platform::clock::monotonic_ms() / 1000.0
    }

    fn after(&self, seconds: f64, wake: FetchWake) {
        let ms = (seconds * 1000.0).ceil().clamp(0.0, f64::from(i32::MAX)) as i32;
        wasm_bindgen_futures::spawn_local(async move {
            crate::api::sleep(ms).await;
            wake();
        });
    }
}

/// Fetch and register the `startup` faces (one after the other). Returns how many loaded.
pub async fn load_startup_fonts() -> usize {
    let mut loaded = 0;
    for f in WEB_FONTS.iter().filter(|f| f.startup && !f.demand) {
        if load(f, STARTUP_TIMEOUT_MS).await {
            loaded += 1;
        }
    }
    loaded
}

/// Fetch and register the `background` faces, [`BACKGROUND_PARALLEL`] at a time, asking `ctx` for
/// a frame after each so the font menus and the canvas pick it up. Only the first call fetches
/// anything.
pub fn spawn_background_fonts(ctx: egui::Context) {
    if BACKGROUND_STARTED.with(|s| s.replace(true)) {
        return;
    }
    let queue: Rc<Vec<&'static WebFont>> = Rc::new(WEB_FONTS.iter().filter(|f| !f.startup && !f.demand).collect());
    let next = Rc::new(Cell::new(0usize));
    for _ in 0..BACKGROUND_PARALLEL.min(queue.len()) {
        let (queue, next, ctx) = (queue.clone(), next.clone(), ctx.clone());
        wasm_bindgen_futures::spawn_local(async move {
            loop {
                let i = next.get();
                next.set(i + 1);
                let Some(f) = queue.get(i) else { break };
                if load(f, BACKGROUND_TIMEOUT_MS).await {
                    ctx.request_repaint();
                }
            }
        });
    }
}

/// Fetch one face and add it to the font database. False (and a console warning) on failure.
async fn load(f: &WebFont, timeout_ms: i32) -> bool {
    let bytes = match fetch(f.url, f.integrity, timeout_ms).await {
        Ok(bytes) => bytes,
        Err(e) => {
            log::warn!("web font {} {}: {e}", f.family, f.style);
            return false;
        }
    };
    if FontDb::global().add_font(bytes) == 0 {
        log::warn!("web font {} {}: not a font, or already loaded", f.family, f.style);
        return false;
    }
    true
}

/// GET `url` (relative to the page) with Subresource Integrity `integrity`, aborted after
/// `timeout_ms`.
async fn fetch(url: &str, integrity: &str, timeout_ms: i32) -> Result<Vec<u8>, String> {
    let abort = web_sys::AbortController::new().map_err(js)?;
    fetch_at_most(url, integrity, timeout_ms, None, Privacy::Page, abort).await
}

/// What a fetch tells the server it goes to.
#[derive(Clone, Copy, PartialEq)]
enum Privacy {
    /// The browser's defaults: the app's own files.
    Page,
    /// No referrer, and credentials only to the page's own origin: a host's font indexes and
    /// faces, whose fetch tells nothing about the document or the user beyond its URL (RFC-0034
    /// section 2.4).
    Host,
}

/// [`fetch`] as `privacy` says, stopped by `abort` (by its timeout too); with `max_bytes`, a larger
/// file is refused before its bytes are copied into the app's memory. Its Content-Length isn't read:
/// it counts the bytes as sent, which a server that compresses them (a CDN gzipping a font) makes
/// fewer or more than the file's.
async fn fetch_at_most(
    url: &str,
    integrity: &str,
    timeout_ms: i32,
    max_bytes: Option<usize>,
    privacy: Privacy,
    abort: web_sys::AbortController,
) -> Result<Vec<u8>, String> {
    let window = web_sys::window().ok_or("no window")?;
    let init = web_sys::RequestInit::new();
    init.set_method("GET");
    init.set_integrity(integrity);
    if privacy == Privacy::Host {
        init.set_referrer_policy(web_sys::ReferrerPolicy::NoReferrer);
        init.set_credentials(web_sys::RequestCredentials::SameOrigin);
    }
    init.set_signal(Some(&abort.signal()));
    let on_timeout = {
        let abort = abort.clone();
        Closure::<dyn FnMut()>::new(move || abort.abort())
    };
    let timer = window.set_timeout_with_callback_and_timeout_and_arguments_0(on_timeout.as_ref().unchecked_ref(), timeout_ms).map_err(js)?;
    let result = async {
        let response: web_sys::Response = JsFuture::from(window.fetch_with_str_and_init(url, &init)).await.map_err(js)?.dyn_into().map_err(js)?;
        if !response.ok() {
            return Err(font_reasons::http_status(response.status(), url));
        }
        let buffer = JsFuture::from(response.array_buffer().map_err(js)?).await.map_err(js)?;
        let bytes = js_sys::Uint8Array::new(&buffer);
        if let Some(max) = max_bytes.filter(|max| bytes.length() as usize > *max) {
            return Err(font_reasons::too_large(url, max));
        }
        Ok(bytes.to_vec())
    }
    .await;
    window.clear_timeout_with_handle(timer);
    // Kept alive until the timer can no longer fire.
    drop(on_timeout);
    // A fetch its timer (or the host's newer set) stopped says so in words, not as the browser's
    // abort error.
    result.map_err(|e| if abort.signal().aborted() { font_reasons::not_fetched(url) } else { e })
}

fn js(e: wasm_bindgen::JsValue) -> String {
    format!("{e:?}")
}
