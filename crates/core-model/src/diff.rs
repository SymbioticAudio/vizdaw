//! What a change does, in plain items (plan 8a Ruling 6): the list
//! Co-Producer's preview shows the composer before they say yes.
//!
//! Every name shown passes through one helper, [`shown_name`], so a name
//! Claude gave a track, sequence or bus can never add or hide lines in
//! that list.

use crate::automation::{AutomationMode, AutomationTarget, strip_of};
use crate::document::{ClickMode, DestKind, Document};
use crate::event::{Event, EventBody, FadeShape, LoopCount};
use crate::groups::{heard_db, vca_muted, vca_offset_db};
use crate::ids::{DestId, EventId, LaneId, OutputPathId, PluginInstanceId, SeqId, StripId, VcaId};
use crate::lane::{FxActsOn, InputChannels, Lane, LaneInput, MonitorMode, QuantizeSpec};
use crate::looper::{LoopRow, LoopSet, LoopStopAt, LoopUnit};
use crate::mixer::{AuxSend, GAIN_FLOOR_DB, Output, ParamId, PluginSlot, Strip, StripKind, Swatch};
use crate::pattern::{Step, StepPattern, StepRow};
use crate::query::length::{Lengths, fill_stop};
use crate::sequence::{Marker, Sequence};
use crate::shape::SegmentShape;
use crate::tempo::TempoPoint;
use crate::time::{PPQ, Tick};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

/// One thing a change does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeItem {
    /// What it acts on ("Track 3, Lead Vox", "Strip Drums", "The song").
    pub thing: String,
    /// What happens to it ("deleted, with 4 notes", "renamed to \"Vox\"").
    pub change: String,
    /// The track or strip it names was Co-Producer's (marked before the
    /// change), and the change takes away none of its regions or notes
    /// (plan 8b Ruling 2; for a track, none of its events, takes or drum
    /// rows, gap slice spec §5.3): Co-Producer may do it without a yes.
    /// Song-wide items are never Co-Producer's.
    pub co_producers: bool,
}

/// Names longer than this are cut to one less plus "…".
const MAX_SHOWN: usize = 60;

/// Whether `c` could add, hide or reorder lines of the list: a C0 or C1
/// control, a bidi control or mark, or a line or paragraph separator.
fn unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061C}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{2028}'
                | '\u{2029}'
        )
}

/// A name as the list shows it: controls, bidi controls and marks, and
/// line and paragraph separators become a space, and a name over 60
/// characters is cut to 59 plus "…".
pub fn shown_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if unsafe_char(c) { ' ' } else { c })
        .collect();
    if clean.chars().count() > MAX_SHOWN {
        let mut cut: String = clean.chars().take(MAX_SHOWN - 1).collect();
        cut.push('…');
        cut
    } else {
        clean
    }
}

fn item(thing: String, change: String) -> ChangeItem {
    ChangeItem {
        thing,
        change,
        co_producers: false,
    }
}

/// An item about a thing that was Co-Producer's when `ours`.
fn item_of(thing: String, change: String, ours: bool) -> ChangeItem {
    ChangeItem {
        co_producers: ours,
        ..item(thing, change)
    }
}

fn renamed(to: &str) -> String {
    format!("renamed to \"{}\"", shown_name(to))
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// What a lane holds over all its takes (deleting the track removes
/// every take): every event but automation, by kind.
#[derive(Default)]
struct Held {
    regions: usize,
    /// Notes, the hits of patterns included.
    notes: usize,
    /// Controller points, program changes included (as
    /// [`changed_controllers`] counts them).
    controllers: usize,
    references: usize,
    /// System exclusive and text events.
    others: usize,
}

impl Held {
    /// "deleted"'s parts (final review I3): regions and notes as before,
    /// then controller points or references in their words, or "N
    /// events" where those kinds mix.
    fn parts(&self) -> Vec<String> {
        let rest = [
            (self.controllers, "controller point", "controller points"),
            (self.references, "reference", "references"),
            (self.others, "event", "events"),
        ];
        let kinds = rest.iter().filter(|(n, ..)| *n > 0).count();
        let mut parts: Vec<String> = [
            (self.regions > 0).then(|| count(self.regions, "region", "regions")),
            (self.notes > 0).then(|| count(self.notes, "note", "notes")),
        ]
        .into_iter()
        .flatten()
        .collect();
        if kinds > 1 {
            let n = rest.iter().map(|(n, ..)| n).sum();
            parts.push(count(n, "event", "events"));
        } else {
            parts.extend(
                rest.iter()
                    .filter(|(n, ..)| *n > 0)
                    .map(|(n, one, many)| count(*n, one, many)),
            );
        }
        parts
    }
}

fn held(l: &Lane) -> Held {
    let mut h = Held::default();
    for e in l.takes.iter().flat_map(|t| t.events.values()) {
        match e.body {
            // MIDI regions count as regions (MIDI regions Task 17): "2
            // regions, 14 notes".
            EventBody::AudioRegion { .. } | EventBody::MidiRegion { .. } => {
                h.regions += 1;
                h.notes += hits_of(e);
            }
            EventBody::Note { .. } => h.notes += 1,
            EventBody::Automation { .. } => {}
            EventBody::Reference { .. } => h.references += 1,
            _ if Controller::of(&e.body).is_some() => h.controllers += 1,
            _ => h.others += 1,
        }
    }
    h
}

/// What a track's item says when its lock is taken off.
pub const UNLOCKED: &str = "unlocked";

/// How many notes one pass of region `e`'s pattern plays, muted rows
/// counted; 0 for an event without one.
fn hits_of(e: &Event) -> usize {
    let hits = e.pattern().zip(midi_window(e));
    hits.map_or(0, |(p, (_, length))| {
        usize::try_from(p.hit_count(length)).unwrap_or(usize::MAX)
    })
}

/// The hits, before and after, of the patterns that are as long in both:
/// what changed in them has its own words ([`changed_pattern`]). One that
/// was trimmed or split is counted like any region.
fn kept_hits(old: &Lane, new: &Lane) -> (usize, usize) {
    let now = regions_of(new);
    let mut sum = (0, 0);
    for (id, o) in regions_of(old) {
        if let Some(e) = now.get(&id)
            && o.pattern().is_some()
            && e.pattern().is_some()
            && midi_window(o).map(|w| w.1) == midi_window(e).map(|w| w.1)
        {
            sum.0 += hits_of(o);
            sum.1 += hits_of(e);
        }
    }
    sum
}

fn track(i: usize, name: &str) -> String {
    format!("Track {}, {}", i + 1, shown_name(name))
}

fn lanes_of(s: &Sequence) -> BTreeMap<LaneId, (usize, &Lane)> {
    s.lanes
        .iter()
        .enumerate()
        .map(|(i, l)| (l.id, (i, l)))
        .collect()
}

/// A fade shape as the Region menu titles it, in the list's lower case.
fn shape(s: FadeShape) -> &'static str {
    match s {
        FadeShape::Linear => "linear",
        FadeShape::EqualPower => "equal power",
        FadeShape::Exponential => "exponential",
        FadeShape::SCurve => "s-curve",
    }
}

/// A lane's audio regions' fades over all its takes, by ID.
fn fades(l: &Lane) -> BTreeMap<EventId, (FadeShape, FadeShape)> {
    l.takes
        .iter()
        .flat_map(|t| t.events.values())
        .filter_map(|e| match &e.body {
            EventBody::AudioRegion {
                fade_in, fade_out, ..
            } => Some((e.id, (fade_in.shape, fade_out.shape))),
            _ => None,
        })
        .collect()
}

/// "fade in linear → s-curve" for each region kept whose fade shapes
/// changed (plan 8e Task 6b).
fn changed_fades(before: &Lane, after: &Lane) -> Vec<String> {
    let old = fades(before);
    let (was, now) = (regions_of(before), regions_of(after));
    let mut parts = Vec::new();
    for (id, (fin, fout)) in fades(after) {
        let Some((oin, oout)) = old.get(&id) else {
            continue;
        };
        // Removed fades and crossfades say so in one part of their own
        // ([`fade_event`]).
        if let (Some(o), Some(e)) = (was.get(&id), now.get(&id))
            && fade_event(o, e).is_some()
        {
            continue;
        }
        for (edge, was, now) in [("in", *oin, fin), ("out", *oout, fout)] {
            if was != now {
                parts.push(format!("fade {edge} {} → {}", shape(was), shape(now)));
            }
        }
    }
    parts
}

/// Whether `body` is an audio or MIDI region.
fn is_region(body: &EventBody) -> bool {
    matches!(
        body,
        EventBody::AudioRegion { .. } | EventBody::MidiRegion { .. }
    )
}

/// A lane's audio and MIDI regions over all its takes, by ID.
fn regions_of(l: &Lane) -> BTreeMap<EventId, &Event> {
    l.takes
        .iter()
        .flat_map(|t| t.events.values())
        .filter(|e| is_region(&e.body))
        .map(|e| (e.id, e))
        .collect()
}

/// A MIDI region's window `(start, length)`; `None` for anything else.
fn midi_window(e: &Event) -> Option<(Tick, Tick)> {
    match e.body {
        EventBody::MidiRegion { length, .. } => Some((e.tick, length)),
        _ => None,
    }
}

/// The MIDI regions of `old` a Join (MIDI regions Task 19) put into
/// another, by the region kept: each is gone from `new`, and the kept
/// region is on its take, still there, its new window holds the gone
/// one's, and every event the gone one owned is now the kept one's. A
/// gone region that owned nothing counts only when the kept region's
/// window changed (an empty region deleted inside an unchanged one is a
/// delete). A pattern neither joins nor is joined: it owns no events, but
/// it is not empty. Cheap when no MIDI region is gone.
fn joins<'a>(old: &'a Lane, new: &Lane) -> BTreeMap<EventId, Vec<&'a Event>> {
    let mut out: BTreeMap<EventId, Vec<&'a Event>> = BTreeMap::new();
    let after: BTreeMap<EventId, &Event> = new
        .takes
        .iter()
        .flat_map(|t| t.events.values())
        .map(|e| (e.id, e))
        .collect();
    for take in &old.takes {
        if new.take(take.id).is_none() {
            continue;
        }
        let gone: Vec<&Event> = take
            .events
            .values()
            .filter(|x| midi_window(x).is_some() && x.pattern().is_none())
            .filter(|x| !after.contains_key(&x.id))
            .collect();
        if gone.is_empty() {
            continue;
        }
        // The kept MIDI regions of this take: (old, new).
        let kept: BTreeMap<EventId, (&Event, &Event)> = take
            .events
            .values()
            .filter(|y| midi_window(y).is_some() && y.pattern().is_none())
            .filter_map(|y| after.get(&y.id).map(|now| (y.id, (y, *now))))
            .collect();
        for x in gone {
            let Some((xs, xl)) = midi_window(x) else {
                continue;
            };
            let owned: Vec<&Event> = take
                .events
                .values()
                .filter(|e| e.region == Some(x.id))
                .collect();
            let holds =
                |y: &Event| midi_window(y).is_some_and(|(s1, l1)| s1 <= xs && xs + xl <= s1 + l1);
            let into = match owned.first() {
                Some(first) => after
                    .get(&first.id)
                    .and_then(|a| a.region)
                    .filter(|y| {
                        owned
                            .iter()
                            .all(|e| after.get(&e.id).is_some_and(|a| a.region == Some(*y)))
                    })
                    .filter(|y| kept.get(y).is_some_and(|(_, now)| holds(now))),
                None => kept
                    .iter()
                    .find(|(_, (was, now))| midi_window(was) != midi_window(now) && holds(now))
                    .map(|(id, _)| *id),
            };
            if let Some(y) = into {
                out.entry(y).or_default().push(x);
            }
        }
    }
    out
}

/// What the list compares of a region.
#[derive(Clone, Copy)]
struct RegionFields<'a> {
    /// Start in its media (frames).
    offset: u64,
    /// Length (frames).
    length: u64,
    gain_db: f32,
    name: Option<&'a str>,
    media: crate::ids::MediaId,
    /// Fade lengths (frames).
    fade_in: u64,
    fade_out: u64,
}

/// `e`'s [`RegionFields`]; `None` for anything but a region.
fn region_fields(e: &Event) -> Option<RegionFields<'_>> {
    match &e.body {
        EventBody::AudioRegion {
            source_offset,
            length,
            gain_db,
            name,
            media,
            fade_in,
            fade_out,
            ..
        } => Some(RegionFields {
            offset: *source_offset,
            length: *length,
            gain_db: *gain_db,
            name: name.as_deref(),
            media: *media,
            fade_in: fade_in.length_frames,
            fade_out: fade_out.length_frames,
        }),
        _ => None,
    }
}

/// How the list names a region: `region "Gtr"`, by its name, else its
/// media's name.
fn region_label(doc: &Document, e: &Event) -> String {
    format!("region \"{}\"", region_name(doc, e))
}

/// A region's name as the list shows it: its own, else its media's
/// (gap slice Task 17's branches name regions so too) or, for a MIDI
/// region, its track's in `doc` (MIDI regions Task 17); empty for an
/// event that is no region.
pub fn region_name(doc: &Document, e: &Event) -> String {
    let name = match (&e.body, region_fields(e)) {
        (EventBody::MidiRegion { name: Some(n), .. }, _) => n.clone(),
        (EventBody::MidiRegion { name: None, .. }, _) => doc
            .locate(e.id)
            .ok()
            .and_then(|loc| doc.lane(loc.seq, loc.lane).ok())
            .map(|l| l.name.clone())
            .unwrap_or_default(),
        (_, Some(RegionFields { name: Some(n), .. })) => n.to_string(),
        (_, Some(f)) => doc
            .media()
            .get(&f.media)
            .map(|m| m.name.clone())
            .unwrap_or_default(),
        (_, None) => String::new(),
    };
    shown_name(&name)
}

/// `frames` of region `e`'s media in whole milliseconds.
fn region_ms(doc: &Document, e: &Event, frames: u64) -> String {
    let rate = region_fields(e)
        .and_then(|f| doc.media().get(&f.media))
        .map_or(48_000.0, |m| f64::from(m.sample_rate.max(1)));
    format!("{} ms", (frames as f64 * 1000.0 / rate).round())
}

