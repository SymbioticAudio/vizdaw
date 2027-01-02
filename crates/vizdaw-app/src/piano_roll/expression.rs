//! The Piano Roll's expression pane: the per-note controller kinds it
//! can show and the saved choice (Swift `ExpressionKind`).
//!
//! `S/` is `app/Sources/VizDAW`, `M/` is `VizDAWAppModel`, `E/` is
//! `VizDAWEditors`.

use std::collections::{BTreeMap, HashSet};

use serde_json::{Map, Value, json};
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef};
use vizdaw_ffi::events::{EventRow, PerNoteKindRow, PerNoteValueRow};

use crate::arrangement::{DEAD_ZONE, Point, TimeAxis};
use crate::document::DocumentModel;
use crate::editor::{DetailSlot, GESTURE_OPEN, Tool};
use crate::select_modify::GestureOrigin;

use super::SIDE;

/// The pane's accessibility group and the bar's toggle title
/// (`S/PianoRollPane.swift:71`).
pub const EXPRESSION: &str = "Expression";

/// A MIDI 2.0 per-note controller the pane shows
/// (`M/PianoRollSettings.swift:5-8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExpressionKind {
    PitchBend,
    Registered(u8),
    Assignable(u8),
}

impl ExpressionKind {
    /// The menu's kinds, in Swift's order (`M/PianoRollSettings.swift:10-13`).
    pub const CHOICES: [ExpressionKind; 11] = [
        ExpressionKind::PitchBend,
        ExpressionKind::Registered(1),
        ExpressionKind::Registered(2),
        ExpressionKind::Registered(3),
        ExpressionKind::Registered(7),
        ExpressionKind::Registered(10),
        ExpressionKind::Registered(74),
        ExpressionKind::Assignable(1),
        ExpressionKind::Assignable(2),
        ExpressionKind::Assignable(3),
        ExpressionKind::Assignable(4),
    ];

    /// `registeredNames` (`M/PianoRollSettings.swift:15-17`).
    fn registered_name(index: u8) -> Option<&'static str> {
        match index {
            1 => Some("Modulation"),
            2 => Some("Breath"),
            3 => Some("Pitch 7.25"),
            7 => Some("Volume"),
            10 => Some("Pan"),
            74 => Some("Timbre"),
            _ => None,
        }
    }

    /// The menu title (`M/PianoRollSettings.swift:35-41`).
    pub fn title(self) -> String {
        match self {
            ExpressionKind::PitchBend => "Per-Note Pitch Bend".to_string(),
            ExpressionKind::Registered(i) => match Self::registered_name(i) {
                Some(name) => format!("Registered {i} ({name})"),
                None => format!("Registered {i}"),
            },
            ExpressionKind::Assignable(i) => format!("Assignable {i}"),
        }
    }

    /// The pane header's label (`E/Expression.swift:76-82`).
    pub fn short_title(self) -> String {
        match self {
            ExpressionKind::PitchBend => "Bend".to_string(),
            ExpressionKind::Registered(i) => format!("Reg {i}"),
            ExpressionKind::Assignable(i) => format!("Asg {i}"),
        }
    }

    /// A note's value before its first point: centre for pitch bend
    /// (`M/PianoRollSettings.swift:44`).
    pub fn neutral(self) -> u32 {
        if self == ExpressionKind::PitchBend {
            0x8000_0000
        } else {
            0
        }
    }

    /// The engine's row (`M/PianoRollSettings.swift:27-33`).
    pub fn row(self) -> PerNoteKindRow {
        match self {
            ExpressionKind::PitchBend => PerNoteKindRow::PitchBend,
            ExpressionKind::Registered(index) => PerNoteKindRow::Registered { index },
            ExpressionKind::Assignable(index) => PerNoteKindRow::Assignable { index },
        }
    }

    /// The kind of an engine row (`M/PianoRollSettings.swift:19-25`).
    pub fn of_row(r: PerNoteKindRow) -> Self {
        match r {
            PerNoteKindRow::PitchBend => ExpressionKind::PitchBend,
            PerNoteKindRow::Registered { index } => ExpressionKind::Registered(index),
            PerNoteKindRow::Assignable { index } => ExpressionKind::Assignable(index),
        }
    }

    /// Swift's enum JSON: `{"pitchBend":{}}`, `{"registered":{"_0":n}}`
    /// or `{"assignable":{"_0":n}}` with `n` a byte.
    pub fn from_json(v: &Value) -> Option<Self> {
        let obj = v.as_object()?;
        let [(kind, payload)] = obj.iter().collect::<Vec<_>>()[..] else {
            return None;
        };
        let payload = payload.as_object()?;
        let index = |p: &Map<String, Value>| {
            p.get("_0")
                .and_then(Value::as_u64)
                .and_then(|n| u8::try_from(n).ok())
        };
        match kind.as_str() {
            "pitchBend" => Some(ExpressionKind::PitchBend),
            "registered" => index(payload).map(ExpressionKind::Registered),
            "assignable" => index(payload).map(ExpressionKind::Assignable),
            _ => None,
        }
    }

    /// The saved form, Swift's enum JSON.
    pub fn json(self) -> Value {
        match self {
            ExpressionKind::PitchBend => json!({"pitchBend": {}}),
            ExpressionKind::Registered(i) => json!({"registered": {"_0": i}}),
            ExpressionKind::Assignable(i) => json!({"assignable": {"_0": i}}),
        }
    }
}

