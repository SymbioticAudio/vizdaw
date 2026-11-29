//! The bottom pane's Audio Editor (plan 7c, slice 10f): the editor of one
//! audio region.

pub mod axis;
pub mod entry;
pub mod geometry;
pub mod handles;

pub use axis::FrameAxis;
pub use entry::{AudioBox, AudioEditorEntry, Unit};
pub use geometry::AudioHandle;
pub use handles::RegionHandle;
