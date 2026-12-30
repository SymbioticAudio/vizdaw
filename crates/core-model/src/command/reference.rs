//! Reference commands: insert, make from selection, re-point, private copy,
//! flatten and per-use parameters.

use super::drum::next_region;
use super::event::{ensure_drum_row, insert_specs};
use super::region::{UNLOOP_TO_SPLIT, split_midi_at};
use super::sequence::clone_sequence;
use super::{Context, Report};
use crate::diff::region_name;
use crate::document::Document;
use crate::error::{ModelError, Result};
use crate::event::{Event, EventBody, EventKind, EventSpec, LoopCount};
use crate::ids::{AnyId, EventId, LaneId, SeqId};
use crate::lane::{DrumLayout, Lane, Take};
use crate::midi_region::{ownable, owned, region_name_for, window};
use crate::query::flatten::Walk;
use crate::query::length::{Lengths, fill_stop, reference_span};
use crate::query::seq_length;
use crate::rules::{check_event_fields, check_reference};
use crate::selection::ViewFilter;
use crate::sequence::{SeqLength, Sequence};
use crate::time::Tick;
use im::Vector;
use std::collections::{BTreeMap, BTreeSet};

/// Reference edits.
#[derive(Debug, Clone, PartialEq)]
pub enum ReferenceCmd {
    /// Insert a reference to `target` into a lane's active take.
    Insert {
        /// Owning sequence.
        seq: SeqId,
        /// Owning lane.
        lane: LaneId,
        /// Position.
        tick: Tick,
        /// Referenced sequence.
        target: SeqId,
        /// Per-use length.
        length: Option<Tick>,
        /// Repeats.
        loop_count: LoopCount,
        /// Transpose in semitones (drum-lane notes are never transposed).
        transpose: i8,
    },
    /// Move the selected lanes' active-take events inside the selection's
    /// time range into new sequence(s) and put reference(s) in their place.
    /// New lanes keep the source lanes' routing, mute, solo, play quantize,
    /// play shift and drum layout; events the view filter hides stay put.
    /// A pattern is split at the range's edges and the part inside moves;
    /// a looped one the range would cut refuses with [`UNLOOP_TO_SPLIT`],
    /// as does a move of the point where an "Until next region" loop
    /// stops, when the loop or what stops it is a pattern (that refusal
    /// names the loop).
    FromSelection {
        /// The sequence the selection is in.
        seq: SeqId,
        /// One reference per lane instead of one multi-lane reference.
        per_lane: bool,
        /// Widen the range to barlines.
        round_to_bars: bool,
        /// Loop count of the new reference(s).
        loop_count: LoopCount,
    },
    /// [`ReferenceCmd::FromSelection`] over named tracks and a named
    /// range (gap slice Task 14): the document's selection and the view
    /// filter are neither read nor changed, so every event in the range
    /// moves.
    FromRange {
        /// The sequence the tracks are in.
        seq: SeqId,
        /// The tracks, each of `seq`.
        lanes: Vec<LaneId>,
        /// The range `[start, end)`.
        range: (Tick, Tick),
        /// One reference per lane instead of one multi-lane reference.
        per_lane: bool,
        /// Widen the range to barlines.
        round_to_bars: bool,
        /// Loop count of the new reference(s).
        loop_count: LoopCount,
    },
    /// Point a reference at another sequence.
    RePoint {
        /// The reference event.
        event: EventId,
        /// New target.
        target: SeqId,
    },
    /// Clone the referenced sequence and point this use at the clone.
    MakePrivateCopy {
        /// The reference event.
        event: EventId,
    },
    /// Replace the reference with its events, inlined in place (length,
    /// loop, transpose (not on drum-lane notes), mute and nested references
    /// applied; destinations made explicit). Events of a muted use are inlined muted.
    Flatten {
        /// The reference event.
        event: EventId,
    },
    /// Set per-use length, loop count and transpose.
    SetParams {
        /// The reference event.
        event: EventId,
        /// Per-use length.
        length: Option<Tick>,
        /// Repeats.
        loop_count: LoopCount,
        /// Transpose.
        transpose: i8,
    },
}

