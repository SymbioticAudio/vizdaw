//! Flattening: resolve a sequence and everything it references into
//! absolute, routed events.
//!
//! Nested timing rule: ticks inside a reference are offset into the playing
//! sequence's tick space, and `seconds` always comes from the playing
//! (top-level) sequence's tempo map. A referenced sequence's own tempo and
//! meter are never consulted here.

use super::length::{Lengths, fill_stop};
use super::routing::resolve;
use crate::command::event::shift_pitch;
use crate::document::Document;
use crate::error::Result;
use crate::event::{Event, EventBody, EventKind, EventSpec, LoopCount};
use crate::ids::{DestId, EventId, LaneId, OutputPathId, SeqId};
use crate::lane::{Lane, QuantizeSpec, Take};
use crate::selection::ViewFilter;
use crate::sequence::Sequence;
use crate::tempo::TempoMap;
use crate::time::Tick;
use std::collections::BTreeMap;

/// Upper bound on loop passes of one lane or one reference use, so a tiny
/// period inside a huge window can't make flattening pathologically slow.
const MAX_PASSES: i64 = 1_000_000;

/// One step of the path from the flattened sequence to a source event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PathStep {
    /// Sequence holding the event.
    pub seq: SeqId,
    /// Lane holding the event.
    pub lane: LaneId,
    /// The event (a reference for every step but the last).
    pub event: EventId,
}

/// A playable event with absolute time and resolved routing.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedEvent {
    /// Absolute tick in the flattened sequence.
    pub tick: Tick,
    /// Seconds from tick 0 under the flattened sequence's tempo map.
    pub seconds: f64,
    /// Resolved MIDI destination (None for audio or unresolved events).
    pub dest: Option<DestId>,
    /// Resolved `(group, channel)`.
    pub group_channel: Option<(u8, u8)>,
    /// Audio output path for audio regions.
    pub audio_out: Option<OutputPathId>,
    /// The note names its own destination or channel, as an event or as a
    /// pattern's row.
    pub own_route: bool,
    /// The body after transpose and duration clipping.
    pub body: EventBody,
    /// Path from the flattened sequence down to the source event; a
    /// pattern's hit ends at its region.
    pub path: Vec<PathStep>,
}

/// One pass of a lane's loop, as [`Walk::lane`] plays it.
struct LanePass<'l> {
    seq: SeqId,
    lane: &'l Lane,
    offset: Tick,
    /// The pass's start in the lane's own ticks.
    base: Tick,
    /// The pass's playing window (shifted).
    lw: (Tick, Tick),
    transpose: i32,
    /// The lane's play quantize; none while a pattern plays.
    quantize: Option<&'l QuantizeSpec>,
}

/// A MIDI region as playback sees it.
struct RegionPlay {
    start: Tick,
    length: Tick,
    mute: bool,
    loop_count: LoopCount,
    /// Where a fill loop stops (ruling R15); unused for a count.
    fill_end: Tick,
    /// The notes one pass of its pattern plays, in time order.
    hits: Vec<Event>,
}

impl RegionPlay {
    /// The span `[start, end)` of pass `j` before the lane's loop and
    /// shift; None when the loop is over.
    fn pass(&self, j: i64) -> Option<(Tick, Tick)> {
        let start = self.start + self.length.times(j);
        let end = start + self.length;
        if j == 0 {
            return Some((start, end));
        }
        if j >= MAX_PASSES {
            return None;
        }
        match self.loop_count {
            LoopCount::Count(n) => (j < i64::from(n.max(1))).then_some((start, end)),
            LoopCount::Fill => (start < self.fill_end).then(|| (start, end.min(self.fill_end))),
        }
    }
}

/// The notes one pass of region `e`'s pattern plays, placed at the region,
/// muted rows left out. They carry the region's ID, as they have none.
fn pattern_notes(e: &Event, length: Tick) -> Vec<Event> {
    let Some(p) = e.pattern() else {
        return Vec::new();
    };
    p.hits(length)
        .iter()
        .filter_map(|h| {
            let row = p.rows.get(h.row).filter(|r| !r.mute)?;
            let body = EventBody::note(row.note, h.velocity, h.length);
            let mut note = EventSpec::new(e.tick + h.at, body).with_id(e.id);
            note.dest = row.dest;
            Some(note)
        })
        .collect()
}

pub(crate) struct Walk<'a> {
    doc: &'a Document,
    tempo: &'a TempoMap,
    filter: &'a ViewFilter,
    range: (Tick, Tick),
    lengths: Lengths,
    stack: Vec<SeqId>,
    /// The top sequence's end, where a point still plays (`flatten`).
    song_end: Option<Tick>,
    pub(crate) out: Vec<ResolvedEvent>,
}

