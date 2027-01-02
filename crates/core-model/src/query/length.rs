//! Derived sequence lengths and event extents.

use crate::document::Document;
use crate::error::Result;
use crate::event::{Event, EventBody, LoopCount};
use crate::ids::{EventId, MediaId, SeqId};
use crate::lane::{Lane, Take};
use crate::sequence::{SeqLength, Sequence};
use crate::time::Tick;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

/// Total ticks a reference use occupies, given the referenced sequence's
/// length `seq_len`: `Count(n)` plays the per-use length `n` times; `Fill`
/// plays the per-use length once (filling it with repeats of the sequence).
pub fn reference_span(seq_len: Tick, length: Option<Tick>, loop_count: LoopCount) -> Tick {
    let use_len = length.unwrap_or(seq_len);
    match loop_count {
        LoopCount::Count(n) => use_len.times(i64::from(n.max(1))),
        LoopCount::Fill => use_len,
    }
}

/// The start of the next MIDI region on `take` after region `e` (a later
/// start; a region starting at the same tick is not "next").
pub(crate) fn next_region_start(take: &Take, e: &Event) -> Option<Tick> {
    take.events
        .range((
            Bound::Excluded((e.tick, EventId(u64::MAX))),
            Bound::Unbounded,
        ))
        .map(|(_, n)| n)
        .find(|n| matches!(n.body, EventBody::MidiRegion { .. }))
        .map(|n| n.tick)
}

/// Where a "Until next region" loop of region `e` on `take` of `lane` stops
/// (ruling R15): the next region's start on the take, else the lane's own
/// length. `None` when there is neither (the caller then uses the
/// sequence's end, computed from the other events).
pub(crate) fn fill_end(lane: &Lane, take: &Take, e: &Event) -> Option<Tick> {
    next_region_start(take, e).or(lane.length)
}

/// Where a Fill loop of MIDI region `e` on `take` of `lane` in `seq`
/// stops (ruling R15): [`fill_end`], else the sequence end from the other
/// events ([`Lengths::without`]). `None` when there is none: the loop
/// then plays its first pass only, as it does when the stop is at or
/// before that pass's end.
pub(crate) fn fill_stop(
    lengths: &mut Lengths,
    doc: &Document,
    seq: SeqId,
    (lane, take): (&Lane, &Take),
    e: &Event,
) -> Option<Tick> {
    fill_end(lane, take, e).or_else(|| lengths.without(doc, seq, e.id))
}

/// Where MIDI region `e` (on `take` of `lane` when known) ends: `Count(n)`
/// after its n passes; `Fill` at its [`fill_end`], never before its first
/// pass ends, and after one pass when there is no fill end (a fill loop
/// never lengthens the sequence itself). `None` for any other event.
pub(crate) fn region_end(place: Option<(&Lane, &Take)>, e: &Event) -> Option<Tick> {
    let EventBody::MidiRegion {
        length, loop_count, ..
    } = e.body
    else {
        return None;
    };
    Some(match loop_count {
        LoopCount::Count(n) => e.tick + length.times(i64::from(n.max(1))),
        LoopCount::Fill => {
            let one = e.tick + length;
            place
                .and_then(|(lane, take)| fill_end(lane, take, e))
                .map_or(one, |f| f.max(one))
        }
    })
}

/// The most repeats [`loop_ghosts`] gives for one region.
pub const MAX_GHOSTS: usize = 65_536;

