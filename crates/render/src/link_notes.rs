//! What the renderers note of the linked images they draw, for a host that supplies linked files
//! (the engine's link sources): the images drawn magnified past the pixels they show, whose files
//! it asks for, and the files drawn, so that those not drawn for longest are dropped first when
//! memory is short. Drawing reads nothing of it.

use std::collections::{BTreeSet, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};

#[derive(Default)]
struct Notes {
    /// The keys of linked images drawn magnified past the pixels they show.
    wanted: BTreeSet<String>,
    /// The addresses of the bytes of the linked files drawn.
    shown: HashSet<usize>,
}

static NOTES: LazyLock<Mutex<Notes>> = LazyLock::new(Mutex::default);

fn notes() -> MutexGuard<'static, Notes> {
    NOTES.lock().unwrap_or_else(PoisonError::into_inner)
}

static TRACKING: AtomicBool = AtomicBool::new(false);

/// Start tracking links when a host can consume the drawing notes.
pub fn note_shown_files() {
    TRACKING.store(true, Ordering::Relaxed);
}

pub(crate) fn tracking() -> bool {
    TRACKING.load(Ordering::Relaxed)
}

/// Linked image `key` was drawn from `bytes`; with `magnified`, past the pixels they hold.
pub(crate) fn drawn(key: &str, bytes: &Arc<Vec<u8>>, magnified: bool) {
    if !tracking() {
        return;
    }
    let mut n = notes();
    n.shown.insert(Arc::as_ptr(bytes) as usize);
    if magnified && !n.wanted.contains(key) {
        n.wanted.insert(key.to_string());
    }
}

/// Were linked images drawn magnified past the pixels they show since [`take_wanted`] was last called?
pub fn has_wanted() -> bool {
    !notes().wanted.is_empty()
}

/// The keys of the linked images drawn magnified past the pixels they show since the last call.
pub fn take_wanted() -> BTreeSet<String> {
    std::mem::take(&mut notes().wanted)
}

/// The addresses of the bytes of the linked files drawn since the last call.
pub fn take_shown() -> HashSet<usize> {
    std::mem::take(&mut notes().shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawing_without_a_link_host_keeps_no_picture_keys() {
        drawn("desktop", &Arc::new(vec![1]), true);
        assert!(!take_wanted().contains("desktop"));
    }
}
