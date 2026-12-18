//! The Euclidean stage (MIDI effects plan, Task 2).
//!
//! An [`EuclidState`] plays a Bjorklund pattern over the transport's tick
//! grid: step `k` of the grid is `floor(tick / rate) mod steps`, so the
//! pattern follows song position. Notes come from the keys held on the
//! lane, or from one note of its own (which plays only while the transport
//! runs). While the transport is stopped, held notes play free-running at
//! the project tempo, the first step at once. Everything but
//! [`EuclidState::new`] runs on the real-time thread: fixed-size arrays
//! only, no allocation, free, lock or I/O.

use super::arp::{block_offset, free_step_frames, generated};
use super::{At, ChainClock, LiveMsg, MAX_HELD, MAX_SOUNDING, up7};
use crate::schedule::TempoTable;
use core_model::input_fx::{Euclid, EuclidOrder, EuclidSource, euclid_pattern};
use core_model::time::Tick;

/// The velocity an Own note plays when none is set.
const OWN_VELOCITY: u8 = 100;

/// A Euclidean stage's running state.
pub(crate) struct EuclidState {
    /// The hit bits, step `i` at bit `i`.
    pattern: u32,
    /// Steps in the pattern, 1–32.
    steps: i64,
    /// Step length in ticks, at least 1.
    step: i64,
    gate: u16,
    fixed: Option<u8>,
    /// `Some(pitch)` for the Own source.
    own: Option<u8>,
    order: EuclidOrder,
    latch: bool,
    held: [(u8, u16); MAX_HELD],
    held_len: usize,
    /// Keys physically down, one bit per pitch.
    down: u128,
    /// Hits played since the set started (picks the note for Up, Down and
    /// As Played).
    index: usize,
    /// The free-running step counter.
    free_k: i64,
    sounding: [(u8, u64); MAX_SOUNDING],
    sounding_len: usize,
    next_free: Option<f64>,
    earliest: u64,
    dropped: u64,
}

/// One grid line, on the chain's frame counter.
#[derive(Clone, Copy)]
struct Line {
    /// The step's frame, unrounded.
    exact: f64,
    frame: u64,
    off_at: u64,
    offset: u32,
}

impl EuclidState {
    /// A fresh stage for `cfg`. Allocates; control thread only.
    pub(crate) fn new(cfg: &Euclid) -> Box<EuclidState> {
        let steps = cfg.steps.clamp(1, 32);
        let (own, order, latch) = match cfg.source {
            EuclidSource::Held { order, latch } => (None, order, latch),
            EuclidSource::Own { pitch } => (Some(pitch.min(127)), EuclidOrder::AllAtOnce, false),
        };
        Box::new(EuclidState {
            pattern: euclid_pattern(steps, cfg.hits.min(steps), cfg.rotation % steps),
            steps: i64::from(steps),
            step: cfg.rate.ticks().0.max(1),
            gate: cfg.gate,
            fixed: cfg.velocity,
            own,
            order,
            latch,
            held: [(0, 0); MAX_HELD],
            held_len: 0,
            down: 0,
            index: 0,
            free_k: 0,
            sounding: [(0, 0); MAX_SOUNDING],
            sounding_len: 0,
            next_free: None,
            earliest: 0,
            dropped: 0,
        })
    }

    /// True for the held source: it plays while the transport is stopped.
    pub(crate) fn is_held(&self) -> bool {
        self.own.is_none()
    }

    /// Takes one message at block offset `at` of the block that starts at
    /// chain frame `now`. Notes edit the held set (Held) or are dropped
    /// (Own); channel messages pass. // RT
    pub(crate) fn input(
        &mut self,
        msg: LiveMsg,
        at: At,
        now: u64,
        dropped: &mut u64,
        emit: &mut dyn FnMut(At, LiveMsg),
    ) {
        if self.own.is_some() {
            if let LiveMsg::Channel(_) = msg {
                emit(at, msg);
            }
            return;
        }
        match msg {
            LiveMsg::NoteOn {
                pitch, velocity, ..
            } => {
                let bit = 1u128 << (pitch & 0x7F);
                if self.down == 0 && self.latch {
                    self.held_len = 0;
                }
                if let Some(h) = self.held().iter().position(|(p, _)| *p == pitch) {
                    if let Some(slot) = self.held.get_mut(h) {
                        slot.1 = velocity;
                    }
                    self.down |= bit;
                    return;
                }
                let Some(slot) = self.held.get_mut(self.held_len) else {
                    *dropped = dropped.saturating_add(1);
                    return;
                };
                *slot = (pitch, velocity);
                if self.held_len == 0 {
                    self.index = 0;
                    self.free_k = 0;
                    self.next_free = None;
                    self.earliest = now.saturating_add(u64::from(at.block));
                }
                self.held_len += 1;
                self.down |= bit;
            }
            LiveMsg::NoteOff { pitch, .. } => {
                let bit = 1u128 << (pitch & 0x7F);
                if self.down & bit == 0 {
                    return;
                }
                self.down &= !bit;
                if self.latch {
                    return;
                }
                if let Some(h) = self.held().iter().position(|(p, _)| *p == pitch)
                    && let Some(rest) = self.held.get_mut(h..self.held_len)
                {
                    rest.rotate_left(1);
                    self.held_len -= 1;
                }
            }
            LiveMsg::PerNote { .. } => {}
            LiveMsg::Channel(_) => emit(at, msg),
        }
    }

