//! Patterns as rows (step sequencer design, "How it lives in the song"):
//! a region's pattern out to the app and back, the hits it plays, and
//! `pattern.get`.

use crate::error::VizError;
use core_model::command::pattern::{PatternCmd, RowChange};
use core_model::document::Document;
use core_model::event::{Event, EventBody};
use core_model::ids::{DestId, EventId, LaneId, SeqId, StepRowId};
use core_model::pattern::{Step, StepPattern, StepRow, StepSize};
use core_model::time::{PPQ, Tick};
use serde_json::{Value, json};

/// How long a step is (core `StepSize`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum StepSizeRow {
    /// 1/4.
    Quarter,
    /// 1/4 triplet.
    QuarterT,
    /// 1/8.
    Eighth,
    /// 1/8 triplet.
    EighthT,
    /// 1/16.
    Sixteenth,
    /// 1/16 triplet.
    SixteenthT,
    /// 1/32.
    ThirtySecond,
    /// 1/32 triplet.
    ThirtySecondT,
}

impl From<StepSize> for StepSizeRow {
    fn from(s: StepSize) -> Self {
        match s {
            StepSize::Quarter => StepSizeRow::Quarter,
            StepSize::QuarterT => StepSizeRow::QuarterT,
            StepSize::Eighth => StepSizeRow::Eighth,
            StepSize::EighthT => StepSizeRow::EighthT,
            StepSize::Sixteenth => StepSizeRow::Sixteenth,
            StepSize::SixteenthT => StepSizeRow::SixteenthT,
            StepSize::ThirtySecond => StepSizeRow::ThirtySecond,
            StepSize::ThirtySecondT => StepSizeRow::ThirtySecondT,
        }
    }
}

impl From<StepSizeRow> for StepSize {
    fn from(s: StepSizeRow) -> Self {
        match s {
            StepSizeRow::Quarter => StepSize::Quarter,
            StepSizeRow::QuarterT => StepSize::QuarterT,
            StepSizeRow::Eighth => StepSize::Eighth,
            StepSizeRow::EighthT => StepSize::EighthT,
            StepSizeRow::Sixteenth => StepSize::Sixteenth,
            StepSizeRow::SixteenthT => StepSize::SixteenthT,
            StepSizeRow::ThirtySecond => StepSize::ThirtySecond,
            StepSizeRow::ThirtySecondT => StepSize::ThirtySecondT,
        }
    }
}

/// One step of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Record)]
pub struct StepCell {
    /// 16-bit velocity; 0 is off.
    pub velocity: u16,
    /// Even hits inside the step, 1–8.
    pub repeats: u8,
}

/// One row of a pattern: a note, and the steps that play it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct StepRowRow {
    /// Row ID, unique in its pattern only: copies share it, so name a row
    /// by its region and this together.
    pub id: u64,
    /// Display name.
    pub name: String,
    /// Note number 0–127.
    pub note: u8,
    /// Where the row plays (`None`: the track's destination).
    pub dest: Option<u64>,
    /// Row mute.
    pub mute: bool,
    /// How long each step is.
    pub size: StepSizeRow,
    /// A hit's length in percent of its share of the step, 1–100.
    pub hit_len: u8,
    /// The steps, 1–64.
    pub steps: Vec<StepCell>,
}

/// A region's pattern.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct PatternRow {
    /// The pattern's time at the region's start, in ticks.
    pub phase: i64,
    /// Swing: 50 (straight) to 75.
    pub swing: u8,
    /// The rows in display order.
    pub rows: Vec<StepRowRow>,
}

/// One note a pattern plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Record)]
pub struct PatternHitRow {
    /// The pattern's region.
    pub region: u64,
    /// The ID of its row, unique in `region` only.
    pub row: u64,
    /// The index of its step in the row.
    pub step: u32,
    /// Its start, in the sequence's ticks.
    pub tick: i64,
    /// Its length in ticks.
    pub length: i64,
    /// Note number 0–127.
    pub pitch: u8,
    /// 16-bit velocity.
    pub velocity: u16,
    /// Its row is muted (the region has a mute of its own).
    pub muted: bool,
}

/// The new value of one step of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Record)]
pub struct StepValueRow {
    /// The step's index in the row, from 0.
    pub step: u32,
    /// What it becomes.
    pub value: StepCell,
}

