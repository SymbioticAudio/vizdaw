//! Strip Chart strokes as lines and editor commands (Swift
//! `StripLineBuilder` and `StripCommands`, `M/StripChart.swift:149-232`;
//! Plan 4d Rulings 15, 17, 22).
//!
//! Two deliberate changes from the Swift app (owner, B-014): a sideways
//! drag (its ends within [`FLAT_DRAG`] points in height) draws Oscillator,
//! Curved and Random over the row's whole range instead of the drag's
//! near-zero span, and on a note-value row the oscillator starts a quarter
//! period in ([`NOTE_PHASE`]), so notes on the grid don't all fall on a
//! sine's zero crossings.

use std::collections::BTreeMap;

use vizdaw_ffi::edit::EditCommand;
use vizdaw_ffi::modify::{ConditionRow, ConditionTest, ModifyRow, RuleRow, SelectModeRow};
use vizdaw_ffi::strip::{LineOpRow, LinePointRow, LineRow, LineShapeRow};

use super::lane::{StripLane, after};
use super::scale::{StripMode, StripScale};
use super::settings::{ShapeKind, StripChartSettings};
use crate::select_modify::line_title;

/// A pointer position in a row: a tick and a value on the row's scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StripPoint {
    pub tick: i64,
    pub value: i64,
}

/// A free line's points: ascending ticks, the later point winning on a
/// tick (`M/StripChart.swift:160-166`).
pub fn free_points(stroke: &[StripPoint]) -> Vec<LinePointRow> {
    let by_tick: BTreeMap<i64, i64> = stroke.iter().map(|p| (p.tick, p.value)).collect();
    by_tick
        .into_iter()
        .map(|(tick, value)| LinePointRow { tick, value })
        .collect()
}

/// A drag whose ends are at most this many points apart in height is
/// sideways (B-014).
pub const FLAT_DRAG: f32 = 4.;

/// Thousandths of a period an oscillator on a note-value row starts
/// later than the bar's phase: a quarter, a sine's peak (B-014).
pub const NOTE_PHASE: u16 = 250;

/// The values the bottom and top of `lane`'s row stand for under `s`: the
/// row's range, or in Modify the operation's amounts (Scale 0 to 200 %,
/// Add minus to plus half the range).
fn row_ends(lane: StripLane, s: &StripChartSettings) -> (i64, i64) {
    let range = lane.range();
    if s.mode != StripMode::Modify {
        return range;
    }
    let sc = StripScale::new(range, 0., s.row_height as f32);
    (
        sc.amount_at(sc.y(range.0), s.op),
        sc.amount_at(sc.y(range.1), s.op),
    )
}

/// Values `a` and `b` are within [`FLAT_DRAG`] points of each other on
/// `lane`'s row at the bar's row height. One unit is allowed for the
/// rounding of each pointer value.
fn sideways(lane: StripLane, s: &StripChartSettings, a: i64, b: i64) -> bool {
    let (lo, hi) = row_ends(lane, s);
    let units = (i128::from(hi) - i128::from(lo)).unsigned_abs() as f64;
    if units == 0. {
        return true;
    }
    let range = lane.range();
    let sc = StripScale::new(range, 0., s.row_height as f32);
    let points = f64::from(sc.y(range.0) - sc.y(range.1));
    let apart = a.abs_diff(b).saturating_sub(1) as f64;
    apart / units * points <= f64::from(FLAT_DRAG)
}

