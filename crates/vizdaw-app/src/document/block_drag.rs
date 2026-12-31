//! The arrangement's block drags on the document (Swift
//! `ArrangementView.handle`'s drag part, `beginDrag`, `target`): the tool
//! machine's events become one gesture. Clicks are the canvas's own.

use super::DocumentModel;
use crate::arrangement::{
    ArrangementFrame, ArrangementHit, BlockDrag, BlockDragState, Carries, Edge, EdgeDragState,
    MachineEvent, Point, ToolMachine,
};
use crate::editor::{Snap, Tool};
use crate::select_modify::GestureOrigin;
use std::collections::HashSet;
use vizdaw_ffi::blocks::BlockKind;
use vizdaw_ffi::edit::{EditCommand, LaneRef};
use vizdaw_ffi::events::MeterEntryRow;
use vizdaw_ffi::tracks::{AUDIO_ON_MIDI, MIDI_ON_AUDIO, row_refusal};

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
                        // blocks stay where they were (slice s88 Task 14a),
                        // and the status line says why (midi-regions Task 9).
                        let refusal = self.drop_refusal(d, frame, *to);
                        self.show_drop_refusal(refusal);
                        let target = self
                            .drag_target(d, frame, *to)
                            .filter(|_| refusal.is_none());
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
            // Nothing was dropped: a refusal's words go with the drag.
            self.show_drop_refusal(None);
        }
    }

    /// Opens the drag of block `index` of track `lane` pressed at `from`,
    /// the pointer now at `to`: only with the arrow tool; ⌥ (`copy`) read
    /// here only. The selection is not changed. A locked track's blocks can
    /// be copied, not moved. `None` when nothing opened.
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
        if !copy && self.refuse_locked(&[(seq, lane)]) {
            return None;
        }
        let events = BlockDrag::events(pressed, &blocks, &self.selected_events);
        let shown = self.shown_lane_events(lane);
        let dragged: HashSet<u64> = events.iter().copied().collect();
        let kinds: Vec<_> = shown
            .iter()
            .filter(|e| dragged.contains(&e.id))
            .map(|e| e.kind)
            .collect();
        let carries = Carries::of(&kinds);
        let region = carries.region_command(copy);
        let d = BlockDragState {
            source: LaneRef { seq, lane },
            block_start: pressed.start,
            kinds,
            events,
            // A region copy names its regions; only a block copy sends rows.
            rows: if copy && !region {
                shown.to_vec()
            } else {
                vec![]
            },
            copy,
            carries,
            start_tick: frame.axis.tick_at(from.x),
            serial: None,
        };
        let lanes = d.touched(frame, &self.arrange_rows(), to);
        self.begin_gesture_from(BlockDrag::label(copy, region), lanes, GestureOrigin::Blocks)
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
        let lanes = self.arrange_rows();
        self.set_gesture_lanes(d.touched(frame, &lanes, to));
        let snap = self.layout().snap;
        let meter = self
            .sequence_info(d.source.seq)
            .map(|i| i.meter.as_slice())
            .unwrap_or_default();
        d.target(frame, &lanes, to, &snap, meter)
    }

    /// Why the track under `to` does not take the drag's events, in the
    /// core's words; `None` when it does: their own track does, another
    /// when it is blank or of their kind (slice s88 Task 14a, the rule the
    /// core refuses the rest by).
    fn drop_refusal(
        &self,
        d: &BlockDragState,
        frame: &ArrangementFrame,
        to: Point,
    ) -> Option<&'static str> {
        let target = d.target_lane(frame, &self.arrange_rows(), to);
        if target == d.source {
            return None;
        }
        self.lanes()
            .iter()
            .find(|l| l.id == target.lane)
            .and_then(|row| row_refusal(row, d.kinds.iter().copied()))
    }

    /// Shows a refused drop's words in the status line (never silent);
    /// over a track that takes the drop, clears the words a refusal left.
    fn show_drop_refusal(&mut self, refusal: Option<&'static str>) {
        match refusal {
            Some(words) if self.status() != Some(words) => self.say(words.to_owned()),
            Some(_) => {}
            None if self
                .status()
                .is_some_and(|s| s == MIDI_ON_AUDIO || s == AUDIO_ON_MIDI) =>
            {
                self.set_status(None);
            }
            None => {}
        }
    }
}

// MARK: Edge trims (slice midi-regions Task 10)

/// A trim's undo step, as the core names both region trims.
pub const TRIM_REGION: &str = "Trim Region";