    /// Plays this block's gate ends and hits in time order, offs before ons
    /// at equal offsets. // RT
    pub(crate) fn tick(
        &mut self,
        clock: &ChainClock<'_>,
        now: u64,
        emit: &mut dyn FnMut(At, LiveMsg),
    ) {
        let end = now.saturating_add(u64::from(clock.frames));
        let free_step = free_step_frames(self.step, clock);
        let mut grid = clock
            .transport
            .map(|(table, f0)| table.frame_to_tick(f0).0.div_euclid(self.step));
        let playable = match self.own {
            Some(_) => clock.transport.is_some(),
            None => self.held_len > 0,
        };
        // At most one grid line per frame: bounded work at any tempo.
        let mut lines_left = clock.frames;
        loop {
            let line = if !playable || lines_left == 0 {
                None
            } else {
                match (clock.transport, grid.as_mut()) {
                    (Some((table, f0)), Some(k)) => self.next_synced(table, f0, now, end, k),
                    _ if self.own.is_some() => None,
                    _ => self.next_free_running(now, end, free_step),
                }
            };
            let next_off = self.next_off().filter(|f| *f < end);
            match (next_off, line) {
                (Some(off), l) if l.is_none_or(|l| off <= l.frame) => {
                    self.end_due(off, now, clock, emit);
                }
                (_, Some(l)) => {
                    lines_left -= 1;
                    let k = match grid.as_mut() {
                        Some(k) => {
                            let cur = *k;
                            *k = k.saturating_add(1);
                            cur
                        }
                        None => {
                            let cur = self.free_k;
                            self.free_k = self.free_k.saturating_add(1);
                            cur
                        }
                    };
                    if self.hit(k) {
                        self.play(l, clock, emit);
                    }
                    self.next_free = Some(l.exact + free_step);
                }
                _ => break,
            }
        }
    }

    /// Note-offs at `at` for every sounding note, then forgets the held and
    /// latched notes. // RT
    pub(crate) fn flush(&mut self, at: At, emit: &mut dyn FnMut(At, LiveMsg)) {
        for (pitch, _) in self.sounding() {
            emit(at, LiveMsg::off(*pitch));
        }
        self.sounding_len = 0;
        self.held_len = 0;
        self.down = 0;
        self.index = 0;
        self.free_k = 0;
        self.next_free = None;
    }

    /// Notes dropped for [`MAX_SOUNDING`] since the last call. // RT
    pub(crate) fn take_dropped(&mut self) -> u64 {
        std::mem::take(&mut self.dropped)
    }

    /// True when grid step `k` is a hit. // RT
    fn hit(&self, k: i64) -> bool {
        self.pattern >> (k.rem_euclid(self.steps) as u32) & 1 == 1
    }

    /// The held notes. // RT
    fn held(&self) -> &[(u8, u16)] {
        self.held.get(..self.held_len).unwrap_or(&[])
    }

    /// The sounding notes. // RT
    fn sounding(&self) -> &[(u8, u64)] {
        self.sounding.get(..self.sounding_len).unwrap_or(&[])
    }

