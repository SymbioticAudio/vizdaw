//! Reference commands: insert, make from selection, re-point, private copy,
//! flatten and per-use parameters.

use super::event::{ensure_drum_row, insert_specs};
use super::sequence::clone_sequence;
use super::{Context, Report};
use crate::document::Document;
use crate::error::{ModelError, Result};
use crate::event::{EventBody, EventSpec, LoopCount};
use crate::ids::{AnyId, EventId, LaneId, SeqId};
use crate::lane::{DrumLayout, Lane};
use crate::query::flatten::Walk;
use crate::query::seq_length;
use crate::rules::{check_event_fields, check_reference};
use crate::selection::ViewFilter;
use crate::sequence::{SeqLength, Sequence};
use crate::time::Tick;
use im::Vector;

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
        let source_gc = x
            .path
            .last()
            .and_then(|p| d.event(p.event).ok())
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
    let old_len = seq_length(d, loc.seq)?;
    d.remove_event(event)?;
    r.removed.push(AnyId::Event(event));
    for spec in specs {
        check_event_fields(d, &spec)?;
        let id = d.counters_mut().alloc_event();
        d.insert_event(loc.seq, loc.lane, Some(loc.take), spec.with_id(id))?;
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

/// Where [`make_reference`] takes its events from: the tracks, the range
/// and the view filter, and the parameter a bad range is named by.
struct Source<'a> {
    lanes: &'a [LaneId],
    range: (Tick, Tick),
    filter: &'a ViewFilter,
    range_name: &'static str,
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
                for e in t
                    .events
                    .values()
                    .filter(|e| e.tick >= a && e.tick < b && filter.allows(l.id, e.body.kind()))
                {
                    moves.push((e.id, nl_id));
                }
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
        for (id, nl) in moves {
            let (mut ev, _) = d.remove_event(id)?;
            ev.tick = ev.tick - a;
            crate::midi_region::uncap(&mut ev.body);
            d.insert_event(new_seq, nl, None, ev)?;
            r.moved.push(AnyId::Event(id));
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
    Ok(())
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