impl ReferenceCmd {
    /// Stable command name.
    pub fn name(&self) -> &'static str {
        match self {
            ReferenceCmd::Insert { .. } => "Insert Reference",
            ReferenceCmd::FromSelection { .. } => "Make Reference from Selection",
            ReferenceCmd::FromRange { .. } => "Make Reference",
            ReferenceCmd::RePoint { .. } => "Re-point Reference",
            ReferenceCmd::MakePrivateCopy { .. } => "Make Private Copy",
            ReferenceCmd::Flatten { .. } => "Flatten Reference",
            ReferenceCmd::SetParams { .. } => "Set Reference Parameters",
        }
    }
}

/// The target of a reference event, or `Invalid` if it is not one.
fn target_of(d: &Document, event: EventId) -> Result<SeqId> {
    match d.event(event)?.0.body {
        EventBody::Reference { seq, .. } => Ok(seq),
        _ => Err(ModelError::invalid(format!("{event} is not a reference"))),
    }
}

fn set_target(d: &mut Document, event: EventId, target: SeqId) -> Result<()> {
    let (ev, loc) = d.event(event)?;
    check_reference(d, loc.seq, target)?;
    let mut ev = ev.clone();
    if let EventBody::Reference { seq, .. } = &mut ev.body {
        *seq = target;
    }
    d.replace_event(ev)?;
    Ok(())
}

/// Whether an active take of `seq`, or of a sequence it refers to, has a
/// pattern.
fn holds_pattern(d: &Document, seq: SeqId, seen: &mut BTreeSet<SeqId>) -> bool {
    let Ok(s) = d.sequence(seq) else {
        return false;
    };
    seen.insert(seq)
        && s.lanes
            .iter()
            .filter_map(|l| l.active())
            .flat_map(|t| t.events.values())
            .any(|e| match e.body {
                EventBody::Reference { seq, .. } => holds_pattern(d, seq, seen),
                _ => e.pattern().is_some(),
            })
}

