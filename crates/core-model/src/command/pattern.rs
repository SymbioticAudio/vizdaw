//! Pattern commands (step sequencer design, "How you play and edit it"):
//! edits of a region's rows and steps, and converting a pattern to notes
//! and back. Each is one undo step.

use super::Report;
use super::event::{ensure_drum_row, note_name};
use super::region::{self, RegionCmd};
use crate::document::Document;
use crate::error::{ModelError, Result};
use crate::event::{Event, EventBody, EventSpec};
use crate::ids::{AnyId, DestId, EventId, LaneId, SeqId, StepRowId};
use crate::lane::QuantizeSpec;
use crate::midi_region::{owned, window};
use crate::pattern::{
    MAX_HITS, MAX_ROWS, MAX_STEPS, NEW_HIT, Step, StepPattern, StepRow, StepSize, spread,
};
use crate::query::routing::resolve;
use crate::query::{loop_ghosts, seq_length};
use crate::rules::check_event_fields;
use crate::time::Tick;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The refusal of a row past the most a pattern holds.
pub const TOO_MANY_ROWS: &str = "A pattern has at most 32 rows";

/// The refusal when a pattern's last row would go.
pub const NEEDS_ONE_ROW: &str = "A pattern needs one row";

/// The refusal of a pattern command on anything but a pattern.
pub const NOT_A_PATTERN: &str = "This is not a pattern";

/// The refusal when Make Pattern names anything but a MIDI region with
/// notes of its own.
pub const NOT_NOTES: &str = "Only a MIDI region with notes becomes a pattern";

/// The refusal when the region holds more than plain notes.
pub const ONLY_NOTES: &str =
    "This region also holds controllers or bends. A pattern keeps only notes.";

/// The refusal when a note has a channel of its own: a row would play it on
/// the destination's, and without a destination of its own through the
/// track's MIDI effects.
pub const OWN_CHANNEL: &str =
    "This region has notes on a channel of their own. A pattern cannot keep it.";

/// The refusal of notes that do not sound.
pub const SILENT_NOTES: &str = "This region has muted notes. Delete them first.";

/// The refusal when a row would need more steps than it can have.
pub const TOO_MANY_STEPS: &str = "A row has at most 64 steps. Split the region first.";

/// The refusal when the rows Make Pattern finds would play too many notes.
pub const TOO_MANY_HITS: &str =
    "This pattern would play more than 20,000 notes. Split the region first.";

/// The refusal of a row the pattern does not have.
pub const NO_ROW: &str = "This row is no longer in the pattern";

/// What Create says when the track has more drum rows than fit.
pub const FIRST_ROWS_ONLY: &str = "Only the first 32 rows were copied";

/// What Convert to Notes says when the track's play quantize, which leaves
/// patterns alone, moves one of the notes.
pub const QUANTIZE_APPLIES: &str = "This track's play quantize now moves these notes";

/// The steps of a new row, and its hit length in percent.
const NEW_STEPS: usize = 16;
const NEW_HIT_LEN: u8 = 50;

/// A step that is off.
const OFF: Step = Step {
    velocity: 0,
    repeats: 1,
};

/// The rows of a new pattern on a track without drum rows.
const BASIC_KIT: [(u8, &str); 3] = [(36, "Kick"), (38, "Snare"), (42, "Closed Hi-Hat")];

/// The step sizes Make Pattern tries, in this order.
const TRIED: [StepSize; 4] = [
    StepSize::Sixteenth,
    StepSize::SixteenthT,
    StepSize::ThirtySecond,
    StepSize::ThirtySecondT,
];

