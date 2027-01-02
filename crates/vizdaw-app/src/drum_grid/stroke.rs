//! Paint and erase strokes as one undo step each (`M/DrumGridModel.swift:
//! 182-270`, Plan 4e Rulings 5-7). A press keeps its target by sequence,
//! track and row ID; nothing opens until the pointer moves or a click has
//! something to change. The stroke keeps the serial of the gesture it
//! opened and touches only that gesture, so a stroke whose gesture went
//! under it cannot end another editor's (slice 10c Outcome 5). Each slot's
//! grid has its own stroke; the `*_in` methods take the slot and the plain
//! names are the pane's.

use vizdaw_ffi::VizError;
use vizdaw_ffi::drum::{
    DrumGridSettingsRow, DrumHitRow, DrumStrokeRow, drum_stroke_begin, drum_stroke_command,
    drum_stroke_extend,
};
use vizdaw_ffi::edit::EditCommand;

use super::{ERASE_LABEL, PAINT_LABEL};
use crate::document::DocumentModel;
use crate::editor::{DetailSlot, GESTURE_OPEN, SlotStates};
use crate::pattern_hits::PatternGround;
use crate::select_modify::GestureOrigin;

/// Extends a stroke to the pointer (the core's `drum_stroke_extend`; a
/// test seam, `set_drum_extend_for_test`).
pub type DrumExtend = fn(
    DrumStrokeRow,
    Vec<DrumHitRow>,
    i64,
    i64,
    Option<u8>,
    DrumGridSettingsRow,
) -> Result<DrumStrokeRow, VizError>;

/// The stroke in progress and what it was pressed on.
pub(super) struct DrumStroke {
    stroke: DrumStrokeRow,
    seq: u64,
    lane: u64,
    row: u64,
    /// The row's hits at the press.
    hits: Vec<DrumHitRow>,
    /// Where the track takes no hit, as it was at the press.
    ground: Option<PatternGround>,
    /// The serial of the gesture it opened (`None`: none yet).
    serial: Option<u64>,
}

impl DocumentModel {
    /// The pane's stroke in progress.
    pub fn drum_stroke(&self) -> Option<&DrumStrokeRow> {
        self.drum_stroke_in(DetailSlot::Pane)
    }

    /// `slot`'s stroke in progress.
    pub fn drum_stroke_in(&self, slot: DetailSlot) -> Option<&DrumStrokeRow> {
        self.drum_grid_in(slot)?.stroke.as_ref().map(|s| &s.stroke)
    }

    /// Every later extend, in every grid, calls `f` instead of the core's.
    pub fn set_drum_extend_for_test(&mut self, f: DrumExtend) {
        self.drum_extend = Some(f);
    }

    /// The open gesture is `s`'s own.
    fn drum_owns(&self, s: &DrumStroke) -> bool {
        s.serial.is_some() && self.gesture_serial() == s.serial
    }

    fn take_drum_stroke(&mut self, slot: DetailSlot) -> Option<DrumStroke> {
        self.drum_grid_mut(slot)?.stroke.take()
    }

    /// A press in the pane's grid.
    #[allow(clippy::too_many_arguments)]
    pub fn drum_stroke_began(
        &mut self,
        lane: usize,
        row: usize,
        at: i64,
        snapped: i64,
        grab: i64,
        velocity: Option<u8>,
        erase: bool,
    ) {
        self.drum_stroke_began_in(
            DetailSlot::Pane,
            lane,
            row,
            at,
            snapped,
            grab,
            velocity,
            erase,
        );
    }

    /// A press in `slot`'s grid on row `row` of shown track `lane` at tick
    /// `at` (`snapped`: on the shared edit grid; `grab`: a hit's least
    /// width in ticks; `velocity`: the row's velocity lane under the
    /// pointer; `erase`: the eraser). The grid becomes the one pressed in
    /// last. A stroke still held there (its release was lost) is cancelled
    /// first; indexes that do not exist do nothing.
    #[allow(clippy::too_many_arguments)]
    pub fn drum_stroke_began_in(
        &mut self,
        slot: DetailSlot,
        lane: usize,
        row: usize,
        at: i64,
        snapped: i64,
        grab: i64,
        velocity: Option<u8>,
        erase: bool,
    ) {
        if self.drum_stroke_in(slot).is_some() {
            self.drum_stroke_cancelled_in(slot);
        }
        let Some(seq) = self.drum_seq_in(slot) else {
            return;
        };
        self.drum_grid_pressed(slot);
        let lanes = self.drum_lanes_in(slot);
        let Some(l) = lanes.get(lane) else { return };
        let Some(r) = l.rows.get(row) else { return };
        self.drum_select_in(slot, lane, row);
        let Ok(stroke) = drum_stroke_begin(
            lane as u32,
            row as u32,
            super::model::heard_hits(r),
            at,
            snapped,
            grab,
            velocity,
            erase,
            self.drum_settings().row(),
        ) else {
            return;
        };
        let ground = self.pattern_ground(seq, l.lane);
        if let Some(g) = self.drum_grid_mut(slot) {
            g.stroke = Some(DrumStroke {
                stroke,
                ground,
                seq,
                lane: l.lane,
                row: r.id,
                hits: super::model::heard_hits(r),
                serial: None,
            });
        }
    }

    pub fn drum_stroke_moved(&mut self, at: i64, grab: i64, velocity: Option<u8>) {
        self.drum_stroke_moved_in(DetailSlot::Pane, at, grab, velocity);
    }