fn flatten_ref(d: &mut Document, event: EventId, r: &mut Report) -> Result<()> {
    target_of(d, event)?;
    let (ev, loc) = d.event(event)?;
    let ev = ev.clone();
    let owner = d.sequence(loc.seq)?.clone();
    let filter = ViewFilter::default();
    let resolved = {
        let mut w = Walk::new(d, &owner.tempo, &filter, (Tick::MIN, Tick::MAX));
        let mut path = Vec::new();
        w.reference(
            &ev,
            ev.tick,
            Tick::ZERO,
            (Tick::MIN, Tick::MAX),
            0,
            &mut path,
        );
        w.out
    };
    let resolved_audio_outs: Vec<_> = resolved
        .iter()
        .filter(|x| matches!(x.body, EventBody::AudioRegion { .. }))
        .map(|x| x.audio_out)
        .collect();
    let mut specs = Vec::with_capacity(resolved.len());
    for x in resolved {
        let source = x.path.last().and_then(|p| d.event(p.event).ok());
        // A pattern's hit leads to its region, whose channel it does not
        // play on.
        let is_hit = source.is_some_and(|(e, _)| e.pattern().is_some());
        let source_gc = source
            .filter(|_| !is_hit)
            .and_then(|(e, _)| e.group_channel);
        specs.push(EventSpec {
            tick: x.tick,
            dest: x.dest,
            group_channel: source_gc,
            // A muted use stays silent once inlined.
            mute: ev.mute,
            body: x.body,
        });
    }
    let owner_lane = d.lane(loc.seq, loc.lane)?;
    let lost_out = resolved_audio_outs
        .iter()
        .filter(|o| o.is_some() && **o != owner_lane.audio_out)
        .count();
    if lost_out > 0 {
        r.warnings.push(format!(
            "{lost_out} flattened audio regions now use this track's audio output instead of their own"
        ));
    }
    if owner_lane.play_quantize.is_some() {
        let notes = specs
            .iter()
            .filter(|s| matches!(s.body, EventBody::Note { .. }))
            .count();
        if notes > 0 {
            r.warnings.push(format!(
                "{notes} flattened notes are now subject to this track's play quantize"
            ));
        }
    }
    let unresolved = specs
        .iter()
        .filter(|s| s.body.is_midi() && s.dest.is_none())
        .count();
    if unresolved > 0 {
        r.warnings.push(format!(
            "{unresolved} flattened events had no destination and now follow this track's"
        ));
    }
    // Silent ones too: they are left out.
    if holds_pattern(d, target_of(d, event)?, &mut BTreeSet::new()) {
        r.warnings.push("Patterns became notes".to_string());
    }
    let old_len = seq_length(d, loc.seq)?;
    let target = target_of(d, event)?;
    let use_end = match ev.body {
        EventBody::Reference {
            length, loop_count, ..
        } => ev.tick + reference_span(seq_length(d, target)?, length, loop_count),
        _ => ev.tick,
    };
    let target = d.sequence(target)?.name.clone();
    d.remove_event(event)?;
    r.removed.push(AnyId::Event(event));
    let mut ids = Vec::with_capacity(specs.len());
    for spec in &specs {
        check_event_fields(d, spec)?;
        ids.push(d.counters_mut().alloc_event());
    }
    // One MIDI region over the flattened span owns what a region may own,
    // named after the referenced sequence.
    let owner_region = match flattened_span(ev.tick, use_end, &specs) {
        Some((start, end)) => {
            let body = EventBody::MidiRegion {
                length: end - start,
                name: region_name_for(&target),
                loop_count: LoopCount::Count(1),
                fill_cap: None,
                pattern: None,
            };
            let spec = EventSpec::new(start, body);
            check_event_fields(d, &spec)?;
            let id = d.counters_mut().alloc_event();
            d.insert_event(loc.seq, loc.lane, Some(loc.take), spec.with_id(id))?;
            r.created.push(AnyId::Event(id));
            Some(id)
        }
        None => None,
    };
    for (spec, id) in specs.into_iter().zip(ids) {
        let own = ownable(&spec.body);
        let mut e = spec.with_id(id);
        e.region = owner_region.filter(|_| own);
        d.insert_event(loc.seq, loc.lane, Some(loc.take), e)?;
        r.created.push(AnyId::Event(id));
        ensure_drum_row(d, id, r)?;
    }
    // The reference's span may have been longer than its events; keep the
    // owner's playing length so playback is unchanged.
    if owner.length == SeqLength::Derived && seq_length(d, loc.seq)? < old_len {
        d.seq_mut(loc.seq)?.length = SeqLength::Locked(old_len);
        r.warnings
            .push("sequence length locked to keep the flattened span".to_string());
    }
    Ok(())
}

/// The span `[start, end)` of a flattened reference whose use ends at
/// `use_end` and starts at `start`, with events `specs`: the use's span
/// widened to every ownable event's span, at least one tick past the last
/// one. `None` when no event is ownable.
fn flattened_span(start: Tick, use_end: Tick, specs: &[EventSpec]) -> Option<(Tick, Tick)> {
    let own = || specs.iter().filter(|s| ownable(&s.body));
    let first = own().map(|s| s.tick).min()?;
    let last = own()
        .map(|s| match s.body {
            EventBody::Note { duration, .. } => (s.tick + duration).max(s.tick + Tick(1)),
            _ => s.tick + Tick(1),
        })
        .max()?;
    let start = first.min(start);
    Some((start, last.max(use_end)))
}

