//! Event commands, plus the shared edit helper and drum-row auto-creation.

use super::Report;
use crate::automation::AutomationTarget;
use crate::diff::region_name;
use crate::document::Document;
use crate::error::{ModelError, Result};
use crate::event::{Event, EventBody, EventSpec, PerNoteCtl, PerNoteKind};
use crate::ids::{AnyId, DestId, EventId, LaneId, SeqId};
use crate::lane::DrumRow;
use crate::midi_region::{
    Hearing, Owners, copy_events, cut_length, expand_regions, hear, keep_cut, rehome, uncap,
    uncap_if_placed, window,
};
use crate::modify::scale_step;
use crate::placement::{TrackKind, region_refusal};
use crate::rules::{check_event, check_event_fields};
use crate::selection::Selection;
use crate::shape::SegmentShape;
use crate::thin::Thinning;
use crate::time::Tick;
use std::collections::BTreeSet;
use std::sync::Arc;

/// What an edit of notes says when it meets a region with a pattern; the
/// refusal when there is nothing else to edit.
pub const PATTERNS_LEFT: &str =
    "Patterns were left as they are. Convert them to notes to change them.";

/// Event-level edits. Commands that take several events apply to each;
/// fields that do not apply to an event's kind leave it unchanged.
#[derive(Debug, Clone, PartialEq)]
pub enum EventCmd {
    /// Insert events into a lane's active take.
    Insert {
        /// Sequence.
        seq: SeqId,
        /// Lane.
        lane: LaneId,
        /// The events.
        events: Vec<EventSpec>,
    },
    /// Delete events.
    Delete {
        /// The events.
        events: Vec<EventId>,
    },
    /// Move in time and optionally to another lane's active take.
    Move {
        /// The events.
        events: Vec<EventId>,
        /// Time offset.
        delta: Tick,
        /// Destination lane.
        to_lane: Option<(SeqId, LaneId)>,
    },
    /// Set note / poly-pressure pitch. This, `SetVelocity`,
    /// `SetDuration`, `Resize` and `TransposeInScale` leave patterns alone
    /// ([`PATTERNS_LEFT`]).
    SetPitch {
        /// The events.
        events: Vec<EventId>,
        /// Pitch 0–127.
        pitch: u8,
    },
    /// Set note velocity.
    SetVelocity {
        /// The events.
        events: Vec<EventId>,
        /// 16-bit velocity.
        velocity: u16,
    },
    /// Set note duration.
    SetDuration {
        /// The events.
        events: Vec<EventId>,
        /// Duration (>= 0).
        duration: Tick,
    },
    /// Set the 32-bit value of CC, pitch bend and pressure events.
    SetValue {
        /// The events.
        events: Vec<EventId>,
        /// Value.
        value: u32,
    },
    /// Set or clear the destination override.
    SetDest {
        /// The events.
        events: Vec<EventId>,
        /// Destination (must exist).
        dest: Option<DestId>,
    },
    /// Set or clear the group/channel override.
    SetGroupChannel {
        /// The events.
        events: Vec<EventId>,
        /// `(group, channel)`, each 0–15.
        group_channel: Option<(u8, u8)>,
    },
    /// Mute or unmute.
    SetMute {
        /// The events.
        events: Vec<EventId>,
        /// Mute flag.
        mute: bool,
    },
    /// Nudge in time and pitch (pitch clamps at 0 and 127). The notes of a
    /// pattern's rows move too, muted ones as well; refused when two rows
    /// would end on one note.
    Nudge {
        /// The events.
        events: Vec<EventId>,
        /// Time offset.
        ticks: Tick,
        /// Pitch offset.
        semitones: i8,
    },
    /// Copy events into their own lanes, moved by `ticks`; notes and poly
    /// pressure transposed by `semitones` (clamped at 0 and 127), and
    /// patterns' rows as in `Nudge`.
    Duplicate {
        /// The events.
        events: Vec<EventId>,
        /// Time offset of the copies.
        ticks: Tick,
        /// Pitch offset of the copies.
        semitones: i8,
    },
    /// Lengthen or shorten notes by `delta`; a note keeps at least 1 tick.
    Resize {
        /// The events.
        events: Vec<EventId>,
        /// Duration change.
        delta: Tick,
    },
    /// Move note and poly-pressure pitches `steps` degrees of a scale.
    TransposeInScale {
        /// The events.
        events: Vec<EventId>,
        /// Scale degrees (negative: down).
        steps: i8,
        /// Root pitch class 0–11.
        root: u8,
        /// 12-bit scale mask (bit `i`: pitch class `root + i`).
        mask: u16,
    },
    /// Replace the per-note values of `kind` whose absolute tick lies in
    /// `from..=to` with the `points` (absolute ticks) inside the note
    /// (`start..end`: a value at the note-off has no effect).
    SetPerNote {
        /// The notes.
        events: Vec<EventId>,
        /// Which per-note controller.
        kind: PerNoteKind,
        /// First tick replaced.
        from: Tick,
        /// Last tick replaced.
        to: Tick,
        /// `(tick, value)` pairs.
        points: Vec<(Tick, u32)>,
    },
    /// Set the curve of the segment after each automation point.
    SetShape {
        /// The events.
        events: Vec<EventId>,
        /// The shape.
        shape: SegmentShape,
    },
    /// Remove the automation points their lines can lose
    /// ([`crate::thin`]).
    ThinAutomation {
        /// The points that may go.
        events: Vec<EventId>,
        /// How closely the rest follow the original.
        thinning: Thinning,
        /// The targets that hold each value, besides mute and solo.
        stepped: BTreeSet<AutomationTarget>,
    },
    /// Replace an event's position, routing, mute and body, keeping its ID
    /// and lane; the kind cannot change (plan 4c: one list edit). A region
    /// keeps its pattern when `spec` has none.
    Replace {
        /// The event.
        event: EventId,
        /// What it becomes.
        spec: EventSpec,
    },
    /// Put copied events on tracks' active takes. An event whose owner is
    /// pasted with it belongs to that region's copy; the others go by the
    /// drawing rule, as inserted ones do. The pasted regions and the
    /// events no pasted region owns become the selection.
    Paste {
        /// Sequence.
        seq: SeqId,
        /// The tracks, each with what it gets.
        tracks: Vec<PasteTrack>,
    },
}