    /// The next synced grid line in this block, from line `k` on. Lines
    /// before the block or before the set's first press are skipped, never
    /// caught up. // RT
    fn next_synced(
        &self,
        table: &TempoTable,
        f0: u64,
        now: u64,
        end: u64,
        k: &mut i64,
    ) -> Option<Line> {
        let block_end = f0.saturating_add(end.saturating_sub(now));
        loop {
            let tick = k.saturating_mul(self.step);
            let at = table.tick_to_frame(Tick(tick));
            if at >= block_end {
                return None;
            }
            let frame = now.saturating_add(at.saturating_sub(f0));
            if at < f0 || frame < self.earliest {
                *k = k.saturating_add(1);
                continue;
            }
            let gate = self.step.saturating_mul(i64::from(self.gate)) / 100;
            let off = table.tick_to_frame(Tick(tick.saturating_add(gate)));
            let off_at = now
                .saturating_add(off.saturating_sub(f0))
                .max(frame.saturating_add(1));
            return Some(Line {
                exact: frame as f64,
                frame,
                off_at,
                offset: block_offset(frame, now),
            });
        }
    }

    /// The next free-running line: the stored next step, or at once. // RT
    fn next_free_running(&self, now: u64, end: u64, free_step: f64) -> Option<Line> {
        let start = self.earliest.max(now) as f64;
        let exact = self.next_free.map_or(start, |f| f.max(start));
        let frame = exact.round() as u64;
        if frame >= end {
            return None;
        }
        let gate = (free_step * f64::from(self.gate) / 100.0).round() as u64;
        Some(Line {
            exact,
            frame,
            off_at: frame.saturating_add(gate.max(1)),
            offset: block_offset(frame, now),
        })
    }

    /// The earliest pending gate end. // RT
    fn next_off(&self) -> Option<u64> {
        self.sounding().iter().map(|(_, off)| *off).min()
    }

    /// Ends every sounding note due at or before `frame`, at `frame`. // RT
    fn end_due(
        &mut self,
        frame: u64,
        now: u64,
        clock: &ChainClock<'_>,
        emit: &mut dyn FnMut(At, LiveMsg),
    ) {
        let at = generated(block_offset(frame, now), clock);
        let mut i = 0;
        while let Some((pitch, off)) = self.sounding().get(i).copied() {
            if off <= frame {
                emit(at, LiveMsg::off(pitch));
                self.remove_sounding(i);
            } else {
                i += 1;
            }
        }
    }

    /// Plays a hit: the own note, or the held notes per the order. A pitch
    /// still sounding is ended first on the same frame. // RT
    fn play(&mut self, l: Line, clock: &ChainClock<'_>, emit: &mut dyn FnMut(At, LiveMsg)) {
        let mut notes = [(0u8, 0u16); MAX_HELD];
        let len = match self.own {
            Some(p) => {
                notes[0] = (p, up7(self.fixed.unwrap_or(OWN_VELOCITY).max(1)));
                1
            }
            None => self.chosen(&mut notes),
        };
        let at = generated(l.offset, clock);
        let chosen = notes.get(..len).unwrap_or(&[]);
        for (pitch, _) in chosen {
            if let Some(i) = self.sounding().iter().position(|(p, _)| p == pitch) {
                emit(at, LiveMsg::off(*pitch));
                self.remove_sounding(i);
            }
        }
        for (pitch, velocity) in chosen {
            let Some(slot) = self.sounding.get_mut(self.sounding_len) else {
                self.dropped = self.dropped.saturating_add(1);
                continue;
            };
            *slot = (*pitch, l.off_at);
            self.sounding_len += 1;
            let velocity = self.fixed.map_or(*velocity, |v| up7(v.max(1)));
            emit(
                at,
                LiveMsg::NoteOn {
                    pitch: *pitch,
                    velocity,
                    expr: Default::default(),
                },
            );
        }
    }

    /// Fills `out` with this hit's held notes; returns how many. // RT
    fn chosen(&mut self, out: &mut [(u8, u16); MAX_HELD]) -> usize {
        let len = self.held_len;
        for (slot, note) in out.iter_mut().zip(self.held()) {
            *slot = *note;
        }
        if len == 0 {
            return 0;
        }
        let Some(all) = out.get_mut(..len) else {
            return 0;
        };
        let pick = match self.order {
            EuclidOrder::AllAtOnce => return len,
            EuclidOrder::Up | EuclidOrder::Down => {
                all.sort_unstable_by_key(|(p, _)| *p);
                if self.order == EuclidOrder::Up {
                    self.index % len
                } else {
                    len - 1 - self.index % len
                }
            }
            EuclidOrder::AsPlayed => self.index % len,
        };
        self.index = self.index.wrapping_add(1);
        out.swap(0, pick);
        1
    }

    /// Removes sounding note `i`, keeping the order. // RT
    fn remove_sounding(&mut self, i: usize) {
        if let Some(rest) = self.sounding.get_mut(i..self.sounding_len) {
            rest.rotate_left(1);
            self.sounding_len -= 1;
        }
    }
}
