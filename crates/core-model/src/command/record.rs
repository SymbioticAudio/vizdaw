//! Recording passes (sub-project 5 spec §4.7, §6.4, §6.5): everything one
//! Record pass adds, applied atomically as `Command::Record` at Stop. The
//! pass is built outside the model (plan 5c Task 7); here it is checked
//! and applied in one step, so it applies whole or not at all.

use super::Report;
use super::media::{NewMedia, add_file};
use super::region::split_midi;
use crate::automation::{AutomationTarget, check_value, target_exists};
use crate::document::{Document, MediaOrigin};
use crate::error::{ModelError, Result};
use crate::event::{Event, EventBody, EventSpec, Fade, LoopCount};
use crate::ids::{AnyId, EventId, LaneId, MediaId, SeqId, TakeId};
use crate::lane::{Lane, Take};
use crate::midi_region::{
    bar_ceil, bar_floor, new_region_for, ownable, owned, owner_at, rehome, set_window,
    window as window_of,
};
use crate::query::length::{Lengths, fill_stop, loop_ghosts, next_region_start, region_end};
use crate::rules::{check_event, check_event_fields, check_ticks};
use crate::shape::SegmentShape;
use crate::time::Tick;
use std::collections::BTreeSet;

/// A file the pass recorded, added to the media pool (origin
/// `Recorded { pass }`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedMedia {
    /// Package-relative path (`Media/Recorded/…`).
    pub path: String,
    /// Sample rate (> 0).
    pub sample_rate: u32,
    /// Channels (1 or 2).
    pub channels: u16,
    /// Length in frames (> 0).
    pub length_frames: u64,
    /// BLAKE3 hex of the sample bytes.
    pub content_hash: String,
    /// Display name.
    pub name: String,
    /// The pass number.
    pub pass: u32,
}

/// A region over a slice of one of the pass's files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordedRegion {
    /// Index into [`RecordPass::media`].
    pub media: usize,
    /// Start tick.
    pub tick: Tick,
    /// First frame of the file it plays.
    pub source_offset: u64,
    /// Frames (≥ 1, within the file).
    pub length: u64,
}

/// What a pass puts into one take.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecordedContent {
    /// MIDI events.
    pub events: Vec<EventSpec>,
    /// Audio regions.
    pub regions: Vec<RecordedRegion>,
    /// The pass window `[start, end)` the MIDI was recorded over. Its
    /// events go into one MIDI region rounded out to bar lines (MIDI
    /// regions spec, "Recording"); `None` places each event by the
    /// insert rule.
    pub window: Option<(Tick, Tick)>,
}

impl RecordedContent {
    /// Nothing recorded.
    pub fn is_empty(&self) -> bool {
        self.events.is_empty() && self.regions.is_empty()
    }
}

/// One lane's part of a pass.
#[derive(Debug, Clone, PartialEq)]
pub struct LaneRecord {
    /// Sequence.
    pub seq: SeqId,
    /// Lane.
    pub lane: LaneId,
    /// Replace mode: the active take's MIDI events (not regions,
    /// references, text or automation) that start in one of these
    /// `[start, end)` ranges are removed first (spec §6.4).
    pub clear: Vec<(Tick, Tick)>,
    /// Into the active take.
    pub active: RecordedContent,
    /// New takes, in order, each with its name; the last becomes active.
    pub takes: Vec<(String, RecordedContent)>,
}

/// One target's automation a pass wrote (spec §7.3, §7.4; plan 5e-1
/// Ruling 4).
#[derive(Debug, Clone, PartialEq)]
pub struct AutomationWrite {
    /// The top-level sequence that played.
    pub seq: SeqId,
    /// What it drives.
    pub target: AutomationTarget,
    /// First tick of the replaced range (included).
    pub start: Tick,
    /// Last tick of the replaced range (included).
    pub end: Tick,
    /// The new points, inside `[start, end]`, by tick.
    pub points: Vec<(Tick, f64)>,
    /// The curve of every written segment but the last point's. Live
    /// writes use `Straight`.
    pub shape: SegmentShape,
    /// The curve after the last point. A live pass whose end edge falls on
    /// a point or inside a hold gives it that shape, so the line after the
    /// pass is unchanged. One that splits a curve writes straight points
    /// along the rest of it instead, so this is `Straight`, as it is
    /// everywhere else.
    pub end_shape: SegmentShape,
    /// The name of the lane made when no playing lane of `seq` holds the
    /// target's automation.
    pub lane_name: String,
}