    /// The pointer moved past the view's dead zone: the first move opens
    /// the gesture, and each move sends the stroke's full command.
    pub fn drum_stroke_moved_in(
        &mut self,
        slot: DetailSlot,
        at: i64,
        grab: i64,
        velocity: Option<u8>,
    ) {
        let Some(mut s) = self.take_drum_stroke(slot) else {
            return;
        };
        let Ok(next) = self.drum_extended(&s, at, grab, velocity) else {
            if let Some(g) = self.drum_grid_mut(slot) {
                g.stroke = Some(s);
            }
            return;
        };
        s.stroke = next;
        if s.serial.is_some() {
            // Its gesture went under it (its track was removed).
            if !self.drum_owns(&s) {
                return;
            }
        } else if !self.open_drum_stroke(&mut s) {
            return;
        }
        let (cmd, _) = self.drum_command(&s);
        if let Some(g) = self.drum_grid_mut(slot) {
            g.stroke = Some(s);
        }
        self.update_gesture(cmd);
    }

    pub fn drum_stroke_ended(&mut self, at: i64, grab: i64, velocity: Option<u8>) {
        self.drum_stroke_ended_in(DetailSlot::Pane, at, grab, velocity);
    }

    /// The pointer went up: a click toggles one hit, a drag ends its run.
    /// A failed extend cancels; a click opens only when it changes
    /// something.
    pub fn drum_stroke_ended_in(
        &mut self,
        slot: DetailSlot,
        at: i64,
        grab: i64,
        velocity: Option<u8>,
    ) {
        let Some(mut s) = self.take_drum_stroke(slot) else {
            return;
        };
        let Ok(next) = self.drum_extended(&s, at, grab, velocity) else {
            // No gesture may stay open.
            if self.drum_owns(&s) {
                self.cancel_gesture();
            }
            return;
        };
        s.stroke = next;
        let (final_, refused) = self.drum_command(&s);
        self.drum_stroke_finish(&mut s, final_);
        // Last: what the pattern under it refused stands in the status.
        if let Some(region) = refused {
            self.refuse_in_pattern(s.seq, s.lane, region);
        }
    }

    /// Ends stroke `s` with `final_`, or without a step when it changes
    /// nothing.
    fn drum_stroke_finish(&mut self, s: &mut DrumStroke, final_: Option<EditCommand>) {
        if s.serial.is_some() {
            if !self.drum_owns(s) {
                return;
            }
        } else if final_.is_none() || !self.open_drum_stroke(s) {
            return;
        }
        match final_ {
            Some(cmd) => self.end_gesture(Some(cmd)),
            None => {
                self.cancel_gesture();
            }
        }
    }

    pub fn drum_stroke_cancelled(&mut self) {
        self.drum_stroke_cancelled_in(DetailSlot::Pane);
    }

    /// Escape, or the grid went away: no undo step. Only the stroke's own
    /// gesture is cancelled.
    pub fn drum_stroke_cancelled_in(&mut self, slot: DetailSlot) {
        if let Some(s) = self.take_drum_stroke(slot)
            && self.drum_owns(&s)
        {
            self.cancel_gesture();
        }
    }

    /// The slots changed from `before`: `slot`'s stroke is cancelled when
    /// its kind or target changed, or it closed (Review Focus 1).
    pub(super) fn drum_stroke_slot_changed(&mut self, slot: DetailSlot, before: &SlotStates) {
        if self.drum_stroke_in(slot).is_none() {
            return;
        }
        let now = self.detail_in(slot).map(|d| (d.kind, d.target));
        let same = before.get(&slot).is_some_and(|b| Some(*b) == now);
        if !same || !self.drum_showing_in(slot) {
            self.drum_stroke_cancelled_in(slot);
        }
    }

    fn drum_extended(
        &self,
        s: &DrumStroke,
        at: i64,
        grab: i64,
        velocity: Option<u8>,
    ) -> Result<DrumStrokeRow, VizError> {
        let extend = self.drum_extend.unwrap_or(drum_stroke_extend);
        extend(
            s.stroke.clone(),
            s.hits.clone(),
            at,
            grab,
            velocity,
            self.drum_settings().row(),
        )
    }

    /// The stroke's command, aimed at the row it was pressed on by ID,
    /// never the row now at its index (Review Focus 2). Hits that would
    /// land in a pattern are left out; with them comes that pattern, as
    /// does an eraser's that met nothing else.
    fn drum_command(&self, s: &DrumStroke) -> (Option<EditCommand>, Option<u64>) {
        let mut stroke = s.stroke.clone();
        let mut refused = None;
        if let Some(ground) = &s.ground {
            if !stroke.erase {
                stroke.hits.retain(|h| {
                    let region = ground.refusing(h.tick);
                    refused = refused.or(region);
                    region.is_none()
                });
            } else if stroke.erased.is_empty() {
                refused = ground.refusing(stroke.anchor);
            }
        }
        let cmd = drum_stroke_command(stroke, s.seq, s.lane, s.row, self.drum_settings().row());
        (cmd.ok().flatten(), refused)
    }

    /// Opens the stroke's gesture on its track (`M/DrumGridModel.swift:
    /// 258-270`); a refusal while another drag is open says so.
    fn open_drum_stroke(&mut self, s: &mut DrumStroke) -> bool {
        if self.refuse_locked(&[(s.seq, s.lane)]) {
            return false;
        }
        let label = if s.stroke.erase {
            ERASE_LABEL
        } else {
            PAINT_LABEL
        };
        let pending = self.gesture().is_some();
        if !self.begin_gesture_from(label, vec![(s.seq, s.lane)], GestureOrigin::Other) {
            if pending {
                self.say(GESTURE_OPEN.into());
            }
            return false;
        }
        s.serial = self.gesture_serial();
        true
    }
}
