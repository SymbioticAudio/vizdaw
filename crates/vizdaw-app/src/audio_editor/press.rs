//! The Audio Editor's handle drags, one undo step each (plan 7c Ruling 6;
//! `E/AudioEditorCanvas.swift:33-52,153-241`), and the shape menu of a
//! fade's area (`E/RegionDrawing.swift:290-309`).
//!
//! The view holds the [`AudioPress`] (Ruling 1). It keeps everything the
//! drag's target is computed from as it was at the press: the region's
//! row, the axis and the wave rect. So a drag edits only the region it
//! pressed, from the row at its press (Review Focus 2).
//!
//! The press keeps the serial of the gesture it opened and touches only
//! that gesture, as the 10c–10e strokes do (`roll_owns_gesture`). A
//! release or an Escape after its gesture went under it never ends or
//! cancels the gesture another editor opened since (Review Focus 1). The
//! document also records the drag (by serial and region), so the prune on
//! `idle` and the next press can end it with no undo step when the view
//! never sees its release.

use vizdaw_ffi::edit::{AudioEdit, EditCommand};

use super::geometry::{self, AudioHandle};
use super::handles::{self, FADE_SHAPES, RegionHandle};
use super::{AudioEditorEntry, EditedRegion, FrameAxis};
use crate::arrangement::{DEAD_ZONE, Point, Rect};
use crate::document::DocumentModel;
use crate::editor::{GESTURE_OPEN, PaneView};

/// A shape menu item: its title, whether it is checked, and the edit it
/// sends (`None`: the same shape, which still lists and sends nothing).
pub type ShapeItem = (String, bool, Option<EditCommand>);

/// "Remove Crossfade" (`E/RegionDrawing.swift:304`).
pub const REMOVE_CROSSFADE: &str = "Remove Crossfade";

/// A press on a handle (`E/AudioEditorCanvas.swift:35-47`). Opaque: the
/// view holds it from the press to the release or the cancel.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioPress {
    handle: AudioHandle,
    region: EditedRegion,
    from: Point,
    axis: FrameAxis,
    wave: Rect,
    media_frames: u64,
    /// Read once, at a Start press (Ruling 13.8); 0 otherwise.
    start_room: u64,
    option: bool,
    /// The gesture it opened (`None`: still inside the dead zone).
    serial: Option<u64>,
    /// The gesture was refused: every later move and the release do
    /// nothing.
    dropped: bool,
}

impl AudioPress {
    /// The handle pressed (the pressed handle's colour).
    pub fn handle(&self) -> AudioHandle {
        self.handle
    }

    /// The region pressed, by event ID.
    pub fn event(&self) -> u64 {
        self.region.row.id
    }
}

/// The open drag, as the document knows it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DragRecord {
    serial: u64,
    event: u64,
}

impl DocumentModel {
    /// Whether the current main view's bottom pane shows the Audio Editor.
    pub fn audio_editor_showing(&self) -> bool {
        let bottom = &self.layout().views.current().bottom;
        bottom.shown && bottom.view == PaneView::AudioEditor
    }

    /// The open gesture is the one `serial` names.
    fn audio_owns(&self, serial: Option<u64>) -> bool {
        serial.is_some() && self.gesture_serial() == serial
    }

    /// Cancels the gesture `serial` names, if it is still the open one,
    /// and forgets the drag's record.
    fn audio_cancel_own(&mut self, serial: Option<u64>) {
        if self.audio_owns(serial) {
            self.cancel_gesture();
        }
        self.audio_forget(serial);
    }

    fn audio_forget(&mut self, serial: Option<u64>) {
        if self.audio.drag.is_some_and(|d| Some(d.serial) == serial) {
            self.audio.drag = None;
        }
    }

