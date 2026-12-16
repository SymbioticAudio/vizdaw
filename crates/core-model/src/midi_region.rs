//! MIDI regions (MIDI regions spec): the owner rules, region windows, bar
//! snapping and the shared silence-gap grouping used by the arrangement
//! blocks, file migration and import.

use crate::document::Document;
use crate::event::{Event, EventBody, EventSpec};
use crate::ids::{EventId, SeqId};
use crate::lane::Take;
use crate::meter::MeterMap;
use crate::time::{PPQ, Tick};

/// The silence that starts a new region when loose events are grouped:
/// four beats.
pub const SILENCE_GAP: Tick = Tick(4 * PPQ);

/// A run of spans with less than the gap between them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GapGroup {
    /// The first span's tick.
    pub start: Tick,
    /// The latest span end.
    pub end: Tick,
    /// The latest span tick.
    pub last: Tick,
    /// Indexes into the input spans, in input order.
    pub members: Vec<usize>,
}

/// Groups `(tick, end)` spans, sorted by tick: a span joins the open group
/// when `tick - group.end < gap.max(1)`, else it starts a new group.
pub fn gap_groups(spans: &[(Tick, Tick)], gap: Tick) -> Vec<GapGroup> {
    let gap = gap.0.max(1);
    let mut out: Vec<GapGroup> = Vec::new();
    for (i, &(tick, end)) in spans.iter().enumerate() {
        match out.last_mut() {
            Some(g) if tick.0.saturating_sub(g.end.0) < gap => {
                g.end = g.end.max(end);
                g.last = g.last.max(tick);
                g.members.push(i);
            }
            _ => out.push(GapGroup {
                start: tick,
                end,
                last: tick,
                members: vec![i],
            }),
        }
    }
    out
}

/// A group's region extent `(start, length)`: to the latest end, and at
/// least one tick past the last event's tick so a trailing point still
/// plays.
pub fn region_span(g: &GapGroup) -> (Tick, Tick) {
    let end = g.end.max(g.last + Tick(1));
    (g.start, end - g.start)
}

/// Whether a region may own an event with this body: MIDI events and text.
pub fn ownable(body: &EventBody) -> bool {
    body.is_midi() || matches!(body, EventBody::Text { .. })
}

/// The window `[start, end)` of a MIDI region event.
pub fn window(e: &Event) -> Option<(Tick, Tick)> {
    match e.body {
        EventBody::MidiRegion { length, .. } => Some((e.tick, e.tick + length)),
        _ => None,
    }
}

/// The events `region` owns on `take`, in take order.
pub fn owned(take: &Take, region: EventId) -> Vec<EventId> {
    take.events
        .values()
        .filter(|e| e.region == Some(region))
        .map(|e| e.id)
        .collect()
}

/// The region on `take` whose window holds `tick`: the latest start wins,
/// then the higher id.
pub fn owner_at(take: &Take, tick: Tick) -> Option<EventId> {
    take.events
        .range(..=(tick, EventId(u64::MAX)))
        .filter_map(|(_, e)| window(e).map(|w| (e, w)))
        .filter(|(_, (start, end))| *start <= tick && tick < *end)
        .map(|(e, _)| (e.tick, e.id))
        .max()
        .map(|(_, id)| id)
}

/// The last bar line at or before `t`.
pub fn bar_floor(meter: &MeterMap, t: Tick) -> Tick {
    meter.barline_at_or_before(t)
}

/// The first bar line at or after `t`.
pub fn bar_ceil(meter: &MeterMap, t: Tick) -> Tick {
    meter.barline_at_or_after(t)
}

/// An event's span `(tick, end)` for grouping: a note runs for its
/// duration, everything else is a point.
fn span(e: &Event) -> (Tick, Tick) {
    match e.body {
        EventBody::Note { duration, .. } => (e.tick, e.tick + duration.max(Tick::ZERO)),
        _ => (e.tick, e.tick),
    }
}

/// Whether an event is ownable and has no owner.
fn loose(e: &Event) -> bool {
    e.region.is_none() && ownable(&e.body)
}

/// Groups the loose ownable events in `events` by [`SILENCE_GAP`], pushes
/// one region per group (named `name`, with the [`region_span`] extent, ids
/// from `alloc`) and makes it the owner of the group's events.
pub fn wrap_loose(
    events: &mut Vec<Event>,
    name: Option<String>,
    alloc: &mut dyn FnMut() -> EventId,
) {
    let mut idx: Vec<usize> = (0..events.len())
        .filter(|&i| events.get(i).is_some_and(loose))
        .collect();
    idx.sort_by_key(|&i| events.get(i).map(Event::key));
    let spans: Vec<(Tick, Tick)> = idx
        .iter()
        .filter_map(|&i| events.get(i).map(span))
        .collect();
    for g in gap_groups(&spans, SILENCE_GAP) {
        let (start, length) = region_span(&g);
        let id = alloc();
        for m in &g.members {
            if let Some(e) = idx.get(*m).and_then(|&i| events.get_mut(i)) {
                e.region = Some(id);
            }
        }
        let body = EventBody::MidiRegion {
            length,
            name: name.clone(),
            loop_count: crate::event::LoopCount::Count(1),
        };
        events.push(EventSpec::new(start, body).with_id(id));
    }
}

/// Whether any take of `seq` holds a loose ownable event (false for an
/// unknown sequence).
pub fn has_loose(doc: &Document, seq: SeqId) -> bool {
    doc.sequence(seq).is_ok_and(|s| {
        s.lanes
            .iter()
            .flat_map(|l| l.takes.iter())
            .any(|t| t.events.values().any(loose))
    })
}