/// Each repeat's span `[start, end)` after MIDI region `region`'s first
/// pass, in time order, as playback repeats it: `Count(n)` gives n - 1
/// repeats; `Fill` repeats until its [`fill_stop`] (the next region's
/// start on its take, else its lane's own length, else the sequence's end
/// from the other events; with none it plays once), the last one cut
/// there (ruling R15). Nothing plays past an explicit lane length, so no
/// repeat reaches past it either. Empty for a region that plays once and
/// for any other event; at most [`MAX_GHOSTS`].
pub fn loop_ghosts(doc: &Document, region: EventId) -> Result<Vec<(Tick, Tick)>> {
    let (e, loc) = doc.event(region)?;
    let EventBody::MidiRegion {
        length, loop_count, ..
    } = e.body
    else {
        return Ok(Vec::new());
    };
    if length <= Tick::ZERO {
        return Ok(Vec::new());
    }
    let lane = doc.lane(loc.seq, loc.lane)?;
    let Some(take) = lane.take(loc.take) else {
        return Ok(Vec::new());
    };
    let stop = match loop_count {
        LoopCount::Count(n) => e.tick + length.times(i64::from(n.max(1))),
        LoopCount::Fill => fill_stop(&mut Lengths::default(), doc, loc.seq, (lane, take), e)
            .unwrap_or(e.tick + length),
    };
    let stop = lane.length.map_or(stop, |l| stop.min(l));
    let mut out = Vec::new();
    let mut at = e.tick + length;
    while at < stop && out.len() < MAX_GHOSTS {
        let end = (at + length).min(stop);
        out.push((at, end));
        at = at + length;
    }
    Ok(out)
}

/// Where each capped MIDI region on `take` stops counting toward another
/// loop's end (its start plus its `fill_cap`).
fn region_caps(take: &Take) -> BTreeMap<EventId, Tick> {
    take.events
        .values()
        .filter_map(|e| match &e.body {
            EventBody::MidiRegion {
                fill_cap: Some(c), ..
            } => Some((e.id, e.tick + *c)),
            _ => None,
        })
        .collect()
}

/// The one-pass window `[start, end)` of every MIDI region on `take`.
fn region_windows(take: &Take) -> BTreeMap<EventId, (Tick, Tick)> {
    take.events
        .values()
        .filter_map(|e| crate::midi_region::window(e).map(|w| (e.id, w)))
        .collect()
}

/// The MIDI regions on `take` that own a point event (any event with no
/// length) on the last tick of their window. Grouping gives a region that
/// ends on a point a window one tick past it (so it plays); for the
/// length the region ends at the point, as a loose point did before
/// regions, so a point on a bar line adds no bar.
fn point_ended(take: &Take, windows: &BTreeMap<EventId, (Tick, Tick)>) -> BTreeSet<EventId> {
    take.events
        .values()
        .filter(|e| e.body.is_point())
        .filter_map(|e| {
            let r = e.region?;
            let (_, end) = windows.get(&r)?;
            (e.tick + Tick(1) == *end).then_some(r)
        })
        .collect()
}

/// Memoising length calculator (guards against cycles in corrupt input).
#[derive(Default)]
pub(crate) struct Lengths {
    memo: BTreeMap<SeqId, Tick>,
    visiting: BTreeSet<SeqId>,
}

impl Lengths {
    /// The playing length of `seq`: locked, or the end of the longest lane
    /// rounded up to a barline (at least one bar).
    pub(crate) fn of(&mut self, doc: &Document, seq: SeqId) -> Tick {
        if let Some(t) = self.memo.get(&seq) {
            return *t;
        }
        let Ok(s) = doc.sequence(seq) else {
            return Tick::ZERO;
        };
        if let SeqLength::Locked(t) = s.length {
            return t;
        }
        if !self.visiting.insert(seq) {
            return Tick::ZERO;
        }
        let end = self.lanes_end(doc, s, None).unwrap_or(Tick::ZERO);
        self.visiting.remove(&seq);
        let len = s.meter.barline_at_or_after(end.max(Tick(1)));
        self.memo.insert(seq, len);
        len
    }

