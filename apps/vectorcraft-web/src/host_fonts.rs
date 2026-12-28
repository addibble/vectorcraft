//! Fonts the page hosting VectorCraft supplies (RFC-0034): font indexes in craft-font-index format,
//! given by the hosting contract's `fonts` message ([`give_indexes`]), each as its bytes or as an
//! https URL with the index's SHA-256, each message the host's whole set. [`fetch_requested`]
//! fetches each face type has asked for (`FontDb::take_face_requests`) from the index's URLs, the
//! best first, with Subresource Integrity, no referrer and credentials to the page's own origin
//! only (section 2.4); [`take_fetched`] hands its bytes to the app's next frame, which checks the
//! face against its entry (`FontDb::settle`). At most [`BACKGROUND_PARALLEL`] are fetched at once.

use std::cell::{Cell, RefCell};

use craft_web_host::FontIndex;
use vectorcraft_text::{FaceRequest, FontDb};
use vectorcraft_ui_egui::font_reasons;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::closure::Closure;
use wasm_bindgen_futures::JsFuture;

use crate::font_timeout;
use crate::fonts::{BACKGROUND_PARALLEL, js, read_limited};
use crate::latest::Latest;
use crate::settle::Fetched;

/// A set of font indexes the host gave, read (each `(id, bytes)`), or why it couldn't be.
type IndexList = Result<Vec<(String, Vec<u8>)>, String>;

thread_local! {
    /// Faces whose fetch ended and that the app hasn't settled yet ([`take_fetched`]).
    static FETCHED: RefCell<Vec<Fetched>> = const { RefCell::new(Vec::new()) };
    /// The latest index set the host gave, once read, for the app's next frame ([`take_indexes`]).
    static INDEXES: RefCell<Latest<IndexList>> = RefCell::new(Latest::default());
    /// Faces being fetched now (at most [`BACKGROUND_PARALLEL`]).
    static IN_FLIGHT: Cell<usize> = const { Cell::new(0) };
    /// The faces being fetched now, each with the abort of its fetch from the URL it is at
    /// ([`abort_unwanted`]).
    static FETCHING: RefCell<Vec<(FaceRequest, web_sys::AbortController)>> = const { RefCell::new(Vec::new()) };
}

/// Fetch, in the background, the faces type has asked for: at most [`BACKGROUND_PARALLEL`] at once,
/// taken from the font database's queue only as fetches are free (each fetch's end asks `ctx` for a
/// frame, whose call here takes the next). A fetch's end waits for [`take_fetched`].
pub fn fetch_requested(ctx: &egui::Context) {
    let free = BACKGROUND_PARALLEL.saturating_sub(IN_FLIGHT.get());
    for src in FontDb::global().take_face_requests(free) {
        IN_FLIGHT.set(IN_FLIGHT.get() + 1);
        let ctx = ctx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let fetched = fetch_face(&src).await;
            FETCHING.with(|f| f.borrow_mut().retain(|(s, _)| *s != src));
            FETCHED.with(|f| f.borrow_mut().push((src, fetched)));
            IN_FLIGHT.set(IN_FLIGHT.get().saturating_sub(1));
            ctx.request_repaint();
        });
    }
}