/// What happened to a region's fades as a whole (gap slice Task 14), said
/// in one part instead of a part per fade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FadeEvent {
    /// Both fades are gone.
    Removed,
    /// Its start is now a crossfade, or its crossfade changed.
    Crossfade,
    /// Its start is no longer a crossfade.
    CrossfadeRemoved,
}

/// The [`FadeEvent`] between region `o` and its later version `e`, if any.
fn fade_event(o: &Event, e: &Event) -> Option<FadeEvent> {
    let fades = |e: &Event| match &e.body {
        EventBody::AudioRegion {
            fade_in,
            fade_out,
            crossfade,
            ..
        } => Some((*fade_in, *fade_out, *crossfade)),
        _ => None,
    };
    let ((oi, oo, ox), (ni, no, nx)) = (fades(o)?, fades(e)?);
    if ox != nx {
        return Some(if nx {
            FadeEvent::Crossfade
        } else {
            FadeEvent::CrossfadeRemoved
        });
    }
    if ni.length_frames == 0
        && no.length_frames == 0
        && (oi.length_frames > 0 || oo.length_frames > 0)
    {
        return Some(FadeEvent::Removed);
    }
    (nx && oi != ni).then_some(FadeEvent::Crossfade)
}

/// The part a [`FadeEvent`] of region `o` (now `e`) makes: `fades removed
/// from region "Gtr"`, `crossfade on region "Gtr" 10 ms equal power`,
/// `crossfade removed from region "Gtr"`.
fn fade_event_part(docs: (&Document, &Document), o: &Event, e: &Event, ev: FadeEvent) -> String {
    let label = region_label(docs.0, o);
    match ev {
        FadeEvent::Removed => format!("fades removed from {label}"),
        FadeEvent::CrossfadeRemoved => format!("crossfade removed from {label}"),
        FadeEvent::Crossfade => {
            let fade_in = match &e.body {
                EventBody::AudioRegion { fade_in, .. } => *fade_in,
                _ => crate::event::Fade::default(),
            };
            format!(
                "crossfade on {label} {} {}",
                region_ms(docs.1, e, fade_in.length_frames),
                shape(fade_in.shape)
            )
        }
    }
}

/// The parts for each region of `new` (gap slice Task 7): renamed, gain,
/// split, trimmed, moved and fade lengths of the regions kept; "moved to"
/// for one that came from another track; "deleted" when one region is
/// gone from the song (for more, the region count says it). Positions
/// are in `seq`'s meter.
fn changed_regions(
    docs: (&Document, &Document),
    seq: &Sequence,
    old: &Lane,
    new: &Lane,
) -> Vec<String> {
    let (was, now) = (regions_of(old), regions_of(new));
    let joins = joins(old, new);
    let mut parts = Vec::new();
    for (id, e) in &now {
        let Some(o) = was.get(id) else {
            if let Ok((o, _)) = docs.0.event(*id) {
                parts.push(format!(
                    "{} moved to {}",
                    region_label(docs.0, o),
                    position(seq, e.tick)
                ));
            }
            continue;
        };
        let label = region_label(docs.0, o);
        if let (Some(w0), Some(w1)) = (midi_window(o), midi_window(e)) {
            parts.extend(changed_midi_region(
                seq,
                &label,
                (o, e),
                (w0, w1),
                (old, new),
                docs.0,
                joins.get(id).map_or(&[][..], Vec::as_slice),
            ));
            match (o.pattern(), e.pattern()) {
                (Some(a), Some(b)) => {
                    let changes = changed_pattern(a, b).into_iter();
                    parts.extend(changes.map(|c| format!("{label}: {c}")));
                }
                (Some(_), None) => parts.push(format!("{label} converted to notes")),
                (None, Some(_)) => parts.push(format!("{label} made a pattern")),
                (None, None) => {}
            }
            continue;
        }
        let (Some(a), Some(b)) = (region_fields(o), region_fields(e)) else {
            continue;
        };
        if a.name != b.name {
            parts.push(match b.name {
                Some(n) => format!("{label} {}", renamed(n)),
                None => format!("{label} name cleared"),
            });
        }
        if a.gain_db != b.gain_db {
            parts.push(format!(
                "{label} gain {} → {}",
                db(f64::from(a.gain_db)),
                db(f64::from(b.gain_db))
            ));
        }
        if let Some(m) = mute_part(&label, o, e) {
            parts.push(m);
        }
        // A split keeps the first part's ID and gives the rest a new one,
        // which plays on from where the first part stops.
        let split = now.values().find(|y| {
            !was.contains_key(&y.id)
                && docs.0.locate(y.id).is_err()
                && region_fields(y).is_some_and(|c| {
                    c.media == b.media
                        && b.offset == a.offset
                        && b.offset.checked_add(b.length) == Some(c.offset)
                        && b.length.checked_add(c.length) == Some(a.length)
                })
        });
        if let Some(y) = split {
            parts.push(format!("{label} split at {}", position(seq, y.tick)));
        } else if (a.offset, a.length) != (b.offset, b.length) {
            parts.push(format!("{label} trimmed"));
        } else if o.tick != e.tick {
            parts.push(format!("{label} moved to {}", position(seq, e.tick)));
        }
        // A crossfade says the fade in; the fade out is still its own part.
        let event = fade_event(o, e);
        if let Some(ev) = event {
            parts.push(fade_event_part(docs, o, e, ev));
            if ev == FadeEvent::Removed {
                continue;
            }
        }
        for (edge, was_f, now_f) in [
            ("in", a.fade_in, b.fade_in),
            ("out", a.fade_out, b.fade_out),
        ] {
            if event.is_some() && edge == "in" {
                continue;
            }
            if was_f != now_f {
                parts.push(format!(
                    "{label} fade {edge} {} → {}",
                    region_ms(docs.0, o, was_f),
                    region_ms(docs.1, e, now_f)
                ));
            }
        }
    }
    // One region gone is named; for more, the count says it. A region
    // gone with its take is said by the take's own part (MIDI regions
    // Task 17: a take of MIDI regions no longer says them twice).
    let kept_take = |id: &EventId| {
        old.takes
            .iter()
            .find(|t| t.events.values().any(|e| e.id == *id))
            .is_some_and(|t| new.take(t.id).is_some())
    };
    // A region joined into another is said by that one (MIDI regions
    // Task 19).
    let joined: std::collections::BTreeSet<EventId> = joins
        .values()
        .flat_map(|v| v.iter().map(|x| x.id))
        .collect();
    let gone: Vec<&&Event> = was
        .iter()
        .filter(|(id, _)| {
            !now.contains_key(id)
                && docs.1.locate(**id).is_err()
                && kept_take(id)
                && !joined.contains(id)
        })
        .map(|(_, o)| o)
        .collect();
    if let [o] = gone.as_slice() {
        parts.push(format!("{} deleted", region_label(docs.0, o)));
    }
    parts
}

/// "region \"Gtr\" muted" or "unmuted" when region `o`'s mute changed in
/// `e` (MIDI regions Task 17).
fn mute_part(label: &str, o: &Event, e: &Event) -> Option<String> {
    (o.mute != e.mute).then(|| format!("{label} {}", if e.mute { "muted" } else { "unmuted" }))
}

/// The parts of a MIDI region kept from `o` to `e` (MIDI regions Task
/// 17), worded as an audio region's: renamed, muted, split, trimmed or
/// moved; Task 18 adds its loop, Task 19 the regions `joined` into it. A
/// split keeps the first part's ID and
/// gives the second a new one that starts where the first now ends and
/// ends where it ended.
fn changed_midi_region(
    seq: &Sequence,
    label: &str,
    (o, e): (&Event, &Event),
    ((s0, l0), (s1, l1)): ((Tick, Tick), (Tick, Tick)),
    (old, new): (&Lane, &Lane),
    before: &Document,
    joined: &[&Event],
) -> Vec<String> {
    let (was, now) = (regions_of(old), regions_of(new));
    let mut parts = Vec::new();
    let name = |e: &Event| match &e.body {
        EventBody::MidiRegion { name, .. } => name.clone(),
        _ => None,
    };
    if name(o) != name(e) {
        parts.push(match name(e) {
            Some(n) => format!("{label} {}", renamed(&n)),
            None => format!("{label} name cleared"),
        });
    }
    if let Some(m) = mute_part(label, o, e) {
        parts.push(m);
    }
    let looped = |e: &Event| match &e.body {
        EventBody::MidiRegion { loop_count, .. } => *loop_count,
        _ => LoopCount::Count(1),
    };
    if looped(o) != looped(e) {
        parts.push(match looped(e) {
            LoopCount::Count(1) => format!("{label} loop off"),
            LoopCount::Count(n) => format!("{label} loops {n} times"),
            LoopCount::Fill => format!("{label} loops until the next region"),
        });
    }
    if let [x] = joined {
        parts.push(format!("{label} joined with {}", region_label(before, x)));
        return parts;
    }
    if !joined.is_empty() {
        parts.push(format!(
            "{label} joined with {}",
            count(joined.len(), "region", "regions")
        ));
        return parts;
    }
    let old_end = s0 + l0;
    let split = now.values().find(|y| {
        !was.contains_key(&y.id)
            && before.locate(y.id).is_err()
            && midi_window(y)
                .is_some_and(|(ys, yl)| s1 == s0 && ys == s1 + l1 && ys + yl == old_end)
    });
    if let Some(y) = split {
        parts.push(format!("{label} split at {}", position(seq, y.tick)));
    } else if l0 != l1 || (s0 != s1 && !moved_with_notes(o, e, old, new)) {
        parts.push(format!("{label} trimmed"));
    } else if s0 != s1 {
        parts.push(format!("{label} moved to {}", position(seq, s1)));
    }
    parts
}

