//! MIDI regions (MIDI regions spec): the owner rules, region windows, bar
//! snapping and the shared silence-gap grouping used by the arrangement
//! blocks, file migration and import.

use crate::command::Report;
use crate::document::{Document, EventLoc};
use crate::error::{ModelError, Result};
use crate::event::{Event, EventBody, EventSpec, LoopCount};
use crate::ids::{AnyId, EventId, LaneId, SeqId, TakeId};
use crate::lane::{QuantizeSpec, Take};
use crate::meter::MeterMap;
use crate::rules::check_event_fields;
use crate::time::{PPQ, Tick};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The silence that starts a new region when loose events are grouped:
/// four beats.
pub const SILENCE_GAP: Tick = Tick(4 * PPQ);

/// The refusal of a stored event in a region that holds a pattern.
pub const NOT_A_HOME: &str = "Patterns hold steps, not notes. Convert it to notes first.";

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
/// then the higher id. Never one with a pattern, which owns no events.
pub fn owner_at(take: &Take, tick: Tick) -> Option<EventId> {
    take.events
        .range(..=(tick, EventId(u64::MAX)))
        .filter(|(_, e)| e.pattern().is_none())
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
    span_of(e.tick, &e.body)
}

/// An event's `(tick, end)`: a note ends after its duration, any other
/// event where it starts.
fn span_of(tick: Tick, body: &EventBody) -> (Tick, Tick) {
    match body {
        EventBody::Note { duration, .. } => (tick, tick + (*duration).max(Tick::ZERO)),
        _ => (tick, tick),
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
            loop_count: LoopCount::Count(1),
            fill_cap: None,
            pattern: None,
        };
        events.push(EventSpec::new(start, body).with_id(id));
    }
}

/// The region name a track's name gives: the name, when region name rules
/// accept it, else none.
pub fn region_name_for(track: &str) -> Option<String> {
    Some(track.to_owned()).filter(|n| crate::rules::check_region_name(n).is_ok())
}

/// The shared "gap-grouping to inserts" rule (ruling R13): the ownable
/// events of `events` are sorted by tick and split by [`gap_groups`] with
/// [`SILENCE_GAP`]; each group is returned as one region spec (a
/// `MidiRegion` at the group's [`region_span`] start and length, named by
/// [`region_name_for`] of `track_name`, one loop) with the group's events
/// in tick order. Events that are not ownable are not returned: the caller
/// places them as it does today. Every ownable event comes back exactly
/// once. The specs carry no ids and the events no owner: an insert gives
/// both. Used by import; later tasks (export, stems, Co-Producer writes)
/// reuse it.
pub fn wrap_groups(track_name: &str, events: &[EventSpec]) -> Vec<(EventSpec, Vec<EventSpec>)> {
    let mut idx: Vec<usize> = (0..events.len())
        .filter(|&i| events.get(i).is_some_and(|e| ownable(&e.body)))
        .collect();
    // Stable: events at one tick keep their input order.
    idx.sort_by_key(|&i| events.get(i).map(|e| e.tick));
    let spans: Vec<(Tick, Tick)> = idx
        .iter()
        .filter_map(|&i| events.get(i).map(|e| span_of(e.tick, &e.body)))
        .collect();
    let name = region_name_for(track_name);
    gap_groups(&spans, SILENCE_GAP)
        .iter()
        .map(|g| {
            let (start, length) = region_span(g);
            let body = EventBody::MidiRegion {
                length,
                name: name.clone(),
                loop_count: LoopCount::Count(1),
                fill_cap: None,
                pattern: None,
            };
            let owned = g
                .members
                .iter()
                .filter_map(|m| idx.get(*m).and_then(|&i| events.get(i)).cloned())
                .collect();
            (EventSpec::new(start, body), owned)
        })
        .collect()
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

/// Refuses an event whose owner is a region with a pattern.
pub(crate) fn check_home(d: &Document, e: &Event) -> Result<()> {
    let owner = e.region.and_then(|id| d.event(id).ok());
    if owner.is_some_and(|(r, _)| r.pattern().is_some()) {
        return Err(ModelError::invalid(NOT_A_HOME));
    }
    Ok(())
}

/// Checks an event's owner: it exists, is a MIDI region in the event's
/// take, and the event is ownable. An event with no owner passes.
pub(crate) fn check_owner(d: &Document, id: EventId) -> Result<()> {
    let (e, loc) = d.event(id)?;
    let Some(rid) = e.region else {
        return Ok(());
    };
    if !ownable(&e.body) {
        return Err(ModelError::invalid(format!(
            "event {id} can't belong to a MIDI region"
        )));
    }
    let bad = || ModelError::invalid(format!("event {id} has no MIDI region {rid} on its take"));
    let (r, rloc) = d.event(rid).map_err(|_| bad())?;
    if window(r).is_none() || (rloc.seq, rloc.lane, rloc.take) != (loc.seq, loc.lane, loc.take) {
        return Err(bad());
    }
    Ok(())
}

/// `ids` with each MIDI region's owned events after it (ruling R4: the one
/// "region + owned events" expansion), each id once, in order. With
/// `audible_only` only owned events whose raw tick is in the region's
/// window come. Unknown ids are kept, for the caller's own refusal.
pub(crate) fn expand_regions(d: &Document, ids: &[EventId], audible_only: bool) -> Vec<EventId> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if !seen.insert(*id) {
            continue;
        }
        out.push(*id);
        let Ok((e, loc)) = d.event(*id) else {
            continue;
        };
        let Some((start, end)) = window(e) else {
            continue;
        };
        let Some(take) = d
            .lane(loc.seq, loc.lane)
            .ok()
            .and_then(|l| l.takes.iter().find(|t| t.id == loc.take))
        else {
            continue;
        };
        for o in take.events.values().filter(|o| o.region == Some(*id)) {
            if audible_only && !(start <= o.tick && o.tick < end) {
                continue;
            }
            if seen.insert(o.id) {
                out.push(o.id);
            }
        }
    }
    out
}

