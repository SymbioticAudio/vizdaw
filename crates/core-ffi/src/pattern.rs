//! Patterns as rows (step sequencer design, "How it lives in the song"):
//! a region's pattern out to the app and back, and the hits it plays.

use crate::error::VizError;
use core_model::document::Document;
use core_model::event::{Event, EventBody};
use core_model::ids::{DestId, LaneId, SeqId, StepRowId};
use core_model::pattern::{Step, StepPattern, StepRow, StepSize};
use core_model::time::Tick;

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