/// What happened to a row's steps, each compared with the one in its
/// place: "2 steps on, 1 off, 1 quieter". Each step counts once, also one
/// that changed twice ("1 quieter with more repeats"). The composer's yes
/// rests on it.
fn changed_steps(old: &[Step], new: &[Step]) -> Option<String> {
    const KINDS: [&str; 10] = [
        "on",
        "off",
        "louder",
        "quieter",
        "louder with more repeats",
        "louder with fewer repeats",
        "quieter with more repeats",
        "quieter with fewer repeats",
        "with more repeats",
        "with fewer repeats",
    ];
    let kind = |a: &Step, b: &Step| match (a.velocity, b.velocity) {
        (0, 0) => None,
        (0, _) => Some("on"),
        (_, 0) => Some("off"),
        (v, w) => match (w.cmp(&v), b.repeats.cmp(&a.repeats)) {
            (Ordering::Equal, Ordering::Equal) => None,
            (Ordering::Greater, Ordering::Equal) => Some("louder"),
            (Ordering::Less, Ordering::Equal) => Some("quieter"),
            (Ordering::Greater, Ordering::Greater) => Some("louder with more repeats"),
            (Ordering::Greater, Ordering::Less) => Some("louder with fewer repeats"),
            (Ordering::Less, Ordering::Greater) => Some("quieter with more repeats"),
            (Ordering::Less, Ordering::Less) => Some("quieter with fewer repeats"),
            (Ordering::Equal, Ordering::Greater) => Some("with more repeats"),
            (Ordering::Equal, Ordering::Less) => Some("with fewer repeats"),
        },
    };
    let changed: Vec<&str> = old
        .iter()
        .zip(new)
        .filter_map(|(a, b)| kind(a, b))
        .collect();
    let mut parts = Vec::new();
    for word in KINDS {
        let n = changed.iter().filter(|w| **w == word).count();
        if n == 0 {
            continue;
        }
        if parts.is_empty() {
            parts.push(format!("{} {word}", count(n, "step", "steps")));
        } else {
            parts.push(format!("{n} {word}"));
        }
    }
    let silent = old.iter().zip(new).filter(|(a, b)| a != b).count();
    if parts.is_empty() && silent > 0 {
        parts.push(format!(
            "{} changed",
            count(silent, "silent step", "silent steps")
        ));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// How the list names row `r` of `p`, as a subject ("Row Kick") and in a
/// sentence ("Kick"). Where another row has its name, both say its place
/// too: "Row 2, Kick", "row 2, Kick".
fn row_names(p: &StepPattern, r: &StepRow) -> (String, String) {
    let name = shown_name(&r.name);
    let mut same = p.rows.iter().filter(|x| shown_name(&x.name) == name);
    if same.nth(1).is_none() {
        return (format!("Row {name}"), name);
    }
    let at = p.rows.iter().position(|x| x.id == r.id).unwrap_or(0) + 1;
    (format!("Row {at}, {name}"), format!("row {at}, {name}"))
}

/// What changed between two versions of a pattern (step sequencer Task 6):
/// its rows, each by its name, their order, and the swing. A row that was
/// there is told from one of the same name by the place it had.
fn changed_pattern(old: &StepPattern, new: &StepPattern) -> Vec<String> {
    let mut parts = Vec::new();
    let kept = |r: &StepRow, p: &StepPattern| p.rows.iter().any(|x| x.id == r.id);
    for r in &new.rows {
        let Some(o) = old.rows.iter().find(|o| o.id == r.id) else {
            parts.push(format!("{} added", row_names(new, r).0));
            continue;
        };
        let was = row_names(old, o).0;
        let (row, name) = if o.name == r.name {
            row_names(old, o)
        } else {
            row_names(new, r)
        };
        let subject = if name == shown_name(&r.name) {
            &name
        } else {
            &row
        };
        if o.name != r.name {
            parts.push(format!("{was} {}", renamed(&r.name)));
        }
        if o.note != r.note {
            parts.push(format!(
                "{subject} plays {}, not {}",
                crate::command::event::note_name(r.note),
                crate::command::event::note_name(o.note)
            ));
        }
        if (o.steps.len(), o.size) != (r.steps.len(), r.size) {
            let cut = o.steps.iter().skip(r.steps.len());
            let lost = match cut.filter(|s| s.velocity > 0).count() {
                0 => String::new(),
                n => format!(", losing {n} that were on"),
            };
            parts.push(format!(
                "{subject} is now {} of {}{lost}",
                count(r.steps.len(), "step", "steps"),
                r.size.label()
            ));
        }
        if let Some(steps) = changed_steps(&o.steps, &r.steps) {
            parts.push(format!("{steps} in {name}"));
        }
        if o.hit_len != r.hit_len {
            parts.push(format!("{subject} hits are now {} % long", r.hit_len));
        }
        if o.mute != r.mute {
            let mute = if r.mute { "muted" } else { "unmuted" };
            parts.push(format!("{row} {mute}"));
        }
    }
    for o in old.rows.iter().filter(|o| !kept(o, new)) {
        parts.push(format!("{} removed", row_names(old, o).0));
    }
    let was = old.rows.iter().filter(|o| kept(o, new)).map(|o| o.id);
    let now = new.rows.iter().filter(|r| kept(r, old)).map(|r| r.id);
    if !was.eq(now) {
        parts.push("Rows in a new order".into());
    }
    if old.swing != new.swing {
        parts.push(format!("Swing is now {}", new.swing));
    }
    parts
}

/// The MIDI regions new in `new`, which a move or a split did not make
/// (they have words of their own): one is named, with its place; for more
/// the count says it. Then each loop "until next region" that stops
/// elsewhere for a new one.
fn new_regions(
    docs: (&Document, &Document),
    seq: &Sequence,
    old: &Lane,
    new: &Lane,
) -> Vec<String> {
    let (was, now) = (regions_of(old), regions_of(new));
    // Where each region kept in its place ends now, and where it ended: a
    // split's second piece goes from the one to the other.
    let cut: BTreeSet<(Tick, Tick)> = was
        .iter()
        .filter_map(|(id, o)| {
            let ((s0, l0), (s1, l1)) = midi_window(o).zip(midi_window(now.get(id)?))?;
            (s0 == s1 && l0 != l1).then_some((s1 + l1, s0 + l0))
        })
        .collect();
    let split = |y: &Event| midi_window(y).is_some_and(|(s, l)| cut.contains(&(s, s + l)));
    let made: Vec<&&Event> = now
        .values()
        .filter(|e| {
            midi_window(e).is_some()
                && !was.contains_key(&e.id)
                && docs.0.locate(e.id).is_err()
                && !split(e)
        })
        .collect();
    let mut parts = Vec::new();
    if let [e] = made.as_slice() {
        let what = if e.pattern().is_some() {
            "pattern"
        } else {
            "region"
        };
        parts.push(format!(
            "{what} \"{}\" added at {}",
            region_name(docs.1, e),
            position(seq, e.tick)
        ));
    }
    if made.is_empty() {
        return parts;
    }
    for (id, e) in &now {
        let Some(o) = was.get(id) else { continue };
        let (Some(a), Some(b)) = (fill_end_of(docs.0, o), fill_end_of(docs.1, e)) else {
            continue;
        };
        if a != b && midi_window(o) == midi_window(e) {
            let only = if b < a { " only" } else { "" };
            parts.push(format!(
                "{} now loops{only} until {}",
                region_label(docs.0, o),
                position(seq, b)
            ));
        }
    }
    parts
}

/// Where region `e` of `doc` stops playing, if it loops "until next
/// region"; `None` for any other.
fn fill_end_of(doc: &Document, e: &Event) -> Option<Tick> {
    let EventBody::MidiRegion {
        length,
        loop_count: LoopCount::Fill,
        ..
    } = e.body
    else {
        return None;
    };
    let loc = doc.locate(e.id).ok()?;
    let lane = doc.lane(loc.seq, loc.lane).ok()?;
    let place = (lane, lane.take(loc.take)?);
    let one = e.tick + length;
    let stop = fill_stop(&mut Lengths::default(), doc, loc.seq, place, e);
    Some(stop.map_or(one, |s| s.max(one)))
}

/// Whether MIDI region `o` (in lane `old`, now `e` in `new`, the same
/// length, a new start) moved with what it holds: no event it owns both
/// before and after stayed where it was. A trim that only shifts the
/// window leaves them where they are.
fn moved_with_notes(o: &Event, e: &Event, old: &Lane, new: &Lane) -> bool {
    let after: BTreeMap<EventId, Tick> = new
        .takes
        .iter()
        .flat_map(|t| t.events.values())
        .filter(|x| x.region == Some(e.id))
        .map(|x| (x.id, x.tick))
        .collect();
    !old.takes
        .iter()
        .flat_map(|t| t.events.values())
        .filter(|x| x.region == Some(o.id))
        .any(|x| after.get(&x.id) == Some(&x.tick))
}

/// A lane's references over the takes it keeps, by ID: (target, length,
/// loop count, transpose).
fn references_of(l: &Lane) -> BTreeMap<EventId, (SeqId, Option<Tick>, LoopCount, i8)> {
    l.takes
        .iter()
        .flat_map(|t| t.events.values())
        .filter_map(|e| match &e.body {
            EventBody::Reference {
                seq,
                length,
                loop_count,
                transpose,
            } => Some((e.id, (*seq, *length, *loop_count, *transpose))),
            _ => None,
        })
        .collect()
}

/// `reference to "Verse"`: a reference by the sequence it plays in `doc`.
fn reference_words(doc: &Document, target: SeqId) -> String {
    let name = doc
        .sequence(target)
        .map(|s| s.name.clone())
        .unwrap_or_default();
    format!("reference to \"{}\"", shown_name(&name))
}

/// The parts for each reference of `old` (gap slice Task 14, M11):
/// re-pointed, made a private copy (its new sequence is new to the song),
/// flattened (gone while the sequence it played stays), and changed,
/// naming which of length, loop and transpose did. A reference that goes
/// with its sequence, or with its take, is said by those items.
fn changed_references(docs: (&Document, &Document), old: &Lane, new: &Lane) -> Vec<String> {
    let kept = |id: &EventId| {
        old.takes
            .iter()
            .any(|t| t.events.values().any(|e| e.id == *id) && new.take(t.id).is_some())
    };
    let now = references_of(new);
    let mut parts = Vec::new();
    for (id, (target, length, loops, transpose)) in references_of(old) {
        let words = reference_words(docs.0, target);
        let Some(&(to, l, lc, t)) = now.get(&id) else {
            if kept(&id) && docs.1.sequence(target).is_ok() && docs.1.locate(id).is_err() {
                parts.push(format!("{words} flattened"));
            }
            continue;
        };
        if to != target {
            parts.push(if docs.0.sequence(to).is_err() {
                format!("{words} made a private copy")
            } else {
                let name = docs
                    .1
                    .sequence(to)
                    .map(|s| s.name.clone())
                    .unwrap_or_default();
                format!("{words} re-pointed to \"{}\"", shown_name(&name))
            });
        }
        let what: Vec<&str> = [
            (length != l).then_some("length"),
            (loops != lc).then_some("loop"),
            (transpose != t).then_some("transpose"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !what.is_empty() {
            parts.push(format!("{words} changed ({})", what.join(", ")));
        }
    }
    parts
}

/// An output path's name as the list shows it; "none" for no output.
fn path_name(doc: &Document, o: Option<OutputPathId>) -> String {
    match o {
        None => "none".into(),
        Some(id) => doc
            .outputs()
            .get(&id)
            .map_or_else(|| format!("output {}", id.0), |p| shown_name(&p.name)),
    }
}

/// A MIDI destination's name as the list shows it; "none" for none.
fn dest_name(doc: &Document, d: Option<DestId>) -> String {
    match d {
        None => "none".into(),
        Some(id) => doc.instruments().get(&id).map_or_else(
            || format!("destination {}", id.0),
            |dest| shown_name(&dest.name),
        ),
    }
}

/// A track's input as the list shows it: "none", "In 1", "In 1-2" (with
/// "(return of <synth>)" for a synth's return) or "MIDI from <port>, ch 3".
fn input_name(doc: &Document, input: Option<&LaneInput>) -> String {
    match input {
        None => "none".into(),
        Some(LaneInput::Audio {
            channels,
            return_of,
        }) => {
            let first = channels.first();
            let mut text = match channels {
                InputChannels::Mono(_) => format!("In {}", u32::from(first) + 1),
                InputChannels::Stereo(_) => {
                    format!("In {}-{}", u32::from(first) + 1, u32::from(first) + 2)
                }
            };
            if return_of.is_some() {
                text.push_str(&format!(" (return of {})", dest_name(doc, *return_of)));
            }
            text
        }
        Some(LaneInput::Midi { port, channel }) => format!(
            "MIDI from {}, {}",
            port.as_deref()
                .map_or_else(|| "any source".to_string(), shown_name),
            channel.map_or_else(|| "any channel".to_string(), |c| format!("ch {}", c + 1))
        ),
    }
}

/// A monitor mode as the list shows it.
fn monitor_name(m: MonitorMode) -> &'static str {
    match m {
        MonitorMode::Auto => "auto",
        MonitorMode::Input => "input",
        MonitorMode::Off => "off",
    }
}

/// Whether Track Synth set up a lane to record the synth `lane` plays:
/// `after` has one recording its return and `before` had none (gap slice
/// Task 13).
fn tracks_its_synth(before: &Sequence, after: &Sequence, old: &Lane, new: &Lane) -> bool {
    new.midi_dest.is_some_and(|d| {
        old.midi_dest == Some(d)
            && before.return_lane(d, Some(new.id)).is_none()
            && after.return_lane(d, Some(new.id)).is_some()
    })
}

/// A play quantize's name (gap slice Task 6): "off" for none, a plain
/// full-strength grid by its name, anything else "custom".
fn quantize_name(q: Option<&QuantizeSpec>) -> String {
    const GRIDS: [(&str, i64); 6] = [
        ("1/4", PPQ),
        ("1/8", PPQ / 2),
        ("1/16", PPQ / 4),
        ("1/32", PPQ / 8),
        ("1/8t", PPQ / 3),
        ("1/16t", PPQ / 6),
    ];
    let Some(q) = q else {
        return "off".into();
    };
    GRIDS
        .iter()
        .find(|(_, g)| q.strength == 100 && q.groove.is_empty() && q.grid.0 == *g)
        .map_or_else(|| "custom".into(), |(n, _)| (*n).into())
}

/// The track items of one sequence present before and after.
fn tracks(
    docs: (&Document, &Document),
    before: &Sequence,
    after: &Sequence,
    out: &mut Vec<ChangeItem>,
) {
    let (b, a) = (lanes_of(before), lanes_of(after));
    for (i, l) in before.lanes.iter().enumerate() {
        if a.contains_key(&l.id) {
            continue;
        }
        let parts = held(l).parts();
        let change = if parts.is_empty() {
            "deleted".to_string()
        } else {
            format!("deleted, with {}", parts.join(" and "))
        };
        out.push(item_of(
            track(i, &l.name),
            change,
            l.co_producer && parts.is_empty(),
        ));
    }
    for (i, l) in after.lanes.iter().enumerate() {
        let Some((_, old)) = b.get(&l.id) else {
            out.push(item(track(i, &l.name), "added".into()));
            continue;
        };
        if old.name != l.name {
            out.push(item_of(
                track(i, &old.name),
                renamed(&l.name),
                old.co_producer,
            ));
        }
        let (was, now) = (held(old), held(l));
        let ((r0, n0), (r1, n1)) = ((was.regions, was.notes), (now.regions, now.notes));
        let mut parts = Vec::new();
        // Drum rows and takes (gap slice Task 12): a row or take taken
        // away says so with what it held, so its notes are not counted
        // again below.
        let (content, took) = rows_and_takes(after, old, l);
        parts.extend(content);
        if r0 != r1 && !took {
            parts.push(format!(
                "{} → {}",
                count(r0, "region", "regions"),
                count(r1, "region", "regions")
            ));
        }
        // A pattern only edited counts as it was on both sides.
        let (k0, k1) = kept_hits(old, l);
        let n1 = n1 - k1 + k0;
        if n0 != n1 && !took {
            parts.push(format!(
                "{} → {}",
                count(n0, "note", "notes"),
                count(n1, "note", "notes")
            ));
        }
        let changed = changed_notes(old, l);
        if !changed.is_empty() {
            parts.push(changed);
        }
        // Controller points added and removed, by kind (gap slice Task 8).
        parts.extend(changed_controllers(old, l));
        // A region's gain, name, place, trim, split and fade lengths,
        // each named by the region (gap slice Task 7).
        parts.extend(new_regions(docs, after, old, l));
        parts.extend(changed_regions(docs, after, old, l));
        // Neither a fade shape, an output, an instrument nor a mute takes
        // work away.
        parts.extend(changed_fades(old, l));
        // A reference re-pointed, copied, flattened or changed (gap
        // slice Task 14).
        parts.extend(changed_references(docs, old, l));
        if old.audio_out != l.audio_out {
            parts.push(format!(
                "output {} → {}",
                path_name(docs.0, old.audio_out),
                path_name(docs.1, l.audio_out)
            ));
        }
        if old.midi_dest != l.midi_dest {
            parts.push(format!(
                "instrument {} → {}",
                dest_name(docs.0, old.midi_dest),
                dest_name(docs.1, l.midi_dest)
            ));
        }
        if old.mute != l.mute {
            parts.push(if l.mute { "muted" } else { "unmuted" }.into());
        }
        if old.solo != l.solo {
            parts.push(if l.solo { "soloed" } else { "unsoloed" }.into());
        }
        if old.hidden != l.hidden {
            parts.push(if l.hidden { "hidden" } else { "shown" }.into());
        }
        if old.locked != l.locked {
            parts.push(if l.locked { "locked" } else { UNLOCKED }.into());
        }
        if old.play_quantize != l.play_quantize {
            parts.push(format!(
                "play quantize {} → {}",
                quantize_name(old.play_quantize.as_ref()),
                quantize_name(l.play_quantize.as_ref())
            ));
        }
        if old.play_shift != l.play_shift {
            parts.push(format!(
                "play shift {} → {} ticks",
                old.play_shift.0, l.play_shift.0
            ));
        }
        // What the track records and hears (gap slice Task 13); none of
        // it takes work away.
        if old.input != l.input {
            parts.push(format!(
                "input {} → {}",
                input_name(docs.0, old.input.as_ref()),
                input_name(docs.1, l.input.as_ref())
            ));
        }
        if old.monitor != l.monitor {
            parts.push(format!(
                "monitor {} → {}",
                monitor_name(old.monitor),
                monitor_name(l.monitor)
            ));
        }
        if old.input_fx != l.input_fx {
            parts.push("input effects changed".into());
        }
        if old.acts_on != l.acts_on {
            parts.push(
                match l.acts_on {
                    FxActsOn::Playback => "MIDI effects act on playback",
                    FxActsOn::Input => "MIDI effects act on input",
                }
                .into(),
            );
        }
        if old.mpe != l.mpe {
            parts.push(
                match (old.mpe, l.mpe) {
                    (None, Some(_)) => "MPE on",
                    (Some(_), None) => "MPE off",
                    _ => "MPE changed",
                }
                .into(),
            );
        }
        if tracks_its_synth(before, after, old, l) {
            parts.push("tracks its synth".into());
        }
        if !parts.is_empty() {
            // Gap slice spec §5.3: adding, moving and changing on
            // Co-Producer's own track stay its own; taking anything away
            // does not.
            let ours = old.co_producer && !removes(old, l);
            out.push(item_of(track(i, &old.name), parts.join(", "), ours));
        }
    }
}

/// A drum row's words: `drum row "Kick"`.
fn drum_row(name: &str) -> String {
    format!("drum row \"{}\"", shown_name(name))
}

/// A take's words: `take "Take 2"`.
fn take_words(name: &str) -> String {
    format!("take \"{}\"", shown_name(name))
}

/// What a lane's drum rows and takes did between `old` and `new` (gap
/// slice Task 12), and whether a row or take was taken away, whose
/// notes the words then count. A row gone from `old` that another track
/// of `after`'s sequences holds moved ("to its own track"); else it is
/// removed.
fn rows_and_takes(after: &Sequence, old: &Lane, new: &Lane) -> (Vec<String>, bool) {
    let mut parts = Vec::new();
    let mut took = false;
    let rows = |l: &Lane| -> Vec<crate::lane::DrumRow> {
        l.drum.iter().flat_map(|d| d.rows.iter().cloned()).collect()
    };
    let (old_rows, new_rows) = (rows(old), rows(new));
    for r in &new_rows {
        match old_rows.iter().find(|o| o.id == r.id) {
            None => parts.push(format!("{} added", drum_row(&r.name))),
            Some(o) if o.note != r.note => {
                let mut p = format!(
                    "{} plays {}, not {}",
                    drum_row(&o.name),
                    crate::command::event::note_name(r.note),
                    crate::command::event::note_name(o.note)
                );
                if o.name != r.name {
                    p = format!("{p}, and is {}", renamed(&r.name));
                }
                parts.push(p);
            }
            Some(o) if o.name != r.name => {
                parts.push(format!("{} {}", drum_row(&o.name), renamed(&r.name)))
            }
            Some(_) => {}
        }
    }
    for o in &old_rows {
        if new_rows.iter().any(|r| r.id == o.id) {
            continue;
        }
        took = true;
        let moved = after.lanes.iter().any(|l| {
            l.id != new.id
                && l.drum
                    .iter()
                    .flat_map(|d| d.rows.iter())
                    .any(|r| r.id == o.id)
        });
        // The row's notes go with it, in every take.
        let notes = old
            .takes
            .iter()
            .flat_map(|t| t.events.values())
            .filter(|e| matches!(e.body, EventBody::Note { pitch, .. } if o.matches(pitch, e.dest)))
            .count();
        parts.push(if moved {
            format!("{} moved to its own track", drum_row(&o.name))
        } else if notes == 0 {
            format!("{} removed", drum_row(&o.name))
        } else {
            format!(
                "{} removed, with {}",
                drum_row(&o.name),
                count(notes, "note", "notes")
            )
        });
    }
    // Deleting the playing take moves play on by itself: that is not a
    // choice.
    if old.active_take != new.active_take && new.take(old.active_take).is_some() {
        if let Some(t) = new.take(new.active_take) {
            parts.push(format!("{} chosen", take_words(&t.name)));
        }
    }
    for t in &new.takes {
        if let Some(o) = old.take(t.id) {
            if o.name != t.name {
                parts.push(format!("{} {}", take_words(&o.name), renamed(&t.name)));
            }
        }
    }
    for o in &old.takes {
        if new.take(o.id).is_some() {
            continue;
        }
        took = true;
        let stored = o
            .events
            .values()
            .filter(|e| matches!(e.body, EventBody::Note { .. }))
            .count();
        let notes = stored + o.events.values().map(hits_of).sum::<usize>();
        let regions = o.events.values().filter(|e| is_region(&e.body)).count();
        let held: Vec<String> = [
            (regions > 0).then(|| count(regions, "region", "regions")),
            (notes > 0).then(|| count(notes, "note", "notes")),
        ]
        .into_iter()
        .flatten()
        .collect();
        parts.push(if held.is_empty() {
            format!("{} deleted", take_words(&o.name))
        } else {
            format!(
                "{} deleted, with {}",
                take_words(&o.name),
                held.join(" and ")
            )
        });
    }
    (parts, took)
}

/// Whether going from `old` to `new` takes something away (gap slice
/// spec §5.3): an event of any take of `old` is missing from `new`, a
/// take is gone, a drum row is gone, or a pattern lost a row or hits
/// ([`pattern_lost`]).
pub(crate) fn removes(old: &Lane, new: &Lane) -> bool {
    let events: std::collections::BTreeSet<EventId> = new
        .takes
        .iter()
        .flat_map(|t| t.events.values().map(|e| e.id))
        .collect();
    let rows = |l: &Lane| -> Vec<crate::ids::DrumRowId> {
        l.drum
            .iter()
            .flat_map(|d| d.rows.iter().map(|r| r.id))
            .collect()
    };
    let new_rows = rows(new);
    // A MIDI region joined into another takes nothing away (MIDI regions
    // Task 19): all it held is still there.
    let joined: std::collections::BTreeSet<EventId> = joins(old, new)
        .into_values()
        .flat_map(|v| v.into_iter().map(|x| x.id))
        .collect();
    old.takes
        .iter()
        .flat_map(|t| t.events.values())
        .any(|e| !events.contains(&e.id) && !joined.contains(&e.id))
        || old.takes.iter().any(|t| new.take(t.id).is_none())
        || rows(old).iter().any(|r| !new_rows.contains(r))
        || pattern_lost(old, new)
}

/// Whether a pattern of `old` that is still a region in `new` lost a row
/// or some of its steps' hits, or is no pattern any more and its region
/// owns fewer notes than it played.
fn pattern_lost(old: &Lane, new: &Lane) -> bool {
    let now = regions_of(new);
    regions_of(old).into_iter().any(|(id, o)| {
        let (Some(p), Some(e)) = (o.pattern(), now.get(&id)) else {
            return false;
        };
        let Some(q) = e.pattern() else {
            let owned = notes(new).values().filter(|n| n.region == Some(id)).count();
            return owned < hits_of(o);
        };
        p.rows.iter().any(|r| {
            let kept = q.rows.iter().find(|x| x.id == r.id);
            kept.is_none_or(|x| steps_lost(&r.steps, &x.steps))
        })
    })
}

/// Whether a step of `old` has fewer hits in `new`, or none as it is gone.
/// Steps that only turned lost nothing.
fn steps_lost(old: &[Step], new: &[Step]) -> bool {
    let hits = |s: &Step| if s.velocity > 0 { s.repeats } else { 0 };
    let turned = || {
        let same = |by: usize| old.iter().cycle().skip(by).take(old.len()).eq(new);
        (1..old.len()).any(same)
    };
    let lost = |(i, s): (usize, &Step)| hits(s) > new.get(i).map_or(0, hits);
    old.iter().enumerate().any(lost) && !turned()
}

/// A lane's notes over all its takes, by ID.
fn notes(l: &Lane) -> BTreeMap<EventId, &Event> {
    l.takes
        .iter()
        .flat_map(|t| t.events.values())
        .filter(|e| matches!(e.body, EventBody::Note { .. }))
        .map(|e| (e.id, e))
        .collect()
}

/// Ruling 5: "N notes changed (start, pitch, velocity, length)" for the
/// notes of both versions whose values differ, naming only the values
/// that do (gap slice Task 8 adds mute and channel, Task 9 release velocity); empty when none
/// differ.
fn changed_notes(before: &Lane, after: &Lane) -> String {
    let after_notes = notes(after);
    // A MIDI region moved on its track carries its notes: the region's
    // move says so (MIDI regions Task 17), not its notes.
    let (was, now) = (regions_of(before), regions_of(after));
    let carried = |b: &Event, a: &Event| {
        let (Some(r), Some(r2)) = (b.region, a.region) else {
            return false;
        };
        match (was.get(&r), now.get(&r)) {
            (Some(o), Some(e)) if r == r2 && o.tick != e.tick => a.tick - b.tick == e.tick - o.tick,
            _ => false,
        }
    };
    let mut n = 0;
    let mut what = [false; 7];
    for (id, b) in notes(before) {
        let Some(a) = after_notes.get(&id) else {
            continue;
        };
        let (
            EventBody::Note {
                pitch: p0,
                velocity: v0,
                release_velocity: r0,
                duration: d0,
                ..
            },
            EventBody::Note {
                pitch: p1,
                velocity: v1,
                release_velocity: r1,
                duration: d1,
                ..
            },
        ) = (&b.body, &a.body)
        else {
            continue;
        };
        let diffs = [
            b.tick != a.tick && !carried(b, a),
            p0 != p1,
            v0 != v1,
            d0 != d1,
            b.mute != a.mute,
            b.group_channel != a.group_channel,
            r0 != r1,
        ];
        if diffs.iter().any(|d| *d) {
            n += 1;
            for (w, d) in what.iter_mut().zip(diffs) {
                *w |= d;
            }
        }
    }
    if n == 0 {
        return String::new();
    }
    let names: Vec<&str> = [
        "start",
        "pitch",
        "velocity",
        "length",
        "mute",
        "channel",
        "release velocity",
    ]
    .into_iter()
    .zip(what)
    .filter_map(|(name, d)| d.then_some(name))
    .collect();
    format!(
        "{} changed ({})",
        count(n, "note", "notes"),
        names.join(", ")
    )
}

/// A controller point's kind, as the sheet names it (gap slice Task 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Controller {
    Cc(u8),
    Bend,
    Pressure,
    PolyPressure,
    Program,
}

impl Controller {
    fn of(body: &EventBody) -> Option<Controller> {
        match body {
            EventBody::Cc { index, .. } => Some(Controller::Cc(*index)),
            EventBody::PitchBend { .. } => Some(Controller::Bend),
            EventBody::ChannelPressure { .. } => Some(Controller::Pressure),
            EventBody::PolyPressure { .. } => Some(Controller::PolyPressure),
            EventBody::Program { .. } => Some(Controller::Program),
            _ => None,
        }
    }

    fn name(self) -> String {
        match self {
            Controller::Cc(n) => format!("CC {n}"),
            Controller::Bend => "pitch bend".into(),
            Controller::Pressure => "pressure".into(),
            Controller::PolyPressure => "poly pressure".into(),
            Controller::Program => "program".into(),
        }
    }
}

/// A lane's controller points over all its takes, by ID.
fn controllers(l: &Lane) -> BTreeMap<EventId, Controller> {
    l.takes
        .iter()
        .flat_map(|t| t.events.values())
        .filter_map(|e| Controller::of(&e.body).map(|k| (e.id, k)))
        .collect()
}

/// "N controller points removed (CC 1)" and "N controller points added
/// (CC 1)" for each kind whose points came or went, removals first.
fn changed_controllers(before: &Lane, after: &Lane) -> Vec<String> {
    let (b, a) = (controllers(before), controllers(after));
    let mut counts: BTreeMap<Controller, (usize, usize)> = BTreeMap::new();
    for (id, k) in &b {
        if !a.contains_key(id) {
            counts.entry(*k).or_default().0 += 1;
        }
    }
    for (id, k) in &a {
        if !b.contains_key(id) {
            counts.entry(*k).or_default().1 += 1;
        }
    }
    let mut parts = Vec::new();
    for (k, (removed, added)) in counts {
        let points = |n| count(n, "controller point", "controller points");
        if removed > 0 {
            parts.push(format!("{} removed ({})", points(removed), k.name()));
        }
        if added > 0 {
            parts.push(format!("{} added ({})", points(added), k.name()));
        }
    }
    parts
}

/// Whether `item` is about a sequence-level thing, which carries no owner
/// flag and so always asks (gap slice spec §12 C4): any marker item, a
/// "Marker … added" the pairing found included, and any sequence item
/// but a new sequence, which is an add (§12 C3). A destination is
/// song-wide too, and every item of one asks, a new one included (gap
/// slice Task 13; only `destinations` makes a thing that starts so), as
/// is every media item and every "The song" item (Task 15; only
/// `media_items` and `song_settings`, and the "other changes" the
/// description falls back to, make things that start so).
pub fn sequence_level(item: &ChangeItem) -> bool {
    item.thing.starts_with("Marker ")
        || (item.thing.starts_with("Sequence ") && item.change != "added")
        || item.thing.starts_with(DESTINATION_PREFIX)
        || item.thing.starts_with(MEDIA_PREFIX)
        || item.thing.starts_with(SONG_THING)
}

/// What every destination item's thing starts with.
const DESTINATION_PREFIX: &str = "Destination \"";

/// What every media item's thing starts with.
const MEDIA_PREFIX: &str = "Media \"";

/// The song's own settings' thing.
const SONG_THING: &str = "The song";

/// A media item's thing: its name before the change.
fn media_thing(name: &str) -> String {
    format!("{MEDIA_PREFIX}{}\"", shown_name(name))
}

/// The media items (gap slice Task 15) present before and after with a new
/// name ("renamed to \"Lead\""), and those gone: "removed", with the
/// regions of `before` that used it ("removed, with 2 regions"). A new
/// item is no item of its own. Every media item is song-wide.
fn media_items(before: &Document, after: &Document, out: &mut Vec<ChangeItem>) {
    for (id, old) in before.media().iter() {
        let Some(new) = after.media().get(id) else {
            let used = before
                .all_events()
                .filter(
                    |(_, e)| matches!(e.body, EventBody::AudioRegion { media, .. } if media == *id),
                )
                .count();
            let change = if used == 0 {
                "removed".to_string()
            } else {
                format!("removed, with {}", count(used, "region", "regions"))
            };
            out.push(item(media_thing(&old.name), change));
            continue;
        };
        if old.name != new.name {
            out.push(item(media_thing(&old.name), renamed(&new.name)));
        }
    }
}

/// The song info's fields as the list names them, in the sheet's order.
const SONG_INFO_WORDS: [&str; 13] = [
    "title",
    "artist",
    "album",
    "original artist",
    "composer",
    "songwriter",
    "producer",
    "arranger",
    "year",
    "genre",
    "copyright",
    "website",
    "comment",
];

fn click_mode(m: ClickMode) -> &'static str {
    match m {
        ClickMode::PlayAndRecord => "play and record",
        ClickMode::RecordOnly => "record only",
    }
}

/// The song's own settings (gap slice Task 15): "The song" / "song info
/// changed (title, artist)" naming the fields that changed, and "click on
/// → off, level −12.0 dB → −6.0 dB, mode play and record → record only"
/// naming what changed.
fn song_settings(before: &Document, after: &Document, out: &mut Vec<ChangeItem>) {
    let (old, new) = (&before.settings().info, &after.settings().info);
    let fields: Vec<&str> = old
        .fields()
        .into_iter()
        .zip(new.fields())
        .zip(SONG_INFO_WORDS)
        .filter(|((a, b), _)| a != b)
        .map(|(_, name)| name)
        .collect();
    if !fields.is_empty() {
        out.push(item(
            SONG_THING.into(),
            format!("song info changed ({})", fields.join(", ")),
        ));
    }
    let (old, new) = (before.settings().click, after.settings().click);
    let on = |v: bool| if v { "on" } else { "off" };
    let mut parts = Vec::new();
    if old.on != new.on {
        parts.push(format!("click {} → {}", on(old.on), on(new.on)));
    }
    if old.level_db != new.level_db {
        parts.push(format!(
            "{}level {} → {}",
            if parts.is_empty() { "click " } else { "" },
            db(old.level_db),
            db(new.level_db)
        ));
    }
    if old.mode != new.mode {
        parts.push(format!(
            "{}mode {} → {}",
            if parts.is_empty() { "click " } else { "" },
            click_mode(old.mode),
            click_mode(new.mode)
        ));
    }
    if !parts.is_empty() {
        out.push(item(SONG_THING.into(), parts.join(", ")));
    }
}

fn destination(name: &str) -> String {
    format!("{DESTINATION_PREFIX}{}\"", shown_name(name))
}

/// A millisecond count as the list shows it: "12", "12.5".
fn ms(v: f32) -> String {
    format!("{v}")
}

/// A MIDI mix controller as the list shows it: "none" or 0 to 127.
fn controller(v: Option<u8>) -> String {
    v.map_or_else(|| "none".into(), |v| v.to_string())
}

/// The destinations (gap slice Task 13) that are external MIDI endpoints
/// or whose MPE output changed: a new one "added"; one present before
/// and after with its return latency, MIDI mix, MPE output, or name,
/// port and channel changed. The Built-in Synth's sound is the
/// "Built-in Synth" item's ([`synth_sounds`]), and a plug-in instrument
/// comes with its strip's items. Every destination is song-wide, so no
/// item is Co-Producer's alone.
fn destinations(before: &Document, after: &Document, out: &mut Vec<ChangeItem>) {
    for (id, new) in after.instruments().iter() {
        let Some(old) = before.instruments().get(id) else {
            if new.kind.is_external() {
                out.push(item(destination(&new.name), "added".into()));
            }
            continue;
        };
        let mut parts = Vec::new();
        if old.kind.is_external()
            && new.kind.is_external()
            && (old.name != new.name || old.kind != new.kind)
        {
            parts.push("edited".to_string());
        }
        if old.return_latency_ms != new.return_latency_ms {
            parts.push(format!(
                "return latency {} ms → {} ms",
                ms(old.return_latency_ms),
                ms(new.return_latency_ms)
            ));
        }
        if old.midi_mix.volume != new.midi_mix.volume {
            parts.push(format!(
                "MIDI mix volume {} → {}",
                controller(old.midi_mix.volume),
                controller(new.midi_mix.volume)
            ));
        }
        if old.midi_mix.pan != new.midi_mix.pan {
            parts.push(format!(
                "MIDI mix pan {} → {}",
                controller(old.midi_mix.pan),
                controller(new.midi_mix.pan)
            ));
        }
        if old.midi_mix.mute != new.midi_mix.mute {
            let on = |m: bool| if m { "on" } else { "off" };
            parts.push(format!(
                "MIDI mix mute {} → {}",
                on(old.midi_mix.mute),
                on(new.midi_mix.mute)
            ));
        }
        if old.mpe != new.mpe && !new.kind.is_builtin_synth() {
            parts.push("MPE changed".into());
        }
        if !parts.is_empty() {
            out.push(item(destination(&old.name), parts.join(", ")));
        }
    }
}

fn marker(i: usize, m: &Marker) -> String {
    format!("Marker {}, {}", i + 1, shown_name(&m.name))
}

/// Ruling 5's marker items of one sequence: markers equal in tick and
/// name match first; of the rest, a pair at the same index and tick is a
/// rename, and one with the same name (the nearest index) a move, "moved
/// to <bar.beat.unit>" (gap slice Task 11); the others are deletions
/// (before's position) and additions (after's).
fn markers(before: &Sequence, after: &Sequence, out: &mut Vec<ChangeItem>) {
    let (b, a) = (&before.markers, &after.markers);
    let mut b_left = vec![true; b.len()];
    let mut a_left = vec![true; a.len()];
    for (i, m) in b.iter().enumerate() {
        let found = a
            .iter()
            .enumerate()
            .find(|(j, n)| a_left.get(*j).copied().unwrap_or(false) && *n == m);
        if let Some((j, _)) = found {
            if let (Some(x), Some(y)) = (b_left.get_mut(i), a_left.get_mut(j)) {
                *x = false;
                *y = false;
            }
        }
    }
    for (i, m) in b.iter().enumerate() {
        if !b_left.get(i).copied().unwrap_or(false) {
            continue;
        }
        let left = |j: &usize| a_left.get(*j).copied().unwrap_or(false);
        let renamed_at = a
            .get(i)
            .filter(|n| left(&i) && n.tick == m.tick)
            .map(|n| (i, renamed(&n.name)));
        // A move keeps the name; it may pass other markers (gap slice
        // Task 11), so the nearest one left of that name pairs.
        let moved = || {
            (0..a.len())
                .filter(|j| left(j) && a.get(*j).is_some_and(|n| n.name == m.name))
                .min_by_key(|j| j.abs_diff(i))
                .and_then(|j| {
                    a.get(j)
                        .map(|n| (j, format!("moved to {}", position(after, n.tick))))
                })
        };
        let Some((j, change)) = renamed_at.or_else(moved) else {
            out.push(item(marker(i, m), "deleted".into()));
            continue;
        };
        if let Some(y) = a_left.get_mut(j) {
            *y = false;
        }
        out.push(item(marker(i, m), change));
    }
    for (j, n) in a.iter().enumerate() {
        if a_left.get(j).copied().unwrap_or(false) {
            out.push(item(marker(j, n), "added".into()));
        }
    }
}

/// A position as `bar.beat.unit` in `seq`'s meter, 960 units to the beat.
fn position(seq: &Sequence, t: Tick) -> String {
    let p = seq.meter.tick_to_bbu(t, 960);
    format!("{}.{}.{}", p.bar, p.beat, p.unit)
}

/// What a sequence's loop range change says: "loop set to A to B" (the
/// new ends) or "loop range removed"; `None` when it did not change.
fn loop_change(before: &Sequence, after: &Sequence) -> Option<String> {
    if before.loop_range == after.loop_range {
        return None;
    }
    Some(match after.loop_range {
        Some(r) => format!(
            "loop set to {} to {}",
            position(after, r.start),
            position(after, r.end)
        ),
        None => "loop range removed".into(),
    })
}

fn sequence(i: usize, name: &str) -> String {
    format!("Sequence {}, {}", i + 1, shown_name(name))
}

/// A keyboard slot as the menus show it ("⇧⌘A", "3"); "none" for none.
fn key_slot(slot: Option<&crate::sequence::KeySlot>) -> String {
    let Some(slot) = slot else {
        return "none".into();
    };
    let mut s = String::new();
    for (bit, glyph) in [(2, '⌃'), (4, '⌥'), (1, '⇧'), (8, '⌘')] {
        if slot.modifiers & bit != 0 {
            s.push(glyph);
        }
    }
    if slot.key.chars().count() == 1 {
        s.push_str(&slot.key.to_uppercase());
    } else {
        s.push_str(&slot.key);
    }
    shown_name(&s)
}

/// A tempo segment's shape in plain words, with its bend when it is not
/// the plain one ("s-curve (bend 700)").
fn tempo_shape(s: SegmentShape) -> String {
    let (name, bend) = match s {
        SegmentShape::Straight => return "straight".into(),
        SegmentShape::Hold => return "hold".into(),
        SegmentShape::EaseIn { bend } => ("ease in", bend),
        SegmentShape::EaseOut { bend } => ("ease out", bend),
        SegmentShape::SCurve { bend } => ("s-curve", bend),
    };
    if bend == crate::shape::DEFAULT_BEND {
        name.into()
    } else {
        format!("{name} (bend {bend})")
    }
}

/// What a sequence's tempo and meter map changes say, each map in tick
/// order (slice s88 Task 10b; gap slice Task 11): a point at a new tick
/// is "tempo change added at <bar.beat.unit>: <bpm> BPM", one gone is
/// "tempo change at <pos> removed", and one kept whose BPM or shape
/// changed is "tempo at <pos> 120 BPM → 96 BPM" or "tempo at <pos>
/// straight → s-curve"; the meter's are "meter change added at <pos>:
/// <num>/<den>", "meter change at <pos> removed" and "meter at <pos> 4/4
/// → 3/4". Positions are in `after`'s meter, a removal's in `before`'s.
/// Any other meter difference (a key) is "meter map changed", once.
fn map_changes(before: &Sequence, after: &Sequence) -> Vec<String> {
    let mut out = Vec::new();
    if before.tempo != after.tempo {
        let old: BTreeMap<Tick, &TempoPoint> =
            before.tempo.points().iter().map(|p| (p.tick, p)).collect();
        let new: BTreeMap<Tick, &TempoPoint> =
            after.tempo.points().iter().map(|p| (p.tick, p)).collect();
        let ticks: BTreeSet<Tick> = old.keys().chain(new.keys()).copied().collect();
        for t in ticks {
            match (old.get(&t), new.get(&t)) {
                (None, Some(p)) => out.push(format!(
                    "tempo change added at {}: {} BPM",
                    position(after, t),
                    value(p.bpm.as_f64())
                )),
                (Some(_), None) => {
                    out.push(format!("tempo change at {} removed", position(before, t)));
                }
                (Some(b), Some(a)) => {
                    if b.bpm != a.bpm {
                        out.push(format!(
                            "tempo at {} {} BPM → {} BPM",
                            position(after, t),
                            value(b.bpm.as_f64()),
                            value(a.bpm.as_f64())
                        ));
                    }
                    if b.shape != a.shape {
                        out.push(format!(
                            "tempo at {} {} → {}",
                            position(after, t),
                            tempo_shape(b.shape),
                            tempo_shape(a.shape)
                        ));
                    }
                }
                (None, None) => {}
            }
        }
    }
    if before.meter != after.meter {
        let old: BTreeMap<Tick, &crate::meter::MeterEntry> =
            before.meter.entries().iter().map(|e| (e.tick, e)).collect();
        let new: BTreeMap<Tick, &crate::meter::MeterEntry> =
            after.meter.entries().iter().map(|e| (e.tick, e)).collect();
        let ticks: BTreeSet<Tick> = old.keys().chain(new.keys()).copied().collect();
        let mut other = false;
        for t in ticks {
            match (old.get(&t), new.get(&t)) {
                (None, Some(e)) => out.push(format!(
                    "meter change added at {}: {}/{}",
                    position(after, t),
                    e.meter.num,
                    e.meter.den
                )),
                (Some(_), None) => {
                    out.push(format!("meter change at {} removed", position(before, t)));
                }
                (Some(b), Some(a)) => {
                    if b.meter != a.meter {
                        out.push(format!(
                            "meter at {} {}/{} → {}/{}",
                            position(after, t),
                            b.meter.num,
                            b.meter.den,
                            a.meter.num,
                            a.meter.den
                        ));
                    }
                    other |= b.key != a.key;
                }
                (None, None) => {}
            }
        }
        if other {
            out.push("meter map changed".into());
        }
    }
    out
}

fn sequences(before: &Document, after: &Document, out: &mut Vec<ChangeItem>) {
    let pos = |d: &Document| -> BTreeMap<SeqId, usize> {
        d.sequences()
            .keys()
            .enumerate()
            .map(|(i, k)| (*k, i))
            .collect()
    };
    let (bp, ap) = (pos(before), pos(after));
    let ids: BTreeSet<SeqId> = bp.keys().chain(ap.keys()).copied().collect();
    for id in ids {
        match (before.sequence(id), after.sequence(id)) {
            (Ok(b), Err(_)) => {
                let i = bp.get(&id).copied().unwrap_or_default();
                // The references that go with it (gap slice spec H4).
                let refs = crate::rules::references_to(before, id)
                    .into_iter()
                    .filter(|e| after.locate(*e).is_err())
                    .count();
                let change = if refs == 0 {
                    "deleted".to_string()
                } else {
                    format!("deleted, with {}", count(refs, "reference", "references"))
                };
                out.push(item(sequence(i, &b.name), change));
            }
            (Err(_), Ok(a)) => {
                let i = ap.get(&id).copied().unwrap_or_default();
                out.push(item(sequence(i, &a.name), "added".into()));
            }
            (Ok(b), Ok(a)) => {
                if b.name != a.name {
                    let i = ap.get(&id).copied().unwrap_or_default();
                    out.push(item(sequence(i, &b.name), renamed(&a.name)));
                }
                if b != a {
                    tracks((before, after), b, a, out);
                    markers(b, a, out);
                    let i = ap.get(&id).copied().unwrap_or_default();
                    for change in map_changes(b, a) {
                        out.push(item(sequence(i, &b.name), change));
                    }
                    if let Some(change) = loop_change(b, a) {
                        out.push(item(sequence(i, &b.name), change));
                    }
                    // Gap slice Task 10 (L7).
                    if b.comment != a.comment {
                        out.push(item(sequence(i, &b.name), "comment changed".into()));
                    }
                    if b.keyboard_slot != a.keyboard_slot {
                        out.push(item(
                            sequence(i, &b.name),
                            format!(
                                "key slot {} → {}",
                                key_slot(b.keyboard_slot.as_ref()),
                                key_slot(a.keyboard_slot.as_ref())
                            ),
                        ));
                    }
                }
            }
            (Err(_), Err(_)) => {}
        }
    }
}

/// Strips in display order: master first, then the display order, then
/// any other (none in a valid document).
fn strip_order(d: &Document) -> Vec<StripId> {
    let m = d.mixer();
    let mut ids = vec![m.master()];
    ids.extend(m.order().iter().copied());
    for id in m.strips().keys() {
        if !ids.contains(id) {
            ids.push(*id);
        }
    }
    ids
}

fn strip(name: &str) -> String {
    format!("Strip {}", shown_name(name))
}

/// A strip colour as the list says it (plan 8b Ruling 3).
fn colour(c: Option<Swatch>) -> &'static str {
    match c {
        None => "none",
        Some(Swatch::Red) => "red",
        Some(Swatch::Orange) => "orange",
        Some(Swatch::Yellow) => "yellow",
        Some(Swatch::Green) => "green",
        Some(Swatch::Teal) => "teal",
        Some(Swatch::Blue) => "blue",
        Some(Swatch::Purple) => "purple",
        Some(Swatch::Pink) => "pink",
    }
}