/// The most points one [`AutomationWrite`] may hold.
pub const MAX_WRITE_POINTS: usize = 100_000;

/// A finished recording pass (spec §4.7).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecordPass {
    /// The input ring overflowed or blocks were lost: the lost frames are
    /// silence, and the undo label says so (spec §6.2).
    pub with_gaps: bool,
    /// The files recorded.
    pub media: Vec<RecordedMedia>,
    /// Each lane's part.
    pub lanes: Vec<LaneRecord>,
    /// Automation written while it played (spec §7.4), applied after the
    /// lanes, in order (plan 5e-1 Ruling 4).
    pub automation: Vec<AutomationWrite>,
}

impl RecordPass {
    /// The undo label: "Record", "Record (with gaps)", or "Write
    /// Automation" for a pass that wrote only automation (spec §7.4).
    pub fn name(&self) -> &'static str {
        if self.media.is_empty() && self.lanes.is_empty() && !self.automation.is_empty() {
            "Write Automation"
        } else if self.with_gaps {
            "Record (with gaps)"
        } else {
            "Record"
        }
    }
}

/// The most takes a pass may add to one lane.
pub const MAX_PASS_TAKES: usize = 256;

/// The pass's files with the media IDs the pool gave them.
struct Files<'a> {
    pass: &'a RecordPass,
    ids: &'a [MediaId],
}

/// The region event of `r`, checked against the file it slices.
fn region_spec(r: &RecordedRegion, files: &Files<'_>) -> Result<EventSpec> {
    let (Some(m), Some(id)) = (files.pass.media.get(r.media), files.ids.get(r.media)) else {
        return Err(ModelError::range("record.region.media", r.media));
    };
    let end = r.source_offset.checked_add(r.length);
    if r.length == 0 || end.is_none_or(|e| e > m.length_frames) {
        return Err(ModelError::range("record.region.length", r.length));
    }
    Ok(EventSpec::new(
        r.tick,
        EventBody::AudioRegion {
            media: *id,
            source_offset: r.source_offset,
            length: r.length,
            gain_db: 0.0,
            fade_in: Fade::default(),
            fade_out: Fade::default(),
            name: None,
            crossfade: false,
        },
    ))
}

/// Inserts `content` into take `take` (the active one when `None`).
/// Its MIDI goes into one region over the pass window (MIDI regions
/// spec, "Recording"): with `merge`, the latest-starting region the
/// span overlaps, muted and looped ones and patterns aside, owns it, when it can grow
/// to cover it without changing what already plays or holds it as it is;
/// else one made later that can; else a new region named after the track.
/// Without a window each event is placed by the insert rule.
#[allow(clippy::too_many_arguments)]
fn insert_content(
    d: &mut Document,
    seq: SeqId,
    lane: LaneId,
    take: Option<TakeId>,
    content: &RecordedContent,
    merge: bool,
    files: &Files<'_>,
    r: &mut Report,
) -> Result<()> {
    let mut specs: Vec<EventSpec> = content.events.clone();
    for reg in &content.regions {
        specs.push(region_spec(reg, files)?);
    }
    if !content.regions.is_empty() && d.lane(seq, lane)?.audio_out.is_none() {
        // A region plays on its lane's output path: a lane without one
        // takes the first, or a new "Audio 1" (5a Ruling 6).
        let out = match d.outputs().keys().next().copied() {
            Some(o) => o,
            None => super::routing::add_output(d, "Audio 1", "audio:1-2", r),
        };
        d.lane_mut(seq, lane)?.audio_out = Some(out);
    }
    for spec in &specs {
        check_event(d, seq, spec)?;
    }
    let owner = match content.window {
        Some(w) => region_for(d, seq, lane, take, w, &content.events, merge, r)?,
        None => None,
    };
    let mut ids = Vec::with_capacity(specs.len());
    for spec in specs {
        let id = d.counters_mut().alloc_event();
        let mut e = spec.with_id(id);
        if ownable(&e.body) {
            e.region = owner;
        }
        d.insert_event(seq, lane, take, e)?;
        r.created.push(AnyId::Event(id));
        super::event::ensure_drum_row(d, id, r)?;
        ids.push(id);
    }
    if content.window.is_none() {
        rehome(d, &ids, r)?;
    }
    Ok(())
}