/// Inserts a new MIDI region `[start, end)` on a take, named after the
/// track (no name when the track's name is empty), and reports it created.
pub(crate) fn new_region_for(
    d: &mut Document,
    seq: SeqId,
    lane: LaneId,
    take: TakeId,
    start: Tick,
    end: Tick,
    r: &mut Report,
) -> Result<EventId> {
    // The track's name, when a region may carry it (a track name may hold
    // what a region name may not); else none.
    let name = region_name_for(&d.lane(seq, lane)?.name);
    let body = EventBody::MidiRegion {
        length: (end - start).max(Tick(1)),
        name,
        loop_count: LoopCount::Count(1),
        fill_cap: None,
        pattern: None,
    };
    let spec = EventSpec::new(start, body);
    check_event_fields(d, &spec)?;
    let id = d.counters_mut().alloc_event();
    d.insert_event(seq, lane, Some(take), spec.with_id(id))?;
    r.created.push(AnyId::Event(id));
    Ok(id)
}

/// Copies of `events` with new ids from `alloc`, in order. A copied
/// event owned by a copied region names that region's copy; one whose
/// region is not among `events` is copied loose.
pub(crate) fn copy_events<'a>(
    events: impl IntoIterator<Item = &'a Event>,
    mut alloc: impl FnMut() -> EventId,
) -> Vec<Event> {
    let pairs: Vec<(&Event, EventId)> = events.into_iter().map(|e| (e, alloc())).collect();
    let ids: BTreeMap<EventId, EventId> = pairs.iter().map(|(e, n)| (e.id, *n)).collect();
    pairs
        .into_iter()
        .map(|(e, n)| {
            let mut c = e.clone();
            c.id = n;
            c.region = e.region.and_then(|o| ids.get(&o).copied());
            c
        })
        .collect()
}

/// The windows of the MIDI regions on one take, sorted by `(start, id)`,
/// kept up to date while [`rehome`] runs so each event costs a short scan
/// instead of a walk over the take.
struct Windows {
    /// `(start, id, end)`.
    sorted: Vec<(Tick, EventId, Tick)>,
    /// Each region's `(start, end)`.
    by_id: BTreeMap<EventId, (Tick, Tick)>,
    /// The regions with a pattern: they take up their time, and own
    /// nothing.
    patterns: BTreeSet<EventId>,
    /// The longest window: no window starting before `t - longest` can
    /// reach `t`.
    longest: Tick,
    /// The edges ([`Edge`]) whose cut [`keep_cut`] has made real: nothing
    /// is left behind them, however far they move on.
    kept: BTreeSet<(EventId, Edge)>,
}

/// An edge of a region's window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Edge {
    Start,
    End,
}