fn strips(
    before: &Document,
    after: &Document,
    automation: &mut BTreeMap<Owner, (Vec<String>, bool)>,
    params: ParamLookup,
    out: &mut Vec<ChangeItem>,
) {
    let (b, a) = (before.mixer().strips(), after.mixer().strips());
    for id in strip_order(before) {
        if let (Some(s), None) = (b.get(&id), a.get(&id)) {
            out.push(item_of(strip(&s.name), "deleted".into(), s.co_producer));
        }
    }
    for id in strip_order(after) {
        let Some(s) = a.get(&id) else { continue };
        let Some(old) = b.get(&id) else {
            out.push(item(strip(&s.name), "added".into()));
            continue;
        };
        if old.name != s.name {
            out.push(item_of(strip(&old.name), renamed(&s.name), old.co_producer));
        }
        if old.colour != s.colour {
            out.push(item_of(
                strip(&old.name),
                format!("colour {} → {}", colour(old.colour), colour(s.colour)),
                old.co_producer,
            ));
        }
        let mut parts = mixer_parts(before, after, old, s, params);
        parts.extend(vca_parts(before, after, old, s));
        let (auto, theirs) = automation.remove(&Owner::Strip(id)).unwrap_or_default();
        parts.extend(auto);
        let parts = capped(parts);
        if !parts.is_empty() {
            let ours = old.co_producer && !theirs;
            out.push(item_of(strip(&old.name), parts.join(", "), ours));
        }
    }
}