/// What [`EventCmd::Paste`] puts on one track.
#[derive(Debug, Clone, PartialEq)]
pub struct PasteTrack {
    /// The track.
    pub lane: LaneId,
    /// Its events.
    pub events: Vec<PasteEvent>,
}

/// One copied event.
#[derive(Debug, Clone, PartialEq)]
pub struct PasteEvent {
    /// Its key among the events pasted on the same track.
    pub key: u64,
    /// The key of the MIDI region that owned it, if any.
    pub owner: Option<u64>,
    /// The event, at the tick it lands on.
    pub spec: EventSpec,
}

/// The refusal of a Paste with nothing in it.
pub const NOTHING_TO_PASTE: &str = "There is nothing to paste.";
/// The refusal of notes and other MIDI events pasted on an audio track.
pub const EVENTS_ON_AUDIO: &str = "MIDI events go only on a MIDI or instrument track.";

/// The refusal of an edit given only events their region hides.
pub const NOTES_HIDDEN: &str = "These notes are hidden by the region's edge.";

impl EventCmd {
    /// Stable command name.
    pub fn name(&self) -> &'static str {
        match self {
            EventCmd::Insert { .. } => "Insert Events",
            EventCmd::Delete { .. } => "Delete Events",
            EventCmd::Move { .. } => "Move Events",
            EventCmd::SetPitch { .. } => "Set Pitch",
            EventCmd::SetVelocity { .. } => "Set Velocity",
            EventCmd::SetDuration { .. } => "Set Duration",
            EventCmd::SetValue { .. } => "Set Value",
            EventCmd::SetDest { .. } => "Set Event Destination",
            EventCmd::SetGroupChannel { .. } => "Set Group/Channel",
            EventCmd::SetMute { .. } => "Mute Events",
            EventCmd::Nudge { .. } => "Nudge Events",
            EventCmd::Duplicate { .. } => "Duplicate Events",
            EventCmd::Resize { .. } => "Resize Notes",
            EventCmd::TransposeInScale { .. } => "Transpose in Scale",
            EventCmd::SetPerNote { .. } => "Set Per-Note Values",
            EventCmd::SetShape { .. } => "Set Curve Shape",
            EventCmd::ThinAutomation { .. } => "Thin Automation",
            EventCmd::Replace { .. } => "Edit Event",
            EventCmd::Paste { .. } => "Paste",
        }
    }
}