/// Where [`make_reference`] takes its events from: the tracks, the range
/// and the view filter, and the parameter a bad range is named by.
struct Source<'a> {
    lanes: &'a [LaneId],
    range: (Tick, Tick),
    filter: &'a ViewFilter,
    range_name: &'static str,
    /// Selected events: a MIDI region among them takes all it owns along,
    /// hidden events too.
    selected: Vec<EventId>,
}

/// [`ReferenceCmd::FromSelection`] with the selection's tracks and range.
fn from_selection(
    d: &mut Document,
    ctx: Context<'_>,
    seq: SeqId,
    per_lane: bool,
    round_to_bars: bool,
    loop_count: LoopCount,
    r: &mut Report,
) -> Result<()> {
    let range = ctx
        .selection
        .time_range
        .ok_or_else(|| ModelError::invalid("selection has no time range"))?;
    let lanes: Vec<LaneId> = ctx
        .selection
        .lanes
        .iter()
        .filter(|(s, _)| *s == seq)
        .map(|(_, l)| *l)
        .collect();
    let src = Source {
        lanes: &lanes,
        range,
        filter: ctx.filter,
        range_name: "selection.time_range",
        selected: ctx.selection.events.iter().copied().collect(),
    };
    make_reference(d, seq, &src, per_lane, round_to_bars, loop_count, r)
}

/// [`ReferenceCmd::FromRange`]: every named track must be one of `seq`'s.
#[allow(clippy::too_many_arguments)]
fn from_range(
    d: &mut Document,
    seq: SeqId,
    lanes: &[LaneId],
    range: (Tick, Tick),
    per_lane: bool,
    round_to_bars: bool,
    loop_count: LoopCount,
    r: &mut Report,
) -> Result<()> {
    let parent = d.sequence(seq)?;
    if let Some(l) = lanes.iter().find(|l| parent.lane(**l).is_none()) {
        return Err(ModelError::invalid(format!(
            "track {} is not in that sequence",
            l.0
        )));
    }
    let filter = ViewFilter::default();
    let src = Source {
        lanes,
        range,
        filter: &filter,
        range_name: "range",
        selected: Vec::new(),
    };
    make_reference(d, seq, &src, per_lane, round_to_bars, loop_count, r)
}

