//! The arrangement's block drags on the document (Swift
//! `ArrangementView.handle`'s drag part, `beginDrag`, `target`): the tool
//! machine's events become one gesture. Clicks are the canvas's own.

use super::DocumentModel;
use crate::arrangement::{
    ArrangementFrame, ArrangementHit, BlockDrag, BlockDragState, MachineEvent, Point, ToolMachine,
};
use crate::editor::Tool;
use crate::select_modify::GestureOrigin;
use std::collections::HashSet;
use vizdaw_ffi::edit::{EditCommand, LaneRef};
use vizdaw_ffi::tracks::row_refusal;

impl DocumentModel {
    /// Runs the block-drag part of `events` (a begin on a block, moves,
    /// the end, a cancel); `drag` is the canvas's drag in progress. Clicks
    /// and drags from empty space are left to the caller.
    pub fn block_drag_events(
        &mut self,
        drag: &mut Option<BlockDragState>,
        events: &[MachineEvent<ArrangementHit>],
        frame: &ArrangementFrame,
    ) {
        for (i, e) in events.iter().enumerate() {
            match e {
                MachineEvent::Begin {
                    hit: ArrangementHit::Block { lane, index },
                    from,
                    modifiers,
                } => {
                    // The first move comes with the begin: its row is the
                    // target the gesture starts out touching.
                    let to = match events.get(i + 1) {
                        Some(MachineEvent::Move { to, .. }) => *to,
                        _ => *from,
                    };
                    *drag =
                        self.begin_block_drag(*lane, *index, *from, to, modifiers.option, frame);
                }
                MachineEvent::Move { to, .. } => {
                    let Some(d) = drag.as_ref() else {
                        continue;
                    };
                    if self.drag_goes_on(d) {
                        // A track of another kind shows no drop target: the
                        // blocks stay where they were (slice s88 Task 14a).
                        let target = self
                            .drag_target(d, frame, *to)
                            .filter(|_| self.takes_drop(d, frame, *to));
                        self.update_gesture(target);
                    } else {
                        self.drop_block_drag(drag);
                    }
                }
                MachineEvent::End { to, .. } => {
                    let Some(d) = drag.take() else {
                        continue;
                    };
                    if self.drag_goes_on(&d) {
                        // A release there still sends the drop: the core
                        // refuses it, and its sentence is the status.
                        let target = self.drag_target(&d, frame, *to);
                        self.end_gesture(target);
                    } else if self.owns_block_gesture(&d) {
                        self.cancel_gesture();
                    }
                }
                MachineEvent::Cancel => {
                    self.drop_block_drag(drag);
                }
                MachineEvent::Begin { .. } | MachineEvent::Click { .. } => {}
            }
        }
    }

    /// Escape on the canvas (Swift `ArrangementView.contentCancel`): the
    /// machine's cancel runs and the drag is dropped with its own gesture.
    /// `own` is the serial of the last gesture the canvas opened: while it
    /// is the open one, a final edit of it still pending on Busy after the
    /// mouse-up is aborted too. Another view's gesture is left alone. The
    /// machine then swallows the matching mouse-up.
    pub fn cancel_block_drag(
        &mut self,
        machine: &mut ToolMachine<ArrangementHit>,
        drag: &mut Option<BlockDragState>,
        own: Option<u64>,
        frame: &ArrangementFrame,
    ) {
        let events = machine.cancel();
        self.block_drag_events(drag, &events, frame);
        self.drop_block_drag(drag);
        if own.is_some() && self.gesture_serial() == own {
            self.cancel_gesture();
        }
    }

    /// The open gesture is the one `d` opened.
    fn owns_block_gesture(&self, d: &BlockDragState) -> bool {
        d.serial.is_some() && self.gesture_serial() == d.serial
    }

    /// `d` may move or end: its gesture is the open one, and the sequence
    /// it was pressed in is still shown.
    fn drag_goes_on(&self, d: &BlockDragState) -> bool {
        self.owns_block_gesture(d) && self.selected_seq() == Some(d.source.seq)
    }

    /// Drops `drag`, cancelling its gesture only while it is the open one.
    fn drop_block_drag(&mut self, drag: &mut Option<BlockDragState>) {
        if let Some(d) = drag.take()
            && self.owns_block_gesture(&d)
        {
            self.cancel_gesture();
        }
    }

    /// Opens the drag of block `index` of track `lane` pressed at `from`,
    /// the pointer now at `to`: only with the arrow tool; ⌥ (`copy`) read
    /// here only. The selection is not changed. `None` when nothing opened.
    pub fn begin_block_drag(
        &mut self,
        lane: u64,
        index: usize,
        from: Point,
        to: Point,
        copy: bool,
        frame: &ArrangementFrame,
    ) -> Option<BlockDragState> {
        if self.tool() != Tool::Arrow {
            return None;
        }
        let seq = self.selected_seq()?;
        let blocks = self.blocks(lane);
        let pressed = blocks.get(index)?;
        let events = BlockDrag::events(pressed, &blocks, &self.selected_events);
        let shown = self.shown_lane_events(lane);
        let dragged: HashSet<u64> = events.iter().copied().collect();
        let d = BlockDragState {
            source: LaneRef { seq, lane },
            block_start: pressed.start,
            kinds: shown
                .iter()
                .filter(|e| dragged.contains(&e.id))
                .map(|e| e.kind)
                .collect(),
            events,
            rows: if copy { shown.to_vec() } else { vec![] },
            copy,
            start_tick: frame.axis.tick_at(from.x),
            serial: None,
        };
        let lanes = d.touched(frame, &self.lane_ids(), to);
        self.begin_gesture_from(BlockDrag::label(copy), lanes, GestureOrigin::Blocks)
            .then(|| BlockDragState {
                serial: self.gesture_serial(),
                ..d
            })
    }

    /// Watches the source and target tracks with the pointer at `to`, and
    /// gives the drag's full target there.
    fn drag_target(
        &mut self,
        d: &BlockDragState,
        frame: &ArrangementFrame,
        to: Point,
    ) -> Option<EditCommand> {
        let lanes = self.lane_ids();
        self.set_gesture_lanes(d.touched(frame, &lanes, to));
        let snap = self.layout().snap;
        let meter = self
            .sequence_info(d.source.seq)
            .map(|i| i.meter.as_slice())
            .unwrap_or_default();
        d.target(frame, &lanes, to, &snap, meter)
    }

    /// Whether the track under `to` takes the drag's events: their own
    /// track does; another when it is blank or of their kind (slice s88
    /// Task 14a, the rule the core refuses the rest by).
    fn takes_drop(&self, d: &BlockDragState, frame: &ArrangementFrame, to: Point) -> bool {
        let target = d.target_lane(frame, &self.lane_ids(), to);
        if target == d.source {
            return true;
        }
        self.lanes()
            .iter()
            .find(|l| l.id == target.lane)
            .is_none_or(|row| row_refusal(row, d.kinds.iter().copied()).is_none())
    }

    fn lane_ids(&self) -> Vec<u64> {
        self.lanes().iter().map(|l| l.id).collect()
    }
}