/// The pattern edits the Step Editor sends (core `PatternCmd`). A row is
/// named by its region and its ID together.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PatternEdit {
    /// Change steps of a row.
    SetSteps {
        /// The region.
        region: u64,
        /// Row ID in that region's pattern.
        row: u64,
        /// The steps that change.
        steps: Vec<StepValueRow>,
    },
    /// Change a row's settings; `None` leaves one.
    SetRow {
        /// The region.
        region: u64,
        /// Row ID in that region's pattern.
        row: u64,
        /// Display name.
        name: Option<String>,
        /// Note 0–127.
        note: Option<u8>,
        /// How many steps, 1–64: new ones are off, the last ones go.
        steps: Option<u8>,
        /// How long each step is.
        size: Option<StepSizeRow>,
        /// A hit's length in percent, 1–100.
        hit_len: Option<u8>,
        /// Row mute.
        mute: Option<bool>,
    },
    /// The pattern's swing, 50–75.
    SetSwing {
        /// The region.
        region: u64,
        /// The swing.
        swing: u8,
    },
}

/// A row's name as the song keeps it: by the rule of a track's.
fn row_name(name: &str) -> Result<String, VizError> {
    let valid = core_model::lane::valid_name(name).map(str::to_owned);
    valid.ok_or_else(|| {
        crate::events::bad("A row's name cannot be empty or hold control or zero-width characters")
    })
}

/// The core command of a pattern edit; a step no row can have is refused.
pub fn pattern_cmd(e: &PatternEdit) -> Result<PatternCmd, VizError> {
    Ok(match e {
        PatternEdit::SetSteps { region, row, steps } => PatternCmd::SetSteps {
            region: EventId(*region),
            row: StepRowId(*row),
            steps: steps
                .iter()
                .map(|s| {
                    let index = u8::try_from(s.step).map_err(|_| VizError::Model {
                        message: format!("no such step: {}", s.step),
                    })?;
                    let step = Step {
                        velocity: s.value.velocity,
                        repeats: s.value.repeats,
                    };
                    Ok((index, step))
                })
                .collect::<Result<_, VizError>>()?,
        },
        PatternEdit::SetRow {
            region,
            row,
            name,
            note,
            steps,
            size,
            hit_len,
            mute,
        } => PatternCmd::SetRow {
            region: EventId(*region),
            row: StepRowId(*row),
            change: RowChange {
                name: name.as_deref().map(row_name).transpose()?,
                note: *note,
                steps: *steps,
                size: size.map(StepSize::from),
                hit_len: *hit_len,
                mute: *mute,
            },
        },
        PatternEdit::SetSwing { region, swing } => PatternCmd::SetSwing {
            region: EventId(*region),
            swing: *swing,
        },
    })
}

