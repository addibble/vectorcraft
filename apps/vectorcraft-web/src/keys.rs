//! Shortcuts the browser would also act on. Many of the app's Cmd and Ctrl chords are the
//! browser's too: the View menu's `Cmd+=`, `Cmd+-` and `Cmd+0` zoom the page, Edit's `Cmd+Z` and
//! `Cmd+Shift+Z` undo and redo in the browser (in Safari, Undo Close Tab when the page has nothing
//! to undo), `Cmd+[` and `Cmd+]` go back and forward, `Cmd+F` finds. eframe lets them through, so
//! the browser acted on them as well. For a press the keymap in effect binds (the user's shortcuts
//! included), the page's default action is cancelled; the key still reaches egui, which runs the
//! command (or a text field its own undo). A few chords never reach a page at all (Safari's
//! `Cmd+L`, Chrome's `Cmd+T`, `Cmd+W` and `Cmd+N`): the browser keeps those.

use craft::keymap::Chord;
// PLAN: assumed path `craft::ui::runtime::commands` for the ui contract's `commands` module.
#[cfg(target_arch = "wasm32")]
use craft::ui::runtime::commands;
use egui::{Key, Modifiers};

/// The chord of a key press the browser's own action may be cancelled for. `key` is the event's
/// `key` (the character typed), `code` its `code` (the key's position), `modifiers` as eframe
/// reports them, and `alt_graph` whether AltGr is held.
///
/// Only Cmd and Ctrl presses: a plain or Shift press types (cancelling it would drop the
/// character it types), and so does AltGr, which Windows reports as Ctrl and Alt held. Cut, Copy
/// and Paste (with any other modifiers) are left to the browser, whose clipboard events carry
/// their text, and Reload too, as eframe leaves them.
pub(crate) fn browser_chord(key: &str, code: &str, modifiers: Modifiers, alt_graph: bool) -> Option<Chord> {
    if !(modifiers.ctrl || modifiers.mac_cmd) || alt_graph {
        return None;
    }
    let key = Key::from_name(key).or(Key::from_name(code))?;
    if matches!(key, Key::C | Key::V | Key::X | Key::R) {
        return None;
    }
    vectorcraft_ui_egui::keymap::chord_of_press(key, modifiers, vectorcraft_ui_egui::keymap::platform())
}

/// Whether the browser's own action for a key press is cancelled: the keymap in effect, the
/// user's shortcuts included, binds its chord. Before the first frame nothing is bound.
#[cfg(target_arch = "wasm32")]
pub(crate) fn kept_from_browser(ctx: &egui::Context, key: &str, code: &str, modifiers: Modifiers, alt_graph: bool) -> bool {
    browser_chord(key, code, modifiers, alt_graph).is_some_and(|chord| commands::holder(ctx, &chord).is_some())
}

/// The chord of any key press the app may run (a tool's `V` as well as a command's chord); `None` with AltGr held,
/// which types.
pub(crate) fn press_chord(key: &str, code: &str, modifiers: Modifiers, alt_graph: bool) -> Option<Chord> {
    if alt_graph {
        return None;
    }
    let key = Key::from_name(key).or(Key::from_name(code))?;
    vectorcraft_ui_egui::keymap::chord_of_press(key, modifiers, vectorcraft_ui_egui::keymap::platform())
}

/// Whether a press that went to the page's body, with nothing on the page holding the keyboard, is pressed on the
/// canvas: the page holds nothing but the app, so a key the app binds (`kept`, [`kept_from_browser`]; or with no Cmd or
/// Ctrl, a chord the keymap binds: `bound`, a tool's `V`) or a key the canvas acts on itself ([`canvas_key`]: Delete,
/// an arrow, Escape) is the app's. Any other key stays with the browser: a Cmd or Ctrl chord the app doesn't bind
/// (Copy, Reload), AltGr, Alt and an arrow (Back and Forward), F11 (Full Screen), and Tab, alone or with Shift, so the
/// keyboard can move from the editor to the rest of the page.
pub(crate) fn pressed_on_canvas(key: &str, code: &str, modifiers: Modifiers, alt_graph: bool, kept: bool, bound: impl Fn(&Chord) -> bool) -> bool {
    if kept {
        return true;
    }
    if Key::from_name(key).or(Key::from_name(code)) == Some(Key::Tab) {
        return false;
    }
    if modifiers.ctrl || modifiers.mac_cmd || alt_graph {
        return false;
    }
    canvas_key(key, code, modifiers) || press_chord(key, code, modifiers, alt_graph).is_some_and(|chord| bound(&chord))
}