/// The region a pass's MIDI `events`, recorded over `window`, go into on
/// `take` (the active one when `None`); `None` when nothing is ownable.
/// The span is the window rounded out to bar lines, widened to cover the
/// events.
#[allow(clippy::too_many_arguments)]
fn region_for(
    d: &mut Document,
    seq: SeqId,
    lane: LaneId,
    take: Option<TakeId>,
    window: (Tick, Tick),
    events: &[EventSpec],
    merge: bool,
    r: &mut Report,
) -> Result<Option<EventId>> {
    let mut first: Option<Tick> = None;
    let mut reach: Option<Tick> = None;
    for e in events.iter().filter(|e| ownable(&e.body)) {
        let end = match e.body {
            EventBody::Note { duration, .. } => e.tick + duration.max(Tick::ZERO),
            _ => e.tick,
        };
        let end = end.max(e.tick + Tick(1));
        first = Some(first.map_or(e.tick, |f| f.min(e.tick)));
        reach = Some(reach.map_or(end, |x| x.max(end)));
    }
    let (Some(first), Some(reach)) = (first, reach) else {
        return Ok(None);
    };
    let meter = d.sequence(seq)?.meter.clone();
    let (lo, hi) = (bar_floor(&meter, first), bar_ceil(&meter, reach));
    let mut start = bar_floor(&meter, window.0).min(lo);
    let end = bar_ceil(&meter, window.1).max(hi);
    // No active take: nothing to own; the insert refuses on its own.
    let Some(take) = take.or_else(|| d.lane(seq, lane).ok()?.active().map(|t| t.id)) else {
        return Ok(None);
    };
    if merge {
        // The regions the span overlaps. Not a muted or looped one
        // (owner, 2026-12-23): the notes would be silent, or play in
        // every repeat. Nor a pattern, which holds no notes.
        let mut under = Vec::new();
        let mut from = start;
        for id in d.regions_on(seq, lane, take) {
            let (e, _) = d.event(id)?;
            let Some((s, x)) = heard_window(d, seq, lane, take, e)? else {
                continue;
            };
            if s >= end || start >= x {
                continue;
            }
            match e.body {
                // A region starting later would be this loop's next one
                // and stop it: the new region starts with it instead.
                EventBody::MidiRegion {
                    loop_count: LoopCount::Fill,
                    ..
                } => from = from.min(s),
                EventBody::MidiRegion {
                    loop_count: LoopCount::Count(1),
                    ..
                } if !e.mute && e.pattern().is_none() => under.push((s, id, x)),
                _ => {}
            }
        }
        start = from;
        // The latest start first, then the higher id. When one can't take
        // the pass, only regions made after it may: further passes join
        // the one an earlier pass made, and no notes go into an older
        // region below.
        under.sort_unstable();
        let mut refused = None;
        for (s, id, x) in under.into_iter().rev() {
            if Some(id) < refused {
                continue;
            }
            let (s2, x2) = (s.min(lo), x.max(hi));
            if (s2, x2) == (s, x) {
                return Ok(Some(id));
            }
            if !growing_is_heard(d, seq, lane, take, id, (s2, x2))? {
                set_window(d, id, s2, x2)?;
                return Ok(Some(id));
            }
            // The bar lines are outside it, but the events are not.
            if s <= first && reach <= x {
                return Ok(Some(id));
            }
            refused = refused.max(Some(id));
        }
    } else {
        // Nor may a new region stop a loop earlier than it did.
        let mut from = start;
        for id in d.regions_on(seq, lane, take) {
            let (e, _) = d.event(id)?;
            if is_fill(e)
                && let Some((s, x)) = heard_window(d, seq, lane, take, e)?
                && s < end
                && start < x
            {
                from = from.min(s);
            }
        }
        start = from;
    }
    new_region_for(d, seq, lane, take, start, end, r).map(Some)
}

/// Whether `e` is a MIDI region that repeats.
fn is_looped(e: &Event) -> bool {
    matches!(e.body, EventBody::MidiRegion { loop_count, .. } if loop_count != LoopCount::Count(1))
}

/// Whether `e` is a MIDI region that loops until the next region.
fn is_fill(e: &Event) -> bool {
    matches!(
        e.body,
        EventBody::MidiRegion {
            loop_count: LoopCount::Fill,
            ..
        }
    )
}

/// The window of MIDI region `e` on `take`; a loop until the next region is
/// there as far as it repeats.
fn heard_window(
    d: &Document,
    seq: SeqId,
    lane: LaneId,
    take: TakeId,
    e: &Event,
) -> Result<Option<(Tick, Tick)>> {
    let Some((s, x)) = window_of(e) else {
        return Ok(None);
    };
    if !is_fill(e) {
        return Ok(Some((s, x)));
    }
    let l = d.lane(seq, lane)?;
    let stop = l
        .take(take)
        .and_then(|t| fill_stop(&mut Lengths::default(), d, seq, (l, t), e));
    Ok(Some((s, stop.map_or(x, |stop| stop.max(x)))))
}