/// Pattern edits. Each is one undo step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternCmd {
    /// Insert a region `[tick, tick + length)` with a pattern into a
    /// track's active take, as Insert Region does. Its rows copy the
    /// track's drum rows, or are kick, snare and hi-hat, with 16 empty
    /// sixteenths each.
    Create {
        /// Sequence.
        seq: SeqId,
        /// Track.
        lane: LaneId,
        /// The region's start.
        tick: Tick,
        /// The region's length (>= 1).
        length: Tick,
        /// The region's name.
        name: Option<String>,
    },
    /// Give some steps of a row new values; the rest stay.
    SetSteps {
        /// The region.
        region: EventId,
        /// Row.
        row: StepRowId,
        /// (index, new value); of two for one step the last counts.
        steps: Vec<(u8, Step)>,
    },
    /// Change a row's settings.
    SetRow {
        /// The region.
        region: EventId,
        /// Row.
        row: StepRowId,
        /// What changes.
        change: RowChange,
    },
    /// Add a row at the end, with 16 empty sixteenths, on the track's
    /// destination. The note must be new there.
    AddRow {
        /// The region.
        region: EventId,
        /// Note 0–127.
        note: u8,
        /// Row name.
        name: String,
    },
    /// Remove a row. The last one stays.
    RemoveRow {
        /// The region.
        region: EventId,
        /// Row.
        row: StepRowId,
    },
    /// Move a row to index `to` (past the end is the end).
    MoveRow {
        /// The region.
        region: EventId,
        /// Row.
        row: StepRowId,
        /// New index.
        to: usize,
    },
    /// Place `hits` hits as evenly as possible (at most one a step). A step
    /// that was on and stays on keeps its velocity and repeats.
    Spread {
        /// The region.
        region: EventId,
        /// Row.
        row: StepRowId,
        /// How many hits.
        hits: u8,
    },
    /// Move a row's steps `by` steps later (earlier below 0); what leaves
    /// one end comes in at the other.
    Turn {
        /// The region.
        region: EventId,
        /// Row.
        row: StepRowId,
        /// How many steps.
        by: i32,
    },
    /// Set the pattern's swing.
    SetSwing {
        /// The region.
        region: EventId,
        /// 50 (straight) to 75.
        swing: u8,
    },
    /// Make each pattern an ordinary region that owns the notes it plays,
    /// a muted row's muted. Name, mute and loop stay.
    ToNotes {
        /// The regions, each with a pattern.
        regions: Vec<EventId>,
    },
    /// Make a region's notes a pattern: a row for each note number and
    /// destination, each hit on the nearest step. The report says what had
    /// to move. Name, mute and loop stay.
    FromNotes {
        /// The MIDI region.
        region: EventId,
    },
}

/// Every field optional; None leaves it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RowChange {
    /// Display name.
    pub name: Option<String>,
    /// Note 0–127; it must be new for the row's destination.
    pub note: Option<u8>,
    /// How many steps, 1–64: new ones are off, and the last ones go.
    pub steps: Option<u8>,
    /// How long each step is.
    pub size: Option<StepSize>,
    /// A hit's length in percent, 1–100.
    pub hit_len: Option<u8>,
    /// Row mute.
    pub mute: Option<bool>,
}

impl PatternCmd {
    /// Stable command name.
    pub fn name(&self) -> &'static str {
        match self {
            PatternCmd::Create { .. } => "Create Pattern",
            PatternCmd::SetSteps { .. } => "Change Steps",
            PatternCmd::SetRow { .. } => "Change Row",
            PatternCmd::AddRow { .. } => "Add Row",
            PatternCmd::RemoveRow { .. } => "Remove Row",
            PatternCmd::MoveRow { .. } => "Move Row",
            PatternCmd::Spread { .. } => "Spread Hits",
            PatternCmd::Turn { .. } => "Turn Row",
            PatternCmd::SetSwing { .. } => "Change Swing",
            PatternCmd::ToNotes { .. } => "Convert to Notes",
            PatternCmd::FromNotes { .. } => "Make Pattern",
        }
    }
}

