//! The points of one line: an automation target's events, or the tempo map.

use core_model::tempo::{Bpm, TempoMap, TempoPoint};
use core_model::time::Tick;
use vizdaw_ffi::events::{
    AutomationTargetRow, EventKindRow, EventRow, SegmentShapeRow, TempoPointRow, shape_of,
};

/// One point of a line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LanePoint {
    /// The event; `None` for a tempo point.
    pub id: Option<u64>,
    pub tick: i64,
    /// 0 to 1 for automation, BPM for tempo.
    pub value: f64,
    /// The curve of the segment after this point.
    pub shape: SegmentShapeRow,
}

/// The points of `target` in `events`, by tick (equal ticks keep their order).
pub fn automation_points(events: &[EventRow], target: AutomationTargetRow) -> Vec<LanePoint> {
    let mut out: Vec<LanePoint> = events
        .iter()
        .filter(|e| e.kind == EventKindRow::Automation)
        .filter_map(|e| {
            let a = e.automation.as_ref()?;
            (a.target == target).then_some(LanePoint {
                id: Some(e.id),
                tick: e.tick,
                value: a.value,
                shape: a.shape,
            })
        })
        .collect();
    out.sort_by_key(|p| p.tick);
    out
}

/// The tempo map's points (they carry no event).
pub fn tempo_points(rows: &[TempoPointRow]) -> Vec<LanePoint> {
    rows.iter()
        .map(|r| LanePoint {
            id: None,
            tick: r.tick,
            value: r.bpm,
            shape: r.shape,
        })
        .collect()
}

/// The model's tempo map for `rows`; the default map when they are not a
/// valid map.
pub fn tempo_map_of(rows: &[TempoPointRow]) -> TempoMap {
    let points = rows
        .iter()
        .map(|r| TempoPoint {
            tick: Tick(r.tick),
            bpm: Bpm((r.bpm * 1000.0).round().clamp(0.0, f64::from(u32::MAX)) as u32),
            shape: shape_of(r.shape),
        })
        .collect();
    TempoMap::new(points).unwrap_or_default()
}