impl Windows {
    /// The take's windows, from the document's region index.
    fn of(d: &Document, loc: &EventLoc) -> Windows {
        let mut w = Windows {
            sorted: Vec::new(),
            by_id: BTreeMap::new(),
            patterns: BTreeSet::new(),
            longest: Tick::ZERO,
            kept: BTreeSet::new(),
        };
        for id in d.regions_on(loc.seq, loc.lane, loc.take) {
            let Ok((e, _)) = d.event(id) else { continue };
            if let Some((s, x)) = window(e) {
                if e.pattern().is_some() {
                    w.patterns.insert(id);
                }
                w.sorted.push((s, id, x));
                w.by_id.insert(id, (s, x));
                w.longest = w.longest.max(x - s);
            }
        }
        w.sorted.sort();
        w
    }

    /// The windows that may reach `[a, b)`: starting before `b`, from
    /// the latest start back to `a - longest`.
    fn near(&self, a: Tick, b: Tick) -> impl Iterator<Item = &(Tick, EventId, Tick)> {
        let hi = self.sorted.partition_point(|w| w.0 < b);
        let floor = Tick(a.0.saturating_sub(self.longest.0));
        self.sorted
            .get(..hi)
            .unwrap_or_default()
            .iter()
            .rev()
            .take_while(move |w| w.0 >= floor)
    }

    /// Region `id`'s window.
    fn get(&self, id: EventId) -> Option<(Tick, Tick)> {
        self.by_id.get(&id).copied()
    }

    /// [`owner_at`] over these windows: the latest start wins, then the
    /// higher id, and never one with a pattern.
    fn at(&self, tick: Tick) -> Option<EventId> {
        self.near(tick, tick + Tick(1))
            .filter(|w| tick < w.2 && !self.patterns.contains(&w.1))
            .map(|w| (w.0, w.1))
            .max()
            .map(|(_, id)| id)
    }

    /// Whether `[a, b)` overlaps a window other than `except`'s. An empty
    /// range overlaps nothing.
    fn overlaps_other(&self, except: EventId, a: Tick, b: Tick) -> bool {
        a < b && self.near(a, b).any(|w| w.1 != except && a < w.2)
    }

    /// Records region `id`'s new (or first) window.
    fn set(&mut self, id: EventId, start: Tick, end: Tick) {
        if let Some((s, _)) = self.by_id.insert(id, (start, end)) {
            let old = self.sorted.partition_point(|w| (w.0, w.1) < (s, id));
            if self.sorted.get(old).is_some_and(|w| w.1 == id) {
                self.sorted.remove(old);
            }
        }
        let at = self.sorted.partition_point(|w| (w.0, w.1) < (start, id));
        self.sorted.insert(at, (start, id, end));
        self.longest = self.longest.max(end - start);
    }
}

/// Clears a MIDI region's `fill_cap`: an edit that places or sizes the
/// region anew (move, nudge, copy, trim, a new window) makes it count in
/// full toward another loop's end, like Loop and list edits do.
pub(crate) fn uncap(body: &mut EventBody) {
    if let EventBody::MidiRegion { fill_cap, .. } = body {
        *fill_cap = None;
    }
}

/// Clears `after`'s `fill_cap` when it no longer has `before`'s start or
/// length.
pub(crate) fn uncap_if_placed(before: &Event, after: &mut Event) {
    if before.tick != after.tick || window(before) != window(after) {
        uncap(&mut after.body);
    }
}

/// Sets region `rid`'s window to `[start, end)`.
pub(crate) fn set_window(d: &mut Document, rid: EventId, start: Tick, end: Tick) -> Result<()> {
    let mut r = d.event(rid)?.0.clone();
    if let EventBody::MidiRegion { length, .. } = &mut r.body {
        *length = end - start;
    }
    r.tick = start;
    uncap(&mut r.body);
    check_event_fields(d, &r.spec())?;
    d.replace_event(r)?;
    Ok(())
}

/// How long a note that plays in a region's window ending at `end` is
/// heard: its `duration`, or less when the end cuts it. The end cuts it as
/// it plays, so after the track's play quantize `quantize`.
fn heard_length(quantize: Option<&QuantizeSpec>, tick: Tick, duration: Tick, end: Tick) -> Tick {
    let at = quantize.map_or(tick, |q| q.apply(tick));
    // Quantized onto or past the end, it keeps its room (`Walk::play`).
    let from = if at >= end { tick } else { at };
    duration.min(end - from)
}

/// What its MIDI region's window does to an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Heard {
    /// The window does not hold it: it is silent.
    pub hidden: bool,
    /// The length a note is heard with when the window's end cuts it.
    pub cut: Option<Tick>,
}