/// The window an overdub needs for notes at `[at, end)` on `lane`'s active
/// take where a region of their own would stop a loop "until the next
/// region" earlier than now; `None` where it would not, or where an
/// ordinary region holds `at` and takes them. A [`RecordPass`] with this
/// window starts their region with the loop; where such a region is there
/// already the window begins with it, so that it grows and none is added
/// for each note.
pub fn window_over_loop(
    d: &Document,
    seq: SeqId,
    lane: LaneId,
    (at, end): (Tick, Tick),
) -> Result<Option<(Tick, Tick)>> {
    let Some(take) = d.lane(seq, lane)?.active() else {
        return Ok(None);
    };
    if owner_at(take, at).is_some() {
        return Ok(None);
    }
    let start = bar_floor(&d.sequence(seq)?.meter, at);
    let mut from = None;
    for id in d.regions_on(seq, lane, take.id) {
        let (e, _) = d.event(id)?;
        if is_fill(e)
            && let Some((s, x)) = heard_window(d, seq, lane, take.id, e)?
            && s < start
            && start < x
        {
            from = Some(from.map_or(s, |f: Tick| f.min(s)));
        }
    }
    let Some(from) = from else {
        return Ok(None);
    };
    let mut joins = false;
    for id in d.regions_on(seq, lane, take.id) {
        let (e, _) = d.event(id)?;
        joins |= e.tick == from && !e.mute && !is_looped(e) && e.pattern().is_none();
    }
    Ok(Some((if joins { from } else { at }, end)))
}