/// Note name such as `C2` for 36 (C-1 is note 0, middle C 60 is `C4`).
pub fn note_name(n: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let name = NAMES.get(usize::from(n % 12)).copied().unwrap_or("?");
    format!("{name}{}", i32::from(n / 12) - 1)
}

/// `p` moved `by` semitones, clamped to 0..=127.
pub(crate) fn shift_pitch(p: u8, by: i32) -> u8 {
    u8::try_from((i32::from(p) + by).clamp(0, 127)).unwrap_or(127)
}

/// Moves the notes of all rows of a pattern, muted ones too.
fn shift_rows(body: &mut EventBody, by: i32) {
    if by != 0
        && let EventBody::MidiRegion {
            pattern: Some(p), ..
        } = body
    {
        for row in &mut Arc::make_mut(p).rows {
            row.note = shift_pitch(row.note, by);
        }
    }
}

/// Refuses, by the name of region `id`, its new state `ev` when two rows of
/// its pattern have the same note and destination.
pub(crate) fn check_rows(d: &Document, id: EventId, ev: &Event) -> Result<()> {
    let mut seen = BTreeSet::new();
    let mut rows = ev.pattern().into_iter().flat_map(|p| &p.rows);
    if rows.all(|r| seen.insert((r.note, r.dest))) {
        return Ok(());
    }
    Err(ModelError::invalid(format!(
        "Two rows of \"{}\" would play the same note. Nothing was changed.",
        region_name(d, d.event(id)?.0)
    )))
}

/// [`check_rows`] for `events` moved `by` semitones.
fn check_shifted(d: &Document, events: &[EventId], by: i32) -> Result<()> {
    for id in events {
        let mut ev = d.event(*id)?.0.clone();
        shift_rows(&mut ev.body, by);
        check_rows(d, *id, &ev)?;
    }
    Ok(())
}

/// For an edit of notes that does not change a pattern's rows: says so when
/// `events` names one, and refuses when it names nothing else.
fn leave_patterns(d: &Document, events: &[EventId], r: &mut Report) -> Result<()> {
    let mut patterns = 0;
    for id in events {
        patterns += usize::from(d.event(*id)?.0.pattern().is_some());
    }
    if patterns > 0 {
        if patterns == events.len() {
            return Err(ModelError::invalid(PATTERNS_LEFT));
        }
        r.warnings.push(PATTERNS_LEFT.to_string());
    }
    Ok(())
}

/// [`edit_events`] for an edit that leaves patterns alone
/// ([`leave_patterns`]).
fn edit_notes(
    d: &mut Document,
    ids: &[EventId],
    r: &mut Report,
    f: impl FnMut(&mut Event) -> Result<()>,
) -> Result<()> {
    leave_patterns(d, ids, r)?;
    edit_events(d, ids, r, f)
}

/// If `id` is a note on a drum lane with no matching row, adds a row.
pub(crate) fn ensure_drum_row(d: &mut Document, id: EventId, r: &mut Report) -> Result<()> {
    let (ev, loc) = d.event(id)?;
    let EventBody::Note { pitch, .. } = ev.body else {
        return Ok(());
    };
    let dest = ev.dest;
    let lane = d.lane(loc.seq, loc.lane)?;
    let Some(drum) = &lane.drum else {
        return Ok(());
    };
    if drum.rows.iter().any(|row| row.matches(pitch, dest)) {
        return Ok(());
    }
    let row_id = d.counters_mut().alloc_drum_row();
    if let Some(drum) = d.lane_mut(loc.seq, loc.lane)?.drum.as_mut() {
        drum.rows.push_back(DrumRow {
            id: row_id,
            name: note_name(pitch),
            note: pitch,
            dest,
            show_velocity: false,
        });
    }
    r.created.push(AnyId::DrumRow(row_id));
    Ok(())
}