/// What the VCAs do to a strip present before (`old`) and after (`new`)
/// (groups-vcas-transport Task 7): `heard <a> → <b>` when the level it is
/// heard at changed while its own fader did not, and `muted by a VCA` or
/// `no longer muted by a VCA`.
fn vca_parts(before: &Document, after: &Document, old: &Strip, new: &Strip) -> Vec<String> {
    let mut parts = Vec::new();
    let heard = |d: &Document, s: &Strip| heard_db(s.gain_db, vca_offset_db(d.mixer(), s.id));
    let (was, now) = (heard(before, old), heard(after, new));
    if old.gain_db == new.gain_db && was != now {
        parts.push(format!("heard {} → {}", db(was), db(now)));
    }
    let (m0, m1) = (
        vca_muted(before.mixer(), old.id),
        vca_muted(after.mixer(), new.id),
    );
    if m0 != m1 {
        parts.push(
            if m1 {
                "muted by a VCA"
            } else {
                "no longer muted by a VCA"
            }
            .into(),
        );
    }
    parts
}

/// Whether every one of `members` is a strip of `doc` marked Co-Producer's.
fn all_ours(doc: &Document, members: &im::Vector<StripId>) -> bool {
    members
        .iter()
        .all(|id| doc.mixer().strip(*id).is_ok_and(|s| s.co_producer))
}

