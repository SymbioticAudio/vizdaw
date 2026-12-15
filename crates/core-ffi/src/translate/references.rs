//! The reference edits of the gap slice (Task 14, M11): a reference's
//! per-use parameters, re-pointing it, a private copy and flattening, each
//! by the reference's `event` id; and Make Reference over named tracks and
//! a named range, which neither reads nor changes the composer's
//! selection. Each checks its targets against the song, so a hostile
//! argument is a `Model` error naming it, never a panic.

use super::args::{id_list, model, need_id, need_int, opt_int};
use crate::error::VizError;
use crate::mixer_chores::PluginLookup;
use core_control::registry::ArgValue;
use core_model::command::{Command, ReferenceCmd};
use core_model::document::Document;
use core_model::event::{EventBody, LoopCount};
use core_model::ids::{EventId, LaneId, SeqId};
use core_model::rules::MAX_LOOPS;
use core_model::time::Tick;

/// The largest tick amount, as the registry's.
const MAX_TICK: i64 = 1 << 40;

/// A reference's fields: (owning sequence, target, length, loop count,
/// transpose).
type Reference = (SeqId, SeqId, Option<Tick>, LoopCount, i8);

/// The reference `event` names, checked against `doc`.
fn reference(
    id: &str,
    doc: &Document,
    args: &[(String, ArgValue)],
) -> Result<(EventId, Reference), VizError> {
    let event = EventId(need_id(id, args, "event")?);
    let (ev, loc) = doc
        .event(event)
        .map_err(|_| model(format!("{id}: `event` names no event")))?;
    match &ev.body {
        EventBody::Reference {
            seq,
            length,
            loop_count,
            transpose,
        } => Ok((event, (loc.seq, *seq, *length, *loop_count, *transpose))),
        _ => Err(model(format!("{id}: `event` must be a reference"))),
    }
}

/// `sequence.set_reference`: the per-use length (0: the sequence's own),
/// loop count (0: fill) and transpose; one not given stays.
pub(crate) fn set_reference(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (event, (_, _, length, loop_count, transpose)) = reference(id, doc, args)?;
    let new_length = opt_int(id, args, "length")?;
    let new_loops = opt_int(id, args, "loop_count")?;
    let new_transpose = opt_int(id, args, "transpose")?;
    if new_length.is_none() && new_loops.is_none() && new_transpose.is_none() {
        return Err(model(format!(
            "{id}: give at least one of `length`, `loop_count` and `transpose`"
        )));
    }
    let length = match new_length {
        None => length,
        Some(0) => None,
        Some(l) if (1..=MAX_TICK).contains(&l) => Some(Tick(l)),
        Some(_) => {
            return Err(model(format!(
                "{id}: `length` must be from 0 to {MAX_TICK} ticks"
            )));
        }
    };
    let loop_count = match new_loops {
        None => loop_count,
        Some(0) => LoopCount::Fill,
        Some(n) => u32::try_from(n)
            .ok()
            .filter(|n| *n <= MAX_LOOPS)
            .map(LoopCount::Count)
            .ok_or_else(|| model(format!("{id}: `loop_count` must be from 0 to {MAX_LOOPS}")))?,
    };
    let transpose = match new_transpose {
        None => transpose,
        Some(t) => i8::try_from(t)
            .map_err(|_| model(format!("{id}: `transpose` must be from -128 to 127")))?,
    };
    Ok(vec![Command::Reference(ReferenceCmd::SetParams {
        event,
        length,
        loop_count,
        transpose,
    })])
}

/// `sequence.make_private_copy`: the sequence it plays is copied, and it
/// plays the copy.
pub(crate) fn make_private_copy(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (event, _) = reference(id, doc, args)?;
    Ok(vec![Command::Reference(ReferenceCmd::MakePrivateCopy {
        event,
    })])
}

/// `sequence.flatten`: the reference becomes the events it plays, on its
/// own track.
pub(crate) fn flatten(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (event, _) = reference(id, doc, args)?;
    Ok(vec![Command::Reference(ReferenceCmd::Flatten { event })])
}

/// `sequence.re_point`: it plays `target`, which must not play the
/// reference's own sequence (nor be it).
pub(crate) fn re_point(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (event, (owner, current, ..)) = reference(id, doc, args)?;
    let target = SeqId(need_id(id, args, "target")?);
    doc.sequence(target)
        .map_err(|_| model(format!("{id}: `target` names no sequence")))?;
    core_model::rules::check_reference(doc, owner, target).map_err(|_| {
        model(format!(
            "{id}: `target` would play the reference's own sequence inside itself"
        ))
    })?;
    if target == current {
        return Ok(Vec::new());
    }
    Ok(vec![Command::Reference(ReferenceCmd::RePoint {
        event,
        target,
    })])
}

/// `sequence.make_reference` over named tracks and a range: the events of
/// `lanes` (tracks of `seq`) in `[start, end)` move into a new sequence,
/// exactly that long, and one reference to it takes their place. The
/// composer's selection and view filter are not read.
pub(crate) fn make_reference(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let seq = SeqId(need_id(id, args, "seq")?);
    let s = doc
        .sequence(seq)
        .map_err(|_| model(format!("{id}: `seq` names no sequence")))?;
    let lanes: Vec<LaneId> = id_list(id, args, "lanes")?
        .into_iter()
        .map(LaneId)
        .collect();
    if lanes.iter().any(|l| s.lane(*l).is_none()) {
        return Err(model(format!(
            "{id}: `lanes` names a track not in that sequence"
        )));
    }
    let start = need_int(id, args, "start")?;
    let end = need_int(id, args, "end")?;
    if !(0..=MAX_TICK).contains(&start) {
        return Err(model(format!("{id}: `start` must be from 0 to {MAX_TICK}")));
    }
    if end <= start || end > MAX_TICK {
        return Err(model(format!(
            "{id}: `end` must be after `start`, at most {MAX_TICK}"
        )));
    }
    Ok(vec![Command::Reference(ReferenceCmd::FromRange {
        seq,
        lanes,
        range: (Tick(start), Tick(end)),
        per_lane: false,
        round_to_bars: false,
        loop_count: LoopCount::Count(1),
    })])
}