/// Whether growing region `id` on `take` to `[start, end)` changes what
/// the take already plays: the region hides an event there, which would
/// play again, or cuts a note at its end, which would ring on, or a loop
/// until the next region that starts before it would stop elsewhere.
fn growing_is_heard(
    d: &Document,
    seq: SeqId,
    lane: LaneId,
    take: TakeId,
    id: EventId,
    (start, end): (Tick, Tick),
) -> Result<bool> {
    let Some((s, x)) = window_of(d.event(id)?.0) else {
        return Ok(false);
    };
    let t = d
        .lane(seq, lane)?
        .take(take)
        .ok_or(ModelError::UnknownId(AnyId::Take(take)))?;
    let uncovers = |e: &Event| {
        if s <= e.tick && e.tick < x {
            let cut = matches!(e.body, EventBody::Note { duration, .. } if e.tick + duration > x);
            cut && end > x
        } else {
            start <= e.tick && e.tick < end
        }
    };
    if t.events
        .values()
        .any(|e| e.region == Some(id) && uncovers(e))
    {
        return Ok(true);
    }
    // The loops its start may stop.
    let mut grown = d.clone();
    set_window(&mut grown, id, start, end)?;
    for e in t.events.values().filter(|e| e.tick < s) {
        if let EventBody::MidiRegion {
            loop_count: LoopCount::Fill,
            ..
        } = e.body
            && loop_ghosts(d, e.id)? != loop_ghosts(&grown, e.id)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A looped MIDI region whose playing span meets the clear range
/// `[a, b)` (MIDI regions Task 18), so Replace silences exactly the
/// repeats inside the range: the region keeps the passes wholly before
/// the range (at least its first, its own events and hidden ones with it),
/// the passes the range meets become one plain region owning a copy of
/// the window's events per pass (each note cut at its pass's end, as it
/// played), and the passes after them become a region looping as many
/// times as the whole ones that played, and a last pass cut short by the
/// stop a plain region cut there. What plays and the song's length do
/// not change; the plain region is then split and cleared as any region
/// is. Nothing for a region that plays once or that the range misses; but
/// an "Until next region" loop whose next region starts where the range
/// does gets the count it played, as that region goes.
///
/// A pattern starts again in each pass, so each pass the range meets
/// becomes a region of its own. `(a, b)` is one of the ranges in `clear`.
/// When whole passes of an "Until next region" pattern are left, the last
/// piece still loops until that region, unless a range covers its start or
/// another loop that starts at or before this one is still there.
#[allow(clippy::too_many_arguments)]
fn unroll_loop(
    d: &mut Document,
    seq: SeqId,
    lane: LaneId,
    take: TakeId,
    id: EventId,
    (a, b): (Tick, Tick),
    clear: &[(Tick, Tick)],
    r: &mut Report,
) -> Result<()> {
    let (src, _) = d.event(id)?;
    let src = src.clone();
    let EventBody::MidiRegion {
        length,
        name,
        loop_count,
        fill_cap,
        pattern,
    } = &src.body
    else {
        return Ok(());
    };
    let (s, l) = (src.tick, *length);
    if *loop_count == LoopCount::Count(1) || l <= Tick::ZERO {
        return Ok(());
    }
    // Where its passes stop, and how many there are.
    let stop = match loop_count {
        LoopCount::Count(n) => s + l.times(i64::from((*n).max(1))),
        LoopCount::Fill => {
            let lane_ref = d.lane(seq, lane)?;
            let t = lane_ref
                .take(take)
                .ok_or(ModelError::UnknownId(AnyId::Take(take)))?;
            fill_stop(&mut Lengths::default(), d, seq, (lane_ref, t), &src)
                .unwrap_or(s + l)
                .max(s + l)
        }
    };
    // The region a loop until the next region stops at.
    let next = if is_fill(&src) {
        let t = d.lane(seq, lane)?.take(take);
        t.and_then(|t| next_region_start(t, &src))
    } else {
        None
    };
    // A range that starts right there takes that region away.
    let loses_its_stop = a == stop && next == Some(a);
    if (a >= stop && !loses_its_stop) || b <= s {
        return Ok(());
    }
    // How far it counted when another "Until next region" loop took its
    // end from the other events: its end as a loop (its first pass for a
    // Fill loop with neither a next region nor a track length), as far as
    // its own cap. Each piece counts no further, so no other loop's end
    // moves (fix round 2).
    let counted = {
        let lane_ref = d.lane(seq, lane)?;
        let end = region_end(lane_ref.take(take).map(|t| (lane_ref, t)), &src).unwrap_or(stop);
        fill_cap.map_or(end, |c| end.min(s + c))
    };
    let cap_at = (counted < stop).then_some(counted);
    let passes = (stop - s).0.saturating_add(l.0 - 1) / l.0;
    let first = ((a - s).0.max(0) / l.0).max(1);
    let last = ((b - s).0.saturating_add(l.0 - 1) / l.0 - 1).min(passes - 1);
    // Whether what is left of a pattern, from `rest` on, may go on looping
    // until that region: a range may take it away, and the pieces of
    // another loop that is still there may come before it.
    let still_fills = pattern.is_some()
        && next.is_some_and(|n| !clear.iter().any(|(a, b)| *a <= n && n < *b))
        && {
            let rest = s + l.times(last + 1);
            let lane_ref = d.lane(seq, lane)?;
            let place = lane_ref.take(take).map(|t| (lane_ref, t));
            !d.regions_on(seq, lane, take).any(|o| {
                o != id
                    && d.event(o).is_ok_and(|(e, _)| {
                        e.tick <= s && is_looped(e) && region_end(place, e) > Some(rest)
                    })
            })
        };
    // The window's events, the ones every pass plays.
    let members = {
        let t = d
            .lane(seq, lane)?
            .take(take)
            .ok_or(ModelError::UnknownId(AnyId::Take(take)))?;
        owned(t, id)
    };
    let mut played: Vec<Event> = Vec::with_capacity(members.len());
    for m in members {
        let e = d.event(m)?.0;
        if s <= e.tick && e.tick < s + l {
            played.push(e.clone());
        }
    }
    let region = |d: &mut Document, at: Tick, length: Tick, lc: LoopCount| {
        let rid = d.counters_mut().alloc_event();
        let e = Event {
            id: rid,
            tick: at,
            dest: src.dest,
            group_channel: src.group_channel,
            mute: src.mute,
            region: None,
            body: EventBody::MidiRegion {
                length,
                name: name.clone(),
                loop_count: lc,
                fill_cap: cap_at.map(|c| c - at),
                // Each piece starts where a pass does.
                pattern: pattern.clone(),
            },
        };
        check_event_fields(d, &e.spec())?;
        d.insert_event(seq, lane, Some(take), e)?;
        Ok::<EventId, ModelError>(rid)
    };
    let copy = |d: &mut Document, owner: EventId, shift: Tick, end: Option<Tick>| {
        let mut ids = Vec::new();
        for e in &played {
            let mut c = e.clone();
            c.id = d.counters_mut().alloc_event();
            c.tick = e.tick + shift;
            c.region = Some(owner);
            if let Some(end) = end {
                if c.tick >= end {
                    continue;
                }
                if let EventBody::Note { duration, .. } = &mut c.body {
                    *duration = (*duration).min(end - c.tick);
                }
                c.body.trim_per_note();
            }
            ids.push(c.id);
            d.insert_event(seq, lane, Some(take), c)?;
        }
        Ok::<Vec<EventId>, ModelError>(ids)
    };
    let mut made = Vec::new();
    if pattern.is_some() {
        // The passes the range meets, each as a region. Those between the
        // first and the last lie inside it, where nothing is left.
        for j in BTreeSet::from([first, last]) {
            let at = s + l.times(j);
            let end = (at + l).min(stop);
            if last >= first && !(a <= at && end <= b) {
                made.push(region(d, at, end - at, LoopCount::Count(1))?);
            }
        }
    } else if last >= first {
        // The passes the range meets, as one plain region.
        let at = s + l.times(first);
        let end = (s + l.times(last + 1)).min(stop);
        let m = region(d, at, end - at, LoopCount::Count(1))?;
        made.push(m);
        for j in first..=last {
            let p_end = (s + l.times(j + 1)).min(stop);
            made.extend(copy(d, m, l.times(j), Some(p_end))?);
        }
    }
    // The whole passes after them, as a region looping that many times,
    // then a last pass cut short by the loop's stop as a plain region cut
    // there: exactly what played, however the stop moves later (a Fill
    // loop of notes never keeps looping here, so nothing grows the song).
    let whole = (stop - s).0 / l.0;
    let fills = still_fills && last + 1 < whole;
    if fills {
        made.push(region(d, s + l.times(last + 1), l, LoopCount::Fill)?);
    } else if last + 1 < whole {
        let n = u32::try_from(whole - 1 - last).unwrap_or(u32::MAX);
        let x = region(d, s + l.times(last + 1), l, LoopCount::Count(n))?;
        made.push(x);
        made.extend(copy(d, x, l.times(last + 1), None)?);
    }
    let tail = s + l.times(whole.max(last + 1));
    if tail < stop && !fills {
        let x = region(d, tail, stop - tail, LoopCount::Count(1))?;
        made.push(x);
        made.extend(copy(d, x, tail - s, Some(stop))?);
    }
    // The region keeps the passes before the range.
    let mut kept = src.clone();
    if let EventBody::MidiRegion {
        loop_count,
        fill_cap,
        ..
    } = &mut kept.body
    {
        *loop_count = LoopCount::Count(u32::try_from(first).unwrap_or(u32::MAX));
        *fill_cap = cap_at.map(|c| c - s);
    }
    check_event_fields(d, &kept.spec())?;
    d.replace_event(kept)?;
    r.created.extend(made.into_iter().map(AnyId::Event));
    Ok(())
}

/// Replace on the active take: each MIDI region with an edge of a clear
/// range strictly inside it is split there, then the MIDI events starting
/// in a range go (spec §6.4), then the pieces lying wholly inside a range
/// go with their owned events. A piece still owning events outside the
/// range (hidden ones) stays, so nothing outside the range is lost; so do
/// the events a region that no range meets hides inside one.
fn clear_ranges(
    d: &mut Document,
    seq: SeqId,
    lane: LaneId,
    clear: &[(Tick, Tick)],
    r: &mut Report,
) -> Result<()> {
    let Some(take) = d.lane(seq, lane)?.active().map(|t| t.id) else {
        return Ok(());
    };
    let windows = |d: &Document| -> Vec<(EventId, Tick, Tick)> {
        d.regions_on(seq, lane, take)
            .filter_map(|id| {
                let (s, x) = d.event(id).ok().and_then(|(e, _)| window_of(e))?;
                Some((id, s, x))
            })
            .collect()
    };
    // The loops until the next region first: the pieces of another loop
    // could be that region.
    for fills in [true, false] {
        for &(a, b) in clear {
            for id in d.regions_on(seq, lane, take).collect::<Vec<_>>() {
                if is_fill(d.event(id)?.0) == fills {
                    unroll_loop(d, seq, lane, take, id, (a, b), clear, r)?;
                }
            }
        }
    }
    for &(a, b) in clear {
        for edge in [a, b] {
            for (id, s, x) in windows(d) {
                if s < edge && edge < x {
                    split_midi(d, id, edge, r)?;
                }
            }
        }
    }
    let in_range = |t: Tick| clear.iter().any(|(a, b)| t >= *a && t < *b);
    // The regions no range meets: what they hide did not play in one, so
    // it stays.
    let missed: BTreeSet<EventId> = windows(d)
        .into_iter()
        .filter(|(_, s, x)| !clear.iter().any(|(a, b)| s < b && a < x))
        .map(|(id, ..)| id)
        .collect();
    let gone: Vec<EventId> = d
        .lane(seq, lane)?
        .active()
        .map(|t| {
            t.events
                .values()
                .filter(|e| e.body.is_midi() && in_range(e.tick))
                .filter(|e| e.region.is_none_or(|r| !missed.contains(&r)))
                .map(|e| e.id)
                .collect()
        })
        .unwrap_or_default();
    for id in gone {
        d.remove_event(id)?;
        r.removed.push(AnyId::Event(id));
    }
    for (id, s, x) in windows(d) {
        let Some(&(a, b)) = clear.iter().find(|(a, b)| *a <= s && x <= *b) else {
            continue;
        };
        let members = {
            let t = d
                .lane(seq, lane)?
                .takes
                .iter()
                .find(|t| t.id == take)
                .ok_or(ModelError::UnknownId(AnyId::Take(take)))?;
            owned(t, id)
        };
        let mut ticks = Vec::with_capacity(members.len());
        for m in &members {
            ticks.push(d.event(*m)?.0.tick);
        }
        if !ticks.iter().all(|t| *t >= a && *t < b) {
            continue;
        }
        for m in members.into_iter().chain([id]) {
            d.remove_event(m)?;
            r.removed.push(AnyId::Event(m));
        }
    }
    Ok(())
}

pub(crate) fn apply(d: &mut Document, pass: &RecordPass, r: &mut Report) -> Result<()> {
    let mut ids = Vec::with_capacity(pass.media.len());
    for m in &pass.media {
        let file = NewMedia {
            path: m.path.clone(),
            sample_rate: m.sample_rate,
            channels: m.channels,
            length_frames: m.length_frames,
            content_hash: m.content_hash.clone(),
            name: m.name.clone(),
        };
        let origin = MediaOrigin::Recorded { pass: m.pass };
        ids.push(add_file(d, &file, origin, r)?);
    }
    let files = Files { pass, ids: &ids };
    for l in &pass.lanes {
        d.lane(l.seq, l.lane)?;
        if l.takes.len() > MAX_PASS_TAKES {
            return Err(ModelError::range("record.takes", l.takes.len()));
        }
        for (a, b) in &l.clear {
            check_ticks("record.clear", a.0)?;
            check_ticks("record.clear", b.0)?;
            if a >= b {
                return Err(ModelError::range("record.clear", b.0));
            }
        }
        if !l.clear.is_empty() {
            clear_ranges(d, l.seq, l.lane, &l.clear, r)?;
        }
        // Replace puts in a new region; overdub joins what is there.
        let merge = l.clear.is_empty();
        insert_content(d, l.seq, l.lane, None, &l.active, merge, &files, r)?;
        for (name, content) in &l.takes {
            let take = d.counters_mut().alloc_take();
            let lane = d.lane_mut(l.seq, l.lane)?;
            lane.takes.push_back(Take::new(take, name.clone()));
            lane.active_take = take;
            r.created.push(AnyId::Take(take));
            insert_content(d, l.seq, l.lane, Some(take), content, false, &files, r)?;
        }
    }
    for w in &pass.automation {
        write_automation(d, w, r)?;
    }
    Ok(())
}

/// Checks `w` against the document before anything changes.
pub(crate) fn check_write(d: &Document, w: &AutomationWrite) -> Result<()> {
    d.sequence(w.seq)?;
    if w.lane_name.trim().is_empty() {
        return Err(ModelError::invalid(
            "an automation write needs a track name",
        ));
    }
    check_ticks("automation.start", w.start.0)?;
    check_ticks("automation.end", w.end.0)?;
    if w.start > w.end {
        return Err(ModelError::range("automation.end", w.end.0));
    }
    w.shape.check()?;
    w.end_shape.check()?;
    if w.points.len() > MAX_WRITE_POINTS {
        return Err(ModelError::range("automation.points", w.points.len()));
    }
    for (t, v) in &w.points {
        if !check_value(*v) {
            return Err(ModelError::range("automation.value", v));
        }
        if *t < w.start || *t > w.end {
            return Err(ModelError::range("automation.tick", t.0));
        }
    }
    if !target_exists(d, w.target) {
        return Err(ModelError::invalid(format!(
            "automation target {:?} does not exist",
            w.target
        )));
    }
    Ok(())
}

/// Places one write (plan 5e-1 Ruling 4; final review I1): the target's
/// points in `[start, end]` leave the active take of every lane of `seq`
/// that plays and holds the target's automation, and the new points go
/// into the first such lane, else into a new lane at the end named
/// `lane_name` (none for a write with no points). Of points at one tick
/// the last is kept. A lane plays as `query::flatten` plays it, which is what
/// the writer read: not muted, and soloed when any lane is; a muted or
/// solo-silenced lane keeps its points. A lane whose events are
/// transformed (a play shift, its own length or its own loop) does not play
/// them at their ticks, so it neither takes the write nor loses points to
/// it (re-review O1). When no playing lane holds the target, the write goes
/// into the first unmuted, untransformed lane holding it that only a solo
/// silences (its points in the range go), so under a solo every write for
/// the target goes into one lane (Task 12 review I2, controller ruling).
/// A new lane is not soloed (owner ruling 2026-10-29): under another
/// lane's solo it is silent until the solo clears.
/// Automation inside referenced sequences is left: their lanes cannot
/// record (spec Ruling 15). Refused when a locked track keeps it from
/// being written ([`crate::lock::blocks_automation`]).
pub(crate) fn write_automation(
    d: &mut Document,
    w: &AutomationWrite,
    r: &mut Report,
) -> Result<()> {
    check_write(d, w)?;
    // A new lane for the points would leave the locked track as it was.
    if let Some(name) = crate::lock::blocks_automation(d, w.seq, w.target) {
        return Err(ModelError::TrackLocked { name });
    }
    let is_target =
        |b: &EventBody| matches!(b, EventBody::Automation { target, .. } if *target == w.target);
    let mut first: Option<LaneId> = None;
    let mut gone = Vec::new();
    let seq = d.sequence(w.seq)?;
    let any_solo = seq.lanes.iter().any(|l| l.solo);
    // The first unmuted, untransformed lane holding the target that only
    // a solo silences, with its points in the range (review I2).
    let mut silenced: Option<(LaneId, Vec<crate::ids::EventId>)> = None;
    let in_range = |take: &crate::lane::Take| -> Vec<crate::ids::EventId> {
        take.events
            .values()
            .filter(|e| is_target(&e.body) && e.tick >= w.start && e.tick <= w.end)
            .map(|e| e.id)
            .collect()
    };
    for lane in &seq.lanes {
        // Its events play at other ticks than their own (re-review O1).
        if lane.mute || lane.play_shift != Tick::ZERO || lane.length.is_some() || lane.looped {
            continue;
        }
        let Some(take) = lane.active() else { continue };
        if !take.events.values().any(|e| is_target(&e.body)) {
            continue;
        }
        if any_solo && !lane.solo {
            if silenced.is_none() {
                silenced = Some((lane.id, in_range(take)));
            }
            continue;
        }
        first.get_or_insert(lane.id);
        gone.extend(in_range(take));
    }
    if first.is_none()
        && let Some((lane, ids)) = silenced
    {
        first = Some(lane);
        gone = ids;
    }
    for id in gone {
        d.remove_event(id)?;
        r.removed.push(AnyId::Event(id));
    }
    let lane = match first {
        Some(l) => l,
        // Nothing to put in a new lane (Task 3 review minor 2).
        None if w.points.is_empty() => return Ok(()),
        None => {
            let c = d.counters_mut();
            let (lane, take) = (c.alloc_lane(), c.alloc_take());
            let new = Lane::new(lane, take, w.lane_name.clone());
            d.seq_mut(w.seq)?.lanes.push_back(new);
            r.created.extend([AnyId::Lane(lane), AnyId::Take(take)]);
            lane
        }
    };
    let mut points = w.points.clone();
    points.sort_by_key(|p| p.0);
    // Of equal ticks the last given wins (the sort is stable), so what
    // plays does not depend on event IDs (Task 3 review minor 3).
    points.reverse();
    points.dedup_by_key(|p| p.0);
    points.reverse();
    let n = points.len();
    for (i, (tick, value)) in points.into_iter().enumerate() {
        let shape = if !w.target.is_curvable() {
            SegmentShape::Straight
        } else if i + 1 < n {
            w.shape
        } else {
            w.end_shape
        };
        let spec = EventSpec::new(tick, EventBody::automation_shaped(w.target, value, shape));
        check_event(d, w.seq, &spec)?;
        let id = d.counters_mut().alloc_event();
        d.insert_event(w.seq, lane, None, spec.with_id(id))?;
        r.created.push(AnyId::Event(id));
    }
    Ok(())
}
