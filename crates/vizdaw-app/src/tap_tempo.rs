//! Tap tempo. [`TapRun`] counts one run of taps; it knows nothing of the
//! song, and its times are nanoseconds on any one clock that never runs
//! back. The document's taps set the tempo in force at the playhead of the
//! first one, once, when the run ends; their clock is
//! [`looper::host_ns`]'s, which learned MIDI messages are timed on too.

use std::collections::VecDeque;
use std::time::Instant;

use vizdaw_ffi::blocks::BlockKind;
use vizdaw_ffi::events::TempoPointRow;

use crate::document::DocumentModel;
use crate::interchange::NO_SEQUENCE;
use crate::looper;
use crate::position::{Bbu, beat_ticks};
use crate::transport_fields::{
    ReadoutEntry, TransportField, commit_readout, readout_entry, readout_refusal,
};

/// Fewer taps than this change nothing, so a stray click is harmless.
pub const TAPS_NEEDED: usize = 4;
/// Only this many of the newest taps are averaged.
pub const TAPS_AVERAGED: usize = 8;

/// Taps closer together than this are one tap.
const BOUNCE_NS: u64 = 40_000_000;
/// The longest a run waits for its next tap.
const LONGEST_WAIT_NS: u64 = 2_000_000_000;
/// How much longer [`TapRun::over`] waits, for a tap still on its way.
const LATE_NS: u64 = 50_000_000;

/// What became of one tap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tapped {
    /// It is in the run.
    Counted,
    /// A bounce, or timed before the last tap.
    Ignored,
    /// It came after the run's end and is not in the run.
    RunOver,
}

/// One run of taps, from its first.
#[derive(Debug, Clone)]
pub struct TapRun {
    /// The times of the newest taps, oldest first; never empty.
    recent: VecDeque<u64>,
    count: usize,
    quarters_per_beat: f64,
}

impl TapRun {
    /// `quarters_per_beat`: `Meter::beat_ticks() / PPQ` at the run's place.
    pub fn start(at_ns: u64, quarters_per_beat: f64) -> TapRun {
        TapRun {
            recent: VecDeque::from([at_ns]),
            count: 1,
            quarters_per_beat,
        }
    }

    pub fn tap(&mut self, at_ns: u64) -> Tapped {
        let gap = match at_ns.checked_sub(self.last()) {
            Some(gap) if gap >= BOUNCE_NS => gap,
            _ => return Tapped::Ignored,
        };
        if !self.in_time(gap) {
            return Tapped::RunOver;
        }
        if self.recent.len() == TAPS_AVERAGED {
            self.recent.pop_front();
        }
        self.recent.push_back(at_ns);
        self.count += 1;
        Tapped::Counted
    }

    /// Every tap of the run, not only those averaged.
    pub fn count(&self) -> usize {
        self.count
    }

    /// Quarter notes a minute to 0.1, from the second tap on.
    pub fn bpm(&self) -> Option<f64> {
        let (span, beats) = self.span();
        if beats == 0 {
            return None;
        }
        let bpm = 60e9 * beats as f64 * self.quarters_per_beat / span as f64;
        Some((bpm * 10.0).round() / 10.0)
    }

    /// True once a tap can no longer join, allowing for one delivered late.
    pub fn over(&self, now_ns: u64) -> bool {
        !self.in_time(now_ns.saturating_sub(self.last()).saturating_sub(LATE_NS))
    }

    /// The tempo the run asks for: none under [`TAPS_NEEDED`] taps.
    pub fn result(&self) -> Option<f64> {
        self.bpm().filter(|_| self.count >= TAPS_NEEDED)
    }

    fn last(&self) -> u64 {
        self.recent.back().copied().unwrap_or_default()
    }

    /// The time the averaged taps cover, and how many beats that is.
    fn span(&self) -> (u64, u64) {
        let first = self.recent.front().copied().unwrap_or_default();
        (self.last() - first, self.recent.len() as u64 - 1)
    }

    /// Whether a tap `gap_ns` after the last is still of this run: at most two
    /// beats, and never more than [`LONGEST_WAIT_NS`].
    fn in_time(&self, gap_ns: u64) -> bool {
        let (span, beats) = self.span();
        // Multiplied out, so that exactly two beats is exact.
        gap_ns <= LONGEST_WAIT_NS && (beats == 0 || gap_ns * beats <= 2 * span)
    }
}

/// A run of taps on a document.
pub(crate) struct Taps {
    run: TapRun,
    /// The tempo it changes, fixed at the first tap.
    entry: ReadoutEntry,
    /// That tempo's BPM then: a run never writes over a later edit.
    bpm: Option<f64>,
}