pub(crate) fn apply(d: &mut Document, cmd: &PatternCmd, r: &mut Report) -> Result<()> {
    match cmd {
        PatternCmd::Create {
            seq,
            lane,
            tick,
            length,
            name,
        } => create(d, *seq, *lane, (*tick, *length), name.as_deref(), r),
        PatternCmd::SetSteps { region, row, steps } => edit_row(d, *region, *row, |x| {
            for (i, step) in steps {
                let old = x.steps.get_mut(usize::from(*i));
                *old.ok_or_else(|| ModelError::range("pattern.step", i))? = *step;
            }
            Ok(())
        }),
        PatternCmd::SetRow {
            region,
            row,
            change,
        } => edit_row(d, *region, *row, |x| {
            if let Some(name) = &change.name {
                x.name = name.clone();
            }
            if let Some(n) = change.steps {
                x.steps.resize(usize::from(n), OFF);
            }
            x.note = change.note.unwrap_or(x.note);
            x.size = change.size.unwrap_or(x.size);
            x.hit_len = change.hit_len.unwrap_or(x.hit_len);
            x.mute = change.mute.unwrap_or(x.mute);
            Ok(())
        }),
        PatternCmd::AddRow { region, note, name } => {
            let row = new_row(d, *note, name.clone(), None);
            r.created.push(AnyId::StepRow(row.id));
            edit(d, *region, |p| {
                if p.rows.len() >= MAX_ROWS {
                    return Err(ModelError::invalid(TOO_MANY_ROWS));
                }
                p.rows.push(row);
                Ok(())
            })
        }
        PatternCmd::RemoveRow { region, row } => edit(d, *region, |p| {
            let i = row_index(p, *row)?;
            if p.rows.len() == 1 {
                return Err(ModelError::invalid(NEEDS_ONE_ROW));
            }
            p.rows.remove(i);
            Ok(())
        }),
        PatternCmd::MoveRow { region, row, to } => edit(d, *region, |p| {
            let i = row_index(p, *row)?;
            let x = p.rows.remove(i);
            p.rows.insert((*to).min(p.rows.len()), x);
            Ok(())
        }),
        PatternCmd::Spread { region, row, hits } => edit_row(d, *region, *row, |x| {
            let on = spread(x.steps.len(), usize::from(*hits));
            for (step, on) in x.steps.iter_mut().zip(on) {
                if !on {
                    *step = OFF;
                } else if step.velocity == 0 {
                    step.velocity = NEW_HIT;
                }
            }
            Ok(())
        }),
        PatternCmd::Turn { region, row, by } => edit_row(d, *region, *row, |x| {
            let n = x.steps.len() as i64;
            let by = i64::from(*by).checked_rem_euclid(n).unwrap_or(0);
            x.steps.rotate_right(usize::try_from(by).unwrap_or(0));
            Ok(())
        }),
        PatternCmd::SetSwing { region, swing } => edit(d, *region, |p| {
            p.swing = *swing;
            Ok(())
        }),
        PatternCmd::ToNotes { regions } => to_notes(d, regions, r),
        PatternCmd::FromNotes { region } => from_notes(d, *region, r),
    }
}

/// A row of empty sixteenths.
fn new_row(d: &mut Document, note: u8, name: String, dest: Option<DestId>) -> StepRow {
    StepRow {
        id: d.counters_mut().alloc_step_row(),
        name,
        note,
        dest,
        mute: false,
        size: StepSize::Sixteenth,
        hit_len: NEW_HIT_LEN,
        steps: vec![OFF; NEW_STEPS],
    }
}

/// Changes region `id`'s pattern with `f` and checks the result.
fn edit(
    d: &mut Document,
    id: EventId,
    f: impl FnOnce(&mut StepPattern) -> Result<()>,
) -> Result<()> {
    let mut e = d.event(id)?.0.clone();
    let EventBody::MidiRegion {
        pattern: Some(p), ..
    } = &mut e.body
    else {
        return Err(ModelError::invalid(NOT_A_PATTERN));
    };
    f(Arc::make_mut(p))?;
    check_event_fields(d, &e.spec())?;
    d.replace_event(e)?;
    Ok(())
}

/// [`edit`] for one row.
fn edit_row(
    d: &mut Document,
    region: EventId,
    row: StepRowId,
    f: impl FnOnce(&mut StepRow) -> Result<()>,
) -> Result<()> {
    edit(d, region, |p| {
        let x = p.rows.iter_mut().find(|x| x.id == row);
        f(x.ok_or_else(|| ModelError::invalid(NO_ROW))?)
    })
}