/// `<strip> <added>` for each of `new` not in `old`, then `<strip>
/// <removed>` for each of `old` not in `new`, each in its list's order;
/// strips named as the strip items name them, by the name before.
fn member_parts(
    before: &Document,
    after: &Document,
    (old, new): (&im::Vector<StripId>, &im::Vector<StripId>),
    (added, removed): (&str, &str),
    parts: &mut Vec<String>,
) {
    for id in new.iter().filter(|id| !old.contains(id)) {
        parts.push(format!("{} {added}", either_name(before, after, *id)));
    }
    for id in old.iter().filter(|id| !new.contains(id)) {
        parts.push(format!("{} {removed}", either_name(before, after, *id)));
    }
}

/// "renamed <old> → <new>" and "colour <old> → <new>" of a group or VCA.
fn name_parts((n0, n1): (&str, &str), (c0, c1): (Swatch, Swatch), parts: &mut Vec<String>) {
    if n0 != n1 {
        parts.push(format!("renamed {} → {}", shown_name(n0), shown_name(n1)));
    }
    if c0 != c1 {
        parts.push(format!(
            "colour {} → {}",
            colour(Some(c0)),
            colour(Some(c1))
        ));
    }
}

/// An automation mode as the strip's menu titles it.
fn mode(m: AutomationMode) -> &'static str {
    match m {
        AutomationMode::Off => "Off",
        AutomationMode::Read => "Read",
        AutomationMode::Touch => "Touch",
        AutomationMode::Latch => "Latch",
        AutomationMode::Write => "Write",
        AutomationMode::Trim => "Trim",
    }
}

/// The "Group <name>" items, by group ID (groups-vcas-transport Task 7):
/// `added`, `deleted`, `renamed`, `colour`, `<strip> added`, `<strip>
/// removed`, `mute link on`/`off` and `solo link on`/`off`. A group is
/// Co-Producer's only when, before and after, it carries Co-Producer's
/// mark and every member is a strip marked Co-Producer's (Ruling 10;
/// owner, 2026-11-19): the composer's group asks, even an empty one.
fn groups(before: &Document, after: &Document, out: &mut Vec<ChangeItem>) {
    let (b, a) = (before.mixer().groups(), after.mixer().groups());
    let ids: BTreeSet<_> = b.keys().chain(a.keys()).copied().collect();
    let none = im::Vector::new();
    for id in ids {
        let (old, new) = (b.get(&id), a.get(&id));
        let (Some(named), true) = (old.or(new), old != new) else {
            continue;
        };
        let mut parts = Vec::new();
        match (old, new) {
            (None, Some(g)) => {
                parts.push("added".to_string());
                member_parts(
                    before,
                    after,
                    (&none, &g.members),
                    ("added", "removed"),
                    &mut parts,
                );
            }
            (Some(_), None) => parts.push("deleted".to_string()),
            (Some(o), Some(g)) => {
                name_parts((&o.name, &g.name), (o.colour, g.colour), &mut parts);
                member_parts(
                    before,
                    after,
                    (&o.members, &g.members),
                    ("added", "removed"),
                    &mut parts,
                );
                for (link, was, now) in [
                    ("mute", o.link_mute, g.link_mute),
                    ("solo", o.link_solo, g.link_solo),
                ] {
                    if was != now {
                        parts.push(format!("{link} link {}", if now { "on" } else { "off" }));
                    }
                }
            }
            (None, None) => {}
        }
        let parts = capped(parts);
        if parts.is_empty() {
            continue;
        }
        let ours = old.is_none_or(|g| g.co_producer && all_ours(before, &g.members))
            && new.is_none_or(|g| g.co_producer && all_ours(after, &g.members));
        out.push(item_of(
            format!("Group {}", shown_name(&named.name)),
            parts.join(", "),
            ours,
        ));
    }
}

/// The points of `doc` that play on VCA `vca`'s fader: their count, the
/// first and last tick, and whether any is on a track not Co-Producer's.
fn vca_points(doc: &Document, vca: VcaId) -> Option<(usize, SeqId, Tick, Tick, bool)> {
    let points = automation_points(doc);
    let mut found: Option<(usize, SeqId, Tick, Tick, bool)> = None;
    for ((target, seq), ps) in &points {
        if *target != AutomationTarget::VcaFader(vca) {
            continue;
        }
        for (t, _, ours, _) in ps.values() {
            let f = found.get_or_insert((0, *seq, *t, *t, false));
            f.0 += 1;
            f.2 = f.2.min(*t);
            f.3 = f.3.max(*t);
            f.4 |= !ours;
        }
    }
    found
}

/// The "VCA <name>" items, by VCA ID (groups-vcas-transport Task 7):
/// `added`, `deleted`, `renamed`, `colour`, `level <a> → <b>`,
/// `muted`/`unmuted`, `soloed`/`unsoloed`, `mode <a> → <b>`, `<strip>
/// assigned`, `<strip> unassigned`, then its fader automation's parts. A
/// deleted VCA's automation stops playing, so its item says so. A VCA is
/// Co-Producer's as a group is ([`groups`]), and not when the change takes
/// away or changes points on a track not Co-Producer's.
fn vcas(
    before: &Document,
    after: &Document,
    automation: &mut BTreeMap<Owner, (Vec<String>, bool)>,
    out: &mut Vec<ChangeItem>,
) {
    let (b, a) = (before.mixer().vcas(), after.mixer().vcas());
    let ids: BTreeSet<_> = b.keys().chain(a.keys()).copied().collect();
    let none = im::Vector::new();
    for id in ids {
        let (old, new) = (b.get(&id), a.get(&id));
        let Some(named) = old.or(new) else { continue };
        let (auto, mut theirs) = automation.remove(&Owner::Vca(id)).unwrap_or_default();
        let mut parts = Vec::new();
        match (old, new) {
            (None, Some(v)) => {
                parts.push("added".to_string());
                member_parts(
                    before,
                    after,
                    (&none, &v.members),
                    ("assigned", "unassigned"),
                    &mut parts,
                );
            }
            (Some(_), None) => {
                parts.push("deleted".to_string());
                if let Some((n, seq, lo, hi, any_theirs)) = vca_points(before, id) {
                    parts.push(format!(
                        "fader automation no longer plays ({}, bars {}–{})",
                        count(n, "point", "points"),
                        bar_of(before, seq, lo),
                        bar_of(before, seq, hi)
                    ));
                    theirs |= any_theirs;
                }
            }
            (Some(o), Some(v)) => {
                name_parts((&o.name, &v.name), (o.colour, v.colour), &mut parts);
                if o.gain_db != v.gain_db {
                    parts.push(format!("level {} → {}", db(o.gain_db), db(v.gain_db)));
                }
                if o.mute != v.mute {
                    parts.push(if v.mute { "muted" } else { "unmuted" }.into());
                }
                if o.solo != v.solo {
                    parts.push(if v.solo { "soloed" } else { "unsoloed" }.into());
                }
                if o.automation != v.automation {
                    parts.push(format!(
                        "mode {} → {}",
                        mode(o.automation),
                        mode(v.automation)
                    ));
                }
                member_parts(
                    before,
                    after,
                    (&o.members, &v.members),
                    ("assigned", "unassigned"),
                    &mut parts,
                );
            }
            (None, None) => {}
        }
        parts.extend(auto);
        let parts = capped(parts);
        if parts.is_empty() {
            continue;
        }
        let ours = !theirs
            && old.is_none_or(|v| v.co_producer && all_ours(before, &v.members))
            && new.is_none_or(|v| v.co_producer && all_ours(after, &v.members));
        out.push(item_of(
            crate::groups::vca_label(&shown_name(&named.name)),
            parts.join(", "),
            ours,
        ));
    }
}

/// A Built-in Synth's sound by its title (plan release-fixes Scope 1:
/// a General MIDI program and channel, with no bank), as its window names
/// it; "another sound" for any other patch.
fn synth_sound(d: &crate::document::Destination) -> &'static str {
    let DestKind::MidiEndpoint { channel, .. } = &d.kind else {
        return "another sound";
    };
    let program = match d.default_patch {
        Some(p) if p.bank.is_some() => return "another sound",
        p => p.map_or(0, |p| p.program),
    };
    match (program, *channel) {
        (0, 0) => "Piano",
        (33, 0) => "Bass",
        (89, 0) => "Pad",
        (80, 0) => "Lead",
        (0, 9) => "Drums",
        _ => "another sound",
    }
}

/// "Built-in Synth" / "sound Piano → Pad" for each Built-in Synth whose
/// sound changed (plan 8e Task 6b). Every track that plays it changes, so
/// it is never Co-Producer's alone.
fn synth_sounds(before: &Document, after: &Document, out: &mut Vec<ChangeItem>) {
    for (id, old) in before.instruments().iter() {
        let Some(new) = after.instruments().get(id) else {
            continue;
        };
        if !(old.kind.is_builtin_synth() && new.kind.is_builtin_synth()) {
            continue;
        }
        let (was, now) = (synth_sound(old), synth_sound(new));
        if was != now {
            out.push(item(
                "Built-in Synth".into(),
                format!("sound {was} → {now}"),
            ));
        }
    }
}