impl DocumentModel {
    /// Runs the edge-drag part of `events` (a begin on a region's edge,
    /// moves, the end, a cancel); `drag` is the canvas's trim in progress.
    /// Each move re-sends the full trim inside one gesture; the release
    /// closes it as one undo step. ⌥ changes nothing here: a ⌥-drag
    /// within an edge zone trims, as the zone is the edge's, not the box's.
    pub fn edge_drag_events(
        &mut self,
        drag: &mut Option<EdgeDragState>,
        events: &[MachineEvent<ArrangementHit>],
        frame: &ArrangementFrame,
    ) {
        for e in events {
            match e {
                MachineEvent::Begin {
                    hit: ArrangementHit::Edge { lane, index, edge },
                    from,
                    ..
                } => {
                    *drag = self
                        .begin_edge_drag(*lane, *index, *edge, *from)
                        .map(|d| d.anchored(&frame.axis));
                }
                MachineEvent::Move { to, .. } => {
                    let Some(d) = drag.as_ref() else {
                        continue;
                    };
                    if self.edge_goes_on(d) {
                        let target = self.edge_target(d, frame.axis.tick_at(to.x));
                        self.update_gesture(target);
                    } else {
                        self.cancel_edge_drag(drag);
                    }
                }
                MachineEvent::End { to, .. } => {
                    let Some(d) = drag.take() else {
                        continue;
                    };
                    if self.edge_goes_on(&d) {
                        let target = self.edge_target(&d, frame.axis.tick_at(to.x));
                        self.end_gesture(target);
                    } else if self.owns_edge_gesture(&d) {
                        self.cancel_gesture();
                    }
                }
                MachineEvent::Cancel => {
                    self.cancel_edge_drag(drag);
                }
                MachineEvent::Begin { .. } | MachineEvent::Click { .. } => {}
            }
        }
    }

    /// Opens the trim of edge `edge` of block `index` (a MIDI or audio
    /// region) of track `lane`, pressed at `from`: only with the Arrow.
    /// The gesture is "Trim Region". `None` when nothing opened.
    pub fn begin_edge_drag(
        &mut self,
        lane: u64,
        index: usize,
        edge: Edge,
        from: Point,
    ) -> Option<EdgeDragState> {
        if self.tool() != Tool::Arrow {
            return None;
        }
        let seq = self.selected_seq()?;
        let block = self.blocks(lane).get(index)?.clone();
        if !matches!(block.kind, BlockKind::MidiRegion | BlockKind::AudioRegion) {
            return None;
        }
        let region = block.region?;
        if self.refuse_locked(&[(seq, lane)]) {
            return None;
        }
        let row = self
            .shown_lane_events(lane)
            .iter()
            .find(|r| r.id == region)?
            .clone();
        let media_frames = match row.media {
            Some(m) if block.kind == BlockKind::AudioRegion => self
                .media_rows()
                .into_iter()
                .find(|r| r.id == m)
                .map_or(row.source_offset.saturating_add(row.frames), |r| r.frames),
            _ => 0,
        };
        // Content plays from the pickup's start (`−start_offset`).
        let earliest = self
            .sequence_info(seq)
            .map_or(0, |i| i.start_offset.saturating_neg())
            .min(row.tick);
        let d = EdgeDragState {
            source: LaneRef { seq, lane },
            earliest,
            row,
            kind: block.kind,
            edge,
            from,
            grab: 0,
            media_frames,
            serial: None,
        };
        self.begin_gesture_from(TRIM_REGION, vec![(seq, lane)], GestureOrigin::Other)
            .then(|| EdgeDragState {
                serial: self.gesture_serial(),
                ..d
            })
    }

    /// Escape: drops the trim in progress with its gesture (nothing is
    /// sent). Whether there was one.
    pub fn cancel_edge_drag(&mut self, drag: &mut Option<EdgeDragState>) -> bool {
        let Some(d) = drag.take() else {
            return false;
        };
        if self.owns_edge_gesture(&d) {
            self.cancel_gesture();
        }
        true
    }

    /// The window `[start, end)` the trim `d` shows with the pointer at
    /// body x `x` of `frame`: the canvas's live preview.
    pub fn edge_preview(&self, d: &EdgeDragState, frame: &ArrangementFrame, x: f32) -> (i64, i64) {
        let (snap, meter) = self.edge_grid(d);
        d.window(frame.axis.tick_at(x), &snap, &meter)
    }

    fn owns_edge_gesture(&self, d: &EdgeDragState) -> bool {
        d.serial.is_some() && self.gesture_serial() == d.serial
    }

    fn edge_goes_on(&self, d: &EdgeDragState) -> bool {
        self.owns_edge_gesture(d) && self.selected_seq() == Some(d.source.seq)
    }

    /// The layout's snap and the sequence's meter.
    fn edge_grid(&self, d: &EdgeDragState) -> (Snap, Vec<MeterEntryRow>) {
        let meter = self
            .sequence_info(d.source.seq)
            .map(|i| i.meter.clone())
            .unwrap_or_default();
        (self.layout().snap, meter)
    }

    /// The trim's full target with the pointer at `to_tick`: an audio
    /// region's frames at its media's rate, through the sequence's tempo
    /// map, snapped to zero crossings as the audio editor's trim is.
    fn edge_target(&self, d: &EdgeDragState, to_tick: i64) -> Option<EditCommand> {
        let (snap, meter) = self.edge_grid(d);
        let tempo = self.lane_tempo(d.source.seq);
        let media = d.row.media.filter(|_| d.kind == BlockKind::AudioRegion);
        let rate = media.map_or(0, |m| {
            self.media_rows()
                .into_iter()
                .find(|r| r.id == m)
                .map_or(0, |r| r.sample_rate)
        });
        match media {
            Some(m) => {
                let zero = self.audio_snapper(m);
                d.command_snapped(to_tick, &snap, &meter, &tempo, rate, &zero)
            }
            None => d.command(to_tick, &snap, &meter, &tempo, rate),
        }
    }
}
