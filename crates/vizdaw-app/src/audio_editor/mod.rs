//! The bottom pane's Audio Editor (plan 7c, slice 10f): the editor of one
//! audio region.

pub mod axis;
pub mod entry;
pub mod geometry;
pub mod handles;
pub mod model;
pub mod press;
pub mod waves;

pub use axis::FrameAxis;
pub use entry::{AudioBox, AudioEditorEntry, Unit};
pub use geometry::AudioHandle;
pub use handles::{RegionHandle, ShapeItem};
pub use model::{
    DEFAULT_PEAK_DB, EMPTY_MESSAGE, EditedRegion, NO_SELECTION, PEAK_RANGE, RADIUS_SECONDS,
    REGION_BUSY,
};
pub use press::AudioPress;