/// The body both Make Reference forms share: the source tracks'
/// active-take events in the range move into new sequence(s), and
/// reference(s) take their place. Each new track is a copy of its source
/// ([`Report::copied`]), so it keeps the source's owner flag (gap slice
/// spec §12 C4).
fn make_reference(
    d: &mut Document,
    seq: SeqId,
    src: &Source<'_>,
    per_lane: bool,
    round_to_bars: bool,
    loop_count: LoopCount,
    r: &mut Report,
) -> Result<()> {
    let parent = d.sequence(seq)?.clone();
    let (mut a, mut b) = src.range;
    if round_to_bars {
        a = parent.meter.barline_at_or_before(a);
        b = parent.meter.barline_at_or_after(b);
    }
    if b <= a {
        return Err(ModelError::range(
            src.range_name,
            format!("{}..{}", a.0, b.0),
        ));
    }
    crate::rules::check_ticks(src.range_name, a.0)?;
    crate::rules::check_ticks(src.range_name, b.0)?;
    crate::rules::check_ticks("length", b.0 - a.0)?;
    let filter = src.filter;
    let lanes: Vec<Lane> = parent
        .lanes
        .iter()
        .filter(|l| src.lanes.contains(&l.id) && !filter.hidden_lanes.contains(&l.id))
        .cloned()
        .collect();
    let any_solo = parent.lanes.iter().any(|l| l.solo);
    if lanes.is_empty() {
        return Err(ModelError::invalid(
            "no tracks of that sequence are selected",
        ));
    }
    let was = d.clone();
    let mut moved = BTreeMap::new();
    let patterns = cut_patterns(d, &lanes, (a, b), src, r)?;
    // The tracks with the pieces the cuts made.
    let cut = d.sequence(seq)?;
    let lanes: Vec<Lane> = lanes
        .iter()
        .filter_map(|l| cut.lane(l.id).cloned())
        .collect();
    let groups: Vec<Vec<Lane>> = if per_lane {
        lanes.into_iter().map(|l| vec![l]).collect()
    } else {
        vec![lanes]
    };
    for group in groups {
        let c = d.counters_mut();
        let new_seq = c.alloc_seq();
        let mut new_lanes = Vector::new();
        let mut moves = Vec::new();
        for l in &group {
            let (nl_id, take) = (c.alloc_lane(), c.alloc_take());
            r.created.extend([AnyId::Lane(nl_id), AnyId::Take(take)]);
            r.copied.push((AnyId::Lane(l.id), AnyId::Lane(nl_id)));
            let mut nl = Lane::new(nl_id, take, l.name.clone());
            nl.midi_dest = l.midi_dest;
            nl.audio_out = l.audio_out;
            nl.mute = l.mute;
            nl.solo = l.solo;
            nl.play_quantize = l.play_quantize.clone();
            nl.play_shift = l.play_shift;
            nl.drum = l.drum.as_ref().map(|dl| DrumLayout {
                rows: dl
                    .rows
                    .iter()
                    .map(|row| {
                        let mut nr = row.clone();
                        nr.id = c.alloc_drum_row();
                        r.created.push(AnyId::DrumRow(nr.id));
                        nr
                    })
                    .collect(),
            });
            new_lanes.push_back(nl);
            if let Some(t) = l.active() {
                let plan = plan_lane(l.id, t, (a, b), filter, &src.selected, &patterns);
                moves.push((nl_id, plan));
            }
        }
        let mut s = Sequence::new(
            new_seq,
            format!("{} part {}", parent.name, new_seq.0),
            new_lanes,
        );
        s.tempo = parent.tempo.clone();
        s.meter = parent.meter.clone();
        s.length = SeqLength::Locked(b - a);
        d.put_sequence(s);
        r.created.push(AnyId::Seq(new_seq));
        for (nl, plan) in moves {
            moved.extend(move_lane(d, new_seq, nl, a, plan, r)?);
        }
        // Host the reference on a lane that is audible in the parent, so
        // the new lanes' own mute/solo decide what plays; offset it by the
        // host's play shift, which the new lanes already carry.
        let host = group
            .iter()
            .find(|l| !l.mute && (!any_solo || l.solo))
            .or_else(|| group.first())
            .ok_or_else(|| ModelError::invalid("empty track group"))?;
        let (host_id, host_shift) = (host.id, host.play_shift);
        let spec = EventSpec::new(
            a - host_shift,
            EventBody::Reference {
                seq: new_seq,
                length: None,
                loop_count,
                transpose: 0,
            },
        );
        insert_specs(d, seq, host_id, &[spec], r)?;
    }
    check_loop_stops(&was, d, seq, &moved, a)
}

/// Where the loop of region `id` stops, in its sequence's ticks, and the
/// next region when that is what stops it.
fn loop_stop(d: &Document, id: EventId) -> Result<(Tick, Option<EventId>)> {
    let (e, loc) = d.event(id)?;
    let EventBody::MidiRegion {
        length, loop_count, ..
    } = e.body
    else {
        return Ok((e.tick, None));
    };
    let end = e.tick + length;
    let lane = d.lane(loc.seq, loc.lane)?;
    Ok(match (loop_count, lane.take(loc.take)) {
        (LoopCount::Fill, Some(take)) => {
            let stop = fill_stop(&mut Lengths::default(), d, loc.seq, (lane, take), e);
            (stop.map_or(end, |s| s.max(end)), next_region(take, e))
        }
        (LoopCount::Count(n), _) => (e.tick + length.times(i64::from(n)), None),
        (LoopCount::Fill, None) => (end, None),
    })
}

