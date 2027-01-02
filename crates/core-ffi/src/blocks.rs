//! Arrangement blocks (spec §3.1, Plan Ruling 5): a lane's active take
//! grouped for the arrangement. A reference, a MIDI region and an audio
//! region are each their own block; only loose events (ownable events no
//! region owns, as in an unmigrated song) group by the rule. Automation
//! points are in no block (slice midi-regions Task 8).

use crate::error::VizError;
use crate::events::{EventKindRow, EventRow, bad, lane_events};
use crate::selection::TickRange;
use core_model::document::Document;
use core_model::ids::{EventId, LaneId, SeqId};
use core_model::meter::MeterMap;
use core_model::midi_region::{gap_groups, has_loose};
use core_model::time::{BarBeatUnit, Tick};
use std::collections::BTreeSet;

/// How a lane's events group into blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum BlockRule {
    /// A new block starts after at least `ticks` (minimum 1) of silence.
    SilenceGap {
        /// Gap size in ticks.
        ticks: i64,
    },
    /// Blocks of `bars` bars, counted from bar 1.
    FixedBars {
        /// Bars per block (minimum 1).
        bars: u32,
    },
    /// One block for all events.
    WholeLane,
}

/// What a block holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum BlockKind {
    /// Loose events, grouped by the block rule.
    Events,
    /// One reference event.
    Reference,
    /// One MIDI region.
    MidiRegion,
    /// One audio region.
    AudioRegion,
}

/// One arrangement block.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct BlockRow {
    /// First tick.
    pub start: i64,
    /// End tick (exclusive; equal to `start` for zero-length content).
    pub end: i64,
    /// Kind.
    pub kind: BlockKind,
    /// The events in the block, in time order.
    pub events: Vec<u64>,
    /// The referenced sequence's name, for reference blocks.
    pub label: Option<String>,
    /// The referenced sequence, for reference blocks.
    pub ref_seq: Option<u64>,
    /// Every event in the block is muted.
    pub muted: bool,
    /// The region, for MIDI and audio region blocks (their `events` is
    /// `[region]`, and `start`/`end` are its window).
    #[uniffi(default = None)]
    pub region: Option<u64>,
    /// A MIDI region's repeats: 1 plays once, 0 loops until the next
    /// region; 1 for every other block.
    #[uniffi(default = 1)]
    pub loops: u32,
    /// A region's name (`None`: unnamed, and for other blocks).
    #[uniffi(default = None)]
    pub name: Option<String>,
    /// It is a MIDI region that plays a pattern.
    #[uniffi(default = false)]
    pub pattern: bool,
}

struct Group {
    start: i64,
    end: i64,
    events: Vec<u64>,
    muted: bool,
    /// The bar span `[start, end)` of a fixed-bars group.
    bars: Option<(i64, i64)>,
}

impl Group {
    fn finish(self) -> BlockRow {
        let (start, end) = self.bars.unwrap_or((self.start, self.end));
        BlockRow {
            start,
            end,
            kind: BlockKind::Events,
            events: self.events,
            label: None,
            ref_seq: None,
            muted: self.muted,
            region: None,
            loops: 1,
            name: None,
            pattern: false,
        }
    }
}

/// The span `[start, end)` of the `bars`-bar group holding `tick`.
fn bar_span(meter: &MeterMap, tick: i64, bars: u32) -> (i64, i64) {
    let n = i32::try_from(bars.max(1)).unwrap_or(i32::MAX);
    let bar = meter.tick_to_bbu(Tick(tick), 1).bar;
    let first = (bar - 1).div_euclid(n).saturating_mul(n).saturating_add(1);
    let at = |bar: i32| {
        meter
            .bbu_to_tick(
                BarBeatUnit {
                    bar,
                    beat: 1,
                    unit: 0,
                },
                1,
            )
            .0
    };
    (at(first), at(first.saturating_add(n)))
}

fn reference_block(doc: &Document, r: &EventRow) -> BlockRow {
    let label = r
        .ref_seq
        .and_then(|s| doc.sequence(SeqId(s)).ok())
        .map_or_else(|| "Missing sequence".to_string(), |s| s.name.clone());
    BlockRow {
        start: r.tick,
        end: r.tick.saturating_add(r.duration.max(0)),
        kind: BlockKind::Reference,
        events: vec![r.id],
        label: Some(label),
        ref_seq: r.ref_seq,
        muted: r.mute,
        region: None,
        loops: 1,
        name: None,
        pattern: false,
    }
}

