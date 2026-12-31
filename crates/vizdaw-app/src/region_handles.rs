//! A region's fade, crossfade and gain handles as one drag, for the
//! arrangement and the Piano Roll's region strip (Swift
//! `E/ArrangementView.swift:344-490`, `E/RegionStripView.swift:248-338`).
//! The canvas hit-tests with [`handles::hit`] and feeds its tool machine's
//! events; the drag keeps the region's row and rectangle as pressed, and
//! touches only the gesture it opened.

use vizdaw_ffi::edit::{AudioEdit, EditCommand, LaneRef};
use vizdaw_ffi::events::{EventRow, FadeShapeRow};

use crate::arrangement::{MachineEvent, Modifiers, Point, Rect, region_gain_label};
use crate::audio_editor::handles::{self, FADE_SHAPES, REMOVE_CROSSFADE, RegionHandle};
use crate::document::{DocumentModel, empty_selection};
use crate::region_commands::sample_rate;
use crate::select_modify::GestureOrigin;

/// A handle under the pointer: its region (track and row) and the region's
/// rectangle when pressed (`E/RegionEditing.swift:13-27`).
#[derive(Debug, Clone, PartialEq)]
pub struct RegionHandleHit {
    pub lane: LaneRef,
    pub row: EventRow,
    pub handle: RegionHandle,
    pub rect: Rect,
}

/// A handle drag in progress. Its serial is the gesture it opened.
#[derive(Debug, Clone, PartialEq)]
pub struct HandleDrag {
    hit: RegionHandleHit,
    from: Point,
    serial: Option<u64>,
    /// The region's media rate, for the crossfade's ms.
    rate: u32,
    to: Point,
    /// ⇧ at the last move.
    fine: bool,
}

/// What a fade-shape menu item does (`E/RegionDrawing.swift:290-309`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FadePick {
    Shape(FadeShapeRow),
    RemoveCrossfade,
}

/// The shape menu of fade `h` of `row`: [`handles::shape_items`]' titles
/// and checks, each with the pick it makes.
pub fn fade_menu_items(row: &EventRow, h: RegionHandle) -> Vec<(String, bool, FadePick)> {
    handles::shape_items(row, h)
        .into_iter()
        .enumerate()
        .map(|(i, (title, checked, _))| {
            let pick = match FADE_SHAPES.get(i) {
                Some(&(shape, _)) => FadePick::Shape(shape),
                None => {
                    debug_assert_eq!(title, REMOVE_CROSSFADE);
                    FadePick::RemoveCrossfade
                }
            };
            (title, checked, pick)
        })
        .collect()
}

impl HandleDrag {
    pub fn handle(&self) -> RegionHandle {
        self.hit.handle
    }

    /// "+5.0 dB" for the gain, "500 ms" for a crossfade, `None` for a fade
    /// (`E/ArrangementView.swift:353-367`).
    pub fn readout(&self) -> Option<String> {
        let row = &self.hit.row;
        match self.hit.handle {
            RegionHandle::Gain => Some(region_gain_label(handles::gain(
                row,
                self.to.y - self.from.y,
                self.fine,
            ))),
            RegionHandle::Crossfade => Some(handles::crossfade_readout(
                row,
                self.to.x - self.from.x,
                self.hit.rect,
                self.rate,
            )),
            RegionHandle::FadeIn | RegionHandle::FadeOut => None,
        }
    }

    /// The pointer at the last move (view points).
    pub fn at(&self) -> Point {
        self.to
    }

    /// The full target from the row at the press.
    fn target(&self) -> Option<EditCommand> {
        handles::target(
            &self.hit.row,
            self.hit.handle,
            self.hit.rect,
            self.to.x - self.from.x,
            self.to.y - self.from.y,
            self.fine,
        )
    }
}

