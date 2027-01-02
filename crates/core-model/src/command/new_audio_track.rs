//! A new audio track with an output and a channel of its own, as To Track and
//! Bounce in Place make them.

use super::Report;
use super::routing::add_output;
use crate::document::Document;
use crate::error::{ModelError, Result};
use crate::ids::{AnyId, LaneId, SeqId, StripId};
use crate::lane::Lane;
use crate::marks::lane_strip;
use crate::mixer::StripKind;

/// Adds audio track `name` at `index` of `seq`, with an output and a channel
/// of its own of the same name. It is empty, and has no input.
pub(crate) fn add_audio_track(
    d: &mut Document,
    seq: SeqId,
    index: usize,
    name: &str,
    r: &mut Report,
) -> Result<(LaneId, StripId)> {
    if index > d.sequence(seq)?.lanes.len() {
        return Err(ModelError::range("index", index));
    }
    let out = add_output(d, name, "audio:1-2", r);
    let strip = d
        .mixer()
        .find_kind(StripKind::AudioPath(out))
        .ok_or(ModelError::UnknownId(AnyId::Output(out)))?;
    let c = d.counters_mut();
    let (lane, take) = (c.alloc_lane(), c.alloc_take());
    let mut row = Lane::new(lane, take, name);
    row.audio_out = Some(out);
    d.seq_mut(seq)?.lanes.insert(index, row);
    r.created.extend([AnyId::Lane(lane), AnyId::Take(take)]);
    Ok((lane, strip))
}

/// Where in `seq` a new track for what `strip` plays goes: below the last
/// track that plays through it, else at the end.
pub(crate) fn index_below(d: &Document, seq: SeqId, strip: StripId) -> Result<usize> {
    let lanes = &d.sequence(seq)?.lanes;
    let own = lanes
        .iter()
        .rposition(|l| lane_strip(d, l.id) == Some(strip));
    Ok(own.map_or(lanes.len(), |i| i + 1))
}