/// The file of `src` from its index's URLs, the best first: the next after any failure, while the
/// face is still wanted.
async fn fetch_face(src: &FaceRequest) -> Result<Vec<u8>, String> {
    let mut last = font_reasons::no_face_url();
    for url in &src.urls {
        if !FontDb::global().is_current_fetch(src) {
            break;
        }
        let abort = web_sys::AbortController::new().map_err(js)?;
        FETCHING.with(|f| {
            let mut f = f.borrow_mut();
            f.retain(|(s, _)| s != src);
            f.push((src.clone(), abort.clone()));
        });
        match fetch(url, &src.file.sha256, src.file.size, abort).await {
            Ok(bytes) => return Ok(bytes),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Stops the fetches of faces no longer wanted ([`FontDb::is_current_fetch`]): those the host's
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

/// The faces whose fetch ended since the last call, for [`crate::settle::settle_fetches`].
pub fn take_fetched() -> Vec<Fetched> {
    FETCHED.with(|f| std::mem::take(&mut *f.borrow_mut()))
}

/// The font indexes the host gives (RFC-0034 section 1), its whole set in place of the one it gave
/// before, read for the app's next frame ([`take_indexes`]), all or nothing: an index given by URL
/// is fetched, and one that can't be gives nothing of the set. The `n`th index of a set is the
/// host's index `page` (`page-2`, … after it). The last set given wins, however long its fetches
/// take. `wake` asks for a frame once the set is read. Only the hosting contract calls this
/// (section 7).
pub fn give_indexes(
    message: Result<Vec<FontIndex>, craft_web_host::FontsProblem>,
    wake: impl Fn() + 'static,
) -> Result<(), craft_web_host::FontsProblem> {
    let (generation, list) = INDEXES.with(|q| q.borrow_mut().submitted(message))?;
    wasm_bindgen_futures::spawn_local(async move {
        let read = read_indexes(list).await;
        if INDEXES.with(|q| q.borrow_mut().finish(generation, read)) {
            wake();
        }
    });
    Ok(())
}

async fn read_indexes(list: Vec<FontIndex>) -> IndexList {
    let mut read = Vec::with_capacity(list.len());
    for (i, index) in list.into_iter().enumerate() {
        let id = if i == 0 { "page".to_string() } else { format!("page-{}", i + 1) };
        let bytes = match index {
            FontIndex::Bytes(bytes) => bytes,
            FontIndex::Url { url, sha256 } => {
                let abort = web_sys::AbortController::new().map_err(js)?;
                fetch(&url, &sha256, craft_web_host::MAX_FONT_INDEX_BYTES as u64, abort).await?
            }
        };
        read.push((id, bytes));
    }
    Ok(read)
}

/// The latest index set the host gave ([`give_indexes`]), once it is read, or why it couldn't be.
pub fn take_indexes() -> Option<IndexList> {
    INDEXES.with(|q| q.borrow_mut().take())
}

/// The Subresource Integrity value, `sha256-<base64>`, of a file whose SHA-256 is `sha256` (64
/// lowercase hex digits, as the font store and the hosting contract have checked).
fn sha256_integrity(sha256: &str) -> String {
    let digest: Vec<u8> = (0..32).filter_map(|i| u8::from_str_radix(sha256.get(2 * i..2 * i + 2)?, 16).ok()).collect();
    format!("sha256-{}", vectorcraft_format::base64_encode(&digest))
}

/// GET `url`, whose file has the SHA-256 `sha256` (the browser checks it) and at most `max` bytes,
/// stopped by `abort` or once it takes longer than a file of that size may. No referrer is sent, and
/// credentials only to the page's own origin: the fetch tells nothing about the document or the
/// person beyond its URL (RFC-0034 section 2.4).
async fn fetch(url: &str, sha256: &str, max: u64, abort: web_sys::AbortController) -> Result<Vec<u8>, String> {
    let window = web_sys::window().ok_or("no window")?;
    let init = web_sys::RequestInit::new();
    init.set_method("GET");
    init.set_integrity(&sha256_integrity(sha256));
    init.set_referrer_policy(web_sys::ReferrerPolicy::NoReferrer);
    init.set_credentials(web_sys::RequestCredentials::SameOrigin);
    init.set_signal(Some(&abort.signal()));
    let on_timeout = {
        let abort = abort.clone();
        Closure::<dyn FnMut()>::new(move || abort.abort())
    };
    let timeout = font_timeout::for_size(max);
    let timer = window.set_timeout_with_callback_and_timeout_and_arguments_0(on_timeout.as_ref().unchecked_ref(), timeout).map_err(js)?;
    let result = async {
        let response: web_sys::Response = JsFuture::from(window.fetch_with_str_and_init(url, &init)).await.map_err(js)?.dyn_into().map_err(js)?;
        if !response.ok() {
            return Err(font_reasons::http_status(response.status(), url));
        }
        let (limit, received) = (usize::try_from(max).unwrap_or(usize::MAX), Cell::new(0));
        read_limited(response, limit, &received).await.map_err(|e| if received.get() > limit { font_reasons::too_large(url, limit) } else { e })
    }
    .await;
    window.clear_timeout_with_handle(timer);
    // Kept alive until the timer can no longer fire.
    drop(on_timeout);
    if abort.signal().aborted() {
        return result.map_err(|_| font_reasons::not_fetched(url));
    }
    if result.is_err() {
        // What is left of a file refused part way isn't downloaded.
        abort.abort();
    }
    result
}