impl<'a> Walk<'a> {
    pub(crate) fn new(
        doc: &'a Document,
        tempo: &'a TempoMap,
        filter: &'a ViewFilter,
        range: (Tick, Tick),
    ) -> Walk<'a> {
        Walk {
            doc,
            tempo,
            filter,
            range,
            lengths: Lengths::default(),
            stack: Vec::new(),
            song_end: None,
            out: Vec::new(),
        }
    }

    /// Walks sequence `s` placed at `offset`, playing its local window
    /// `win`, with accumulated `transpose`.
    fn sequence(
        &mut self,
        s: &Sequence,
        offset: Tick,
        win: (Tick, Tick),
        transpose: i32,
        path: &mut Vec<PathStep>,
    ) {
        if win.0 >= win.1 || self.stack.contains(&s.id) {
            return;
        }
        self.stack.push(s.id);
        let any_solo = s.lanes.iter().any(|l| l.solo);
        for lane in &s.lanes {
            if lane.mute || (any_solo && !lane.solo) || self.filter.hidden_lanes.contains(&lane.id)
            {
                continue;
            }
            self.lane(s.id, lane, offset, win, transpose, path);
        }
        self.stack.pop();
    }

    fn lane(
        &mut self,
        seq: SeqId,
        lane: &Lane,
        offset: Tick,
        win: (Tick, Tick),
        transpose: i32,
        path: &mut Vec<PathStep>,
    ) {
        let Some(take) = lane.active() else {
            return;
        };
        let (period, limit) = match lane.length {
            Some(l) if lane.looped && l.0 > 0 => (Some(l), l),
            Some(l) => (None, l),
            None => (None, Tick::MAX),
        };
        let regions = self.regions(seq, lane, take);
        let mut k = 0i64;
        loop {
            let base = period.map_or(Tick::ZERO, |p| p.times(k));
            if k > 0 && (base + lane.play_shift >= win.1 || k >= MAX_PASSES) {
                break;
            }
            // A pass spans [base, base + limit) (shifted); playback of the
            // lane stops at its own length. Negative-tick (pickup) events
            // play only before the first pass: later passes start at their
            // loop point.
            let pass_start = if k > 0 {
                base + lane.play_shift
            } else {
                Tick::MIN
            };
            let lw = (
                win.0.max(pass_start),
                win.1.min(base + limit + lane.play_shift),
            );
            let pass = LanePass {
                seq,
                lane,
                offset,
                base,
                lw,
                transpose,
                quantize: lane.play_quantize.as_ref(),
            };
            // Events at or after the loop limit never play, so skip them
            // without scanning.
            for (_, e) in take.events.range(..(limit, EventId(0))) {
                if e.mute {
                    continue;
                }
                // A MIDI region is a window on the take, never an event;
                // its pattern plays there.
                if matches!(e.body, EventBody::MidiRegion { .. }) {
                    if let Some(r) = regions.get(&e.id) {
                        self.pattern(&pass, r, limit, path);
                    }
                    continue;
                }
                if !self.filter.allows(lane.id, e.body.kind()) {
                    continue;
                }
                // An owner that is not on this take (checked when commands
                // run, not on load) leaves the event loose.
                let Some(r) = e.region.and_then(|id| regions.get(&id)) else {
                    self.play(&pass, e, e.tick, None, path);
                    continue;
                };
                // The window tests the raw tick, before play quantize and
                // play shift.
                if r.mute || e.tick < r.start || e.tick >= r.start + r.length {
                    continue;
                }
                let mut j = 0i64;
                while let Some((p_start, p_end)) = r.pass(j) {
                    let t = e.tick + r.length.times(j);
                    // Before p_end in a whole pass; the last pass of a
                    // loop until the next region may be cut short.
                    if j > 0
                        && (t >= p_end || t >= limit || p_start + base + lane.play_shift >= lw.1)
                    {
                        break;
                    }
                    self.play(&pass, e, t, Some(p_end), path);
                    j += 1;
                }
            }
            if period.is_none() {
                break;
            }
            k += 1;
        }
    }

    /// Plays every pass of region `r`'s pattern within `limit`, the lane's
    /// length. The rows start again on each.
    fn pattern(
        &mut self,
        pass: &LanePass<'_>,
        r: &RegionPlay,
        limit: Tick,
        path: &mut Vec<PathStep>,
    ) {
        if r.hits.is_empty() {
            return;
        }
        // Play quantize would pull triplets and repeats onto its grid.
        let pass = LanePass {
            quantize: None,
            ..*pass
        };
        let mut j = 0i64;
        while let Some((start, end)) = r.pass(j) {
            if start >= limit || start + pass.base + pass.lane.play_shift >= pass.lw.1 {
                break;
            }
            for note in &r.hits {
                let t = note.tick + r.length.times(j);
                if t >= end {
                    break;
                }
                self.play(&pass, note, t, Some(end), path);
            }
            j += 1;
        }
    }

    /// The MIDI regions on `take` of `lane`, by id, built once per lane.
    fn regions(&mut self, seq: SeqId, lane: &Lane, take: &Take) -> BTreeMap<EventId, RegionPlay> {
        let mut out = BTreeMap::new();
        for e in take.events.values() {
            let EventBody::MidiRegion {
                length, loop_count, ..
            } = e.body
            else {
                continue;
            };
            let fill_end = match loop_count {
                LoopCount::Fill => fill_stop(&mut self.lengths, self.doc, seq, (lane, take), e)
                    .unwrap_or(e.tick + length),
                LoopCount::Count(_) => Tick::MAX,
            };
            let plays = !e.mute && self.filter.allows(lane.id, EventKind::Note);
            out.insert(
                e.id,
                RegionPlay {
                    start: e.tick,
                    length,
                    mute: e.mute,
                    loop_count,
                    fill_end,
                    hits: if plays {
                        pattern_notes(e, length)
                    } else {
                        Vec::new()
                    },
                },
            );
        }
        out
    }

    /// Plays event `e` of `pass` at local take tick `t` (before the lane's
    /// loop, quantize and shift). `cut` is the end of the region pass it
    /// plays in (None for a loose event): a note still sounding there is
    /// cut.
    fn play(
        &mut self,
        pass: &LanePass<'_>,
        e: &Event,
        t: Tick,
        cut: Option<Tick>,
        path: &mut Vec<PathStep>,
    ) {
        let lane = pass.lane;
        let lw = pass.lw;
        let mut lt = t + pass.base;
        if let (Some(q), EventBody::Note { .. }) = (pass.quantize, &e.body) {
            lt = q.apply(lt);
        }
        lt = lt + lane.play_shift;
        // A reference that starts before the window still plays the
        // part of it that falls inside.
        let is_ref = matches!(e.body, EventBody::Reference { .. });
        // A point on the song's end is its last event and plays;
        // nothing else at a window's end does.
        let at_song_end =
            lt == lw.1 && self.stack.len() == 1 && self.song_end == Some(lt) && e.body.is_point();
        if (lt < lw.0 && !is_ref) || (lt >= lw.1 && !at_song_end) {
            return;
        }
        let win_end = match cut {
            None => lw.1,
            Some(c) => {
                let edge = c + pass.base + lane.play_shift;
                // Quantize may move a note inside the window onto or past
                // the edge: it keeps the time it sounds inside the region.
                let edge = if lt >= edge { lt + (c - t) } else { edge };
                lw.1.min(edge)
            }
        };
        path.push(PathStep {
            seq: pass.seq,
            lane: lane.id,
            event: e.id,
        });
        if is_ref {
            self.reference(e, lt, pass.offset, lw, pass.transpose, path);
        } else {
            self.emit(lane, e, lt, pass.offset, win_end, pass.transpose, path);
        }
        path.pop();
    }

    /// Expands reference `e` placed at local tick `lt` of a sequence playing
    /// its local window `win`.
    pub(crate) fn reference(
        &mut self,
        e: &Event,
        lt: Tick,
        offset: Tick,
        win: (Tick, Tick),
        transpose: i32,
        path: &mut Vec<PathStep>,
    ) {
        let EventBody::Reference {
            seq,
            length,
            loop_count,
            transpose: tp,
        } = e.body
        else {
            return;
        };
        let doc = self.doc;
        let Ok(target) = doc.sequence(seq) else {
            return;
        };
        let b = self.lengths.of(doc, seq);
        if b.0 <= 0 {
            return;
        }
        let use_len = length.unwrap_or(b);
        let (iter_len, count) = match loop_count {
            LoopCount::Count(n) => (use_len, i64::from(n.max(1))),
            // Ceiling division without overflow (b > 0).
            LoopCount::Fill => (b, use_len.0.saturating_add(b.0 - 1) / b.0),
        };
        let count = count.min(MAX_PASSES);
        let total = match loop_count {
            LoopCount::Count(_) => iter_len.times(count),
            LoopCount::Fill => use_len,
        };
        let end = (lt + total).min(win.1);
        for i in 0..count {
            let start = lt + iter_len.times(i);
            if start >= end {
                break;
            }
            let lo = if i == 0 {
                -target.start_offset
            } else {
                Tick::ZERO
            }
            .max(win.0 - start);
            let hi = iter_len.min(end - start);
            let abs_lo = offset + start + lo;
            let abs_hi = offset + start + hi;
            if i > 0 && abs_lo >= self.range.1 {
                break;
            }
            if abs_hi <= self.range.0 || abs_lo >= self.range.1 {
                continue;
            }
            self.sequence(
                target,
                offset + start,
                (lo, hi),
                transpose + i32::from(tp),
                path,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit(
        &mut self,
        lane: &Lane,
        e: &Event,
        lt: Tick,
        offset: Tick,
        win_end: Tick,
        transpose: i32,
        path: &[PathStep],
    ) {
        let abs = offset + lt;
        if abs < self.range.0 || abs >= self.range.1 {
            return;
        }
        // Per-use transpose never moves drum-lane pitches (ruling O21).
        let transpose = if lane.drum.is_some() { 0 } else { transpose };
        let mut body = e.body.clone();
        match &mut body {
            EventBody::Note {
                pitch,
                duration,
                per_note,
                ..
            } => {
                *pitch = shift_pitch(*pitch, transpose);
                let clipped = (*duration).min(win_end - lt);
                if clipped < *duration {
                    // Same rule as the cut command: a value at the note-off has
                    // no effect, so only offsets inside the note are kept.
                    per_note.retain(|p| p.offset < clipped);
                }
                *duration = clipped;
            }
            EventBody::PolyPressure { pitch, .. } => *pitch = shift_pitch(*pitch, transpose),
            EventBody::AudioRegion { media, length, .. } => {
                // Clip at the window end, measured in the playing tempo.
                let rate = self
                    .doc
                    .media()
                    .get(media)
                    .map_or(48_000, |m| m.sample_rate.max(1));
                let secs =
                    self.tempo.tick_to_seconds(offset + win_end) - self.tempo.tick_to_seconds(abs);
                // A tiny epsilon keeps float error from losing a whole frame.
                let avail = (secs * f64::from(rate) + 1e-6).floor();
                if avail < 1.0 {
                    return;
                }
                // Float-to-int `as` saturates, so a huge window is safe.
                let clipped = avail as u64;
                if clipped < *length {
                    *length = clipped;
                    // Clipped like a trim, so its fades fit the same way
                    // (5a Ruling 1): Flatten and Make Private Copy store
                    // what plays, and it must be valid.
                    crate::command::audio::clamp_region_fades(&mut body);
                }
            }
            _ => {}
        }
        let (dest, group_channel, audio_out) = match body {
            _ if body.is_midi() => {
                let r = resolve(self.doc, lane, e);
                (r.dest, r.group_channel, None)
            }
            EventBody::AudioRegion { .. } => (None, None, lane.audio_out),
            // Text meta-events carry no routing; the engine ignores them.
            _ => (None, None, None),
        };
        self.out.push(ResolvedEvent {
            tick: abs,
            seconds: self.tempo.tick_to_seconds(abs),
            dest,
            group_channel,
            audio_out,
            own_route: e.dest.is_some() || e.group_channel.is_some(),
            body,
            path: path.to_vec(),
        });
    }
}

/// Flattens `seq` over its playing window `[-start_offset, length)`, a
/// point event (no length, [`EventBody::is_point`]) of its own lanes at
/// `length` too (a derived length ends at a last point on a barline),
/// keeping events whose absolute tick is in `range` (all when `None`) and
/// visible through `filter`. Events are ordered by tick (stable).
pub fn flatten(
    doc: &Document,
    seq: SeqId,
    range: Option<(Tick, Tick)>,
    filter: &ViewFilter,
) -> Result<std::vec::IntoIter<ResolvedEvent>> {
    let s = doc.sequence(seq)?;
    let len = Lengths::default().of(doc, seq);
    let mut w = Walk::new(
        doc,
        &s.tempo,
        filter,
        range.unwrap_or((Tick::MIN, Tick::MAX)),
    );
    w.song_end = Some(len);
    let mut path = Vec::new();
    w.sequence(s, Tick::ZERO, (-s.start_offset, len), 0, &mut path);
    let mut out = w.out;
    out.sort_by_key(|r| r.tick);
    Ok(out.into_iter())
}
