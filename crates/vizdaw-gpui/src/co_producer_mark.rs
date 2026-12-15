//! The Co-Producer row mark's geometry and wash (spec §8 C1): on a track
//! Co-Producer added, the accent edge down the row's left, a flat accent
//! wash over the row and a 1-point accent line along its top and bottom,
//! shared by the track header and the arrangement's lane. An automation
//! lane gets the edge only. The wash has no texture: diagonal hatching
//! stays offline media's.

use gpui::Hsla;
use vizdaw_app::arrangement::Rect;

use crate::co_producer_badge::EDGE_WIDTH;
use crate::strip_palette;

/// The wash lines' thickness, in points.
pub const WASH_LINE: f32 = 1.0;
/// What the wash is recorded as.
pub const WASH_LABEL: &str = "Co-Producer wash";

/// What kind of row is marked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkRow {
    Track,
    AutomationLane,
}

/// The rectangles of a row's mark.
#[derive(Debug, Clone, PartialEq)]
pub struct MarkRects {
    pub edge: Rect,
    pub wash: Option<Rect>,
    /// The lines along the row's top and bottom.
    pub lines: Vec<Rect>,
}

/// The mark of `row`: the edge at its left; on a track, the wash over the
/// whole row and its two lines.
pub fn mark_rects(row: Rect, kind: MarkRow) -> MarkRects {
    let edge = Rect {
        width: EDGE_WIDTH,
        ..row
    };
    match kind {
        MarkRow::AutomationLane => MarkRects {
            edge,
            wash: None,
            lines: vec![],
        },
        MarkRow::Track => MarkRects {
            edge,
            wash: Some(row),
            lines: vec![
                Rect {
                    height: WASH_LINE,
                    ..row
                },
                Rect {
                    y: row.y + row.height - WASH_LINE,
                    height: WASH_LINE,
                    ..row
                },
            ],
        },
    }
}

/// The wash's opacity in theme `theme`: faint, so a block's colour reads
/// unchanged. Dark themes take a little more than light ones.
pub fn wash_alpha(theme: &str) -> f32 {
    match theme {
        "studio-dark" | "console" | "eg13" => 0.10,
        "classic-light" => 0.07,
        _ => 0.08,
    }
}

/// The wash's colour in the current theme: its accent at [`wash_alpha`].
pub fn wash_colour() -> Hsla {
    let id = crate::appearance::current().id.as_str();
    Hsla::from(gpui::rgb(strip_palette::tokens().accent)).opacity(wash_alpha(id))
}

/// The lines' colour in the current theme: the accent.
pub fn line_colour() -> Hsla {
    Hsla::from(gpui::rgb(strip_palette::tokens().accent))
}