    /// A press at `at` in the canvas whose wave rect is `wave` (`option`:
    /// ⌥ held). `None` when no region is edited or no handle is hit. A
    /// drag the editor still holds (its release was lost) is ended first,
    /// with no undo step; another editor's gesture is left alone.
    pub fn audio_press(&mut self, at: Point, wave: Rect, option: bool) -> Option<AudioPress> {
        if let Some(d) = self.audio.drag {
            self.audio_cancel_own(Some(d.serial));
        }
        let region = self.edited_region()?;
        let axis = self.audio_axis();
        let handle = geometry::hit(at, &region.row, &axis, wave)?;
        let start_room = if handle == AudioHandle::Start {
            self.audio_start_room()
        } else {
            0
        };
        Some(AudioPress {
            handle,
            media_frames: region.media_frames(),
            region,
            from: at,
            axis,
            wave,
            start_room,
            option,
            serial: None,
            dropped: false,
        })
    }

    /// The press is no longer the editor's to act on: the edited region
    /// is not the one pressed (by event ID), the pane no longer shows the
    /// Audio Editor, the gesture it opened is no longer the open one, or
    /// its gesture was refused.
    pub fn audio_press_stale(&self, press: &AudioPress) -> bool {
        press.dropped
            || self.edited_region().map(|r| r.row.id) != Some(press.region.row.id)
            || !self.audio_editor_showing()
            || (press.serial.is_some() && !self.audio_owns(press.serial))
    }

    /// The pointer moved to `to` (`fine`: ⇧). Past the dead zone the
    /// gesture opens; each move sends the full target from the row at the
    /// press (`E/AudioEditorCanvas.swift:171-195`). A refusal drops the
    /// press, and while another drag is open says so. A stale press ends
    /// its own gesture and is dropped. The answer is the readout: the gain
    /// while the gain band is dragged, the length while the X is.
    pub fn audio_drag(&mut self, press: &mut AudioPress, to: Point, fine: bool) -> Option<String> {
        if press.dropped {
            return None;
        }
        if self.audio_press_stale(press) {
            self.audio_cancel_own(press.serial);
            press.dropped = true;
            return None;
        }
        if press.serial.is_none() {
            let (dx, dy) = (to.x - press.from.x, to.y - press.from.y);
            // A NaN distance is no move.
            if dx.hypot(dy).is_nan() || dx.hypot(dy) <= DEAD_ZONE {
                return None;
            }
            let other = self.gesture().is_some();
            let lane = press.region.lane;
            if !self.begin_gesture(press.handle.label(), vec![lane]) {
                if other {
                    self.status = Some(GESTURE_OPEN.into());
                }
                press.dropped = true;
                return None;
            }
            press.serial = self.gesture_serial();
            self.audio.drag = press.serial.map(|serial| DragRecord {
                serial,
                event: press.region.row.id,
            });
        }
        let target = self.audio_target(press, to, fine);
        self.update_gesture(target);
        let row = &press.region.row;
        match press.handle {
            AudioHandle::Gain => {
                let g = handles::gain(row, to.y - press.from.y, fine);
                Some(AudioEditorEntry::gain_text(f64::from(g)))
            }
            AudioHandle::Crossfade => {
                let rect = geometry::region_rect(row, &press.axis, press.wave);
                let dx = to.x - press.from.x;
                // As the target does: a non-finite move is none, and
                // beyond twice the width the length is clamped anyway.
                let limit = rect.width * 2.;
                let dx = if dx.is_finite() {
                    dx.max(-limit).min(limit)
                } else {
                    0.
                };
                Some(handles::crossfade_readout(
                    row,
                    dx,
                    rect,
                    press.region.rate(),
                ))
            }
            _ => None,
        }
    }

    /// The pointer went up at `to` (`E/AudioEditorCanvas.swift:198-208`).
    /// An opened gesture ends with the target only while it is still the
    /// press's own; a stale one is cancelled instead (its own only). An
    /// unmoved ⌥-press on the gain band resets the gain.
    pub fn audio_release(&mut self, press: AudioPress, to: Point, fine: bool) {
        if press.dropped {
            return;
        }
        if press.serial.is_some() {
            if !self.audio_owns(press.serial) {
                self.audio_forget(press.serial);
                return;
            }
            if self.audio_press_stale(&press) {
                self.audio_cancel_own(press.serial);
                return;
            }
            let target = self.audio_target(&press, to, fine);
            self.audio_forget(press.serial);
            self.end_gesture(target);
        } else if press.option
            && press.handle == AudioHandle::Gain
            && !self.audio_press_stale(&press)
            && let Some(c) = handles::reset_gain(&press.region.row)
        {
            self.edit(c);
        }
    }

