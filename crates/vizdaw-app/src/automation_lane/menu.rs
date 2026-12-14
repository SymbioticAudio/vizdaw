//! The shape menu of a segment.

use vizdaw_ffi::events::SegmentShapeRow;

/// One choice of the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShapeItem {
    pub label: &'static str,
    pub shape: SegmentShapeRow,
}

/// The menu: the segment's shape now, and whether it can change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapeMenu {
    pub items: Vec<ShapeItem>,
    pub current: SegmentShapeRow,
    pub enabled: bool,
}

/// The menu for a segment now shaped `current`. Curved items start at
/// bend 500.
pub fn shape_menu(current: SegmentShapeRow, enabled: bool) -> ShapeMenu {
    let item = |label, shape| ShapeItem { label, shape };
    ShapeMenu {
        items: vec![
            item("Straight", SegmentShapeRow::Straight),
            item("Ease In", SegmentShapeRow::EaseIn { bend: 500 }),
            item("Ease Out", SegmentShapeRow::EaseOut { bend: 500 }),
            item("S-Curve", SegmentShapeRow::SCurve { bend: 500 }),
            item("Hold", SegmentShapeRow::Hold),
        ],
        current,
        enabled,
    }
}