    /// The end of what `s`'s tracks hold, as [`Lengths::of`] counts it,
    /// leaving out MIDI region `skip` and the events it owns; `None` when
    /// nothing counts (no event and no track length).
    fn lanes_end(&mut self, doc: &Document, s: &Sequence, skip: Option<EventId>) -> Option<Tick> {
        let mut end: Option<Tick> = None;
        for lane in &s.lanes {
            let lane_end = match lane.length {
                Some(l) => Some(l),
                None => lane.active().and_then(|t| {
                    let windows = region_windows(t);
                    let pointed = point_ended(t, &windows);
                    // For another loop's end only: a region Replace made
                    // from a loop's passes counts as far as its cap.
                    let caps = if skip.is_some() {
                        region_caps(t)
                    } else {
                        BTreeMap::new()
                    };
                    let capped =
                        |owner: EventId, end: Tick| caps.get(&owner).map_or(end, |c| end.min(*c));
                    t.events
                        .values()
                        .filter(|e| skip.is_none_or(|k| e.id != k && e.region != Some(k)))
                        .filter_map(|e| {
                            if let Some(end) = region_end(Some((lane, t)), e) {
                                // A region whose last tick holds a point
                                // it owns ends at that point, as the point
                                // alone would: the tick past it that the
                                // window needs adds no bar.
                                let end = match e.body {
                                    EventBody::MidiRegion {
                                        loop_count: LoopCount::Count(_),
                                        ..
                                    } if pointed.contains(&e.id) => end - Tick(1),
                                    _ => end,
                                };
                                return Some(capped(e.id, end));
                            }
                            let end = self.event_end(doc, s, e);
                            // An owned event counts only up to its
                            // region's end (one pass: the region
                            // supplies its loops), a hidden one not at
                            // all.
                            match e.region.and_then(|r| windows.get(&r).map(|w| (r, w))) {
                                None => Some(end),
                                Some((r, &(a, b))) if a <= e.tick && e.tick < b => {
                                    Some(capped(r, end.min(b)))
                                }
                                Some(_) => None,
                            }
                        })
                        .max()
                }),
            };
            end = end.max(lane_end);
        }
        end
    }

    /// The sequence end a Fill loop of MIDI region `region` in `seq` stops
    /// at when it has no next region and no track length (ruling R15, as
    /// ruled in Task 18 fix round 1): the sequence's length computed from
    /// the other events, never from the region or what it owns; a locked
    /// length as it is. `None` when nothing else counts.
    pub(crate) fn without(&mut self, doc: &Document, seq: SeqId, region: EventId) -> Option<Tick> {
        let s = doc.sequence(seq).ok()?;
        if let SeqLength::Locked(t) = s.length {
            return Some(t);
        }
        let end = self.lanes_end(doc, s, Some(region))?;
        Some(s.meter.barline_at_or_after(end.max(Tick(1))))
    }

    /// Where an event in `owner` ends.
    pub(crate) fn event_end(&mut self, doc: &Document, owner: &Sequence, e: &Event) -> Tick {
        match &e.body {
            EventBody::Note { duration, .. } => e.tick + *duration,
            EventBody::Reference {
                seq,
                length,
                loop_count,
                ..
            } => {
                let b = self.of(doc, *seq);
                e.tick + reference_span(b, *length, *loop_count)
            }
            EventBody::AudioRegion { media, length, .. } => {
                audio_end(doc, owner, e.tick, *media, *length)
            }
            EventBody::MidiRegion { .. } => {
                // Its take decides where a fill loop stops.
                let place = doc.locate(e.id).ok().and_then(|loc| {
                    if loc.seq != owner.id {
                        return None;
                    }
                    let lane = owner.lane(loc.lane)?;
                    Some((lane, lane.take(loc.take)?))
                });
                region_end(place, e).unwrap_or(e.tick)
            }
            _ => e.tick,
        }
    }
}

/// Where `length` frames of `media` that start at `tick` end, in the tempo
/// of `playing`.
pub(crate) fn audio_end(
    doc: &Document,
    playing: &Sequence,
    tick: Tick,
    media: MediaId,
    length: u64,
) -> Tick {
    let rate = doc
        .media()
        .get(&media)
        .map_or(48_000, |m| m.sample_rate.max(1));
    let start = playing.tempo.tick_to_seconds(tick);
    playing
        .tempo
        .seconds_to_tick(start + length as f64 / f64::from(rate))
}

/// Where event `e` of sequence `seq` ends: a note after its duration, a
/// reference after its uses, a region after its audio, a MIDI region after
/// its loops ([`region_end`]), any other event at its tick.
pub fn event_end(doc: &Document, seq: SeqId, e: &Event) -> Result<Tick> {
    let owner = doc.sequence(seq)?;
    Ok(Lengths::default().event_end(doc, owner, e))
}

/// The playing length of a sequence (derived lengths are computed, never
/// stored).
pub fn seq_length(doc: &Document, seq: SeqId) -> Result<Tick> {
    doc.sequence(seq)?;
    Ok(Lengths::default().of(doc, seq))
}