/// The keys the canvas acts on without the keymap, pressed alone or with Shift: Enter and Escape (a tool's), Delete and Backspace (Clear), Space (the Hand tool held) and the arrows (a nudge; Shift nudges further).
fn canvas_key(key: &str, code: &str, modifiers: Modifiers) -> bool {
    if modifiers.alt {
        return false;
    }
    let named = Key::from_name(key).or(Key::from_name(code));
    matches!(
        named,
        Some(Key::Enter | Key::Escape | Key::Delete | Key::Backspace | Key::Space | Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown)
    ) || code == "Space"
}

/// The egui context of the running app; empty until the first start fills it, and filled again by
/// every restart after the graphics were lost.
#[cfg(target_arch = "wasm32")]
pub(crate) type ContextSlot = std::rc::Rc<std::cell::RefCell<Option<egui::Context>>>;

/// The modifiers of a key event as eframe reports them to egui (its `modifiers_from_kb_event`).
#[cfg(target_arch = "wasm32")]
fn modifiers(e: &web_sys::KeyboardEvent) -> Modifiers {
    Modifiers { alt: e.alt_key(), ctrl: e.ctrl_key(), shift: e.shift_key(), mac_cmd: e.meta_key(), command: e.ctrl_key() || e.meta_key() }
}

/// Whether the app has the keyboard for this event: it went to the canvas, or to the text input
/// eframe places right after it while a text field has the focus. Elsewhere (the page's body, a
/// file input) eframe ignores the key, so the browser keeps it.
#[cfg(target_arch = "wasm32")]
fn to_the_app(e: &web_sys::KeyboardEvent) -> bool {
    use wasm_bindgen::JsCast as _;
    let Some(target) = e.target() else { return false };
    if target.has_type::<web_sys::HtmlCanvasElement>() {
        return true;
    }
    target
        .dyn_ref::<web_sys::HtmlInputElement>()
        .and_then(|input| input.previous_element_sibling())
        .is_some_and(|before| before.has_type::<web_sys::HtmlCanvasElement>())
}

/// Whether nothing on the page has the keyboard: the event went to its body (or the document), as it does once a text
/// field lets go of the focus without giving it back to the canvas. Where the page holds nothing but the app, such a key
/// is the app's.
#[cfg(target_arch = "wasm32")]
fn to_the_page(e: &web_sys::KeyboardEvent) -> bool {
    use wasm_bindgen::JsCast as _;
    let Some(target) = e.target() else { return false };
    target.has_type::<web_sys::Document>() || target.dyn_ref::<web_sys::Element>().is_some_and(|el| matches!(el.tag_name().as_str(), "BODY" | "HTML"))
}

