//! The edits of a segment editor: new points, bends and shifts, and the
//! commands that set a shape (each one undo step).

use vizdaw_ffi::edit::{EditCommand, EventEdit, SequenceEdit};
use vizdaw_ffi::events::{AutomationTargetRow, SegmentShapeRow, TempoPointRow};

use super::points::LanePoint;

/// The point a click at `tick`, `value` adds. It copies the shape of the
/// segment it lands in, so the curve is not changed; outside every segment
/// it is straight.
pub fn add_point(points: &[LanePoint], tick: i64, value: f64) -> LanePoint {
    let shape = points
        .windows(2)
        .find(|w| w[0].tick <= tick && tick < w[1].tick)
        .map_or(SegmentShapeRow::Straight, |w| w[0].shape);
    LanePoint {
        id: None,
        tick,
        value,
        shape,
    }
}

/// The shape a vertical drag of `dy` points makes from `start`, in a lane
/// `lane_height` points tall. Under 2 points is straight; up eases out and
/// down eases in; an S-curve stays one and only its bend changes.
pub fn bend_from_drag(start: SegmentShapeRow, dy: f32, lane_height: f32) -> SegmentShapeRow {
    if dy.is_nan() || dy.abs() < 2.0 || lane_height.is_nan() || lane_height <= 0.0 {
        return SegmentShapeRow::Straight;
    }
    let bend = (f64::from(dy.abs()) / (f64::from(lane_height) / 2.0) * 1000.0)
        .round()
        .clamp(1.0, 1000.0) as u16;
    match start {
        SegmentShapeRow::SCurve { .. } => SegmentShapeRow::SCurve { bend },
        _ if dy < 0.0 => SegmentShapeRow::EaseOut { bend },
        _ => SegmentShapeRow::EaseIn { bend },
    }
}

/// The new values of both ends of segment `seg` (points `seg` and
/// `seg + 1`) after a shift by `dv`, each clamped to `min..=max`. An end
/// that does not exist reads as `min`.
pub fn shift_segment(
    points: &[LanePoint],
    seg: usize,
    dv: f64,
    min: f64,
    max: f64,
) -> [(usize, f64); 2] {
    let end = |i: usize| {
        let v = points.get(i).map_or(min, |p| p.value);
        (i, (v + dv).clamp(min, max))
    };
    [end(seg), end(seg + 1)]
}

/// Whether a segment of `target` (`None`: tempo) may be curved. Switches,
/// velocity scale and stepped parameters hold their value.
pub fn can_curve(target: Option<AutomationTargetRow>, stepped_param: bool) -> bool {
    match target {
        None => true,
        Some(AutomationTargetRow::StripMute { .. })
        | Some(AutomationTargetRow::StripSolo { .. })
        | Some(AutomationTargetRow::VelocityScale { .. }) => false,
        Some(AutomationTargetRow::PluginParam { .. }) => !stepped_param,
        Some(_) => true,
    }
}

/// One undo step: the segments after the automation points `ids` take `shape`.
pub fn set_shape_command(ids: Vec<u64>, shape: SegmentShapeRow) -> EditCommand {
    EditCommand::Event {
        edit: EventEdit::SetShape { events: ids, shape },
    }
}

/// One undo step: the tempo segment after point `seg` takes `shape`; the
/// whole new map is sent. `None` when there is no such point or no change.
pub fn tempo_shape_command(
    seq: u64,
    rows: &[TempoPointRow],
    seg: usize,
    shape: SegmentShapeRow,
) -> Option<EditCommand> {
    let old = rows.get(seg)?;
    if old.shape == shape {
        return None;
    }
    let mut tempo = rows.to_vec();
    tempo[seg].shape = shape;
    Some(EditCommand::Sequence {
        edit: SequenceEdit::SetTempo { seq, tempo },
    })
}