/// What `window`, its region's, does to `e`.
fn heard_in(e: &Event, (s, x): (Tick, Tick), quantize: Option<&QuantizeSpec>) -> Heard {
    if e.tick < s || e.tick >= x {
        return Heard {
            hidden: true,
            cut: None,
        };
    }
    let cut = match e.body {
        EventBody::Note { duration, .. } => {
            Some(heard_length(quantize, e.tick, duration, x)).filter(|h| *h < duration)
        }
        _ => None,
    };
    Heard { hidden: false, cut }
}

/// Where a take is.
type TakeLoc = (SeqId, LaneId, TakeId);

/// A region's window, and where and how its events play.
#[derive(Clone, Copy)]
struct Home<'a> {
    window: (Tick, Tick),
    take: TakeLoc,
    quantize: Option<&'a QuantizeSpec>,
}

/// What their regions' windows do to many events: each region is found
/// once, where [`is_hidden`] and [`cut_length`] find it at each call.
pub struct Hearing<'a> {
    doc: &'a Document,
    homes: HashMap<EventId, Option<Home<'a>>>,
}

impl<'a> Hearing<'a> {
    /// For events of `doc`.
    pub fn new(doc: &'a Document) -> Self {
        let homes = HashMap::new();
        Hearing { doc, homes }
    }

    /// What its region's window does to `e`, an event on `take`.
    pub fn heard(&mut self, e: &Event, take: TakeLoc) -> Heard {
        let Some(region) = e.region.filter(|_| ownable(&e.body)) else {
            return Heard::default();
        };
        let doc = self.doc;
        let home = self.homes.entry(region).or_insert_with(|| {
            let (r, at) = doc.event(region).ok()?;
            Some(Home {
                window: window(r)?,
                take: (at.seq, at.lane, at.take),
                quantize: doc.lane(at.seq, at.lane).ok()?.play_quantize.as_ref(),
            })
        });
        home.filter(|h| h.take == take)
            .map_or_else(Heard::default, |h| heard_in(e, h.window, h.quantize))
    }

    /// What its region's window does to event `id`; nothing to an unknown
    /// one.
    pub fn of(&mut self, id: EventId) -> Heard {
        self.doc.event(id).map_or_else(
            |_| Heard::default(),
            |(e, at)| self.heard(e, (at.seq, at.lane, at.take)),
        )
    }
}

/// What its region's window does to event `id`.
fn heard(d: &Document, id: EventId) -> Heard {
    Hearing::new(d).of(id)
}

/// Whether event `id` belongs to a region whose window does not hold it:
/// it is silent.
pub fn is_hidden(d: &Document, id: EventId) -> bool {
    heard(d, id).hidden
}

/// The length note `id` is heard with when its region's end cuts it;
/// `None` for a note heard whole, a hidden one and any other event.
pub fn cut_length(d: &Document, id: EventId) -> Option<Tick> {
    heard(d, id).cut
}

/// The events of takes by owner, each take read once: for an edit that
/// grows many regions ([`keep_cut`]). Valid while no event but the `edited`
/// ones changes its owner.
#[derive(Default)]
pub(crate) struct Owners {
    /// The events [`keep_cut`] leaves as they are.
    edited: BTreeSet<EventId>,
    /// `(owner, tick, event)`, sorted, without the `edited` ones.
    takes: BTreeMap<TakeLoc, Vec<(EventId, Tick, EventId)>>,
}

impl Owners {
    /// For an edit of `edited`.
    fn but(edited: BTreeSet<EventId>) -> Owners {
        let takes = BTreeMap::new();
        Owners { edited, takes }
    }

    /// The events region `rid` on `take` owns, in take order; one removed
    /// since the take was read may be among them.
    fn of(
        &mut self,
        d: &Document,
        rid: EventId,
        take: TakeLoc,
    ) -> Result<impl Iterator<Item = EventId> + '_> {
        if !self.takes.contains_key(&take) {
            let events = &d
                .lane(take.0, take.1)?
                .take(take.2)
                .ok_or(ModelError::UnknownId(AnyId::Take(take.2)))?
                .events;
            let mut all: Vec<_> = events
                .values()
                .filter_map(|e| Some((e.region?, e.tick, e.id)))
                .filter(|(_, _, id)| !self.edited.contains(id))
                .collect();
            all.sort_unstable();
            self.takes.insert(take, all);
        }
        let all = self.takes.get(&take).map_or(&[][..], Vec::as_slice);
        let first = all.partition_point(|o| o.0 < rid);
        let rest = all.get(first..).unwrap_or_default();
        Ok(rest.iter().take_while(move |o| o.0 == rid).map(|o| o.2))
    }
}