fn row_index(p: &StepPattern, row: StepRowId) -> Result<usize> {
    let i = p.rows.iter().position(|x| x.id == row);
    i.ok_or_else(|| ModelError::invalid(NO_ROW))
}

/// Gives region `id` the pattern, or none, and checks the result.
fn put_pattern(d: &mut Document, id: EventId, new: Option<StepPattern>) -> Result<()> {
    let mut e = d.event(id)?.0.clone();
    if let EventBody::MidiRegion { pattern, .. } = &mut e.body {
        *pattern = new.map(Arc::new);
    }
    check_event_fields(d, &e.spec())?;
    d.replace_event(e)?;
    Ok(())
}

fn create(
    d: &mut Document,
    seq: SeqId,
    lane: LaneId,
    (tick, length): (Tick, Tick),
    name: Option<&str>,
    r: &mut Report,
) -> Result<()> {
    let drum = d.lane(seq, lane)?.drum.iter().flat_map(|l| &l.rows);
    let mut rows: Vec<(u8, String, Option<DestId>)> =
        drum.map(|x| (x.note, x.name.clone(), x.dest)).collect();
    // A replaced destination can leave two drum rows for the same notes.
    let mut seen = BTreeSet::new();
    rows.retain(|(note, _, dest)| seen.insert((*note, *dest)));
    if rows.is_empty() {
        rows.extend(BASIC_KIT.map(|(note, name)| (note, name.to_owned(), None)));
    }
    if rows.len() > MAX_ROWS {
        rows.truncate(MAX_ROWS);
        r.warnings.push(FIRST_ROWS_ONLY.to_owned());
    }
    let insert = RegionCmd::Insert {
        seq,
        lane,
        tick,
        length,
        name: name.map(str::to_owned),
        events: Vec::new(),
    };
    region::apply(d, &insert, r)?;
    let Some(AnyId::Event(id)) = r.created.last().copied() else {
        return Err(ModelError::invalid("no region was made"));
    };
    let rows = rows.into_iter();
    let pattern = StepPattern {
        phase: Tick::ZERO,
        swing: 50,
        rows: rows
            .map(|(note, n, dest)| new_row(d, note, n, dest))
            .collect(),
    };
    put_pattern(d, id, Some(pattern))
}

fn to_notes(d: &mut Document, regions: &[EventId], r: &mut Report) -> Result<()> {
    if regions.is_empty() {
        return Err(ModelError::invalid("no regions"));
    }
    let regions: BTreeSet<EventId> = regions.iter().copied().collect();
    let mut quantized = false;
    for id in regions {
        let (e, loc) = d.event(id)?;
        let (Some(p), Some((start, end))) = (e.pattern().cloned(), window(e)) else {
            return Err(ModelError::invalid(NOT_A_PATTERN));
        };
        let hits = p.hits(end - start);
        if let Some(q) = Quantized::of(d, id)? {
            let heard = |row: usize| p.rows.get(row).is_some_and(|r| !r.mute);
            quantized |= hits.iter().any(|h| heard(h.row) && q.moves(start + h.at));
        }
        // First, as a pattern owns no notes.
        put_pattern(d, id, None)?;
        for h in hits {
            let Some(row) = p.rows.get(h.row) else {
                continue;
            };
            let body = EventBody::note(row.note, h.velocity, h.length);
            let mut spec = EventSpec::new(start + h.at, body);
            spec.dest = row.dest;
            spec.mute = row.mute;
            check_event_fields(d, &spec)?;
            let mut note = spec.with_id(d.counters_mut().alloc_event());
            note.region = Some(id);
            let note_id = note.id;
            d.insert_event(loc.seq, loc.lane, Some(loc.take), note)?;
            r.created.push(AnyId::Event(note_id));
            let made = r.created.len();
            ensure_drum_row(d, note_id, r)?;
            if let Some(AnyId::DrumRow(new)) = r.created.get(made).copied() {
                let drum = d.lane_mut(loc.seq, loc.lane)?.drum.as_mut();
                let mut rows = drum.into_iter().flat_map(|l| l.rows.iter_mut());
                if let Some(x) = rows.find(|x| x.id == new) {
                    x.name = row.name.clone();
                }
            }
        }
    }
    if quantized {
        r.warnings.push(QUANTIZE_APPLIES.to_owned());
    }
    Ok(())
}