/// Applies `f` to each event (deduplicated), re-validates it, stores it and
/// auto-creates drum rows.
pub(crate) fn edit_events(
    d: &mut Document,
    ids: &[EventId],
    r: &mut Report,
    mut f: impl FnMut(&mut Event) -> Result<()>,
) -> Result<()> {
    let unique: BTreeSet<EventId> = ids.iter().copied().collect();
    for id in unique {
        let (before, _) = d.event(id)?;
        let mut ev = before.clone();
        f(&mut ev)?;
        uncap_if_placed(before, &mut ev);
        check_event_fields(d, &ev.spec())?;
        d.replace_event(ev)?;
        ensure_drum_row(d, id, r)?;
    }
    Ok(())
}

/// Inserts specs into the active take of a lane; returns the new IDs.
pub(crate) fn insert_specs(
    d: &mut Document,
    seq: SeqId,
    lane: LaneId,
    specs: &[EventSpec],
    r: &mut Report,
) -> Result<Vec<EventId>> {
    d.lane(seq, lane)?;
    let mut ids = Vec::with_capacity(specs.len());
    for spec in specs {
        check_event(d, seq, spec)?;
        let id = d.counters_mut().alloc_event();
        d.insert_event(seq, lane, None, spec.clone().with_id(id))?;
        r.created.push(AnyId::Event(id));
        ensure_drum_row(d, id, r)?;
        ids.push(id);
    }
    // The drawing rule: new ownable events join the region under them or
    // get one of their own.
    rehome(d, &ids, r)?;
    Ok(ids)
}

/// Each event's `(tick, note duration)`, to find which ones an edit moved
/// or lengthened.
pub(crate) fn spans(d: &Document, ids: &[EventId]) -> Result<Vec<(EventId, Tick, Option<Tick>)>> {
    ids.iter()
        .map(|id| {
            let e = d.event(*id)?.0;
            let dur = match e.body {
                EventBody::Note { duration, .. } => Some(duration),
                _ => None,
            };
            Ok((*id, e.tick, dur))
        })
        .collect()
}

/// Re-homes the events of `before` whose tick or note duration changed
/// (those still in the document).
pub(crate) fn rehome_changed(
    d: &mut Document,
    before: &[(EventId, Tick, Option<Tick>)],
    r: &mut Report,
) -> Result<()> {
    let mut deltas = std::collections::BTreeMap::new();
    for (id, tick, dur) in before {
        let Ok((e, _)) = d.event(*id) else { continue };
        let now = match e.body {
            EventBody::Note { duration, .. } => Some(duration),
            _ => None,
        };
        if e.tick != *tick || now != *dur {
            deltas.insert(*id, e.tick - *tick);
        }
    }
    let ids: Vec<EventId> = deltas.keys().copied().collect();
    // A note is carried with its region only when both moved alike.
    crate::midi_region::rehome_moved(d, &ids, Some(&deltas), r)
}

