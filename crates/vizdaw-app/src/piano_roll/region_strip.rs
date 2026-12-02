//! The audio region strip between the notes and the expression pane (Swift
//! `RegionStripLayout`, `E/RegionStrip.swift`): lines, rectangles, hits and
//! the move target. Pure; the canvas is the GPUI crate's.

use std::collections::HashMap;

use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef};
use vizdaw_ffi::events::{EventRow, MeterEntryRow};

use super::NoteDrag;
use crate::arrangement::{Point, Rect, TimeAxis};
use crate::editor::Snap;
use crate::track_routing::NO_OUTPUT;

/// One line's height (`E/RegionStrip.swift:35`).
pub const ROW_HEIGHT: f32 = 22.;
/// The side column's width (`E/PianoRollContainer.swift:24`).
pub const SIDE: f32 = 64.;
/// Shown when a line's output has no mixer strip (`M/PianoRollModel.swift:154`).
pub const NO_STRIP_MESSAGE: &str = "This output has no mixer strip.";
/// The drag's undo step (`E/RegionStripView.swift:249`).
pub const MOVE_REGION: &str = "Move Region";
/// The strip's accessibility group (`E/RegionStripView.swift:346`).
pub const GROUP: &str = "Audio Regions";
/// The pane's audio label (`S/PianoRollPane.swift:70`).
pub const AUDIO: &str = "Audio";

/// A region and the lane it is on.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionItem {
    pub lane: LaneRef,
    pub row: EventRow,
}

/// One output path's line: its regions in time order.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionLine {
    pub output: Option<u64>,
    pub title: String,
    pub items: Vec<RegionItem>,
}

/// What a point on the strip is over.
// A hit is made once per pointer event; the brief fixes `Region(RegionItem)`.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum RegionHit {
    Mute(u64),
    Solo(u64),
    Region(RegionItem),
    None,
}

/// A lane's regions and its output path, as [`lines`] takes them.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionLane {
    pub lane: LaneRef,
    pub output: Option<u64>,
    pub regions: Vec<EventRow>,
}

/// One line per output path of the lanes that hold regions, in first-seen
/// order, then "No Output"; each line's regions in time order (`:42-60`).
pub fn lines(lanes: &[RegionLane], names: &HashMap<u64, String>) -> Vec<RegionLine> {
    let mut out: Vec<RegionLine> = Vec::new();
    let mut loose: Vec<RegionItem> = Vec::new();
    for l in lanes.iter().filter(|l| !l.regions.is_empty()) {
        let items = l.regions.iter().map(|r| RegionItem {
            lane: l.lane,
            row: r.clone(),
        });
        match l.output {
            None => loose.extend(items),
            Some(o) => match out.iter_mut().find(|x| x.output == Some(o)) {
                Some(line) => line.items.extend(items),
                None => out.push(RegionLine {
                    output: Some(o),
                    title: names
                        .get(&o)
                        .cloned()
                        .unwrap_or_else(|| format!("Output {o}")),
                    items: items.collect(),
                }),
            },
        }
    }
    if !loose.is_empty() {
        out.push(RegionLine {
            output: None,
            title: NO_OUTPUT.to_owned(),
            items: loose,
        });
    }
    for line in &mut out {
        line.items.sort_by_key(|i| i.row.tick);
    }
    out
}

/// The strip's height (`:62`).
pub fn height(lines: usize) -> f32 {
    if lines == 0 {
        0.
    } else {
        lines as f32 * ROW_HEIGHT + 1.
    }
}

fn top(line: usize) -> f32 {
    line as f32 * ROW_HEIGHT
}

/// A region's rectangle on `line` (`:66-70`).
pub fn rect(r: &EventRow, line: usize, axis: &TimeAxis) -> Rect {
    Rect {
        x: SIDE + axis.x(r.tick),
        y: top(line) + 2.,
        width: axis.width_of_ticks(r.duration).max(3.),
        height: ROW_HEIGHT - 4.,
    }
}

/// True when a region of `line` (at `index`) covers `title`: the title is
/// then left out, never drawn over the region (`:75-79`).
pub fn title_covered(title: Rect, line: &RegionLine, index: usize, axis: &TimeAxis) -> bool {
    line.items
        .iter()
        .any(|i| rect(&i.row, index, axis).intersects(&title))
}

/// The line's mute button (`:81`).
pub fn mute_rect(line: usize) -> Rect {
    Rect {
        x: 4.,
        y: top(line) + 3.,
        width: 18.,
        height: 16.,
    }
}

/// The line's solo button (`:82`).
pub fn solo_rect(line: usize) -> Rect {
    Rect {
        x: 24.,
        ..mute_rect(line)
    }
}

/// What is under `p` (`:84-99`).
pub fn hit(p: Point, lines: &[RegionLine], axis: &TimeAxis) -> RegionHit {
    if !(p.y.is_finite() && p.x.is_finite()) || p.y < 0. {
        return RegionHit::None;
    }
    let i = (p.y / ROW_HEIGHT).floor() as usize;
    let Some(line) = lines.get(i) else {
        return RegionHit::None;
    };
    if p.x < SIDE {
        let Some(o) = line.output else {
            return RegionHit::None;
        };
        if mute_rect(i).contains(p) {
            return RegionHit::Mute(o);
        }
        if solo_rect(i).contains(p) {
            return RegionHit::Solo(o);
        }
        return RegionHit::None;
    }
    match line
        .items
        .iter()
        .rev()
        .find(|it| rect(&it.row, i, axis).contains(p))
    {
        Some(item) => RegionHit::Region(item.clone()),
        None => RegionHit::None,
    }
}

/// A region drag's full target: its start snapped (`None`: no change)
/// (`:120-125`).
pub fn move_command(
    item: &RegionItem,
    raw_ticks: i64,
    snap: &Snap,
    meter: &[MeterEntryRow],
) -> Option<EditCommand> {
    let delta = NoteDrag::time_delta(raw_ticks, item.row.tick, snap, meter);
    (delta != 0).then(|| EditCommand::Event {
        edit: EventEdit::Move {
            events: vec![item.row.id],
            delta,
            to_lane: None,
        },
    })
}

/// A strip's label; offline strips say so (`E/RegionDrawing.swift:221-223`).
pub fn strip_label(name: &str, offline: bool) -> String {
    match (offline, name.is_empty()) {
        (false, _) => name.to_owned(),
        (true, true) => "Offline".to_owned(),
        (true, false) => format!("{name} \u{2014} Offline"),
    }
}