/// Makes real what region `rid`'s window does at each edge that moves
/// outwards when the window becomes `[start, end)` (owner, 2026-12-30:
/// what a trim cut stays cut). Of the events it owns, those behind such an
/// edge are removed, and a note its end cuts gets the length it is heard
/// with, so the grown window plays what the old one did. The events
/// `owners` leaves out stay as they are. Call it before the window changes.
///
/// A region's end sends nothing of its own: a controller, pedal or bend
/// left on by a hidden event stays on after it, with or without that event.
pub(crate) fn keep_cut(
    d: &mut Document,
    rid: EventId,
    (start, end): (Tick, Tick),
    owners: &mut Owners,
    r: &mut Report,
) -> Result<()> {
    let (e, loc) = d.event(rid)?;
    let Some((s, x)) = window(e) else {
        return Ok(());
    };
    let (before, after) = (start < s, end > x);
    if !before && !after {
        return Ok(());
    }
    let mut gone = Vec::new();
    let mut notes = 0;
    let mut cut = Vec::new();
    {
        let lane = d.lane(loc.seq, loc.lane)?;
        for id in owners.of(d, rid, (loc.seq, loc.lane, loc.take))? {
            let Ok((e, _)) = d.event(id) else {
                continue;
            };
            if !(if e.tick < s { before } else { after }) {
                continue;
            }
            if e.tick < s || e.tick >= x {
                gone.push(e.id);
                notes += usize::from(matches!(e.body, EventBody::Note { .. }));
            } else if after && let EventBody::Note { duration, .. } = e.body {
                let heard = heard_length(lane.play_quantize.as_ref(), e.tick, duration, x);
                if heard < duration {
                    cut.push((e.id, heard));
                }
            }
        }
    }
    r.hidden_removed += notes;
    for id in gone {
        d.remove_event(id)?;
        r.removed.push(AnyId::Event(id));
    }
    for (id, heard) in cut {
        set_length(d, id, heard)?;
    }
    Ok(())
}

/// Gives each note of `ids` its region's end cuts the length it is heard
/// with: what an edit moves or measures from is the note as heard. A note
/// whose region is in `ids` moves with it and stays as it is.
pub(crate) fn hear(d: &mut Document, ids: &[EventId]) -> Result<()> {
    let all: BTreeSet<EventId> = ids.iter().copied().collect();
    let mut cut = Vec::new();
    let mut hearing = Hearing::new(d);
    for id in &all {
        let (e, at) = d.event(*id)?;
        if let Some(heard) = hearing.heard(e, (at.seq, at.lane, at.take)).cut
            && !e.region.is_some_and(|o| all.contains(&o))
        {
            cut.push((*id, heard));
        }
    }
    for (id, heard) in cut {
        set_length(d, id, heard)?;
    }
    Ok(())
}

/// Gives note `id` the length `length`.
fn set_length(d: &mut Document, id: EventId, length: Tick) -> Result<()> {
    let mut e = d.event(id)?.0.clone();
    if let EventBody::Note { duration, .. } = &mut e.body {
        *duration = length;
    }
    d.replace_event(e)?;
    Ok(())
}

/// Gives event `id` the owner `rid`.
fn set_owner(d: &mut Document, id: EventId, rid: EventId) -> Result<()> {
    let mut e = d.event(id)?.0.clone();
    if e.region != Some(rid) {
        e.region = Some(rid);
        d.replace_event(e)?;
    }
    Ok(())
}

/// Re-homes the ownable events of `ids` after an insert or a tick or
/// length change (MIDI regions spec, "moving notes"), in tick order:
/// 1. an event whose owner's window still holds its tick stays;
/// 2. else one that lands in a region on its take ([`owner_at`]) joins it;
/// 3. else its own region grows to `[bar_floor(tick), bar_ceil(end))`,
///    unless the growth would overlap another region;
/// 4. else a new region `[bar_floor(tick), bar_ceil(max(end, tick + 1)))`
///    named after the track takes it.
///
/// In 1 and 2 a note ending past its region's end grows that end to the
/// bar line when the growth overlaps no other region; otherwise playback
/// cuts it. Events whose owner is itself in `ids` are carried with their
/// region and are skipped (R2): every event in `ids` moved by the same
/// delta.
///
/// A region grows only for a note its end would cut as it is heard, and
/// brings back nothing it hid or cut but the events re-homed here
/// ([`keep_cut`]).
pub(crate) fn rehome(d: &mut Document, ids: &[EventId], r: &mut Report) -> Result<()> {
    rehome_moved(d, ids, None, r)
}