/// The most different places in its grid [`Quantized`] looks at; more than
/// any real song has.
const MAX_PLACES: usize = 4096;

/// How a track's play quantize meets the notes of one of its regions.
struct Quantized {
    spec: QuantizeSpec,
    /// How much later than in its first pass a note plays in each other
    /// one, of the region's loop and the track's, within the grid.
    later: BTreeSet<i64>,
}

impl Quantized {
    /// `None` when region `id`'s track has no play quantize.
    fn of(d: &Document, id: EventId) -> Result<Option<Quantized>> {
        let (e, loc) = d.event(id)?;
        let lane = d.lane(loc.seq, loc.lane)?;
        let Some(spec) = lane.play_quantize.clone() else {
            return Ok(None);
        };
        // It does the same again after each round of its groove.
        let round = spec.grid.times(spec.groove.len().max(1) as i64).0.max(1);
        let ghosts = loop_ghosts(d, id)?;
        let mut passes = BTreeSet::from([0]);
        passes.extend(ghosts.iter().map(|g| (g.0 - e.tick).0.rem_euclid(round)));
        let mut laps = BTreeSet::from([0]);
        if let Some(l) = lane.length.filter(|l| lane.looped && l.0 > 0) {
            let end = seq_length(d, loc.seq)?;
            let starts = (1..).map(|k| l.times(k)).take_while(|t| *t < end);
            laps.extend(starts.take(MAX_PLACES).map(|t| t.0.rem_euclid(round)));
        }
        let all = laps.iter().flat_map(|a| passes.iter().map(move |b| a + b));
        let later = all.take(MAX_PLACES).collect();
        Ok(Some(Quantized { spec, later }))
    }

    /// Whether a note at `t` is moved in any pass.
    fn moves(&self, t: Tick) -> bool {
        self.differs(t, t)
    }

    /// Whether quantize moves a note at `t`, and to another time than one
    /// at `plain`, which is not quantized, in any pass.
    fn differs(&self, t: Tick, plain: Tick) -> bool {
        let mut later = self.later.iter().map(|by| Tick(*by));
        later.any(|by| {
            let heard = self.spec.apply(t + by);
            heard != t + by && heard != plain + by
        })
    }
}

/// A note as Make Pattern reads it.
struct Played {
    /// From the region's start.
    at: i64,
    /// As heard: not past the region's end.
    length: i64,
    velocity: u16,
    /// It has a release velocity.
    release: bool,
}

/// What Make Pattern had to change, over all rows.
#[derive(Default)]
struct Fitted {
    /// Hits kept that were not on a step.
    moved: usize,
    /// Notes that shared a step, on how many steps, and the most on one.
    sharing: usize,
    shared: usize,
    most: usize,
    /// Hits kept that lost their length, the time play quantize gave them,
    /// or their release velocity.
    relengthed: usize,
    elsewhere: usize,
    released: usize,
}

impl Fitted {
    fn words(&self) -> Vec<String> {
        let mut out = Vec::new();
        match self.moved {
            0 => {}
            1 => out.push("1 hit moved onto a step".to_owned()),
            n => out.push(format!("{n} hits moved onto steps")),
        }
        let n = self.sharing;
        let kept = if self.most > 2 { "loudest" } else { "louder" };
        match self.shared {
            0 => {}
            1 => out.push(format!("{n} notes shared a step; the {kept} one was kept")),
            m => out.push(format!(
                "{n} notes shared {m} steps; the {kept} ones were kept"
            )),
        }
        let notes = |n: usize| match n {
            1 => "1 note".to_owned(),
            n => format!("{n} notes"),
        };
        if self.relengthed > 0 {
            out.push(format!("{} changed length", notes(self.relengthed)));
        }
        if self.elsewhere > 0 {
            let play = if self.elsewhere == 1 { "plays" } else { "play" };
            out.push(format!(
                "{} {play} at another time without play quantize",
                notes(self.elsewhere)
            ));
        }
        if self.released > 0 {
            let their = if self.released == 1 { "its" } else { "their" };
            out.push(format!(
                "{} lost {their} release velocity",
                notes(self.released)
            ));
        }
        out
    }
}