impl DocumentModel {
    /// The handle part of `events`; `as_handle` picks a handle out of the
    /// view's own hit. Block and region-move events are left alone.
    pub fn handle_drag_events<H>(
        &mut self,
        drag: &mut Option<HandleDrag>,
        events: &[MachineEvent<H>],
        as_handle: impl Fn(&H) -> Option<&RegionHandleHit>,
    ) {
        for e in events {
            match e {
                MachineEvent::Begin {
                    hit,
                    from,
                    modifiers,
                } => {
                    if let Some(h) = as_handle(hit) {
                        *drag = self.begin_handle_drag(h, *from, modifiers.shift);
                    }
                }
                MachineEvent::Move { to, modifiers, .. } => {
                    if let Some(d) = drag.as_mut()
                        && self.owns_handle_gesture(d)
                    {
                        d.to = *to;
                        d.fine = modifiers.shift;
                        self.update_gesture(d.target());
                    }
                }
                // The release's own point and modifiers
                // (`E/ArrangementView.swift:431-440`).
                MachineEvent::End { to, modifiers, .. } => {
                    if let Some(mut d) = drag.take()
                        && self.owns_handle_gesture(&d)
                    {
                        d.to = *to;
                        d.fine = modifiers.shift;
                        self.end_gesture(d.target());
                    }
                }
                MachineEvent::Cancel => {
                    self.cancel_handle_drag(drag);
                }
                MachineEvent::Click { .. } => {}
            }
        }
    }

    /// Opens the gesture of a drag of `h` pressed at `from`. Exact Mode
    /// does not apply to handles (`E/ArrangementView.swift:419`). `None`
    /// when nothing opened.
    fn begin_handle_drag(
        &mut self,
        h: &RegionHandleHit,
        from: Point,
        fine: bool,
    ) -> Option<HandleDrag> {
        if self.refuse_locked(&[(h.lane.seq, h.lane.lane)]) {
            return None;
        }
        self.begin_gesture_from(
            handles::handle_label(h.handle),
            vec![(h.lane.seq, h.lane.lane)],
            GestureOrigin::Other,
        )
        .then(|| HandleDrag {
            hit: h.clone(),
            from,
            serial: self.gesture_serial(),
            rate: sample_rate(&h.row, self),
            to: from,
            fine,
        })
    }

    /// The open gesture is the one `d` opened.
    fn owns_handle_gesture(&self, d: &HandleDrag) -> bool {
        d.serial.is_some() && self.gesture_serial() == d.serial
    }

    /// Drops `drag`, aborting its gesture only while it is the open one.
    /// True when there was a drag.
    pub fn cancel_handle_drag(&mut self, drag: &mut Option<HandleDrag>) -> bool {
        let Some(d) = drag.take() else {
            return false;
        };
        if self.owns_handle_gesture(&d) {
            self.cancel_gesture();
        }
        true
    }

    /// ⌥-click on the gain band: 0 dB, one edit (none when it is already).
    /// True when the click was that.
    pub fn reset_gain_click(&mut self, hit: &RegionHandleHit, m: Modifiers) -> bool {
        if hit.handle != RegionHandle::Gain || !m.option {
            return false;
        }
        if self.refuse_hidden(hit.lane.seq, hit.lane.lane) {
            return true;
        }
        if let Some(c) = handles::reset_gain(&hit.row) {
            self.edit(c);
        }
        true
    }

    /// A click on a handle in the arrangement: the region alone, or added
    /// with ⇧ (`E/ArrangementView.swift:484-489`).
    pub fn select_region(&mut self, lane: LaneRef, event: u64, adding: bool) {
        let mut s = if adding {
            self.selection().clone()
        } else {
            empty_selection()
        };
        if !s.events.contains(&event) {
            s.events.push(event);
        }
        if !s.lanes.contains(&lane) {
            s.lanes.push(lane);
        }
        self.set_selection(s);
    }

    /// Acts on region `event` as `lane` holds it now. False, with no edit,
    /// when it is gone, its fade in became or stopped being a crossfade
    /// (the menu was opened on the other kind), or nothing would change.
    pub fn pick_fade(
        &mut self,
        lane: LaneRef,
        event: u64,
        h: RegionHandle,
        pick: FadePick,
    ) -> bool {
        if self.refuse_hidden(lane.seq, lane.lane) {
            return false;
        }
        let events = self.lane_events(lane.seq, lane.lane);
        let Some(row) = events.iter().find(|r| r.id == event) else {
            return false;
        };
        let kind_holds = match h {
            RegionHandle::FadeIn => !row.crossfade,
            RegionHandle::Crossfade => row.crossfade,
            RegionHandle::FadeOut => true,
            RegionHandle::Gain => false,
        };
        if !kind_holds {
            return false;
        }
        let command = match pick {
            FadePick::Shape(shape) => handles::shape_command(row, h, shape),
            FadePick::RemoveCrossfade if h == RegionHandle::Crossfade => Some(EditCommand::Audio {
                edit: AudioEdit::RemoveCrossfade { event: row.id },
            }),
            FadePick::RemoveCrossfade => None,
        };
        let Some(command) = command else {
            return false;
        };
        self.edit(command);
        true
    }
}