impl DocumentModel {
    /// One tap, at `host_time_ns` on [`looper::host_ns`]'s clock (`None`:
    /// now). The first starts a run, unless the tempo cannot be changed now;
    /// the status line says why, else how many taps there are.
    pub fn tap_tempo(&mut self, host_time_ns: Option<u64>) {
        let at = host_time_ns.unwrap_or_else(|| looper::host_ns(Instant::now()));
        match self.taps.as_mut().map(|t| t.run.tap(at)) {
            Some(Tapped::Ignored) => return,
            Some(Tapped::Counted) => {}
            Some(Tapped::RunOver) | None => {
                self.end_taps();
                self.start_taps(at);
            }
        }
        if let Some(t) = &self.taps {
            let n = t.run.count();
            self.say(format!("Tap {n} of at least {TAPS_NEEDED}. Esc cancels."));
        }
    }

    /// Ends a run that no tap can join any more at `now_ns`.
    pub fn tap_poll(&mut self, now_ns: u64) {
        if self.taps.as_ref().is_some_and(|t| t.run.over(now_ns)) {
            self.end_taps();
        }
    }

    /// Drops the run. True if there was one.
    pub fn cancel_taps(&mut self) -> bool {
        let tapping = self.taps.take().is_some();
        if tapping {
            self.set_status(None);
        }
        tapping
    }

    /// The speed of the run, from its second tap: "\u{2248} 96.4".
    pub fn tap_readout(&self) -> Option<String> {
        let bpm = self.taps.as_ref()?.run.bpm()?;
        Some(format!("\u{2248} {bpm:.1}"))
    }

    /// A run of taps goes on.
    pub fn tapping(&self) -> bool {
        self.taps.is_some()
    }

    fn start_taps(&mut self, at_ns: u64) {
        let _ = self.poll_transport();
        if let Some(why) = readout_refusal(self) {
            self.say(why.into());
            return;
        }
        let playhead = self.last_transport().tick;
        let Some(entry) = readout_entry(self, TransportField::Tempo, playhead) else {
            self.say(NO_SEQUENCE.into());
            return;
        };
        let meter = self.sequence_info(entry.seq()).map(|i| i.meter.as_slice());
        let beat = beat_ticks(playhead, meter.unwrap_or_default());
        let quarters = beat as f64 / crate::arrangement::PPQ as f64;
        let bpm = self.tapped_tempo(&entry).map(|(point, _)| point.bpm);
        self.taps = Some(Taps {
            run: TapRun::start(at_ns, quarters),
            entry,
            bpm,
        });
    }

    /// Ends the run, if there is one, and sets its tempo in one undo step.
    fn end_taps(&mut self) {
        let Some(Taps {
            run,
            entry,
            bpm: old,
        }) = self.taps.take()
        else {
            return;
        };
        let Some(bpm) = run.result() else {
            self.say(format!(
                "Tap at least {TAPS_NEEDED} times. Nothing was changed."
            ));
            return;
        };
        let before = self.tapped_tempo(&entry);
        if let Some((point, _)) = &before
            && Some(point.bpm) != old
        {
            self.say("The tempo changed while you tapped, so your taps were not used.".into());
            return;
        }
        // Refused, or with the tempo gone, it has said why.
        if !commit_readout(self, TransportField::Tempo, &format!("{bpm:.1}"), &entry) {
            return;
        }
        let Some((point, place)) = before else { return };
        if point.bpm == bpm {
            self.say(format!("Tempo is already {bpm} BPM. Nothing was changed."));
            return;
        }
        let audio = if self.shows_audio() {
            " The audio here no longer fits the bars."
        } else {
            ""
        };
        self.say(format!(
            "Tempo{place} set to {bpm} BPM. Undo puts {} back.{audio}",
            point.bpm
        ));
    }

    /// The tempo that `entry` changes, and where it starts (" from bar 17";
    /// nothing for a sequence's only one). None when it is not shown.
    fn tapped_tempo(&self, entry: &ReadoutEntry) -> Option<(TempoPointRow, String)> {
        let seq = self.selected_seq().filter(|s| *s == entry.seq())?;
        let info = self.sequence_info(seq)?;
        let point = *info.tempo.iter().find(|p| p.tick == entry.tick())?;
        let place = if info.tempo.len() == 1 {
            String::new()
        } else {
            match Bbu::of(point.tick, &info.meter) {
                Bbu {
                    bar,
                    beat: 1,
                    unit: 0,
                } => format!(" from bar {bar}"),
                inside => format!(" from {}", inside.text()),
            }
        };
        Some((point, place))
    }

    /// The shown sequence has an audio region.
    fn shows_audio(&self) -> bool {
        self.lanes().iter().any(|l| {
            let blocks = self.blocks(l.id);
            blocks.iter().any(|b| b.kind == BlockKind::AudioRegion)
        })
    }
}
