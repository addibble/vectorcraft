//! The last of a sequence of requests whose results arrive in any order: each request takes the
//! next generation, and a result is kept only while it is the latest request's. The host's
//! `fonts` messages go through one, so the last message wins however long each one's index fetches
//! take (RFC-0034: each message gives the host's whole set).

/// The latest request's result, once it arrives ([`Latest::take`]).
pub struct Latest<T> {
    started: u64,
    ready: Option<T>,
}

impl<T> Default for Latest<T> {
    fn default() -> Self {
        Latest { started: 0, ready: None }
    }
}

impl<T> Latest<T> {
    /// A new request: its generation, which its result is given with. A result not taken yet of an
    /// earlier request is dropped.
    pub fn start(&mut self) -> u64 {
        self.started += 1;
        self.ready = None;
        self.started
    }

    /// Even an invalid replacement retires pending and unread results.
    pub fn submitted<I, E>(&mut self, message: Result<I, E>) -> Result<(u64, I), E> {
        let generation = self.start();
        message.map(|list| (generation, list))
    }

    /// The result of request `generation`: kept when it is the latest request's, else dropped.
    /// Returns whether it was kept.
    pub fn finish(&mut self, generation: u64, value: T) -> bool {
        if generation != self.started {
            return false;
        }
        self.ready = Some(value);
        true
    }

    /// The latest request's result, once, when it has arrived.
    pub fn take(&mut self) -> Option<T> {
        self.ready.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_font_message_leaves_no_earlier_index_waiting_to_install() {
        let mut latest = Latest::default();
        let (old, _) = latest.submitted(Ok::<_, ()>("slow index")).unwrap();
        assert!(latest.submitted(Err::<(), _>("empty list")).is_err());
        assert!(!latest.finish(old, "stale fonts"));
        assert!(latest.take().is_none());
    }

    /// A request's result that arrives after a later request started is dropped, and the later
    /// one's is kept, in whichever order they arrive.
    #[test]
    fn the_last_request_wins_whatever_order_results_arrive_in() {
        let mut latest = Latest::default();
        let (first, second) = (latest.start(), latest.start());
        assert!(latest.finish(second, "second"));
        assert!(!latest.finish(first, "first"), "an older request's late result is dropped");
        assert_eq!(latest.take(), Some("second"));
        assert_eq!(latest.take(), None, "taken once");

        let first = latest.start();
        assert!(latest.finish(first, "early"));
        let second = latest.start();
        assert_eq!(latest.take(), None, "a result not taken is dropped when a later request starts");
        assert!(latest.finish(second, "late"));
        assert_eq!(latest.take(), Some("late"));
    }
}