/// The app's canvas given the keyboard and the press `e` pressed on it again, so egui runs it (eframe reads keys only
/// from the canvas and its text input).
#[cfg(target_arch = "wasm32")]
fn press_on_canvas(e: &web_sys::KeyboardEvent) {
    use wasm_bindgen::JsCast as _;
    // The app's own canvas, by its id (a new one after a graphics restart keeps it).
    let Some(canvas) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id(crate::web::CANVAS_ID))
        .and_then(|c| c.dyn_into::<web_sys::HtmlCanvasElement>().ok())
    else {
        return;
    };
    // Focus failing only leaves the key unpressed, as it was.
    let _ = canvas.focus();
    let init = web_sys::KeyboardEventInit::new();
    init.set_key(&e.key());
    init.set_code(&e.code());
    init.set_location(e.location());
    init.set_repeat(e.repeat());
    init.set_ctrl_key(e.ctrl_key());
    init.set_meta_key(e.meta_key());
    init.set_alt_key(e.alt_key());
    init.set_shift_key(e.shift_key());
    init.set_bubbles(true);
    init.set_cancelable(true);
    init.set_composed(true);
    if let Ok(press) = web_sys::KeyboardEvent::new_with_keyboard_event_init_dict("keydown", &init) {
        // Whether egui took it is the canvas's own business; the browser's action is cancelled.
        let _ = canvas.dispatch_event(&press);
    }
}

