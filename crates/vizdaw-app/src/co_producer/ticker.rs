//! The time probe's pure state (Swift `MetricsTicker.swift`): when the next
//! sample is due, how long ago the last input was, and the main menu's
//! tracking session. It holds only times and a menu item's title: never a
//! key, a position or a window.

/// Timing for the time probe.
#[derive(Debug, Clone)]
pub struct MetricsTicker {
    sample_ms: u64,
    /// The time the next sample is due; None before the first.
    next_due: Option<u64>,
    last_due: Option<u64>,
    last_input: Option<u64>,
    menu_start: Option<u64>,
    chosen: Option<String>,
}

impl MetricsTicker {
    pub fn new(sample_ms: u64) -> Self {
        Self {
            sample_ms: sample_ms.max(1),
            next_due: None,
            last_due: None,
            last_input: None,
            menu_start: None,
            chosen: None,
        }
    }

    /// Only that some input happened at `ms`.
    pub fn input(&mut self, ms: u64) {
        self.last_input = Some(ms);
    }

    /// Seconds since the last input; None when there has been none.
    pub fn seconds_since_input(&self, ms: u64) -> Option<f64> {
        let last = self.last_input?;
        Some(ms.saturating_sub(last) as f64 / 1000.0)
    }

    /// True once per sample interval. The due times keep to a grid from the
    /// first, so a late tick does not push the next one out; after a gap
    /// (sleep, a stall) it is due once and the grid restarts half an
    /// interval on, between the timer's ticks.
    pub fn due(&mut self, ms: u64) -> bool {
        match (self.next_due, self.last_due) {
            (Some(next), Some(last)) if ms >= last => {
                if ms < next {
                    return false;
                }
                self.next_due = Some(if ms >= next + self.sample_ms {
                    ms + self.sample_ms / 2
                } else {
                    next + self.sample_ms
                });
            }
            // The first sample, or the clock was set back.
            _ => self.next_due = Some(ms + self.sample_ms),
        }
        self.last_due = Some(ms);
        true
    }

    /// The main menu began tracking; a second begin restarts the session.
    pub fn menu_began(&mut self, ms: u64) {
        self.menu_start = Some(ms);
        self.chosen = None;
    }

    /// The item chosen while the menu tracks; the last one is kept.
    pub fn menu_chose(&mut self, title: &str) {
        if self.menu_start.is_some() {
            self.chosen = Some(title.to_owned());
        }
    }

    /// The session's length and chosen item; None with no session begun.
    pub fn menu_ended(&mut self, ms: u64) -> Option<(u64, Option<String>)> {
        let start = self.menu_start.take()?;
        let made = self.chosen.take();
        Some((ms.saturating_sub(start), made))
    }
}