/// The line a drag from `a` to `b` on `lane`'s row draws
/// (`M/StripChart.swift:168-187`): its ends in time order (a right-to-left
/// drag is turned around), Flat holding `a`'s value, a Free line through
/// `stroke` (`[a, b]` when it is empty). A sideways drag with Oscillator,
/// Curved or Random spans the whole row (bottom to top); a note-value
/// row's oscillator starts [`NOTE_PHASE`] later.
pub fn stroke_line(
    lane: StripLane,
    a: StripPoint,
    b: StripPoint,
    stroke: &[StripPoint],
    s: &StripChartSettings,
    seed: u64,
) -> LineRow {
    let step = s.step.max(1);
    if s.shape == ShapeKind::Free {
        let points = if stroke.is_empty() {
            free_points(&[a, b])
        } else {
            free_points(stroke)
        };
        if let (Some(f), Some(l)) = (points.first().copied(), points.last().copied()) {
            return LineRow {
                from: f.tick,
                to: l.tick,
                start: f.value,
                end: l.value,
                step,
                shape: LineShapeRow::Free { points },
            };
        }
    }
    let (lo, hi) = if a.tick <= b.tick { (a, b) } else { (b, a) };
    if s.shape == ShapeKind::Flat {
        return LineRow {
            from: lo.tick,
            to: hi.tick,
            start: a.value,
            end: a.value,
            step,
            shape: LineShapeRow::Flat,
        };
    }
    let fills = matches!(
        s.shape,
        ShapeKind::Oscillator | ShapeKind::Curved | ShapeKind::Random
    );
    let (start, end) = if fills && lo.tick < hi.tick && sideways(lane, s, a.value, b.value) {
        row_ends(lane, s)
    } else {
        (lo.value, hi.value)
    };
    let shape = match s.shape_row(seed) {
        LineShapeRow::Oscillator {
            wave,
            period,
            phase,
        } if lane.is_note_value() => LineShapeRow::Oscillator {
            wave,
            period,
            phase: (phase + NOTE_PHASE) % 1000,
        },
        other => other,
    };
    LineRow {
        from: lo.tick,
        to: hi.tick,
        start,
        end,
        step,
        shape,
    }
}

/// The operation of a Draw or Modify line: Draw writes a series and sets a
/// note value; Modify uses the bar's operation
/// (`M/StripChart.swift:191-196`).
pub fn stroke_op(lane: StripLane, s: &StripChartSettings) -> LineOpRow {
    if s.mode != StripMode::Modify {
        return if lane.is_note_value() {
            LineOpRow::Set
        } else {
            LineOpRow::Draw
        };
    }
    s.op.row()
}

/// A line over `[from, to]` of the shown track; `selected_only` (⌥ at the
/// press) limits it to the selected events (`M/StripChart.swift:198-209`).
pub fn line_command(
    lane: StripLane,
    op: LineOpRow,
    line: LineRow,
    selected_only: bool,
) -> EditCommand {
    EditCommand::SelectAndModify {
        rule: Some(RuleRow {
            conditions: vec![ConditionRow {
                test: ConditionTest::TimeRange {
                    start: line.from,
                    end: after(line.to),
                },
                negate: false,
            }],
            match_all: true,
        }),
        mode: if selected_only {
            SelectModeRow::Refine
        } else {
            SelectModeRow::Select
        },
        modify: Some(ModifyRow::Line {
            target: lane.line_target(),
            op,
            line,
        }),
        to_copy: false,
    }
}

/// A Compress rectangle: the values in its time range onto its bottom
/// (`start`) and top (`end`), ticks and values both ordered
/// (`M/StripChart.swift:211-220`).
pub fn compress_command(
    lane: StripLane,
    a: StripPoint,
    b: StripPoint,
    step: i64,
    selected_only: bool,
) -> EditCommand {
    let rect = LineRow {
        from: a.tick.min(b.tick),
        to: a.tick.max(b.tick),
        start: a.value.min(b.value),
        end: a.value.max(b.value),
        step: step.max(1),
        shape: LineShapeRow::Flat,
    };
    line_command(lane, LineOpRow::Compress, rect, selected_only)
}

/// The eraser over `[from, to]`: the row's series goes; `None` for note
/// values and tempo (`M/StripChart.swift:222-226`).
pub fn erase_command(lane: StripLane, from: i64, to: i64) -> Option<EditCommand> {
    lane.erase_rule(from, to)
        .map(|rule| EditCommand::SelectAndModify {
            rule: Some(rule),
            mode: SelectModeRow::Select,
            modify: Some(ModifyRow::Delete),
            to_copy: false,
        })
}

/// The undo step's name (the core's, `M/StripChart.swift:228-231`).
pub fn stroke_label(lane: StripLane, op: LineOpRow) -> &'static str {
    line_title(&lane.line_target(), op)
}