/// The events a command acts on (`None`: it names none). Where its list
/// names MIDI regions, Delete, Move, Nudge and Duplicate carry every owned
/// event, hidden ones too; the note edits act on owned audible events only,
/// and other commands on the list as given (a region's mute is its own).
/// An event its region hides is not there for an edit: only Delete, or the
/// region it moves with, takes it. [`NOTES_HIDDEN`] with nothing else given.
fn targets(d: &Document, cmd: &EventCmd) -> Result<Option<Vec<EventId>>> {
    let (given, all, carry) = match cmd {
        EventCmd::Insert { .. } | EventCmd::Paste { .. } => return Ok(None),
        EventCmd::Delete { events } => return Ok(Some(expand_regions(d, events, false))),
        EventCmd::Move { events, .. }
        | EventCmd::Nudge { events, .. }
        | EventCmd::Duplicate { events, .. } => {
            (events.as_slice(), expand_regions(d, events, false), true)
        }
        EventCmd::SetVelocity { events, .. }
        | EventCmd::SetPitch { events, .. }
        | EventCmd::TransposeInScale { events, .. }
        | EventCmd::Resize { events, .. }
        | EventCmd::SetDuration { events, .. } => {
            (events.as_slice(), expand_regions(d, events, true), false)
        }
        EventCmd::SetValue { events, .. }
        | EventCmd::SetDest { events, .. }
        | EventCmd::SetGroupChannel { events, .. }
        | EventCmd::SetMute { events, .. }
        | EventCmd::SetPerNote { events, .. }
        | EventCmd::SetShape { events, .. }
        | EventCmd::ThinAutomation { events, .. } => (events.as_slice(), events.clone(), false),
        EventCmd::Replace { event, .. } => (std::slice::from_ref(event), vec![*event], false),
    };
    let named: BTreeSet<EventId> = all.iter().copied().collect();
    let owner = |id: EventId| d.event(id).ok().and_then(|(e, _)| e.region);
    let mut hearing = Hearing::new(d);
    let kept: Vec<EventId> = all
        .into_iter()
        .filter(|id| {
            !hearing.of(*id).hidden || (carry && owner(*id).is_some_and(|o| named.contains(&o)))
        })
        .collect();
    if kept.is_empty() && !given.is_empty() {
        return Err(ModelError::invalid(NOTES_HIDDEN));
    }
    Ok(Some(kept))
}

/// Moves `events` by `delta`, and onto another track's active take when
/// `to_lane` names one. Events carried with their own region keep it
/// (R2); the others are re-homed. A MIDI region onto an audio track is
/// refused before anything moves.
fn move_events(
    d: &mut Document,
    events: &[EventId],
    delta: Tick,
    to_lane: Option<(SeqId, LaneId)>,
    r: &mut Report,
) -> Result<()> {
    let Some((seq, lane)) = to_lane else {
        if delta != Tick::ZERO {
            hear(d, events)?;
        }
        let before = spans(d, events)?;
        edit_events(d, events, r, |e| {
            e.tick = e.tick + delta;
            Ok(())
        })?;
        return rehome_changed(d, &before, r);
    };
    d.lane(seq, lane)?;
    hear(d, events)?;
    for id in events {
        let body = &d.event(*id)?.0.body;
        if matches!(body, EventBody::MidiRegion { .. })
            && let Some(why) = region_refusal(d, seq, lane, body)
        {
            return Err(ModelError::invalid(why));
        }
    }
    let unique: BTreeSet<EventId> = events.iter().copied().collect();
    for id in unique {
        let (mut ev, _) = d.remove_event(id)?;
        ev.tick = ev.tick + delta;
        uncap(&mut ev.body);
        check_event(d, seq, &ev.spec())?;
        d.insert_event(seq, lane, None, ev)?;
        r.moved.push(AnyId::Event(id));
        ensure_drum_row(d, id, r)?;
    }
    // On another take the old owner no longer holds them.
    rehome(d, events, r)
}