/// The pane's accessibility label (`E/ExpressionPaneView.swift:215`).
pub fn group_label(kind: ExpressionKind) -> String {
    format!("Expression: {}", kind.title())
}

impl DocumentModel {
    /// Saves the pane's kind in the layout's `pianoRoll.expression`.
    pub fn set_roll_expression_kind(&mut self, kind: ExpressionKind) {
        self.update_layout(|l| l.piano_roll.expression = kind.json());
    }
}

/// The pane's height in points (`E/Expression.swift:7`).
pub const PANE_HEIGHT: f32 = 96.;
/// One stroke point is kept per this many points of x (`:9`).
pub const POINT_SPACING: f32 = 4.;
/// The pencil's title in the pane (`E/ExpressionPaneView.swift:159`).
pub const DRAW_EXPRESSION: &str = "Draw Expression";
/// The eraser's title in the pane.
pub const ERASE_EXPRESSION: &str = "Erase Expression";

/// A 32-bit value to y inside a pane `height` tall: the maximum at the
/// top, `inset` points kept free above and below (`E/PitchAxis.swift:78`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ValueAxis {
    height: f32,
    inset: f32,
}

impl ValueAxis {
    pub const INSET: f32 = 3.;

    pub fn new(height: f32, inset: f32) -> Self {
        let finite = |v: f32| if v.is_finite() { v } else { 0. };
        ValueAxis {
            height: finite(height),
            inset: finite(inset),
        }
    }

    fn span(&self) -> f64 {
        (f64::from(self.height) - 2. * f64::from(self.inset)).max(1.)
    }

    pub fn y(&self, v: u32) -> f32 {
        let f = f64::from(v) / f64::from(u32::MAX);
        (f64::from(self.inset) + self.span() * (1. - f)) as f32
    }

    pub fn value_at(&self, y: f32) -> u32 {
        if !y.is_finite() {
            return 0;
        }
        let f = (1. - (f64::from(y) - f64::from(self.inset)) / self.span()).clamp(0., 1.);
        if !f.is_finite() {
            return 0;
        }
        (f * f64::from(u32::MAX)).round() as u32
    }
}

/// One held value over `from..to` ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub from: i64,
    pub to: i64,
    pub value: u32,
}

/// A note's values of `kind` as steps over its span: `neutral` until the
/// first point, then each value until the next point or the note's end
/// (`E/Expression.swift:13-28`).
pub fn steps(n: &EventRow, kind: PerNoteKindRow, neutral: u32) -> Vec<Step> {
    let end = n.tick + n.duration.max(0);
    let mut out = Vec::new();
    let mut at = n.tick;
    let mut value = neutral;
    for p in n.per_note.iter().filter(|p| p.kind == kind) {
        let t = (n.tick + p.offset).clamp(n.tick, end);
        if t > at {
            out.push(Step {
                from: at,
                to: t,
                value,
            });
        }
        at = at.max(t);
        value = p.value;
    }
    out.push(Step {
        from: at,
        to: end,
        value,
    });
    out
}