/// Refuses, by the loop's name, a Make Reference on `seq` from `was` to `d`
/// that moved the point where an "Until next region" loop on an active take
/// stops, when the loop or the region that stopped it is a pattern, or a
/// piece cut off a pattern stops it now. Loops of notes among notes are left as they come out.
/// `moved` gives the regions of the new sequences by their sources, and `a`
/// is where those sequences start.
fn check_loop_stops(
    was: &Document,
    d: &Document,
    seq: SeqId,
    moved: &BTreeMap<EventId, EventId>,
    a: Tick,
) -> Result<()> {
    let has_pattern =
        |d: &Document, id: EventId| d.event(id).is_ok_and(|(e, _)| e.pattern().is_some());
    let takes = was.sequence(seq)?.lanes.iter().filter_map(|l| l.active());
    for e in takes.flat_map(|t| t.events.values()) {
        if !matches!(
            e.body,
            EventBody::MidiRegion {
                loop_count: LoopCount::Fill,
                ..
            }
        ) {
            continue;
        }
        let (stop, by) = loop_stop(was, e.id)?;
        let ours = e.pattern().is_some() || by.is_some_and(|id| has_pattern(was, id));
        let copy = moved.get(&e.id).filter(|id| **id != e.id);
        for id in std::iter::once(&e.id).chain(copy) {
            let (now, by) = loop_stop(d, *id)?;
            let start = if d.locate(*id)?.seq == seq {
                Tick::ZERO
            } else {
                a
            };
            let piece = by.is_some_and(|id| was.event(id).is_err() && has_pattern(d, id));
            if (ours || piece) && now + start != stop {
                return Err(ModelError::invalid(format!(
                    "Unloop \"{}\" first. This edit would change how long it plays.",
                    region_name(was, e)
                )));
            }
        }
    }
    Ok(())
}

/// Splits the patterns on the active takes of `lanes` at the edges of the
/// range, so that each lies wholly inside or outside it, and gives the ones
/// inside. A pattern the view shows no notes of stays whole and is not
/// given, unless it is selected. Refuses a looped pattern whose first pass
/// meets the range when not all its passes lie inside; one whose first pass
/// misses it stays. [`check_loop_stops`] looks at the passes of an "Until
/// next region" loop.
fn cut_patterns(
    d: &mut Document,
    lanes: &[Lane],
    (a, b): (Tick, Tick),
    src: &Source<'_>,
    r: &mut Report,
) -> Result<BTreeSet<EventId>> {
    let mut inside = BTreeSet::new();
    for lane in lanes {
        let Some(take) = lane.active() else {
            continue;
        };
        for e in take.events.values().filter(|e| e.pattern().is_some()) {
            let EventBody::MidiRegion {
                length, loop_count, ..
            } = e.body
            else {
                continue;
            };
            let (start, end) = (e.tick, e.tick + length);
            let shown = src.filter.allows(lane.id, EventKind::Note);
            if !(shown || src.selected.contains(&e.id)) || end <= a || b <= start {
                continue;
            }
            if loop_count != LoopCount::Count(1) {
                let stop = match loop_count {
                    LoopCount::Count(n) => start + length.times(i64::from(n)),
                    LoopCount::Fill => end,
                };
                if start < a || b < stop {
                    return Err(ModelError::invalid(UNLOOP_TO_SPLIT));
                }
                inside.insert(e.id);
                continue;
            }
            let cuts: Vec<Tick> = [a, b]
                .into_iter()
                .filter(|c| start < *c && *c < end)
                .collect();
            let pieces = if cuts.is_empty() {
                Vec::new()
            } else {
                split_midi_at(d, e.id, &cuts, r)?
            };
            if start < a {
                inside.extend(pieces.first());
            } else {
                inside.insert(e.id);
            }
        }
    }
    Ok(inside)
}