/// Name and current value of a running plug-in's parameter, if known.
pub type ParamLookup<'a> = &'a dyn Fn(PluginInstanceId, ParamId) -> Option<(String, f64)>;

/// The most parts one mixer item lists before "and N more changes"
/// (plan 8d Ruling 4).
pub const MAX_PARTS: usize = 12;

/// The strip an instrument's own slot belongs to: its destination's
/// `Instrument` strip with output 0.
pub fn instrument_strip(doc: &Document, slot: PluginInstanceId) -> Option<StripId> {
    let dest = doc
        .instruments()
        .values()
        .find(|d| matches!(&d.kind, DestKind::PluginInstrument { slot: s } if s.id == slot))?;
    doc.mixer().find_kind(StripKind::Instrument(dest.id))
}

/// A plug-in instrument destination's own slot.
fn own_slot(doc: &Document, dest: DestId) -> Option<&PluginSlot> {
    match &doc.instruments().get(&dest)?.kind {
        DestKind::PluginInstrument { slot } => Some(slot),
        DestKind::MidiEndpoint { .. } => None,
    }
}

/// `parts`, cut to [`MAX_PARTS`] plus "and N more changes".
fn capped(mut parts: Vec<String>) -> Vec<String> {
    if parts.len() > MAX_PARTS {
        let more = parts.len() - MAX_PARTS;
        parts.truncate(MAX_PARTS);
        parts.push(format!(
            "and {}",
            count(more, "more change", "more changes")
        ));
    }
    parts
}

/// `text` with U+2212 for a minus, unless it shows as zero.
fn signed(negative: bool, text: String) -> String {
    if negative && text.chars().any(|c| c.is_ascii_digit() && c != '0') {
        format!("−{text}")
    } else {
        text
    }
}

/// A level: one decimal, "−∞ dB" at the floor.
fn db(v: f64) -> String {
    if v <= GAIN_FLOOR_DB {
        return "−∞ dB".into();
    }
    format!("{} dB", signed(v < 0.0, format!("{:.1}", v.abs())))
}

/// A pan: "centre", "30% left" or "30% right".
fn pan(p: f64) -> String {
    let n = (p * 100.0).round() as i64;
    match n {
        0 => "centre".into(),
        n if n < 0 => format!("{}% left", n.unsigned_abs()),
        n => format!("{n}% right"),
    }
}

/// A parameter value: at most 3 decimals, trailing zeros dropped.
fn value(v: f64) -> String {
    if !v.is_finite() || v.abs() >= 1e12 {
        return format!("{v:.3e}");
    }
    let s = format!("{:.3}", v.abs());
    let s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    signed(v < 0.0, s)
}

/// A strip's name as `doc` has it.
fn strip_name(doc: &Document, id: StripId) -> String {
    match doc.mixer().strip(id) {
        Ok(s) => shown_name(&s.name),
        Err(_) => format!("strip {id}"),
    }
}

fn output_name(doc: &Document, o: Output) -> String {
    match o {
        Output::Master => strip_name(doc, doc.mixer().master()),
        Output::Bus(id) => strip_name(doc, id),
    }
}

/// A strip named as `before` has it, else as `after` does.
fn either_name(before: &Document, after: &Document, id: StripId) -> String {
    if before.mixer().strip(id).is_ok() {
        strip_name(before, id)
    } else {
        strip_name(after, id)
    }
}

fn sidechain_name(doc: &Document, s: Option<StripId>) -> String {
    s.map_or_else(|| "none".into(), |id| strip_name(doc, id))
}

/// Ruling 4's parts for a strip present before (`old`) and after (`new`).
fn mixer_parts(
    before: &Document,
    after: &Document,
    old: &Strip,
    new: &Strip,
    params: ParamLookup,
) -> Vec<String> {
    let mut parts = Vec::new();
    if old.gain_db != new.gain_db {
        parts.push(format!("volume {} → {}", db(old.gain_db), db(new.gain_db)));
    }
    if old.pan != new.pan {
        parts.push(format!("pan {} → {}", pan(old.pan), pan(new.pan)));
    }
    if old.mute != new.mute {
        parts.push(if new.mute { "muted" } else { "unmuted" }.into());
    }
    if old.solo != new.solo {
        parts.push(if new.solo { "soloed" } else { "unsoloed" }.into());
    }
    if old.automation != new.automation {
        parts.push(format!(
            "automation mode {} → {}",
            mode(old.automation),
            mode(new.automation)
        ));
    }
    if old.output != new.output {
        parts.push(format!(
            "output {} → {}",
            output_name(before, old.output),
            output_name(after, new.output)
        ));
    }
    sends(before, after, old, new, &mut parts);
    eq(before, after, old, new, &mut parts);
    inserts(before, after, old, new, &mut parts);
    // The instrument's own slot (`mixer.set_bypass` reaches it too).
    let own = match (old.kind, new.kind) {
        (StripKind::Instrument(d0), StripKind::Instrument(d1)) => {
            match (own_slot(before, d0), own_slot(after, d1)) {
                (Some(a), Some(b)) if a.id == b.id => Some((a, b)),
                _ => None,
            }
        }
        _ => None,
    };
    if let Some((a, b)) = own {
        let label = format!("instrument {}", shown_name(&a.plugin.name));
        slot_parts(before, after, &label, a, b, &mut parts);
    }
    // Parameters, in signal order: the instrument's own slot, the EQ,
    // then the inserts.
    if let Some((a, b)) = own {
        param_parts(a, b, params, &mut parts);
    }
    let old_slots: BTreeMap<PluginInstanceId, &PluginSlot> =
        old.chain().map(|p| (p.id, p)).collect();
    for b in new.chain() {
        if let Some(a) = old_slots.get(&b.id) {
            param_parts(a, b, params, &mut parts);
        }
    }
    parts
}

/// Sends, matched by target and then by order among sends to it.
fn sends(before: &Document, after: &Document, old: &Strip, new: &Strip, parts: &mut Vec<String>) {
    let group = |s: &Strip| {
        let mut m: BTreeMap<StripId, Vec<AuxSend>> = BTreeMap::new();
        for x in &s.sends {
            m.entry(x.target).or_default().push(*x);
        }
        m
    };
    let (b, a) = (group(old), group(new));
    let mut seen = BTreeSet::new();
    let targets: Vec<StripId> = old
        .sends
        .iter()
        .chain(new.sends.iter())
        .map(|x| x.target)
        .filter(|t| seen.insert(*t))
        .collect();
    let none = Vec::new();
    for t in targets {
        let name = format!("send to {}", either_name(before, after, t));
        let (bs, as_) = (b.get(&t).unwrap_or(&none), a.get(&t).unwrap_or(&none));
        for k in 0..bs.len().max(as_.len()) {
            match (bs.get(k), as_.get(k)) {
                (Some(x), Some(y)) => {
                    let mut what = Vec::new();
                    if x.level_db != y.level_db {
                        what.push(format!("{} → {}", db(x.level_db), db(y.level_db)));
                    }
                    if x.pre_fader != y.pre_fader {
                        what.push(
                            if y.pre_fader {
                                "now pre-fader"
                            } else {
                                "now post-fader"
                            }
                            .into(),
                        );
                    }
                    if x.enabled != y.enabled {
                        what.push(if y.enabled { "on" } else { "off" }.into());
                    }
                    if !what.is_empty() {
                        parts.push(format!("{name} {}", what.join(", ")));
                    }
                }
                (Some(_), None) => parts.push(format!("{name} deleted")),
                (None, Some(y)) => parts.push(format!(
                    "{name} added ({}, {}{})",
                    db(y.level_db),
                    if y.pre_fader {
                        "pre-fader"
                    } else {
                        "post-fader"
                    },
                    if y.enabled { "" } else { ", off" }
                )),
                (None, None) => {}
            }
        }
    }
}

/// Bypass, sidechain and looper parts of a slot present before and after.
fn slot_parts(
    before: &Document,
    after: &Document,
    label: &str,
    a: &PluginSlot,
    b: &PluginSlot,
    parts: &mut Vec<String>,
) {
    if a.bypass != b.bypass {
        let what = if b.bypass {
            "bypassed"
        } else {
            "turned back on"
        };
        parts.push(format!("{label} {what}"));
    }
    if a.sidechain != b.sidechain {
        parts.push(format!(
            "{label} sidechain {} → {}",
            sidechain_name(before, a.sidechain),
            sidechain_name(after, b.sidechain)
        ));
    }
    loop_parts(before, after, label, a, b, parts);
}

/// What changed in a looper: its loops, then its options.
fn loop_parts(
    before: &Document,
    after: &Document,
    label: &str,
    a: &PluginSlot,
    b: &PluginSlot,
    parts: &mut Vec<String>,
) {
    if a.looper == b.looper {
        return;
    }
    // Without loops it is as a new looper.
    let new = LoopSet::new(SeqId(0));
    let (old, set) = (
        a.looper.as_deref().unwrap_or(&new),
        b.looper.as_deref().unwrap_or(&new),
    );
    let mut say = |what: String| parts.push(format!("{label} {what}"));
    for (i, (o, n)) in old.loops.iter().zip(&set.loops).enumerate() {
        let name = format!("Loop {}", i + 1);
        if n.layers.is_empty() && !o.layers.is_empty() {
            say(format!("{name} cleared"));
        } else if o.shown != n.shown {
            say(format!("{name} layers {} → {}", o.shown, n.shown));
        } else if o.layers != n.layers {
            say(format!("{name} recorded again"));
        }
        if (o.unit, o.count) != (n.unit, n.count) {
            say(format!("{name} length {} → {}", length(o), length(n)));
        }
        if o.level_db != n.level_db {
            let (from, to) = (db(o.level_db.into()), db(n.level_db.into()));
            say(format!("{name} level {from} → {to}"));
        }
        if o.output != n.output {
            let (from, to) = (loop_output(before, o.output), loop_output(after, n.output));
            say(format!("{name} output {from} → {to}"));
        }
        // A cleared loop has neither.
        if n.layers.is_empty() && !o.layers.is_empty() {
            continue;
        }
        if o.reverse != n.reverse {
            let how = if n.reverse { "backward" } else { "forward" };
            say(format!("{name} plays {how}"));
        }
        if o.half != n.half {
            let speed = if n.half { "half" } else { "full" };
            say(format!("{name} plays at {speed} speed"));
        }
    }
    let on = |on: bool| if on { "on" } else { "off" };
    if old.take_turns != set.take_turns {
        say(format!("Take Turns {}", on(set.take_turns)));
    }
    if old.stop_at != set.stop_at {
        let at = |at| match at {
            LoopStopAt::Now => "Now",
            LoopStopAt::LoopEnd => "Loop End",
            LoopStopAt::Fade => "Fade",
        };
        say(format!("Stop At {} → {}", at(old.stop_at), at(set.stop_at)));
    }
    if old.with_song != set.with_song {
        say(format!("With Song {}", on(set.with_song)));
    }
}

fn loop_output(doc: &Document, o: Option<Output>) -> String {
    o.map_or_else(|| "This channel".into(), |o| output_name(doc, o))
}

/// A loop's length setting: "Auto", "1 bar", "6 beats" or "Free".
fn length(l: &LoopRow) -> String {
    let unit = match l.unit {
        LoopUnit::Free => return "Free".into(),
        LoopUnit::Bars => "bar",
        LoopUnit::Beats => "beat",
    };
    match l.count {
        0 => format!("Auto ({unit}s)"),
        1 => format!("1 {unit}"),
        n => format!("{n} {unit}s"),
    }
}

fn eq(before: &Document, after: &Document, old: &Strip, new: &Strip, parts: &mut Vec<String>) {
    match (&old.eq, &new.eq) {
        (None, Some(e)) => parts.push(format!("EQ {} added", shown_name(&e.plugin.name))),
        (Some(e), None) => parts.push(format!("EQ {} deleted", shown_name(&e.plugin.name))),
        (Some(a), Some(b)) if a.id != b.id => parts.push(format!(
            "EQ {} → {}",
            shown_name(&a.plugin.name),
            shown_name(&b.plugin.name)
        )),
        (Some(a), Some(b)) => {
            let label = format!("EQ {}", shown_name(&a.plugin.name));
            slot_parts(before, after, &label, a, b, parts);
        }
        (None, None) => {}
    }
}

/// Which of `seq` (distinct numbers) stay put: one longest increasing
/// run, so the fewest slots read as moved.
fn kept(seq: &[usize]) -> Vec<bool> {
    let mut tails: Vec<usize> = Vec::new();
    let mut prev: Vec<Option<usize>> = vec![None; seq.len()];
    for (i, v) in seq.iter().enumerate() {
        let k = tails.partition_point(|t| seq.get(*t).is_some_and(|x| x < v));
        if let (Some(p), Some(t)) = (prev.get_mut(i), k.checked_sub(1)) {
            *p = tails.get(t).copied();
        }
        match tails.get_mut(k) {
            Some(t) => *t = i,
            None => tails.push(i),
        }
    }
    let mut keep = vec![false; seq.len()];
    let mut cur = tails.last().copied();
    while let Some(i) = cur {
        if let Some(k) = keep.get_mut(i) {
            *k = true;
        }
        cur = prev.get(i).copied().flatten();
    }
    keep
}

/// Inserts, matched by slot ID: added, deleted, moved (among the slots
/// present before and after), then bypass and sidechain.
fn inserts(before: &Document, after: &Document, old: &Strip, new: &Strip, parts: &mut Vec<String>) {
    let pos = |s: &Strip| -> BTreeMap<PluginInstanceId, usize> {
        s.inserts
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id, i))
            .collect()
    };
    let (bp, ap) = (pos(old), pos(new));
    let label = |p: &PluginSlot| format!("insert {}", shown_name(&p.plugin.name));
    for (j, p) in new.inserts.iter().enumerate() {
        if !bp.contains_key(&p.id) {
            parts.push(format!("{} added at {}", label(p), j + 1));
        }
    }
    for p in &old.inserts {
        if !ap.contains_key(&p.id) {
            parts.push(format!("{} deleted", label(p)));
        }
    }
    // (before position, after position, before slot, after slot) of the
    // slots in both, in after's order.
    let both: Vec<(usize, usize, &PluginSlot, &PluginSlot)> = new
        .inserts
        .iter()
        .enumerate()
        .filter_map(|(j, b)| {
            let i = *bp.get(&b.id)?;
            Some((i, j, old.inserts.get(i)?, b))
        })
        .collect();
    let order: Vec<usize> = both.iter().map(|x| x.0).collect();
    for ((i, j, a, _), stays) in both.iter().zip(kept(&order)) {
        if !stays {
            parts.push(format!("{} moved {} → {}", label(a), i + 1, j + 1));
        }
    }
    for (_, _, a, b) in &both {
        slot_parts(before, after, &label(a), a, b, parts);
    }
}