/// The notes a stroke over `from..=to` edits: the selected ones among
/// those it overlaps, else all it overlaps (`:32-36`); never one its
/// region hides.
pub fn targets(notes: &[EventRow], from: i64, to: i64, selected: &HashSet<u64>) -> Vec<u64> {
    let under: Vec<&EventRow> = notes
        .iter()
        .filter(|n| !n.hidden && n.tick <= to && n.tick + n.duration >= from)
        .collect();
    let chosen: Vec<u64> = under
        .iter()
        .filter(|n| selected.contains(&n.id))
        .map(|n| n.id)
        .collect();
    if chosen.is_empty() {
        under.iter().map(|n| n.id).collect()
    } else {
        chosen
    }
}

/// Stroke points (time-area coordinates) as values, ascending, one per
/// `POINT_SPACING` points; on one tick the later point wins. The last
/// point replaces a close kept point, but never the first (`:42-59`).
pub fn points(stroke: &[Point], time: &TimeAxis, values: &ValueAxis) -> Vec<PerNoteValueRow> {
    let spacing = TimeAxis::clamp_tick(f64::from(POINT_SPACING) * time.ticks_per_point()).max(1);
    let mut by_tick: BTreeMap<i64, u32> = BTreeMap::new();
    for p in stroke {
        by_tick.insert(time.tick_at(p.x), values.value_at(p.y));
    }
    let count = by_tick.len();
    let mut out: Vec<PerNoteValueRow> = Vec::new();
    for (i, (tick, value)) in by_tick.into_iter().enumerate() {
        let row = PerNoteValueRow { tick, value };
        match out.last() {
            Some(last) if tick - last.tick < spacing => {
                if i != count - 1 {
                    continue;
                }
                if out.len() > 1 {
                    let end = out.len() - 1;
                    out[end] = row;
                } else {
                    out.push(row);
                }
            }
            _ => out.push(row),
        }
    }
    out
}

/// A stroke's full target: one `SetPerNote` over its time range (`:62-73`).
pub fn command(
    stroke: &[Point],
    erase: bool,
    kind: PerNoteKindRow,
    notes: &[EventRow],
    selected: &HashSet<u64>,
    time: &TimeAxis,
    values: &ValueAxis,
) -> Option<EditCommand> {
    let lo = stroke.iter().map(|p| p.x).min_by(f32::total_cmp)?;
    let hi = stroke.iter().map(|p| p.x).max_by(f32::total_cmp)?;
    let from = time.tick_at(lo);
    let to = time.tick_at(hi);
    let events = targets(notes, from, to, selected);
    if events.is_empty() {
        return None;
    }
    let points = if erase {
        Vec::new()
    } else {
        points(stroke, time, values)
    };
    Some(EditCommand::Event {
        edit: EventEdit::SetPerNote {
            events,
            kind,
            from,
            to,
            points,
        },
    })
}

/// The pane's frame for one pointer event: the time axis and the pane's
/// height, in pane points (x includes the side column, y runs from the
/// pane's top).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExpressionFrame {
    pub axis: TimeAxis,
    pub height: f32,
}

/// A stroke in progress: its points (time-area coordinates), whether it
/// erases, where and on which track it was pressed, and the gesture it
/// opened.
#[derive(Debug, Clone, Default)]
pub struct ExpressionStroke {
    points: Vec<Point>,
    erasing: bool,
    start: Option<Point>,
    /// The Insert Into track at the press.
    lane: Option<LaneRef>,
    serial: Option<u64>,
}

impl ExpressionStroke {
    /// A press is held (not yet released or cancelled).
    pub fn pressing(&self) -> bool {
        self.start.is_some()
    }

    /// The stroke opened a gesture.
    pub fn open(&self) -> bool {
        self.serial.is_some()
    }
}