/// What Make Reference moves from one source track's active take.
struct LanePlan {
    /// The events that move, regions last, in take order.
    events: Vec<EventId>,
    /// Each MIDI region the move touches: its source id and its window in
    /// the new sequence's track, clipped to the range (source ticks).
    regions: Vec<(EventId, (Tick, Tick))>,
}

/// The events of `take` (of track `lane`) that move into a reference over
/// `range`: those that start in it and the view filter shows, plus all the
/// events of each selected MIDI region (`selected`), hidden ones too.
/// Every MIDI region that owns a moving event, starts in the range or is
/// selected is listed with its window clipped to the range; a region whose
/// window misses the range keeps its events here instead. Of the regions
/// with a pattern, exactly `patterns` move ([`cut_patterns`]).
fn plan_lane(
    lane: LaneId,
    take: &Take,
    (a, b): (Tick, Tick),
    filter: &ViewFilter,
    selected: &[EventId],
    patterns: &BTreeSet<EventId>,
) -> LanePlan {
    let by_id: BTreeMap<EventId, &Event> = take.events.values().map(|e| (e.id, e)).collect();
    let is_region = |e: &Event| matches!(e.body, EventBody::MidiRegion { .. });
    let chosen: BTreeSet<EventId> = selected
        .iter()
        .filter(|id| {
            by_id
                .get(id)
                .is_some_and(|e| is_region(e) && e.pattern().is_none())
        })
        .chain(patterns.iter().filter(|id| by_id.contains_key(id)))
        .copied()
        .collect();
    let mut events: BTreeSet<EventId> = take
        .events
        .values()
        .filter(|e| filter.allows(lane, e.body.kind()))
        .filter(|e| {
            (!is_region(e) && e.tick >= a && e.tick < b)
                || e.region.is_some_and(|o| chosen.contains(&o))
        })
        .map(|e| e.id)
        .collect();
    let mut regions: BTreeSet<EventId> = chosen;
    for e in take.events.values() {
        let in_range = is_region(e) && e.pattern().is_none() && e.tick >= a && e.tick < b;
        if in_range && filter.allows(lane, e.body.kind()) {
            regions.insert(e.id);
        }
        if events.contains(&e.id)
            && let Some(o) = e
                .region
                .filter(|o| by_id.get(o).is_some_and(|r| is_region(r)))
        {
            regions.insert(o);
        }
    }
    let mut clipped = Vec::new();
    for id in regions {
        let Some(w) = by_id.get(&id).and_then(|e| window(e)) else {
            continue;
        };
        let (s, x) = (w.0.max(a), w.1.min(b));
        if s < x {
            clipped.push((id, (s, x)));
        } else {
            events.retain(|e| by_id.get(e).is_none_or(|e| e.region != Some(id)));
        }
    }
    let events = take
        .events
        .values()
        .filter(|e| events.contains(&e.id))
        .map(|e| e.id)
        .collect();
    LanePlan {
        events,
        regions: clipped,
    }
}