fn from_notes(d: &mut Document, id: EventId, r: &mut Report) -> Result<()> {
    let (e, loc) = d.event(id)?;
    let (None, Some((start, end))) = (e.pattern(), window(e)) else {
        return Err(ModelError::invalid(NOT_NOTES));
    };
    let lane = d.lane(loc.seq, loc.lane)?;
    let take = lane
        .take(loc.take)
        .ok_or(ModelError::UnknownId(AnyId::Take(loc.take)))?;
    let ids = owned(take, id);
    let events: Vec<&Event> = take
        .events
        .values()
        .filter(|e| e.region == Some(id))
        .collect();
    let quantized = Quantized::of(d, id)?;
    let mut notes: BTreeMap<(u8, Option<DestId>), Vec<Played>> = BTreeMap::new();
    let (mut own_channel, mut silent) = (false, false);
    let mut hidden = 0;
    for e in &events {
        // What a trim hid is not heard, so the pattern goes without it.
        if !(start <= e.tick && e.tick < end) {
            hidden += usize::from(matches!(e.body, EventBody::Note { .. }));
            continue;
        }
        let EventBody::Note {
            pitch,
            velocity,
            release_velocity,
            duration,
            attribute: None,
            per_note,
        } = &e.body
        else {
            return Err(ModelError::invalid(ONLY_NOTES));
        };
        if !per_note.is_empty() {
            return Err(ModelError::invalid(ONLY_NOTES));
        }
        let plain = Event {
            group_channel: None,
            ..(*e).clone()
        };
        own_channel |= e.group_channel.is_some()
            && (e.dest.is_none() || resolve(d, lane, e) != resolve(d, lane, &plain));
        silent |= e.mute;
        notes.entry((*pitch, e.dest)).or_default().push(Played {
            at: (e.tick - start).0,
            length: (*duration).min(end - e.tick).0,
            // A step at 0 would be off.
            velocity: (*velocity).max(1),
            release: *release_velocity > 0,
        });
    }
    if silent {
        return Err(ModelError::invalid(SILENT_NOTES));
    }
    if own_channel {
        return Err(ModelError::invalid(OWN_CHANNEL));
    }
    if notes.is_empty() {
        return Err(ModelError::invalid(NOT_NOTES));
    }
    if notes.len() > MAX_ROWS {
        return Err(ModelError::invalid(TOO_MANY_ROWS));
    }
    let bar = d.sequence(loc.seq)?.meter.entry_at(start).meter.bar_ticks();
    // In the order of the track's drum rows, then by note.
    let drum: Vec<_> = lane.drum.iter().flat_map(|l| &l.rows).cloned().collect();
    let mut found: Vec<_> = notes
        .into_iter()
        .map(|((note, dest), played)| {
            let at = drum.iter().position(|x| x.matches(note, dest));
            (at.unwrap_or(usize::MAX), note, dest, played)
        })
        .collect();
    found.sort_by_key(|(at, note, dest, _)| (*at, *note, *dest));
    let differs = |at: i64, step: i64| {
        let q = quantized.as_ref();
        q.is_some_and(|q| q.differs(start + Tick(at), start + Tick(step)))
    };
    let mut fitted = Fitted::default();
    let mut rows = Vec::with_capacity(found.len());
    for (at, note, dest, played) in found {
        let name = drum
            .get(at)
            .map_or_else(|| note_name(note), |x| x.name.clone());
        let mut row = new_row(d, note, name, dest);
        fit(
            &mut row,
            &played,
            (end - start).0,
            bar,
            &differs,
            &mut fitted,
        )?;
        rows.push(row);
    }
    let pattern = StepPattern {
        phase: Tick::ZERO,
        swing: 50,
        rows,
    };
    if pattern.hit_count(end - start) > MAX_HITS {
        return Err(ModelError::invalid(TOO_MANY_HITS));
    }
    for note in ids {
        d.remove_event(note)?;
        r.removed.push(AnyId::Event(note));
    }
    r.hidden_removed += hidden;
    put_pattern(d, id, Some(pattern))?;
    r.warnings.extend(fitted.words());
    Ok(())
}