impl DocumentModel {
    /// A press on the pane (`E/ExpressionPaneView.swift:119-127`); the side
    /// column starts nothing.
    pub fn expression_began_in(&mut self, slot: DetailSlot, s: &mut ExpressionStroke, at: Point) {
        *s = ExpressionStroke::default();
        if at.x < SIDE {
            return;
        }
        s.erasing = self.tool() == Tool::Eraser;
        s.start = Some(at);
        s.lane = self.roll_edit_lane_in(slot);
        s.points = vec![Point {
            x: at.x - SIDE,
            y: at.y,
        }];
    }

    /// The pointer moved with the button down (`:129-137`).
    pub fn expression_moved_in(
        &mut self,
        slot: DetailSlot,
        s: &mut ExpressionStroke,
        f: &ExpressionFrame,
        to: Point,
    ) {
        let Some(start) = s.start else { return };
        s.points.push(Point {
            x: to.x.max(SIDE) - SIDE,
            y: to.y,
        });
        if !s.open() {
            if (to.x - start.x).hypot(to.y - start.y) <= DEAD_ZONE {
                return;
            }
            if self.insert_into_moved(slot, s.lane) {
                *s = ExpressionStroke::default();
                return;
            }
            let Some(lane) = s.lane else { return };
            // The stroke goes, so that the held press does not ask again.
            if self.refuse_locked(&[(lane.seq, lane.lane)]) {
                *s = ExpressionStroke::default();
                return;
            }
            if self.begin_gesture_from(
                stroke_label(s),
                vec![(lane.seq, lane.lane)],
                GestureOrigin::Expression,
            ) {
                s.serial = self.gesture_serial();
            }
        }
        if s.open() && self.gesture_serial() == s.serial {
            let c = self.expression_command(slot, s, f);
            self.update_gesture(c);
        }
    }

    /// The release: the stroke's end, or a tap (`:139-157`).
    pub fn expression_ended_in(
        &mut self,
        slot: DetailSlot,
        s: &mut ExpressionStroke,
        f: &ExpressionFrame,
    ) {
        if s.pressing() {
            if s.open() {
                if self.gesture_serial() == s.serial {
                    let c = self.expression_command(slot, s, f);
                    self.end_gesture(c);
                }
            } else if !self.insert_into_moved(slot, s.lane)
                && let (Some(c), Some(lane)) = (self.expression_command(slot, s, f), s.lane)
                && !self.refuse_locked(&[(lane.seq, lane.lane)])
            {
                // A tap is one step named like a stroke.
                let pending = self.gesture().is_some();
                if self.begin_gesture_from(
                    stroke_label(s),
                    vec![(lane.seq, lane.lane)],
                    GestureOrigin::Expression,
                ) {
                    self.end_gesture(Some(c));
                } else if pending {
                    self.set_status(Some(GESTURE_OPEN.into()));
                }
            }
        }
        *s = ExpressionStroke::default();
    }

    /// Escape, or the pane leaving its window: the stroke is dropped and
    /// its gesture aborted, only when it is the stroke's own. True when
    /// anything was held (`:168-173`).
    pub fn expression_cancel_in(&mut self, _slot: DetailSlot, s: &mut ExpressionStroke) -> bool {
        let held = s.pressing();
        if s.open() && self.gesture_serial() == s.serial {
            self.cancel_gesture();
        }
        *s = ExpressionStroke::default();
        held
    }

    /// The stroke's full target now (`:176-179`).
    fn expression_command(
        &self,
        slot: DetailSlot,
        s: &ExpressionStroke,
        f: &ExpressionFrame,
    ) -> Option<EditCommand> {
        let lane = self.roll_edit_lane_in(slot)?;
        let notes = self.roll_notes_in(slot, lane);
        let selected: HashSet<u64> = self.selection().events.iter().copied().collect();
        let values = ValueAxis::new(f.height, ValueAxis::INSET);
        command(
            &s.points,
            s.erasing,
            self.layout().piano_roll.expression_kind().row(),
            &notes,
            &selected,
            &f.axis,
            &values,
        )
    }
}

fn stroke_label(s: &ExpressionStroke) -> &'static str {
    if s.erasing {
        ERASE_EXPRESSION
    } else {
        DRAW_EXPRESSION
    }
}
