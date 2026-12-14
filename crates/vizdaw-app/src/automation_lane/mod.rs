//! The segment editor the automation lanes and the Strip Chart share: the
//! points of a line, its drawing path, hit testing, the edits that change
//! a segment and the shape menu. No GPUI; the views are the GPUI crate's.

mod edit;
mod menu;
mod points;
mod view;

pub use edit::{
    add_point, bend_from_drag, can_curve, set_shape_command, shift_segment, tempo_shape_command,
};
pub use menu::{ShapeItem, ShapeMenu, shape_menu};
pub use points::{LanePoint, automation_points, tempo_map_of, tempo_points};
pub use view::{LaneHit, LaneView, curve_path, hit};