/// Cancel the page's default action for [`kept_from_browser`] presses, before eframe's listener
/// sees the event (it doesn't stop it). The framework cancels no browser default itself, so this
/// listener stays; it reads the context from `ctx` because it is installed before the first frame.
/// A press with nothing on the page holding the keyboard ([`to_the_page`]: after a text field let go) is pressed on
/// the canvas instead when it is the app's ([`pressed_on_canvas`]): Cmd+S saves rather than the browser's Save Page,
/// and `V` picks the Selection tool. Not with `body` false: the canvas is one element of a page of its host's then, whose
/// body's keys are the page's.
#[cfg(target_arch = "wasm32")]
pub(crate) fn keep_app_keys(ctx: ContextSlot, body: bool) {
    use wasm_bindgen::JsCast as _;
    let Some(window) = web_sys::window() else { return };
    let on_key = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(move |e: web_sys::KeyboardEvent| {
        // An IME's keys are its own until it commits.
        if e.is_composing() {
            return;
        }
        let Some(ctx) = ctx.borrow().clone() else { return };
        let (app, alt_graph) = (to_the_app(&e), e.get_modifier_state("AltGraph"));
        let page = body && !app && to_the_page(&e);
        let kept = (app || page) && kept_from_browser(&ctx, &e.key(), &e.code(), modifiers(&e), alt_graph);
        let bound = |chord: &Chord| commands::holder(&ctx, chord).is_some();
        if !(kept || (page && pressed_on_canvas(&e.key(), &e.code(), modifiers(&e), alt_graph, kept, bound))) {
            return;
        }
        e.prevent_default();
        if page {
            // Pressed again once this listener has returned: the press on the canvas reaches this listener too, which
            // can't run inside itself.
            let press = e.clone();
            wasm_bindgen_futures::spawn_local(async move { press_on_canvas(&press) });
        }
    });
    if let Err(e) = window.add_event_listener_with_callback_and_bool("keydown", on_key.as_ref().unchecked_ref(), true) {
        log::error!("couldn't follow keydown events: {e:?}");
    }
    // The listener lives as long as the page.
    on_key.forget();
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft::keymap::{Key as ChordKey, Mods};

    /// Cmd as egui reports it on this platform: the Command key on macOS, Ctrl elsewhere.
    fn cmd() -> Modifiers {
        if cfg!(target_os = "macos") { Modifiers::MAC_CMD | Modifiers::COMMAND } else { Modifiers::CTRL | Modifiers::COMMAND }
    }

    #[test]
    fn the_keymaps_chords_are_kept_from_the_browser() {
        for (key, code, mods, want) in [
            ("=", "Equal", cmd(), Chord::new(Mods::CMD, ChordKey::Equals)),
            ("-", "Minus", cmd(), Chord::parse("Cmd+-").unwrap()),
            ("0", "Digit0", cmd(), Chord::parse("Cmd+0").unwrap()),
            ("z", "KeyZ", cmd(), Chord::parse("Cmd+Z").unwrap()),
            ("Z", "KeyZ", cmd() | Modifiers::SHIFT, Chord::parse("Cmd+Shift+Z").unwrap()),
            ("[", "BracketLeft", cmd(), Chord::parse("Cmd+[").unwrap()),
        ] {
            assert_eq!(browser_chord(key, code, mods, false), Some(want), "{key} ({code}) {mods:?}");
        }
    }

    #[test]
    fn typing_the_clipboard_and_reload_stay_with_the_browser() {
        for (key, code, mods) in [
            // Typing: plain and Shift presses.
            ("z", "KeyZ", Modifiers::NONE),
            ("Z", "KeyZ", Modifiers::SHIFT),
            ("=", "Equal", Modifiers::NONE),
            // The clipboard's events carry the text; Paste and Match Style is Shift+Cmd+V.
            ("c", "KeyC", cmd()),
            ("x", "KeyX", cmd()),
            ("v", "KeyV", cmd()),
            ("V", "KeyV", cmd() | Modifiers::SHIFT),
            ("r", "KeyR", cmd()),
        ] {
            assert!(browser_chord(key, code, mods, false).is_none(), "{key} ({code}) {mods:?}");
        }
        // AltGr+Z types ż on a Polish layout, reported as Ctrl and Alt held on Windows.
        let ctrl_alt = Modifiers::CTRL | Modifiers::COMMAND | Modifiers::ALT;
        assert!(browser_chord("ż", "KeyZ", ctrl_alt, true).is_none());
        assert!(browser_chord("}", "Digit0", ctrl_alt, true).is_none());
    }

    #[test]
    fn a_press_on_the_page_body_is_the_apps_unless_the_browser_keeps_it() {
        // `V` and `P` bound (as the tools are), and the keys the canvas acts on, alone or with Shift: the canvas's.
        let tools = [Chord::parse("V").unwrap(), Chord::parse("P").unwrap()];
        let bound = |chord: &Chord| tools.contains(chord);
        for (key, code, mods) in [
            ("v", "KeyV", Modifiers::NONE),
            ("p", "KeyP", Modifiers::NONE),
            ("Delete", "Delete", Modifiers::NONE),
            ("Backspace", "Backspace", Modifiers::NONE),
            ("Escape", "Escape", Modifiers::NONE),
            ("Enter", "Enter", Modifiers::NONE),
            (" ", "Space", Modifiers::NONE),
            ("ArrowLeft", "ArrowLeft", Modifiers::NONE),
            ("ArrowDown", "ArrowDown", Modifiers::SHIFT),
        ] {
            assert!(pressed_on_canvas(key, code, mods, false, false, bound), "{key} ({code}) {mods:?}");
        }
        // An unbound plain key types into nothing: the browser's.
        assert!(!pressed_on_canvas("q", "KeyQ", Modifiers::NONE, false, false, bound));
        // A bound chord: the canvas's; an unbound one (Copy, Reload) and AltGr: the browser's.
        assert!(pressed_on_canvas("s", "KeyS", cmd(), false, true, bound));
        assert!(!pressed_on_canvas("c", "KeyC", cmd(), false, false, bound));
        assert!(!pressed_on_canvas("ż", "KeyZ", Modifiers::CTRL | Modifiers::ALT, true, false, bound));
        // Tab, alone or with Shift, moves the page's focus, bound or not.
        let tab = |chord: &Chord| *chord == Chord::parse("Tab").unwrap() || bound(chord);
        for mods in [Modifiers::NONE, Modifiers::SHIFT] {
            assert!(!pressed_on_canvas("Tab", "Tab", mods, false, false, tab), "Tab {mods:?}");
        }
        // Keys the app binds to nothing stay with the browser: Alt+arrows (Back and Forward) and F11 (Full Screen).
        for (key, code, mods) in
            [("ArrowLeft", "ArrowLeft", Modifiers::ALT), ("ArrowRight", "ArrowRight", Modifiers::ALT), ("F11", "F11", Modifiers::NONE)]
        {
            assert!(!pressed_on_canvas(key, code, mods, false, false, bound), "{key} ({code}) {mods:?}");
        }
    }
}
