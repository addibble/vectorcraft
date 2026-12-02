//! Link sources (`links.addSources`): the linked files the embedding page can supply.
//! [`fetch_requested`] fetches each file the engine asks for
//! (`vectorcraft_engine::link_sources::requests`), at most [`PARALLEL`] at once, and keeps the
//! bytes, with the request they answer, until the app's next frame hands them to the engine
//! ([`take_fetched`]: one the source's new URL or a later request has overtaken is dropped there). A
//! request the engine no longer waits for ([`vectorcraft_engine::link_sources::awaits`]: its
//! source moved, or a larger one overtook it) is not started, and one under way is given up. A
//! file larger than the engine takes is refused by its `Content-Length` before its body is read,
//! and otherwise before its bytes are copied into the app's memory. The page's own cookies go with
//! each fetch, as with any same-origin request.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use vectorcraft_engine::link_sources::{MAX_SUPPLIED, SourceRequest};
use wasm_bindgen::JsCast as _;
use wasm_bindgen::closure::Closure;
use wasm_bindgen_futures::JsFuture;

/// Fetches at once, leaving the connection to the app's own requests.
const PARALLEL: usize = 4;
/// A fetch given up after this long.
const TIMEOUT_MS: i32 = 120_000;

thread_local! {
    /// Files fetched and not yet handed to the engine: (the request, bytes).
    static FETCHED: RefCell<Vec<(SourceRequest, Vec<u8>)>> = const { RefCell::new(Vec::new()) };
    /// Fetches that failed: (the request, why).
    static FAILED: RefCell<Vec<(SourceRequest, String)>> = const { RefCell::new(Vec::new()) };
    /// Files asked for and not fetched yet, waiting for a free fetch.
    static WAITING: RefCell<VecDeque<SourceRequest>> = const { RefCell::new(VecDeque::new()) };
    /// Fetches under way (at most [`PARALLEL`]), each with what gives it up.
    static IN_FLIGHT: RefCell<Vec<(u64, SourceRequest, web_sys::AbortController)>> = const { RefCell::new(Vec::new()) };
    /// The next fetch's number.
    static NEXT: Cell<u64> = const { Cell::new(0) };
}

/// Fetch, in the background, the files the engine asks for now: at most [`PARALLEL`] at once, the
/// rest when one finishes (each asks `ctx` for a frame, whose call here starts the next). Those the
/// engine no longer waits for are dropped from the queue, and given up when under way.
pub fn fetch_requested(ctx: &egui::Context, session: &vectorcraft_engine::Session) {
    use vectorcraft_engine::link_sources::{awaits, requests, set_fetcher};
    set_fetcher(true);
    WAITING.with(|w| {
        let mut w = w.borrow_mut();
        w.extend(requests(session));
        w.retain(awaits);
    });
    IN_FLIGHT.with(|f| {
        for (_, req, abort) in f.borrow().iter() {
            if !awaits(req) {
                abort.abort();
            }
        }
    });
    while IN_FLIGHT.with(|f| f.borrow().len()) < PARALLEL {
        // The controller first: one the browser can't make leaves the request waiting, not lost.
        if WAITING.with(|w| w.borrow().is_empty()) {
            break;
        }
        let Ok(abort) = web_sys::AbortController::new() else { break };
        let Some(req) = WAITING.with(|w| w.borrow_mut().pop_front()) else { break };
        let id = NEXT.get();
        NEXT.set(id + 1);
        IN_FLIGHT.with(|f| f.borrow_mut().push((id, req.clone(), abort.clone())));
        let ctx = ctx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            match fetch(&req.url, &abort).await {
                Ok(bytes) => FETCHED.with(|f| f.borrow_mut().push((req, bytes))),
                Err(e) => {
                    log::warn!("link source {}: {e}", req.path);
                    FAILED.with(|f| f.borrow_mut().push((req, e)));
                }
            }
            IN_FLIGHT.with(|f| f.borrow_mut().retain(|(n, ..)| *n != id));
            ctx.request_repaint();
        });
    }
}

/// The files fetched since the last call: (the request, bytes).
pub fn take_fetched() -> Vec<(SourceRequest, Vec<u8>)> {
    FETCHED.with(|f| std::mem::take(&mut *f.borrow_mut()))
}

/// The fetches that failed since the last call: (the request, why).
pub fn take_failed() -> Vec<(SourceRequest, String)> {
    FAILED.with(|f| std::mem::take(&mut *f.borrow_mut()))
}

/// The file at `url` (relative to the page), given up after [`TIMEOUT_MS`] or when `abort` aborts;
/// one larger than the engine takes is refused by its `Content-Length` before its body is read, else
/// before its bytes are copied into the app's memory.
async fn fetch(url: &str, abort: &web_sys::AbortController) -> Result<Vec<u8>, String> {
    let window = web_sys::window().ok_or("no window")?;
    let init = web_sys::RequestInit::new();
    init.set_method("GET");
    init.set_signal(Some(&abort.signal()));
    let on_timeout = {
        let abort = abort.clone();
        Closure::<dyn FnMut()>::new(move || abort.abort())
    };
    let timer = window.set_timeout_with_callback_and_timeout_and_arguments_0(on_timeout.as_ref().unchecked_ref(), TIMEOUT_MS).map_err(js)?;
    let result = async {
        let response: web_sys::Response = JsFuture::from(window.fetch_with_str_and_init(url, &init)).await.map_err(js)?.dyn_into().map_err(js)?;
        if !response.ok() {
            return Err(format!("HTTP {} for {url}", response.status()));
        }
        let length = response.headers().get("content-length").ok().flatten().and_then(|l| l.trim().parse::<u64>().ok());
        if length.is_some_and(|l| l > MAX_SUPPLIED as u64) {
            abort.abort();
            return Err(format!("{url} is larger than {} MB", MAX_SUPPLIED >> 20));
        }
        let buffer = JsFuture::from(response.array_buffer().map_err(js)?).await.map_err(js)?;
        let bytes = js_sys::Uint8Array::new(&buffer);
        if bytes.length() as usize > MAX_SUPPLIED {
            return Err(format!("{url} is larger than {} MB", MAX_SUPPLIED >> 20));
        }
        Ok(bytes.to_vec())
    }
    .await;
    window.clear_timeout_with_handle(timer);
    // Kept alive until the timer can no longer fire.
    drop(on_timeout);
    result
}

fn js(e: wasm_bindgen::JsValue) -> String {
    format!("{e:?}")
}