/// `Strip Bass` / `insert Compressor settings changed` for each plug-in
/// whose saved settings differ. Only for a step with nothing else to say:
/// the song also stores what a plug-in holds without a step (a save does),
/// which is no change of the sound.
fn plugin_settings(before: &Document, after: &Document, out: &mut Vec<ChangeItem>) {
    for id in strip_order(after) {
        let strips = (before.mixer().strips(), after.mixer().strips());
        let (Some(old), Some(new)) = (strips.0.get(&id), strips.1.get(&id)) else {
            continue;
        };
        let own = |doc: &Document, s: &Strip| match s.kind {
            StripKind::Instrument(d) => own_slot(doc, d).cloned(),
            _ => None,
        };
        let changed = |a: Option<&PluginSlot>, b: Option<&PluginSlot>| match (a, b) {
            (Some(a), Some(b)) => a.id == b.id && a.state != b.state,
            _ => false,
        };
        let mut parts = Vec::new();
        let (a, b) = (own(before, old), own(after, new));
        if changed(a.as_ref(), b.as_ref()) {
            parts.extend(b.map(|p| format!("instrument {}", shown_name(&p.plugin.name))));
        }
        if changed(old.eq.as_ref(), new.eq.as_ref()) {
            parts.extend(
                new.eq
                    .as_ref()
                    .map(|p| format!("EQ {}", shown_name(&p.plugin.name))),
            );
        }
        for p in &new.inserts {
            if changed(old.inserts.iter().find(|o| o.id == p.id), Some(p)) {
                parts.push(format!("insert {}", shown_name(&p.plugin.name)));
            }
        }
        let parts = capped(parts.into_iter().map(|p| p + " settings changed").collect());
        if !parts.is_empty() {
            out.push(item_of(strip(&old.name), parts.join(", "), old.co_producer));
        }
    }
}

/// What loading the user's preset `name` into `slot` is, on the sheet and
/// in the notes: `Compressor on Bass` / `load your preset "Bass"`.
pub fn preset_load_item(doc: &Document, slot: PluginInstanceId, name: &str) -> ChangeItem {
    let plugin = doc.plugin_slot(slot).map(|s| shown_name(&s.plugin.name));
    let plugin = plugin.unwrap_or_default();
    let mut slots = doc.mixer().slots();
    let on = slots.find(|(_, p)| p.id == slot).map(|(s, _)| s);
    let on = on
        .or_else(|| instrument_strip(doc, slot))
        .and_then(|s| doc.mixer().strip(s).ok());
    let change = format!("load your preset \"{}\"", shown_name(name));
    match on {
        Some(s) => {
            let thing = format!("{plugin} on {}", shown_name(&s.name));
            item_of(thing, change, s.co_producer)
        }
        None => item(plugin, change),
    }
}

/// One part per overlay value of `b` that differs from `a`'s.
fn param_parts(a: &PluginSlot, b: &PluginSlot, params: ParamLookup, parts: &mut Vec<String>) {
    let slot = shown_name(&b.plugin.name);
    for (id, v) in b.params.iter() {
        let was = a.params.get(id).copied();
        if was == Some(*v) {
            continue;
        }
        let known = params(b.id, *id);
        let name = known
            .as_ref()
            .map_or_else(|| format!("parameter {}", id.0), |(n, _)| shown_name(n));
        match was.or(known.map(|(_, x)| x)) {
            Some(o) => parts.push(format!("{slot} {name} {} → {}", value(o), value(*v))),
            None => parts.push(format!("{slot} {name} set to {}", value(*v))),
        }
    }
}

/// The 1-based bar a tick falls in, from `seq`'s meter: bar 1 for a
/// tick before it, or a sequence `doc` does not have.
pub fn bar_of(doc: &Document, seq: SeqId, tick: Tick) -> u32 {
    let Ok(s) = doc.sequence(seq) else { return 1 };
    u32::try_from(s.meter.tick_to_bbu(tick, 1).bar)
        .unwrap_or(1)
        .max(1)
}

/// What an automation part joins: a strip's item, or a VCA's
/// (groups-vcas-transport Task 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Owner {
    Strip(StripId),
    Vca(VcaId),
}

/// Every automation point of `doc`, by target and sequence, then by ID:
/// its tick and value, and whether its lane is Co-Producer's. Points of
/// every take of every lane count.
type Points = BTreeMap<(AutomationTarget, SeqId), BTreeMap<EventId, Point>>;

/// One point: tick, value, its lane's Co-Producer mark, and the shape of
/// the segment after it.
type Point = (Tick, f64, bool, SegmentShape);

fn automation_points(doc: &Document) -> Points {
    let mut out: Points = BTreeMap::new();
    for (id, seq) in doc.sequences() {
        for (lane, e) in seq
            .lanes
            .iter()
            .flat_map(|l| l.takes.iter().map(move |t| (l, t)))
            .flat_map(|(l, t)| t.events.values().map(move |e| (l, e)))
        {
            if let EventBody::Automation {
                target,
                value,
                shape,
            } = e.body
            {
                out.entry((target, *id))
                    .or_default()
                    .insert(e.id, (e.tick, value, lane.co_producer, shape));
            }
        }
    }
    out
}

/// What a target's automation part calls it (plan 8e Ruling 4): `fader`,
/// `pan`, `mute`, `solo`, `send to <bus>` or `<slot name> <param name>`;
/// `None` for a target no strip shows.
fn automation_label(
    before: &Document,
    after: &Document,
    target: AutomationTarget,
    params: ParamLookup,
) -> Option<String> {
    Some(match target {
        AutomationTarget::StripFader(_) => "fader".into(),
        AutomationTarget::StripPan(_) => "pan".into(),
        AutomationTarget::StripMute(_) => "mute".into(),
        AutomationTarget::StripSolo(_) => "solo".into(),
        AutomationTarget::SendLevel(s, i) => {
            let send_to = |d: &Document| {
                d.mixer()
                    .strip(s)
                    .ok()
                    .and_then(|x| x.sends.get(usize::from(i.0)))
                    .map(|x| x.target)
            };
            match send_to(after).or_else(|| send_to(before)) {
                Some(t) => format!("send to {}", either_name(before, after, t)),
                None => format!("send {}", u32::from(i.0) + 1),
            }
        }
        AutomationTarget::PluginParam(p, id) => {
            let slot = after.plugin_slot(p).or_else(|| before.plugin_slot(p))?;
            let name = params(p, id)
                .map_or_else(|| format!("parameter {}", id.0), |(n, _)| shown_name(&n));
            format!("{} {name}", shown_name(&slot.plugin.name))
        }
        // A VCA's fader joins its VCA's item.
        AutomationTarget::VcaFader(_) => "fader".into(),
        AutomationTarget::VelocityScale(_) => return None,
    })
}

/// Ruling 4's automation parts, by the strip (or VCA) whose item they join: for
/// each target and sequence whose points differ, `<label> automation <n>
/// points → <m> points, bars <a>–<b>` (or `<label> automation cleared,
/// bars <a>–<b>` when none are left), over the ticks from the first to
/// the last point that went, came or changed. With each strip's parts,
/// whether they take away or change a point of a track that is not
/// Co-Producer's (8e Task 2 fix round 1): then the item needs a yes.
fn automation_parts(
    before: &Document,
    after: &Document,
    params: ParamLookup,
) -> BTreeMap<Owner, (Vec<String>, bool)> {
    let (b, a) = (automation_points(before), automation_points(after));
    let keys: BTreeSet<(AutomationTarget, SeqId)> = b.keys().chain(a.keys()).copied().collect();
    let none = BTreeMap::new();
    let mut out: BTreeMap<Owner, (Vec<String>, bool)> = BTreeMap::new();
    for key in keys {
        let (target, seq) = key;
        let (old, new) = (b.get(&key).unwrap_or(&none), a.get(&key).unwrap_or(&none));
        // The points of `x` that `y` does not have at the same tick
        // and value.
        let differ = |x: &BTreeMap<EventId, Point>, y: &BTreeMap<EventId, Point>| {
            x.iter()
                .filter(|(id, (t, v, _, s))| {
                    y.get(id)
                        .is_none_or(|(t1, v1, _, s1)| (t, v, s) != (t1, v1, s1))
                })
                .map(|(_, p)| *p)
                .collect::<Vec<Point>>()
        };
        let gone = differ(old, new);
        let theirs = gone.iter().any(|(_, _, ours, _)| !ours);
        let mut changed: Vec<Tick> = gone.iter().map(|p| p.0).collect();
        changed.extend(differ(new, old).iter().map(|p| p.0));
        let (Some(lo), Some(hi)) = (changed.iter().min().copied(), changed.iter().max().copied())
        else {
            continue;
        };
        let owner = match target {
            AutomationTarget::VcaFader(v) => Owner::Vca(v),
            _ => match strip_of(after, target).or_else(|| strip_of(before, target)) {
                Some(strip) => Owner::Strip(strip),
                None => continue,
            },
        };
        let Some(label) = automation_label(before, after, target, params) else {
            continue;
        };
        let within = |m: &BTreeMap<EventId, Point>| {
            m.values()
                .filter(|(t, _, _, _)| (lo..=hi).contains(t))
                .count()
        };
        // Only curve shapes changed: the same points, bent differently.
        let moved = |x: &BTreeMap<EventId, Point>, y: &BTreeMap<EventId, Point>| {
            x.iter()
                .any(|(id, (t, v, _, _))| y.get(id).is_none_or(|(t1, v1, _, _)| (t, v) != (t1, v1)))
        };
        let shapes_only = !moved(old, new) && !moved(new, old);
        let (n, m) = (within(old), within(new));
        let doc = if after.sequence(seq).is_ok() {
            after
        } else {
            before
        };
        let bars = format!("bars {}–{}", bar_of(doc, seq, lo), bar_of(doc, seq, hi));
        let part = if shapes_only {
            format!("{label} automation curve shape changed, {bars}")
        } else if m == 0 {
            format!("{label} automation cleared, {bars}")
        } else {
            format!(
                "{label} automation {} → {}, {bars}",
                count(n, "point", "points"),
                count(m, "point", "points")
            )
        };
        let entry = out.entry(owner).or_default();
        entry.0.push(part);
        entry.1 |= theirs;
    }
    out
}

/// Plain items for what differs from `before` to `after` (Ruling 6): by
/// sequence then track order, then strips; `[]` when they are equal, and
/// one "The song" / "other changes" when they differ in nothing listed.
/// "Track N" is the track's 1-based position in its sequence, before the
/// change for a removal and after it otherwise.
///
/// A strip present before and after gets one item for its mixer changes
/// (plan 8d Ruling 4), after its rename and colour items; its automation
/// changes (plan 8e Ruling 4) follow the parameters in that item, after
/// what its VCAs do to it (`heard …`, `muted by a VCA`). The "Group" and
/// "VCA" items follow the strips (groups-vcas-transport Task 7).
///
/// A track's item also lists its regions' fade shapes ("fade in linear →
/// s-curve"), its output ("output Audio 1 → none"), its instrument
/// ("instrument none → Built-in Synth"), its mute, its play settings
/// ("play quantize off → 1/16", "play shift 0 → 120 ticks"), and each
/// region's edits by the region's name, else its media's (`region "Gtr"
/// gain 0.0 dB → −3.0 dB`, `renamed to "Lead"`, `moved to 5.1.0`,
/// `trimmed`, `split at 3.1.0`, `fade in 0 ms → 10 ms`, `deleted`) after
/// its region count (gap slice Task 7), and its controller points added
/// and removed by kind after the note changes (`8 controller points added
/// (CC 1)`, gap slice Task 8); a Built-in Synth
/// whose sound changed is one "Built-in Synth" / "sound Piano → Pad" item
/// after the strips (plan 8e Task 6b). A track's item also lists its input,
/// monitor, input effects and MPE (`input In 1 → In 2`, `monitor off →
/// input`, `input effects changed`, `MPE on`, `tracks its synth`), and an
/// external MIDI destination is an item of its own (`Destination "Synth"`:
/// `added`, `edited`, `return latency 0 ms → 12 ms`, `MIDI mix volume 100
/// → 90`, `MPE changed`) after the Built-in Synth's (gap slice Task 13).
/// A media item renamed or removed is a `Media "a.caf"` item (`renamed to
/// "Lead"`, `removed, with 2 regions`), and the song's own settings are
/// "The song" items (`song info changed (title, artist)`, `click on →
/// off, level −12.0 dB → −6.0 dB, mode play and record → record only`),
/// both after the destinations (gap slice Task 15).
pub fn describe(before: &Document, after: &Document) -> Vec<ChangeItem> {
    describe_with(before, after, &|_, _| None)
}

/// [`describe`], with parameter names and present values from `params`
/// (plan 8d Ruling 4).
pub fn describe_with(before: &Document, after: &Document, params: ParamLookup) -> Vec<ChangeItem> {
    if before == after {
        return Vec::new();
    }
    let mut out = Vec::new();
    sequences(before, after, &mut out);
    let mut automation = automation_parts(before, after, params);
    strips(before, after, &mut automation, params, &mut out);
    groups(before, after, &mut out);
    vcas(before, after, &mut automation, &mut out);
    synth_sounds(before, after, &mut out);
    destinations(before, after, &mut out);
    media_items(before, after, &mut out);
    song_settings(before, after, &mut out);
    if out.is_empty() {
        plugin_settings(before, after, &mut out);
    }
    if out.is_empty() {
        out.push(item("The song".into(), "other changes".into()));
    }
    out
}
