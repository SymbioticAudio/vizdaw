//! The Piano Roll detail editor's logic (Swift `PianoRollSettings`,
//! `PianoRollModel`, `EditorModel+Pencil`, `PitchAxis`,
//! `PianoRollGeometry`, `PianoTools` and `PianoRollView`'s gestures):
//! saved settings, shown tracks, the edit track, notes and selection,
//! the geometry, and the note drags the canvas feeds in. No GPUI; the
//! canvas is the GPUI crate's.
//!
//! Note drags differ from the Swift app on purpose (owner, 2026-12-04):
//! a drag from anywhere on a note but its right edge moves it in time
//! and pitch at once, as an arrangement block moves; Swift moved only
//! from the start edge and only transposed from the middle. The right
//! edge still resizes.

mod drag;
mod expression;
mod geometry;
mod model;
mod region_strip;
mod settings;

pub use drag::{
    AuditionRequest, Eraser, NoteDrag, Pencil, RollDragState, RollFrame, RollOutcome, RollPointer,
};
pub use expression::{
    DRAW_EXPRESSION, ERASE_EXPRESSION, EXPRESSION, ExpressionFrame, ExpressionKind,
    ExpressionStroke, PANE_HEIGHT, POINT_SPACING, Step, ValueAxis, command, group_label, points,
    steps, targets,
};
pub use geometry::{
    CursorKind, NoteHit, NoteZone, PitchAxis, RollGeometry, RollHit, a11y_label, band_rect,
    is_black, key_label,
};
pub use model::{LaneNotes, PianoRollModel, PianoRollReveal};
pub use region_strip::{
    AUDIO, GROUP, MOVE_REGION, NO_STRIP_MESSAGE, ROW_HEIGHT, RegionHit, RegionItem, RegionLane,
    RegionLine, SIDE, StripFrame, StripPointer, drop_lane, fade_area_hit, handle_hit, height, hit,
    lines, move_command, mute_rect, rect, solo_rect, strip_label, title_covered,
};
pub use settings::PianoRollSettings;