/// Copies of `events` in their own takes, moved by `ticks` and with notes,
/// poly pressure and patterns' rows transposed by `semitones`. A copy owned
/// by a copied region is owned by that region's copy; the others start in
/// their source's region and are re-homed like moved events.
fn duplicate_events(
    d: &mut Document,
    events: &[EventId],
    ticks: Tick,
    semitones: i8,
    r: &mut Report,
) -> Result<()> {
    check_shifted(d, events, i32::from(semitones))?;
    let unique: BTreeSet<EventId> = events.iter().copied().collect();
    let sources: Vec<Event> = unique
        .iter()
        .map(|id| d.event(*id).map(|(e, _)| e.clone()))
        .collect::<Result<_>>()?;
    let copies = {
        let counters = d.counters_mut();
        copy_events(&sources, || counters.alloc_event())
    };
    let mut ids = Vec::with_capacity(copies.len());
    for (src, mut copy) in sources.iter().zip(copies) {
        let loc = d.locate(src.id)?;
        if copy.region.is_none() {
            copy.region = src.region;
            // The copy of a note its region's end cuts sounds as it does.
            if let (Some(heard), EventBody::Note { duration, .. }) =
                (cut_length(d, src.id), &mut copy.body)
            {
                *duration = heard;
                copy.body.trim_per_note();
            }
        }
        copy.tick = copy.tick + ticks;
        uncap(&mut copy.body);
        shift_rows(&mut copy.body, i32::from(semitones));
        match &mut copy.body {
            EventBody::Note { pitch, .. } | EventBody::PolyPressure { pitch, .. } => {
                *pitch = shift_pitch(*pitch, i32::from(semitones))
            }
            _ => {}
        }
        check_event(d, loc.seq, &copy.spec())?;
        let id = copy.id;
        d.insert_event(loc.seq, loc.lane, Some(loc.take), copy)?;
        r.created.push(AnyId::Event(id));
        ensure_drum_row(d, id, r)?;
        ids.push(id);
    }
    // Copies carried with a copied region keep it (R2).
    rehome(d, &ids, r)
}

/// Pastes `tracks` ([`EventCmd::Paste`]); the selection it makes.
pub(crate) fn paste(
    d: &mut Document,
    seq: SeqId,
    tracks: &[PasteTrack],
    r: &mut Report,
) -> Result<Selection> {
    if tracks.iter().all(|t| t.events.is_empty()) {
        return Err(ModelError::invalid(NOTHING_TO_PASTE));
    }
    // Every refusal of a track before anything lands.
    for t in tracks {
        let lane = d.lane(seq, t.lane)?;
        let audio = !crate::placement::lane_is_blank(lane)
            && crate::placement::track_kind(d, seq, t.lane)? == TrackKind::Audio;
        for e in &t.events {
            if let Some(why) = region_refusal(d, seq, t.lane, &e.spec.body) {
                return Err(ModelError::invalid(why));
            }
            if audio && crate::midi_region::ownable(&e.spec.body) {
                return Err(ModelError::invalid(EVENTS_ON_AUDIO));
            }
        }
    }
    let mut out = Selection::default();
    for t in tracks {
        let mut ids = std::collections::BTreeMap::new();
        for e in &t.events {
            let id = d.counters_mut().alloc_event();
            if ids.insert(e.key, id).is_some() {
                return Err(ModelError::invalid("two pasted events share a key"));
            }
        }
        let regions: BTreeSet<u64> = t
            .events
            .iter()
            .filter(|e| matches!(e.spec.body, EventBody::MidiRegion { .. }))
            .map(|e| e.key)
            .collect();
        let mut made = Vec::with_capacity(t.events.len());
        for e in &t.events {
            let mut spec = e.spec.clone();
            uncap(&mut spec.body);
            check_event(d, seq, &spec)?;
            // Every key went in above.
            let Some(&id) = ids.get(&e.key) else { continue };
            let owner = e
                .owner
                .filter(|o| regions.contains(o) && crate::midi_region::ownable(&spec.body))
                .and_then(|o| ids.get(&o).copied());
            let mut ev = spec.with_id(id);
            ev.region = owner;
            d.insert_event(seq, t.lane, None, ev)?;
            r.created.push(AnyId::Event(id));
            ensure_drum_row(d, id, r)?;
            made.push(id);
            if owner.is_none() {
                out.events.insert(id);
            }
        }
        // Owned copies are carried with their region; the rest join the
        // region under them or get one.
        rehome(d, &made, r)?;
        if !made.is_empty() {
            out.lanes.insert((seq, t.lane));
        }
    }
    Ok(out)
}

