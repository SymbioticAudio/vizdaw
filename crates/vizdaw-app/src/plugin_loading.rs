//! The plug-ins a song is loading, counted for the bar above the editors:
//! "Loading plug-ins, 3 of 12…". The core finishes them a few at a time
//! between frames, so opening a song with heavy ones takes a while.

use std::time::{Duration, Instant};

/// How long a batch loads before its bar shows: a quick one shows none.
pub const SHOW_AFTER: Duration = Duration::from_millis(500);

/// One batch: from the first plug-in loading until none is.
#[derive(Debug, Clone, Copy, Default)]
pub struct PluginLoading {
    /// Those still loading.
    left: u32,
    /// The batch's plug-ins, with any added while it runs.
    total: u32,
    since: Option<Instant>,
    slow: bool,
}

impl PluginLoading {
    /// `left` plug-ins are loading at `now`; true when the bar changed.
    pub fn note(&mut self, left: u32, now: Instant) -> bool {
        let before = self.shown();
        if left == 0 {
            *self = Self::default();
        } else {
            let since = *self.since.get_or_insert(now);
            self.total += left.saturating_sub(self.left);
            self.left = left;
            self.slow |= now.duration_since(since) >= SHOW_AFTER;
        }
        self.shown() != before
    }

    /// Some plug-in is loading (whether the bar shows or not).
    pub fn running(&self) -> bool {
        self.left > 0
    }

    /// Which plug-in loads now, of how many: `None` while the bar is
    /// hidden (one plug-in alone never shows it).
    pub fn shown(&self) -> Option<(u32, u32)> {
        (self.slow && self.total > 1).then(|| (self.total - self.left + 1, self.total))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_batch_counts_up_and_goes() {
        let t = Instant::now();
        let mut l = PluginLoading::default();
        assert!(!l.note(0, t));
        assert!(!l.note(12, t));
        assert!(!l.note(11, t + Duration::from_millis(499)), "still quick");
        assert!(l.note(10, t + SHOW_AFTER));
        assert_eq!(l.shown(), Some((3, 12)));
        assert!(!l.note(10, t + SHOW_AFTER * 2), "nothing new");
        // Two more arrive while one finishes.
        assert!(l.note(11, t + SHOW_AFTER * 3));
        assert_eq!(l.shown(), Some((3, 13)));
        assert!(l.note(0, t + SHOW_AFTER * 4));
        assert_eq!(l.shown(), None);
        // The next batch starts over.
        assert!(!l.note(2, t + SHOW_AFTER * 5));
        assert_eq!(l.shown(), None);
    }

    #[test]
    fn one_plug_in_alone_shows_no_bar() {
        let t = Instant::now();
        let mut l = PluginLoading::default();
        l.note(1, t);
        assert!(!l.note(1, t + SHOW_AFTER * 4));
        assert_eq!(l.shown(), None);
    }
}