/// The step nearest to `at` in a row as long as a region of `length`.
fn nearest(at: i64, size: i64, length: i64) -> i64 {
    let last = (length - 1).div_euclid(size);
    (at + size / 2).div_euclid(size).min(last)
}

/// Puts `played`, at least one note, on `row`'s steps: the size that moves
/// the fewest, then the fewest whole bars that repeat to the region's end.
/// `differs` says whether a note sounds at another time on its step.
fn fit(
    row: &mut StepRow,
    played: &[Played],
    length: i64,
    bar: i64,
    differs: &dyn Fn(i64, i64) -> bool,
    fitted: &mut Fitted,
) -> Result<()> {
    let off_step = |p: &Played, size: i64| nearest(p.at, size, length) * size != p.at;
    let moved = |s: &StepSize| played.iter().filter(|p| off_step(p, s.ticks())).count();
    // The first of equals.
    row.size = TRIED
        .into_iter()
        .min_by_key(moved)
        .unwrap_or(StepSize::Sixteenth);
    let size = row.size.ticks();

    let mut on_step: BTreeMap<i64, Vec<&Played>> = BTreeMap::new();
    for p in played {
        let step = nearest(p.at, size, length);
        on_step.entry(step).or_default().push(p);
    }
    let mut hits: BTreeMap<i64, u16> = BTreeMap::new();
    let mut all_kept: Vec<(i64, &Played)> = Vec::new();
    for (step, notes) in &on_step {
        if notes.len() > 1 {
            fitted.sharing += notes.len();
            fitted.shared += 1;
            fitted.most = fitted.most.max(notes.len());
        }
        // Of equally loud ones, the one that is already there.
        let kept = notes
            .iter()
            .max_by_key(|p| (p.velocity, !off_step(p, size)));
        if let Some(p) = kept.copied() {
            fitted.moved += usize::from(off_step(p, size));
            fitted.elsewhere += usize::from(differs(p.at, step * size));
            fitted.released += usize::from(p.release);
            all_kept.push((*step, p));
            hits.insert(*step, p.velocity);
        }
    }

    let whole = (length - 1).div_euclid(size) + 1;
    let same = |a: i64, b: i64| hits.get(&a) == hits.get(&b);
    let repeats = |n: &i64| {
        hits.keys()
            .all(|k| (k < n || same(*k, k - n)) && (k + n >= whole || same(*k, k + n)))
    };
    let most = MAX_STEPS as i64;
    let bars = (1..)
        .map(|n| bar.saturating_mul(n))
        .take_while(|t| *t <= most * size && *t < whole.saturating_mul(size))
        .filter(|t| t % size == 0)
        .map(|t| t / size);
    let n = bars.into_iter().find(repeats).unwrap_or(whole);
    if n > most {
        return Err(ModelError::invalid(TOO_MANY_STEPS));
    }
    row.steps = (0..n)
        .map(|k| Step {
            velocity: hits.get(&k).copied().unwrap_or(0),
            repeats: 1,
        })
        .collect();

    let mut lengths: Vec<i64> = played.iter().map(|p| p.length).collect();
    lengths.sort_unstable();
    let middle = lengths.get(lengths.len() / 2).copied().unwrap_or(0);
    let percent = (middle.clamp(0, size) * 100 + size / 2) / size;
    row.hit_len = u8::try_from(percent.clamp(1, 100)).unwrap_or(NEW_HIT_LEN);
    // Whole percents are at most half a percent off, and then whole ticks.
    let rounding = size / 200 + 1;
    let hit = (size * i64::from(row.hit_len) / 100).max(1);
    let changed = |(step, p): &&(i64, &Played)| {
        let now = hit.min(length - step * size);
        (now - p.length).abs() > rounding
    };
    fitted.relengthed += all_kept.iter().filter(changed).count();
    Ok(())
}