    /// Escape, or the view dropped the press
    /// (`E/AudioEditorCanvas.swift:220-226`): its gesture, and only its
    /// own, is cancelled with no undo step.
    pub fn audio_cancel(&mut self, press: AudioPress) {
        self.audio_cancel_own(press.serial);
    }

    /// Whether the editor's drag holds its gesture open (by its record).
    pub fn audio_dragging(&self) -> bool {
        self.audio
            .drag
            .is_some_and(|d| self.audio_owns(Some(d.serial)))
    }

    /// The document closes, or Escape reaches the canvas after its press
    /// went: the drag the editor recorded is cancelled with no undo step,
    /// only while its gesture is still the open one.
    pub fn audio_end_drag(&mut self) {
        if let Some(d) = self.audio.drag {
            self.audio_cancel_own(Some(d.serial));
        }
    }

    /// The prune on `idle`: a drag whose region is no longer the edited
    /// one (deselected, deleted or undone away), or whose pane no longer
    /// shows the editor, ends with no undo step. A gesture that is no
    /// longer the drag's is left alone, and the record forgotten.
    pub(super) fn audio_prune_drag(&mut self) {
        let Some(d) = self.audio.drag else { return };
        if !self.audio_owns(Some(d.serial)) {
            self.audio.drag = None;
            return;
        }
        let here = self.edited_region().map(|r| r.row.id) == Some(d.event);
        if !here || !self.audio_editor_showing() {
            self.audio_cancel_own(Some(d.serial));
        }
    }

    /// The drag's full target at `to`, from the row at the press. A trim's
    /// new edge snaps to a zero crossing; the other handles never ask.
    fn audio_target(&self, press: &AudioPress, to: Point, fine: bool) -> Option<EditCommand> {
        let row = &press.region.row;
        let media = row
            .media
            .filter(|_| matches!(press.handle, AudioHandle::Start | AudioHandle::End));
        let snapper = media.map(|m| self.audio_snapper(m));
        let identity = |f: u64| f;
        let snap: &dyn Fn(u64) -> u64 = match &snapper {
            Some(s) => s,
            None => &identity,
        };
        geometry::target(
            row,
            press.handle,
            to.x - press.from.x,
            to.y - press.from.y,
            fine,
            &press.axis,
            press.media_frames,
            press.start_room,
            press.wave,
            snap,
        )
    }

    /// The context menu at `at` in a fade's area of the edited region
    /// (`E/AudioEditorCanvas.swift:263-270`, `E/RegionDrawing.swift:
    /// 290-309`): "‹Fade In|Fade Out|Crossfade›: ‹shape›" for each shape,
    /// the current one checked; a crossfade's adds "Remove Crossfade".
    /// `None` outside the wave, without an edited region, or outside a
    /// fade's area.
    pub fn audio_shape_menu(
        &self,
        at: Point,
        wave: Rect,
    ) -> Option<(RegionHandle, Vec<ShapeItem>)> {
        if !wave.contains(at) {
            return None;
        }
        let r = self.edited_region()?.row;
        let rect = geometry::region_rect(&r, &self.audio_axis(), wave);
        let h = handles::fade_area(at, &r, rect)?;
        let current = if h == RegionHandle::FadeOut {
            r.fade_out.shape
        } else {
            r.fade_in.shape
        };
        let fade = handles::handle_label(h);
        let mut items: Vec<ShapeItem> = FADE_SHAPES
            .iter()
            .map(|&(shape, title)| {
                (
                    format!("{fade}: {title}"),
                    shape == current,
                    handles::shape_command(&r, h, shape),
                )
            })
            .collect();
        if h == RegionHandle::Crossfade {
            items.push((
                REMOVE_CROSSFADE.into(),
                false,
                Some(EditCommand::Audio {
                    edit: AudioEdit::RemoveCrossfade { event: r.id },
                }),
            ));
        }
        Some((h, items))
    }
}