/// [`rehome`] where each event of `ids` moved by its own delta in
/// `deltas` (`None`: all by the same one). An event is carried with its
/// region only when both moved by the same delta; else it is re-homed.
pub(crate) fn rehome_moved(
    d: &mut Document,
    ids: &[EventId],
    deltas: Option<&BTreeMap<EventId, Tick>>,
    r: &mut Report,
) -> Result<()> {
    let carried: BTreeSet<EventId> = ids.iter().copied().collect();
    let same = |a: EventId, b: EventId| deltas.is_none_or(|m| m.get(&a) == m.get(&b));
    let mut order: Vec<(Tick, EventId)> = Vec::with_capacity(ids.len());
    for id in &carried {
        let e = d.event(*id)?.0;
        if !ownable(&e.body)
            || e.region
                .is_some_and(|o| carried.contains(&o) && same(o, *id))
        {
            continue;
        }
        order.push((e.tick, *id));
    }
    order.sort();
    let mut owners = Owners::but(order.iter().map(|(_, id)| *id).collect());
    let mut takes: BTreeMap<TakeLoc, Windows> = BTreeMap::new();
    for (_, id) in order {
        let loc = d.locate(id)?;
        let windows = takes
            .entry((loc.seq, loc.lane, loc.take))
            .or_insert_with(|| Windows::of(d, &loc));
        rehome_one(d, id, windows, &mut owners, r)?;
    }
    Ok(())
}

/// Grows region `id`'s window to `[start, end)`.
fn grow(
    d: &mut Document,
    id: EventId,
    (start, end): (Tick, Tick),
    windows: &mut Windows,
    owners: &mut Owners,
    r: &mut Report,
) -> Result<()> {
    if let Some((s, x)) = windows.get(id) {
        // Once per edge: a region grown bar by bar is walked once.
        let first = start < s && windows.kept.insert((id, Edge::Start));
        let last = end > x && windows.kept.insert((id, Edge::End));
        let to = (if first { start } else { s }, if last { end } else { x });
        keep_cut(d, id, to, owners, r)?;
    }
    set_window(d, id, start, end)?;
    windows.set(id, start, end);
    Ok(())
}

fn rehome_one(
    d: &mut Document,
    id: EventId,
    windows: &mut Windows,
    owners: &mut Owners,
    r: &mut Report,
) -> Result<()> {
    let (e, loc) = d.event(id)?;
    let tick = e.tick;
    let end = span(e).1.max(tick);
    let reach = end.max(tick + Tick(1));
    let own = e.region.filter(|_| check_owner(d, id).is_ok());
    let meter = d.sequence(loc.seq)?.meter.clone();
    let own_window = own.and_then(|o| windows.get(o));
    // Steps 1 and 2: a region on the take holds the tick.
    let home = match (own, own_window) {
        (Some(o), Some((s, x))) if s <= tick && tick < x => Some(o),
        _ => windows.at(tick),
    };
    if let Some(h) = home {
        if let Some((s, x)) = windows.get(h) {
            let grown = bar_ceil(&meter, end);
            // Written past the end it may still be heard whole.
            let quantize = d.lane(loc.seq, loc.lane)?.play_quantize.as_ref();
            let cut = heard_length(quantize, tick, end - tick, x) < end - tick;
            if end > x && cut && !windows.overlaps_other(h, x, grown) {
                grow(d, h, (s, grown), windows, owners, r)?;
            }
        }
        return set_owner(d, id, h);
    }
    // Step 3: its own region grows to the bar lines.
    if let (Some(o), Some((s, x))) = (own, own_window) {
        let start = s.min(bar_floor(&meter, tick));
        let stop = x.max(bar_ceil(&meter, reach));
        if !windows.overlaps_other(o, start, s) && !windows.overlaps_other(o, x, stop) {
            return grow(d, o, (start, stop), windows, owners, r);
        }
    }
    // Step 4: a new whole-bar region.
    let (start, stop) = (bar_floor(&meter, tick), bar_ceil(&meter, reach));
    let rid = new_region_for(d, loc.seq, loc.lane, loc.take, start, stop, r)?;
    windows.set(rid, start, stop);
    // A new region hides nothing.
    windows.kept.extend([(rid, Edge::Start), (rid, Edge::End)]);
    set_owner(d, id, rid)
}