/// Moves one track's [`LanePlan`] into track `nl` of `new_seq`, `a` earlier.
/// A region left owning nothing on its own track moves itself (its id
/// kept); else a copy is made, the source keeping what stays. Either way
/// the new region's window is the plan's clipped one and keeps the loop
/// only when nothing was clipped. The moved events go with their region's
/// move or copy; an owner not in the plan is dropped. Gives each region's
/// id there by its source's.
fn move_lane(
    d: &mut Document,
    new_seq: SeqId,
    nl: LaneId,
    a: Tick,
    plan: LanePlan,
    r: &mut Report,
) -> Result<BTreeMap<EventId, EventId>> {
    let moving: BTreeSet<EventId> = plan.events.iter().copied().collect();
    let mut owners: BTreeMap<EventId, EventId> = BTreeMap::new();
    for (id, (s, x)) in plan.regions {
        let (src, loc) = d.event(id)?;
        let src = src.clone();
        let take = d
            .lane(loc.seq, loc.lane)?
            .take(loc.take)
            .ok_or(ModelError::UnknownId(AnyId::Take(loc.take)))?;
        let stays = owned(take, id).iter().any(|e| !moving.contains(e));
        let mut ev = src.clone();
        ev.tick = s - a;
        if let EventBody::MidiRegion {
            length,
            loop_count,
            fill_cap,
            ..
        } = &mut ev.body
        {
            let whole = window(&src) == Some((s, x));
            *length = x - s;
            if !whole {
                *loop_count = LoopCount::Count(1);
            }
            *fill_cap = None;
        }
        if stays {
            ev.id = d.counters_mut().alloc_event();
            ev.region = None;
            check_event_fields(d, &ev.spec())?;
            d.insert_event(new_seq, nl, None, ev.clone())?;
            r.created.push(AnyId::Event(ev.id));
        } else {
            d.remove_event(id)?;
            d.insert_event(new_seq, nl, None, ev.clone())?;
            r.moved.push(AnyId::Event(id));
        }
        owners.insert(id, ev.id);
    }
    for id in plan.events {
        let (mut ev, _) = d.remove_event(id)?;
        ev.tick = ev.tick - a;
        crate::midi_region::uncap(&mut ev.body);
        ev.region = ev.region.and_then(|o| owners.get(&o).copied());
        d.insert_event(new_seq, nl, None, ev)?;
        r.moved.push(AnyId::Event(id));
    }
    Ok(owners)
}

pub(crate) fn apply(
    d: &mut Document,
    ctx: Context<'_>,
    cmd: &ReferenceCmd,
    r: &mut Report,
) -> Result<()> {
    match cmd {
        ReferenceCmd::Insert {
            seq,
            lane,
            tick,
            target,
            length,
            loop_count,
            transpose,
        } => {
            let spec = EventSpec::new(
                *tick,
                EventBody::Reference {
                    seq: *target,
                    length: *length,
                    loop_count: *loop_count,
                    transpose: *transpose,
                },
            );
            insert_specs(d, *seq, *lane, &[spec], r)?;
        }
        ReferenceCmd::FromSelection {
            seq,
            per_lane,
            round_to_bars,
            loop_count,
        } => from_selection(d, ctx, *seq, *per_lane, *round_to_bars, *loop_count, r)?,
        ReferenceCmd::FromRange {
            seq,
            lanes,
            range,
            per_lane,
            round_to_bars,
            loop_count,
        } => from_range(
            d,
            *seq,
            lanes,
            *range,
            *per_lane,
            *round_to_bars,
            *loop_count,
            r,
        )?,
        ReferenceCmd::RePoint { event, target } => {
            target_of(d, *event)?;
            set_target(d, *event, *target)?;
        }
        ReferenceCmd::MakePrivateCopy { event } => {
            let target = target_of(d, *event)?;
            let name = format!("{} (copy)", d.sequence(target)?.name);
            let copy = clone_sequence(d, target, name, r)?;
            r.created.push(AnyId::Seq(copy));
            r.created
                .extend(d.sequence(copy)?.lanes.iter().map(|l| AnyId::Lane(l.id)));
            set_target(d, *event, copy)?;
        }
        ReferenceCmd::Flatten { event } => flatten_ref(d, *event, r)?,
        ReferenceCmd::SetParams {
            event,
            length,
            loop_count,
            transpose,
        } => {
            target_of(d, *event)?;
            let mut ev = d.event(*event)?.0.clone();
            if let EventBody::Reference {
                length: l,
                loop_count: lc,
                transpose: t,
                ..
            } = &mut ev.body
            {
                *l = *length;
                *lc = *loop_count;
                *t = *transpose;
            }
            check_event_fields(d, &ev.spec())?;
            d.replace_event(ev)?;
        }
    }
    Ok(())
}
