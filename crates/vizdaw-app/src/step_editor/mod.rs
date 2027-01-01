//! The Step Editor apart from drawing (step sequencer design, "What you
//! see"): [`frame`] turns a pattern and what is selected in it into every
//! text, position and state a view draws. The view itself (the selected
//! step and row, the bar shown, the lower lane) is the editor's own: it is
//! neither saved with the song nor undone.
//!
//! A row is always named by its region and its ID together, as two
//! patterns can have rows with the same ID (a copy, the pieces of a split).

mod commands;
mod entry;
mod model;
mod overview;

use std::sync::Arc;

use core_model::command::event::note_name;
use core_model::pattern::StepSize;
use vizdaw_ffi::pattern::{StepRowRow, velocity7};

pub use commands::{
    NO_EDITOR, RowChange, create_in, enabled, is_command, is_on, repeats, run, run_key,
};
pub(crate) use entry::Entered;
pub use entry::NO_TIES;
pub(crate) use model::StepEditors;
pub use overview::{Overview, OverviewBar, OverviewHit};

use crate::arrangement::beat_ticks;
use crate::document::DocumentModel;
use crate::editor::{DetailEditorKind, DetailSlot};
use model::OpenPattern;

/// What the lane under the steps shows for the selected row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LowerLane {
    #[default]
    Velocity,
    Repeats,
}

/// What is selected and shown in one Step Editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StepEditorView {
    /// The pattern's region.
    pub region: u64,
    /// The selected row's ID in that region's pattern.
    pub row: u64,
    /// The selected step's index in the row, from 0.
    pub step: u32,
    /// The bar shown: 0 is the one the region starts in.
    pub bar: i64,
    pub lower: LowerLane,
}

/// One step as drawn in the bar shown, cut at the ends of the bar and of
/// the region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// The row's ID in the pattern shown.
    pub row: u64,
    /// The step's index in its row, from 0.
    pub step: u32,
    /// The part shown, in the sequence's ticks.
    pub start: i64,
    pub end: i64,
    /// The whole step. Where this is not the part shown, the step goes on
    /// over the end of the bar or region: it is one step, and its repeats
    /// divide the whole of it.
    pub whole_start: i64,
    pub whole_end: i64,
    /// The step has come before in this region: a change here changes that
    /// one.
    pub later_pass: bool,
    /// 1–127; 0 is off.
    pub velocity: u8,
    pub repeats: u8,
    /// "Kick step 5, velocity 100, 3 repeats".
    pub name: String,
}

/// The bar shown, cut at the region's ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarFrame {
    /// 0 is the bar the region starts in.
    pub index: i64,
    /// How many bars the region touches.
    pub count: i64,
    /// The song's number of the bar.
    pub number: i64,
    pub start: i64,
    pub end: i64,
    /// The beats of the bar inside the region.
    pub beats: Vec<i64>,
    /// The first of `beats` in its bar, from 1.
    pub first_beat: i64,
}

/// How a row's length sits in the bar, which gives it its colour; its
/// words ("3 beats", "6 in a bar") say the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RowInk {
    /// It fills whole bars.
    Bar,
    /// In triplets, and it fills whole bars.
    Triplet,
    /// It ends inside a bar, and drifts against the others.
    Drifting,
}

/// A row's head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowFrame {
    pub id: u64,
    pub name: String,
    pub note: u8,
    /// "C2".
    pub note_name: String,
    pub muted: bool,
    pub steps: u32,
    /// "1/16T".
    pub size: &'static str,
    /// The row's length: "3 beats", "6 in a bar".
    pub words: String,
    pub ink: RowInk,
    /// In percent of a step.
    pub hit_len: u8,
    pub selected: bool,
    /// The edge to drag: where the row's first pass ends, if that is in
    /// the bar shown. None in a pattern that was split or trimmed at its
    /// start: there the row moves as it gets longer, away from the
    /// pointer, so only − and + change its length.
    pub end: Option<i64>,
}

/// One bar of the lower lane.
#[derive(Debug, Clone, PartialEq)]
pub struct LowerBar {
    pub step: u32,
    /// Its step's ticks, as its cell has them.
    pub start: i64,
    pub end: i64,
    pub later_pass: bool,
    /// 0 to 1.
    pub height: f64,
    pub label: String,
}

/// The lane under the steps: the selected row's velocity or repeats.
#[derive(Debug, Clone, PartialEq)]
pub struct LowerFrame {
    pub lane: LowerLane,
    /// "Kick step 5, velocity 100, 3 repeats": the selected step.
    pub text: String,
    /// The steps that are on.
    pub bars: Vec<LowerBar>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BottomFrame {
    pub swing: u8,
    /// "Straight", or "56 %".
    pub swing_text: String,
    /// How many hits Spread places.
    pub hits: u32,
    /// "5 of 12".
    pub hits_text: String,
}

/// Everything one Step Editor draws.
#[derive(Debug, Clone, PartialEq)]
pub struct StepFrame {
    pub view: StepEditorView,
    /// The region's name, or its track's.
    pub name: String,
    /// The region is muted.
    pub muted: bool,
    /// "Rows meet every 3 bars".
    pub meets: String,
    pub overview: Overview,
    pub bar: BarFrame,
    pub rows: Vec<RowFrame>,
    /// Row by row, each in time order.
    pub cells: Vec<Cell>,
    pub lower: LowerFrame,
    pub bottom: BottomFrame,
}

/// What a Step Editor with no pattern says, and the command its button
/// runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepOffer {
    pub title: &'static str,
    pub text: &'static str,
    pub button: &'static str,
    pub command: &'static str,
}