pub(crate) fn apply(d: &mut Document, cmd: &EventCmd, r: &mut Report) -> Result<()> {
    let targets = targets(d, cmd)?.unwrap_or_default();
    let targets = targets.as_slice();
    match cmd {
        EventCmd::Insert { seq, lane, events } => {
            insert_specs(d, *seq, *lane, events, r)?;
        }
        EventCmd::Paste { seq, tracks } => {
            paste(d, *seq, tracks, r)?;
        }
        EventCmd::Delete { .. } => {
            let unique: BTreeSet<EventId> = targets.iter().copied().collect();
            for id in unique {
                d.remove_event(id)?;
                r.removed.push(AnyId::Event(id));
            }
        }
        EventCmd::Move { delta, to_lane, .. } => move_events(d, targets, *delta, *to_lane, r)?,
        EventCmd::Replace { event, spec } => {
            let (kind, loc, stored) = {
                let (e, l) = d.event(*event)?;
                (e.body.kind(), l, e.pattern().cloned())
            };
            if kind != spec.body.kind() {
                return Err(ModelError::invalid("an edit cannot change an event's kind"));
            }
            let mut spec = spec.clone();
            // Only a pattern command takes a pattern away.
            if let EventBody::MidiRegion { pattern, .. } = &mut spec.body {
                *pattern = pattern.take().or(stored);
            }
            check_event(d, loc.seq, &spec)?;
            let before = spans(d, &[*event])?;
            let owner = d.event(*event)?.0.region;
            let mut ev = spec.with_id(*event);
            ev.region = owner;
            uncap_if_placed(d.event(*event)?.0, &mut ev);
            // A cut note given a new start and no new length keeps the one
            // it is heard with.
            let (from, _) = d.event(*event)?;
            if let (
                EventBody::Note { duration: was, .. },
                EventBody::Note { duration: now, .. },
                Some(heard),
            ) = (&from.body, &mut ev.body, cut_length(d, *event))
                && ev.tick != from.tick
                && *now == *was
            {
                *now = heard;
            }
            // A region given a longer window grows as its edges do.
            if let Some(to) = window(&ev) {
                keep_cut(d, *event, to, &mut Owners::default(), r)?;
            }
            d.replace_event(ev)?;
            ensure_drum_row(d, *event, r)?;
            rehome_changed(d, &before, r)?;
        }
        EventCmd::SetPitch { pitch, .. } => edit_notes(d, targets, r, |e| {
            match &mut e.body {
                EventBody::Note { pitch: p, .. } | EventBody::PolyPressure { pitch: p, .. } => {
                    *p = *pitch
                }
                _ => {}
            }
            Ok(())
        })?,
        EventCmd::SetVelocity { velocity, .. } => edit_notes(d, targets, r, |e| {
            if let EventBody::Note { velocity: v, .. } = &mut e.body {
                *v = *velocity;
            }
            Ok(())
        })?,
        EventCmd::SetDuration { duration, .. } => edit_notes(d, targets, r, |e| {
            if let EventBody::Note { duration: v, .. } = &mut e.body {
                *v = *duration;
            }
            Ok(())
        })?,
        EventCmd::SetValue { value, .. } => edit_events(d, targets, r, |e| {
            match &mut e.body {
                EventBody::Cc { value: v, .. }
                | EventBody::PitchBend { value: v }
                | EventBody::ChannelPressure { value: v }
                | EventBody::PolyPressure { value: v, .. } => *v = *value,
                _ => {}
            }
            Ok(())
        })?,
        EventCmd::SetShape { shape, .. } => {
            shape.check()?;
            let cant = || ModelError::invalid("this value can't be curved");
            for id in targets {
                match &d.event(*id)?.0.body {
                    EventBody::Automation { target, .. } if target.is_curvable() => {}
                    _ => return Err(cant()),
                }
            }
            edit_events(d, targets, r, |e| {
                if let EventBody::Automation { shape: s, .. } = &mut e.body {
                    *s = *shape;
                }
                Ok(())
            })?
        }
        EventCmd::ThinAutomation {
            thinning, stepped, ..
        } => crate::thin::thin_events(d, targets, *thinning, stepped, r)?,
        EventCmd::SetDest { dest, .. } => edit_events(d, targets, r, |e| {
            e.dest = *dest;
            Ok(())
        })?,
        EventCmd::SetGroupChannel { group_channel, .. } => edit_events(d, targets, r, |e| {
            e.group_channel = *group_channel;
            Ok(())
        })?,
        EventCmd::SetMute { mute, .. } => edit_events(d, targets, r, |e| {
            e.mute = *mute;
            Ok(())
        })?,
        EventCmd::Nudge {
            ticks, semitones, ..
        } => {
            check_shifted(d, targets, i32::from(*semitones))?;
            if *ticks != Tick::ZERO {
                hear(d, targets)?;
            }
            let before = spans(d, targets)?;
            edit_events(d, targets, r, |e| {
                e.tick = e.tick + *ticks;
                shift_rows(&mut e.body, i32::from(*semitones));
                match &mut e.body {
                    EventBody::Note { pitch, .. } | EventBody::PolyPressure { pitch, .. } => {
                        *pitch = shift_pitch(*pitch, i32::from(*semitones))
                    }
                    _ => {}
                }
                Ok(())
            })?;
            rehome_changed(d, &before, r)?;
        }
        EventCmd::Duplicate {
            ticks, semitones, ..
        } => duplicate_events(d, targets, *ticks, *semitones, r)?,
        EventCmd::Resize { delta, .. } => {
            leave_patterns(d, targets, r)?;
            if *delta != Tick::ZERO {
                // A region named here stands for its notes: none is carried.
                let notes: Vec<EventId> = targets
                    .iter()
                    .copied()
                    .filter(|id| d.event(*id).is_ok_and(|(e, _)| window(e).is_none()))
                    .collect();
                hear(d, &notes)?;
            }
            let before = spans(d, targets)?;
            edit_events(d, targets, r, |e| {
                if let EventBody::Note { duration, .. } = &mut e.body {
                    if delta.0 != 0 {
                        *duration = Tick(duration.0.saturating_add(delta.0).max(1));
                    }
                }
                Ok(())
            })?;
            rehome_changed(d, &before, r)?;
        }
        EventCmd::TransposeInScale {
            steps, root, mask, ..
        } => {
            if *root > 11 {
                return Err(ModelError::range("scale.root", root));
            }
            if mask & 0x0fff == 0 {
                return Err(ModelError::range("scale.mask", mask));
            }
            edit_notes(d, targets, r, |e| {
                match &mut e.body {
                    EventBody::Note { pitch, .. } | EventBody::PolyPressure { pitch, .. } => {
                        *pitch = scale_step(*pitch, i32::from(*steps), *root, *mask)
                    }
                    _ => {}
                }
                Ok(())
            })?
        }
        EventCmd::SetPerNote {
            kind,
            from,
            to,
            points,
            ..
        } => {
            if from > to {
                return Err(ModelError::range(
                    "per_note.range",
                    format!("{}..={}", from.0, to.0),
                ));
            }
            edit_events(d, targets, r, |e| {
                let start = e.tick;
                if let EventBody::Note {
                    duration, per_note, ..
                } = &mut e.body
                {
                    let end = start + *duration;
                    let mut kept: Vec<PerNoteCtl> = per_note
                        .iter()
                        .filter(|p| {
                            let at = start + p.offset;
                            p.kind != *kind || at < *from || at > *to
                        })
                        .copied()
                        .collect();
                    kept.extend(
                        points
                            .iter()
                            // A value at the note-off has no effect: only ticks inside
                            // the note (`start..end`) are kept.
                            .filter(|(t, _)| *t >= *from && *t <= *to && *t >= start && *t < end)
                            .map(|(t, v)| PerNoteCtl {
                                kind: *kind,
                                offset: *t - start,
                                value: *v,
                            }),
                    );
                    kept.sort_by_key(|p| p.offset);
                    *per_note = kept.into_iter().collect();
                }
                Ok(())
            })?
        }
    }
    Ok(())
}