/// A pattern as a row.
pub fn pattern_row(p: &StepPattern) -> PatternRow {
    PatternRow {
        phase: p.phase.0,
        swing: p.swing,
        rows: p
            .rows
            .iter()
            .map(|r| StepRowRow {
                id: r.id.0,
                name: r.name.clone(),
                note: r.note,
                dest: r.dest.map(|d| d.0),
                mute: r.mute,
                size: r.size.into(),
                hit_len: r.hit_len,
                steps: r
                    .steps
                    .iter()
                    .map(|s| StepCell {
                        velocity: s.velocity,
                        repeats: s.repeats,
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// The core pattern of a row. The core checks it when it is stored.
pub fn pattern_of(p: &PatternRow) -> StepPattern {
    StepPattern {
        phase: Tick(p.phase),
        swing: p.swing,
        rows: p
            .rows
            .iter()
            .map(|r| StepRow {
                id: StepRowId(r.id),
                name: r.name.clone(),
                note: r.note,
                dest: r.dest.map(DestId),
                mute: r.mute,
                size: r.size.into(),
                hit_len: r.hit_len,
                steps: r
                    .steps
                    .iter()
                    .map(|s| Step {
                        velocity: s.velocity,
                        repeats: s.repeats,
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// The hits of each pattern on the active take of `lane`, muted ones too:
/// region by region, each in time order, the first pass of a loop only.
pub fn pattern_hits(
    doc: &Document,
    seq: SeqId,
    lane: LaneId,
) -> Result<Vec<PatternHitRow>, VizError> {
    let take = doc.lane(seq, lane)?.active();
    let events = take.into_iter().flat_map(|t| t.events.values());
    Ok(events.flat_map(region_hits).collect())
}

/// The hits of one pass of `e`'s pattern; none without one.
pub fn region_hits(e: &Event) -> Vec<PatternHitRow> {
    let (Some(p), EventBody::MidiRegion { length, .. }) = (e.pattern(), &e.body) else {
        return Vec::new();
    };
    p.hits(*length)
        .iter()
        .filter_map(|h| {
            let row = p.rows.get(h.row)?;
            Some(PatternHitRow {
                region: e.id.0,
                row: row.id.0,
                step: u32::try_from(h.step).ok()?,
                tick: (e.tick + h.at).0,
                length: h.length.0,
                pitch: row.note,
                velocity: h.velocity,
                muted: row.mute,
            })
        })
        .collect()
}

/// One row of `pattern.get`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PatternReadRowRow {
    /// Row ID, unique in its pattern only.
    pub id: u64,
    /// Its name, safe to show.
    pub name: String,
    /// Note number 0–127.
    pub note: u8,
    /// Where the row plays (`None`: the track's destination).
    pub dest: Option<u64>,
    /// Row mute.
    pub mute: bool,
    /// How long each step is.
    pub size: StepSizeRow,
    /// A hit's length in percent, 1–100.
    pub hit_length: u8,
    /// The steps, as `pattern.set_steps` takes them.
    pub steps: String,
}

/// What `pattern.get` answers.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PatternReadRow {
    /// The region.
    pub region: u64,
    /// Its sequence.
    pub seq: u64,
    /// Its track.
    pub lane: u64,
    /// The region's name, safe to show.
    pub name: String,
    /// Where the region starts, in ticks.
    pub tick: i64,
    /// Its length in ticks.
    pub length: i64,
    /// The hits of one pass, muted rows counted.
    pub hits: u64,
    /// Swing: 50 (straight) to 75.
    pub swing: u8,
    /// Quarter notes until all rows start together again; `None` past 64
    /// bars.
    pub rows_meet_every: Option<f64>,
    /// The rows in display order.
    pub rows: Vec<PatternReadRowRow>,
}

/// The most bars `rows_meet_every` looks ahead.
const MEET_BARS: i64 = 64;

/// `v`, a stored velocity, of 127: the inverse of `input::upscale_velocity`,
/// but a hit never reads as off.
pub fn velocity7(v: u16) -> u8 {
    let seven = u8::try_from(v >> 9).unwrap_or(127);
    if v == 0 { 0 } else { seven.max(1) }
}

/// `row`'s steps as `core_control::pattern` reads and writes them.
pub(crate) fn steps_of(row: &StepRow) -> Vec<(u8, u8)> {
    let steps = row.steps.iter();
    steps.map(|s| (velocity7(s.velocity), s.repeats)).collect()
}

/// `pattern.get`: region `region`'s pattern. `Model` for anything else.
pub fn pattern_read(doc: &Document, region: u64) -> Result<PatternReadRow, VizError> {
    let (e, at) = doc.event(EventId(region))?;
    let (Some(p), EventBody::MidiRegion { length, .. }) = (e.pattern(), &e.body) else {
        return Err(VizError::Model {
            message: core_model::command::pattern::NOT_A_PATTERN.into(),
        });
    };
    let meter = doc.sequence(at.seq)?.meter.entry_at(e.tick).meter;
    let meets = p.meets_every(Tick(meter.bar_ticks() * MEET_BARS));
    Ok(PatternReadRow {
        region,
        seq: at.seq.0,
        lane: at.lane.0,
        name: core_model::diff::region_name(doc, e),
        tick: e.tick.0,
        length: length.0,
        hits: p.hit_count(*length),
        swing: p.swing,
        rows_meet_every: meets.map(|t| t.0 as f64 / PPQ as f64),
        rows: p
            .rows
            .iter()
            .map(|r| PatternReadRowRow {
                id: r.id.0,
                name: core_model::diff::shown_name(&r.name),
                note: r.note,
                dest: r.dest.map(|d| d.0),
                mute: r.mute,
                size: r.size.into(),
                hit_length: r.hit_len,
                steps: core_control::pattern::steps_text(&steps_of(r)),
            })
            .collect(),
    })
}

/// `pattern.get`'s answer as the channel writes it.
pub fn pattern_read_json(p: &PatternReadRow) -> Value {
    let rows = p.rows.iter().map(|r| {
        json!({
            "row": r.id, "name": r.name, "note": r.note, "destination": r.dest,
            "mute": r.mute, "size": StepSize::from(r.size).label(),
            "hit_length": r.hit_length, "steps": r.steps,
        })
    });
    json!({
        "region": p.region, "seq": p.seq, "track": p.lane, "name": p.name,
        "tick": p.tick, "length": p.length, "hits": p.hits, "swing": p.swing,
        "rows_meet_every": p.rows_meet_every,
        "rows": rows.collect::<Vec<_>>(),
    })
}

/// Whether any take of the song holds a pattern.
pub fn has_pattern(doc: &Document) -> bool {
    let lanes = doc.sequences().values().flat_map(|s| s.lanes.iter());
    let mut events = lanes
        .flat_map(|l| l.takes.iter())
        .flat_map(|t| t.events.values());
    events.any(|e| e.pattern().is_some())
}