/// A MIDI or audio region's own block: its window, named as it is.
pub fn region_block(r: &EventRow, kind: BlockKind) -> BlockRow {
    BlockRow {
        start: r.tick,
        end: r.tick.saturating_add(r.duration.max(0)),
        kind,
        events: vec![r.id],
        label: None,
        ref_seq: None,
        muted: r.mute,
        region: Some(r.id),
        loops: if kind == BlockKind::MidiRegion {
            r.ref_loops
        } else {
            1
        },
        name: r.region_name.clone(),
        pattern: r.pattern.is_some(),
    }
}

/// Each repeat's span after MIDI region `region` on track `lane` of
/// `seq`, in time order (`core_model::query::loop_ghosts`): the lighter
/// copies the arrangement draws after a looped region's box. Refuses a
/// region that is not on that track.
pub fn loop_ghosts(
    doc: &Document,
    seq: SeqId,
    lane: LaneId,
    region: EventId,
) -> Result<Vec<TickRange>, VizError> {
    let loc = doc.locate(region).map_err(|e| bad(&e.to_string()))?;
    if (loc.seq, loc.lane) != (seq, lane) {
        return Err(bad(&format!("event {region} is not on that track")));
    }
    Ok(core_model::query::loop_ghosts(doc, region)
        .map_err(|e| bad(&e.to_string()))?
        .into_iter()
        .map(|(a, b)| TickRange {
            start: a.0,
            end: b.0,
        })
        .collect())
}

/// Whether any track of `seq` holds a loose ownable event, so the block
/// rule still matters (false for an unknown sequence).
pub fn has_loose_events(doc: &Document, seq: SeqId) -> bool {
    has_loose(doc, seq)
}

/// The blocks of `lane` under `rule`, sorted by start, then end.
pub fn blocks(
    doc: &Document,
    seq: SeqId,
    lane: LaneId,
    rule: BlockRule,
) -> Result<Vec<BlockRow>, VizError> {
    let meter = &doc.sequence(seq)?.meter;
    let rows = lane_events(doc, seq, lane, 0)?.events;
    let mut out = Vec::new();
    let mut rest: Vec<&EventRow> = Vec::new();
    // An event whose owner is not on this take still shows, as loose.
    let regions: BTreeSet<u64> = rows
        .iter()
        .filter(|r| r.kind == EventKindRow::MidiRegion)
        .map(|r| r.id)
        .collect();
    for r in &rows {
        match r.kind {
            EventKindRow::Reference => out.push(reference_block(doc, r)),
            EventKindRow::MidiRegion => out.push(region_block(r, BlockKind::MidiRegion)),
            EventKindRow::AudioRegion => out.push(region_block(r, BlockKind::AudioRegion)),
            EventKindRow::Automation => {}
            _ if r.region.is_some_and(|o| regions.contains(&o)) => {}
            _ => rest.push(r),
        }
    }
    let end_of = |r: &EventRow| r.tick.saturating_add(r.duration.max(0));
    match rule {
        BlockRule::SilenceGap { ticks } => {
            let spans: Vec<(Tick, Tick)> = rest
                .iter()
                .map(|r| (Tick(r.tick), Tick(end_of(r))))
                .collect();
            for g in gap_groups(&spans, Tick(ticks)) {
                let members: Vec<&EventRow> = g
                    .members
                    .iter()
                    .filter_map(|&i| rest.get(i).copied())
                    .collect();
                out.push(
                    Group {
                        start: g.start.0,
                        end: g.end.0,
                        events: members.iter().map(|r| r.id).collect(),
                        muted: members.iter().all(|r| r.mute),
                        bars: None,
                    }
                    .finish(),
                );
            }
        }
        BlockRule::FixedBars { .. } | BlockRule::WholeLane => {
            let mut group: Option<Group> = None;
            for r in rest {
                let end = end_of(r);
                let bars = match rule {
                    BlockRule::FixedBars { bars } => Some(bar_span(meter, r.tick, bars)),
                    _ => None,
                };
                match group.as_mut() {
                    Some(g) if g.bars == bars => {
                        g.end = g.end.max(end);
                        g.events.push(r.id);
                        g.muted &= r.mute;
                    }
                    _ => {
                        if let Some(g) = group.take() {
                            out.push(g.finish());
                        }
                        group = Some(Group {
                            start: r.tick,
                            end,
                            events: vec![r.id],
                            muted: r.mute,
                            bars,
                        });
                    }
                }
            }
            if let Some(g) = group {
                out.push(g.finish());
            }
        }
    }
    out.sort_by_key(|b| (b.start, b.end));
    Ok(out)
}