const OFFER: StepOffer = StepOffer {
    title: "No pattern here",
    text: "Create a pattern on this track, or double-click one in the arrangement.",
    button: "Create Pattern",
    command: commands::CREATE,
};

/// The offer `slot` shows: a Step Editor with no pattern. Its button runs
/// [`create_in`].
pub fn offer(d: &DocumentModel, slot: DetailSlot) -> Option<StepOffer> {
    let kind = d.detail_in(slot)?.kind;
    (kind == DetailEditorKind::StepEditor && d.step_pattern(slot).is_none()).then_some(OFFER)
}

/// Everything drawn, decided here: header, overview, rows, cells of the bar
/// shown, lower lane, bottom bar. `None` without a pattern ([`offer`]).
pub fn frame(d: &DocumentModel, slot: DetailSlot) -> Option<StepFrame> {
    let p = d.step_pattern(slot)?;
    let view = d.step_view(slot)?;
    let bar = p.bar(view.bar);
    let cells: Vec<Cell> = p
        .rows
        .rows
        .iter()
        .flat_map(|r| cells_of(&p, r, &bar))
        .collect();
    let row = p.row(view.row)?;
    let on = row.steps.iter().filter(|s| s.velocity > 0).count() as u32;
    let steps = row.steps.len() as u32;
    let hits = d.spread_hits(slot).unwrap_or(on).min(steps);
    let swing = p.rows.swing;
    Some(StepFrame {
        view,
        name: p.name.clone(),
        muted: p.muted,
        meets: overview::meets_text(&p),
        overview: d.step_overview(&p),
        rows: p
            .rows
            .rows
            .iter()
            .map(|r| RowFrame {
                id: r.id,
                name: r.name.clone(),
                note: r.note,
                note_name: note_name(r.note),
                muted: r.mute,
                steps: r.steps.len() as u32,
                size: StepSize::from(r.size).label(),
                words: overview::row_words(&p, r),
                ink: overview::row_ink(&p, r),
                hit_len: r.hit_len,
                selected: r.id == view.row,
                end: p.dragged_end(r).filter(|e| bar.start < *e && *e <= bar.end),
            })
            .collect(),
        lower: LowerFrame {
            lane: view.lower,
            text: step_name(row, view.step),
            bars: cells
                .iter()
                .filter(|c| c.row == view.row && c.velocity > 0)
                .map(|c| lower_bar(c, view.lower))
                .collect(),
        },
        bottom: BottomFrame {
            swing,
            swing_text: if swing == 50 {
                "Straight".into()
            } else {
                format!("{swing} %")
            },
            hits,
            hits_text: format!("{hits} of {steps}"),
        },
        bar,
        cells,
    })
}

fn lower_bar(c: &Cell, lane: LowerLane) -> LowerBar {
    let (value, most) = match lane {
        LowerLane::Velocity => (c.velocity, 127.),
        LowerLane::Repeats => (c.repeats, 8.),
    };
    LowerBar {
        step: c.step,
        start: c.start,
        end: c.end,
        later_pass: c.later_pass,
        height: f64::from(value) / most,
        label: value.to_string(),
    }
}

/// "Kick step 5, velocity 100, 3 repeats"; "Kick step 5, off".
fn step_name(r: &StepRowRow, step: u32) -> String {
    let mut out = format!("{} step {}", r.name, step + 1);
    match r.steps.get(step as usize) {
        Some(s) if s.velocity > 0 => {
            out.push_str(&format!(", velocity {}", velocity7(s.velocity)));
            if s.repeats > 1 {
                out.push_str(&format!(", {} repeats", s.repeats));
            }
        }
        _ => out.push_str(", off"),
    }
    out
}

/// Row `r`'s steps that `bar` shows.
fn cells_of(p: &OpenPattern, r: &StepRowRow, bar: &BarFrame) -> Vec<Cell> {
    let size = StepSize::from(r.size).ticks();
    let count = r.steps.len() as i64;
    let phase = p.row_phase(r);
    // The step under the region's start.
    let first = phase.div_euclid(size);
    let mut k = (bar.start - p.start + phase).div_euclid(size);
    let mut out = Vec::new();
    loop {
        let start = p.start - phase + k * size;
        if start >= bar.end || count == 0 {
            return out;
        }
        let step = k.rem_euclid(count) as u32;
        let later_pass = k - first >= count;
        let s = r.steps[step as usize];
        let mut name = step_name(r, step);
        if later_pass {
            name.push_str(", later pass");
        }
        out.push(Cell {
            row: r.id,
            step,
            start: start.max(bar.start),
            end: (start + size).min(bar.end),
            whole_start: start,
            whole_end: start + size,
            later_pass,
            velocity: velocity7(s.velocity),
            repeats: s.repeats,
            name,
        });
        k += 1;
    }
}

/// The beats of a bar from `start`, inside `from..to`.
fn beats(bar: &crate::arrangement::Bar, from: i64, to: i64) -> Vec<i64> {
    let beat = beat_ticks(&bar.meter).max(1);
    let all = (0..i64::from(bar.meter.num)).map(|i| bar.start + i * beat);
    all.filter(|t| (from..to).contains(t)).collect()
}

/// The hits of a pattern, shared with what drew them last.
pub(crate) type Hits = Arc<[OverviewHit]>;
