//! What each Strip Chart shows, per document (`M/StripChartModel.swift:
//! 62-330`): the track and rows of the bottom pane's chart and of the
//! right pane's Controllers chart, their values and the write in progress,
//! and the one automation target cache they share (Ruling 4).
//!
//! A deliberate change from the Swift app (owner, B-012): a Draw click on a
//! note-value row sets the note nearest the pointer among the notes in
//! view, not only a note starting at the snapped tick; with none in view
//! it does nothing.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use vizdaw_ffi::edit::{EditCommand, LaneRef};
use vizdaw_ffi::events::{
    AutomationTargetRow, EventKindRow, EventRow, MeterEntryRow, SegmentShapeRow,
};
use vizdaw_ffi::selection::SelectionRow;
use vizdaw_ffi::strip::LineOpRow;

use super::{
    AutomationTargets, MAX_ROWS, StripChartSettings, StripFrame, StripLane, StripMode, StripOp,
    StripPoint, StripValue, compress_command, erase_command, line_command, stroke_label,
    stroke_line, stroke_op, v32,
};
use crate::automation_lane::{
    ShapeMenu, automation_points, bend_from_drag, can_curve, set_shape_command, shape_menu,
    tempo_points, tempo_shape_command,
};
use crate::document::DocumentModel;
use crate::editor::{
    DetailEditorKind, DetailSlot, DetailState, EditorTarget, GESTURE_OPEN, SlotStates, TornId,
    controllers_key,
};
use crate::select_modify::GestureOrigin;

/// An Erase stroke on a row with no series to erase
/// (`M/StripChartModel.swift:104`).
pub const ERASE_NOTES: &str = "Erase works on controller, program and automation rows.";

/// Which chart: the bottom pane's, the right pane's Controllers, or a
/// torn-off window's (Ruling 12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChartSlot {
    Pane,
    Controllers,
    Window(TornId),
}

impl From<DetailSlot> for ChartSlot {
    fn from(s: DetailSlot) -> Self {
        match s {
            DetailSlot::Pane => ChartSlot::Pane,
            DetailSlot::Window(id) => ChartSlot::Window(id),
        }
    }
}

/// A Strip Chart drag in progress, in track space
/// (`M/StripChartModel.swift:62-78`).
#[derive(Debug, Clone, PartialEq)]
pub struct StripStroke {
    /// The track shown at the press.
    pub track: Option<(u64, u64)>,
    pub row: usize,
    pub lane: StripLane,
    pub start: StripPoint,
    pub current: StripPoint,
    /// Every pointer point so far (a free line's).
    pub points: Vec<StripPoint>,
    pub mode: StripMode,
    /// A Compress rectangle (Modify with Compress).
    pub compress: bool,
    /// ⌥ (Alt) at the press: the selected events only.
    pub selected_only: bool,
    pub seed: u64,
    /// Its gesture is open.
    pub open: bool,
    /// The serial of the gesture it opened: a stroke whose gesture went
    /// (its track removed) never touches another one.
    pub serial: Option<u64>,
}

/// What a chart's view shows at a release: the ticks in view and the
/// pointer's tick before the snap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StripView {
    pub from: i64,
    pub to: i64,
    pub pointer: i64,
}

/// One chart's own state; not saved.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StripChartModel {
    /// For a sequence target: the track chosen.
    pub chosen_lane: Option<(u64, u64)>,
    pub stroke: Option<StripStroke>,
    /// The seed of the next random line (`None`: a fresh one; tests set it).
    pub seed: Option<u64>,
}

/// The automation targets with the snapshot and slots versions they were
/// read at.
struct TargetsCache {
    version: u64,
    slots: u64,
    targets: Arc<AutomationTargets>,
}

/// A document's charts and the target cache: the pane's and the
/// Controllers', and one per window while it shows a Strip Chart
/// (`M/DocumentModel.swift:348-390`).
#[derive(Default)]
pub(crate) struct StripCharts {
    pane: StripChartModel,
    controllers: StripChartModel,
    windows: BTreeMap<TornId, StripChartModel>,
    targets: Mutex<Option<TargetsCache>>,
}

/// What a window with no chart reads as.
static NO_CHART: StripChartModel = StripChartModel {
    chosen_lane: None,
    stroke: None,
    seed: None,
};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The one target `events` automate, when they are all automation points
/// of it (Ruling 10); `None` for an empty track, notes or more than one
/// target (`M/StripChartModel.swift:254-262`). MIDI region rows are boxes
/// around events, not events, and are ignored.
pub fn only_target(events: &[EventRow]) -> Option<AutomationTargetRow> {
    let mut shown = events
        .iter()
        .filter(|e| e.kind != EventKindRow::MidiRegion)
        .peekable();
    let first = shown.peek()?.automation.as_ref()?.target;
    shown
        .all(|e| {
            e.kind == EventKindRow::Automation
                && e.automation.as_ref().map(|a| a.target) == Some(first)
        })
        .then_some(first)
}

/// The rows a track automating only `t` opens on (ruling T6-2): `t`'s row
/// first, then `kept` without it. The row cap drops none of `kept`
/// (`M/StripChartModel.swift:264-271`).
pub fn opening(t: AutomationTargetRow, kept: &[StripLane]) -> Vec<StripLane> {
    let own = StripLane::Automation(t);
    std::iter::once(own)
        .chain(kept.iter().copied().filter(|l| *l != own))
        .collect()
}

impl DocumentModel {
    /// The chart in `slot`; a window that shows none (or is gone) reads
    /// as an empty chart.
    pub fn strip_chart(&self, slot: ChartSlot) -> &StripChartModel {
        match slot {
            ChartSlot::Pane => &self.strip_charts.pane,
            ChartSlot::Controllers => &self.strip_charts.controllers,
            ChartSlot::Window(id) => self.strip_charts.windows.get(&id).unwrap_or(&NO_CHART),
        }
    }

    /// The chart in `slot`, to change; `None` for a window that shows no
    /// Strip Chart (it has no chart to change).
    fn strip_chart_mut(&mut self, slot: ChartSlot) -> Option<&mut StripChartModel> {
        match slot {
            ChartSlot::Pane => Some(&mut self.strip_charts.pane),
            ChartSlot::Controllers => Some(&mut self.strip_charts.controllers),
            ChartSlot::Window(id) => self.strip_charts.windows.get_mut(&id),
        }
    }

    /// The document's automation targets, read once per snapshot version
    /// and slots version (`M/StripChartModel.swift:312-329`). While a
    /// gesture is open the cache is used as it is (each step bumps the
    /// version; the mixer cannot change mid-gesture). Busy keeps the
    /// previous value (or an empty one) and caches nothing, so the next
    /// call retries.
    pub fn automation_targets(&self) -> Arc<AutomationTargets> {
        let version = self.snapshot().version;
        let slots = self.slots_version();
        let mut cache = lock(&self.strip_charts.targets);
        if let Some(c) = cache.as_ref()
            && ((c.version == version && c.slots == slots) || self.gesture().is_some())
        {
            return c.targets.clone();
        }
        match AutomationTargets::load(self.session.as_ref()) {
            Ok(t) => {
                let t = Arc::new(t);
                *cache = Some(TargetsCache {
                    version,
                    slots,
                    targets: t.clone(),
                });
                t
            }
            Err(_) => cache
                .as_ref()
                .map_or_else(Default::default, |c| c.targets.clone()),
        }
    }

    /// What `slot`'s chart shows: the pane's or the window's detail; for
    /// the Controllers,
    /// the focused track of the shown sequence as a Strip Chart with that
    /// track's saved rows (`M/StripChartModel.swift:118-131`); `None`
    /// with no track focused.
    pub fn strip_state(&self, slot: ChartSlot) -> Option<DetailState> {
        match slot {
            ChartSlot::Pane => self.layout().detail.clone(),
            ChartSlot::Window(id) => self.detail_in(DetailSlot::Window(id)).cloned(),
            ChartSlot::Controllers => {
                let seq = self.selected_seq()?;
                let lane = self.focus_lanes().first()?.id;
                let mut d = DetailState::new(
                    DetailEditorKind::StripChart,
                    EditorTarget::Lane { seq, lane },
                );
                // Capped as `stripRows` is (Task 2 review).
                let rows = self
                    .layout()
                    .controllers
                    .get(&controllers_key(seq, lane))
                    .filter(|r| (1..=MAX_ROWS + 1).contains(&r.len()))
                    .cloned();
                d.set_strip_rows(rows);
                d.set_strip_rows_lane(Some((seq, lane)));
                Some(d)
            }
        }
    }

    pub fn strip_target(&self, slot: ChartSlot) -> Option<EditorTarget> {
        self.strip_state(slot).map(|d| d.target)
    }

    /// The track shown: the target's, else the chosen one while it
    /// exists, else the sequence's first (`M/StripChartModel.swift:166-174`).
    pub fn strip_lane(&self, slot: ChartSlot) -> Option<(u64, u64)> {
        let t = self.strip_target(slot)?;
        self.lane_of(slot, &t)
    }

    fn lane_of(&self, slot: ChartSlot, t: &EditorTarget) -> Option<(u64, u64)> {
        let seq = t.seq();
        if let Some(l) = t.lane() {
            return Some((seq, l));
        }
        let rows = self.lane_rows(seq);
        if let Some(c) = self.strip_chart(slot).chosen_lane
            && c.0 == seq
            && rows.iter().any(|r| r.id == c.1)
        {
            return Some(c);
        }
        rows.iter().find(|r| !r.hidden).map(|r| (seq, r.id))
    }

    /// For a sequence target: shows `lane`.
    pub fn set_strip_chosen_lane(&mut self, slot: ChartSlot, lane: (u64, u64)) {
        if let Some(c) = self.strip_chart_mut(slot) {
            c.chosen_lane = Some(lane);
        }
    }

    /// The rows: the saved ones (else Velocity) without automation rows
    /// whose strip, slot, destination or VCA is gone (Velocity when none
    /// is left). A track holding one target's automation and nothing else
    /// opens on that target's row unless the rows were saved for this
    /// very track (`M/StripChartModel.swift:180-204`).
    pub fn strip_rows(&self, slot: ChartSlot) -> Vec<StripLane> {
        let Some(state) = self.strip_state(slot) else {
            return vec![StripLane::Velocity];
        };
        self.rows_of(slot, &state)
    }

    fn rows_of(&self, slot: ChartSlot, state: &DetailState) -> Vec<StripLane> {
        let saved = state.strip_rows();
        let kept = saved
            .as_deref()
            .map_or_else(|| vec![StripLane::Velocity], |s| self.known(s));
        let lane = self.lane_of(slot, &state.target);
        if saved.is_some() && state.strip_rows_lane() == lane {
            return kept;
        }
        let events = lane.map_or_else(|| Arc::from([]), |(s, l)| self.lane_events(s, l));
        match only_target(&events) {
            Some(t) => opening(t, &kept),
            None => kept,
        }
    }

    /// `saved` without automation rows the mixer no longer has. Targets
    /// never read (a Busy first read) have no strips, and such names know
    /// every target (`StripNames::knows`): the rows are unknown yet, not
    /// gone, so an edit then keeps them (fix round 1).
    fn known(&self, saved: &[StripLane]) -> Vec<StripLane> {
        if !saved.iter().any(|l| matches!(l, StripLane::Automation(_))) {
            return saved.to_vec();
        }
        let targets = self.automation_targets();
        let kept: Vec<_> = saved
            .iter()
            .copied()
            .filter(|l| match l {
                StripLane::Automation(t) => targets.names.knows(t),
                _ => true,
            })
            .collect();
        if kept.is_empty() {
            vec![StripLane::Velocity]
        } else {
            kept
        }
    }

    pub fn set_strip_row(&mut self, slot: ChartSlot, i: usize, lane: StripLane) {
        self.update_strip_rows(slot, |r| {
            if let Some(x) = r.get_mut(i) {
                *x = lane;
            }
        });
    }

    /// Adds a Controller 7 row while there are fewer than [`MAX_ROWS`].
    pub fn add_strip_row(&mut self, slot: ChartSlot) {
        self.update_strip_rows(slot, |r| {
            if r.len() < MAX_ROWS {
                r.push(StripLane::Controller(7));
            }
        });
    }

    /// Removes row `i`; one row stays.
    pub fn remove_strip_row(&mut self, slot: ChartSlot, i: usize) {
        self.update_strip_rows(slot, |r| {
            if r.len() > 1 && i < r.len() {
                r.remove(i);
            }
        });
    }

    /// Writes the changed rows, with the track shown as theirs: into the
    /// detail for the pane or a window (only that slot's); for the
    /// Controllers into `controllers` under
    /// the key of the track the state was read for, never the focus now
    /// (`M/StripChartModel.swift:120-131,224-231`).
    fn update_strip_rows(&mut self, slot: ChartSlot, change: impl FnOnce(&mut Vec<StripLane>)) {
        let Some(mut state) = self.strip_state(slot) else {
            return;
        };
        let mut rows = self.rows_of(slot, &state);
        change(&mut rows);
        let lane = self.lane_of(slot, &state.target);
        state.set_strip_rows(Some(rows.clone()));
        state.set_strip_rows_lane(lane);
        match slot {
            ChartSlot::Pane => self.update_layout(|l| l.detail = Some(state)),
            ChartSlot::Window(id) => {
                self.update_detail_in(DetailSlot::Window(id), |d| *d = state);
            }
            ChartSlot::Controllers => {
                if let EditorTarget::Lane { seq, lane } = state.target {
                    self.update_layout(|l| {
                        l.controllers.insert(controllers_key(seq, lane), rows);
                    });
                }
            }
        }
    }

    /// The bar's settings, shared by every chart.
    pub fn strip_settings(&self) -> &StripChartSettings {
        &self.layout().strip_chart
    }

    pub fn update_strip_settings(&mut self, change: impl FnOnce(&mut StripChartSettings)) {
        self.update_layout(|l| change(&mut l.strip_chart));
    }

    /// The meter map of the chart's sequence.
    pub fn strip_meter(&self, slot: ChartSlot) -> Vec<MeterEntryRow> {
        self.strip_target(slot)
            .and_then(|t| self.sequence_info(t.seq()))
            .map(|i| i.meter.clone())
            .unwrap_or_default()
    }

    /// The shown track's events.
    pub fn strip_events(&self, slot: ChartSlot) -> Arc<[EventRow]> {
        self.strip_lane(slot)
            .map_or_else(|| Arc::from([]), |(s, l)| self.lane_events(s, l))
    }

    /// Whether the shown track has a pattern in the target's range: the
    /// chart says it does not show it.
    pub fn strip_leaves_patterns(&self, slot: ChartSlot) -> bool {
        let (Some(t), Some((seq, lane))) = (self.strip_target(slot), self.strip_lane(slot)) else {
            return false;
        };
        let range = self.target_ticks(&t).map(|r| r.start..r.end);
        self.has_pattern_on(seq, [lane], range)
    }

    /// `row`'s values on the shown track (the tempo from the sequence).
    pub fn strip_values(&self, slot: ChartSlot, row: StripLane) -> Vec<StripValue> {
        let tempo = self
            .strip_target(slot)
            .and_then(|t| self.sequence_info(t.seq()))
            .map(|i| i.tempo.as_slice())
            .unwrap_or_default();
        row.values(&self.strip_events(slot), tempo)
    }

    /// Selects the event drawn on `row` at tick `at`, unless it is selected
    /// already: of those starting within `[at - before, at + after]` the
    /// nearest, and of several at its tick (a chord's bars) the one whose
    /// value is nearest `value`. Where one of those is selected, or nothing
    /// is there, the selection stays.
    pub fn strip_select_at(
        &mut self,
        slot: ChartSlot,
        row: StripLane,
        at: StripPoint,
        (before, after): (i64, i64),
    ) {
        let Some((seq, lane)) = self.strip_lane(slot) else {
            return;
        };
        let near: Vec<(u64, i64, i64)> = self
            .strip_values(slot, row)
            .into_iter()
            .filter(|v| {
                v.tick >= at.tick.saturating_sub(before) && v.tick <= at.tick.saturating_add(after)
            })
            .filter_map(|v| Some((v.id?, v.tick, v.value)))
            .collect();
        let Some(tick) = near.iter().map(|v| v.1).min_by_key(|t| t.abs_diff(at.tick)) else {
            return;
        };
        let here = || near.iter().filter(|v| v.1 == tick);
        if here().any(|v| self.selection().events.contains(&v.0)) {
            return;
        }
        let Some(id) = here().min_by_key(|v| v.2.abs_diff(at.value)).map(|v| v.0) else {
            return;
        };
        self.set_selection(SelectionRow {
            time_range: None,
            lanes: vec![LaneRef { seq, lane }],
            events: vec![id],
        });
    }

    /// The write in progress on `row` (Plan 5e-2 Ruling 9): the session's
    /// preview of its target while `playing_seq` is the chart's sequence;
    /// empty for other rows, when stopped, while another sequence plays,
    /// or on an error (`M/StripChartModel.swift:273-288`).
    pub fn strip_preview(
        &self,
        slot: ChartSlot,
        row: StripLane,
        playing_seq: Option<u64>,
    ) -> Vec<StripValue> {
        let StripLane::Automation(t) = row else {
            return vec![];
        };
        let Some(seq) = self.strip_target(slot).map(|t| t.seq()) else {
            return vec![];
        };
        if playing_seq != Some(seq) {
            return vec![];
        }
        self.session
            .automation_preview(t)
            .unwrap_or_default()
            .into_iter()
            .map(|p| StripValue {
                id: None,
                tick: p.tick,
                length: 0,
                value: v32(p.value),
                ramp: true,
                shape: SegmentShapeRow::Straight,
            })
            .collect()
    }
}

/// A fresh random-line seed: a counter through splitmix64, xored with the
/// clock, so two strokes always differ (as `next_seed` of Select and
/// Modify).
fn fresh_seed() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let mut z = n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    z ^ (now & 0xFFFF_0000_0000_0000)
}

// MARK: Segment shapes

/// What the shape menu works on at one place of a row: the segment under
/// the pointer.
enum ShapeSpot {
    /// The point after which the automation segment starts.
    Event(u64),
    /// The index of the tempo point the segment starts at.
    Tempo(usize),
}

impl DocumentModel {
    /// The segment of `row` at `at`'s tick (from one point up to, not
    /// including, the next) with its shape and whether it may curve. Only
    /// automation and tempo rows have segments. The pointer's value is not
    /// used: the whole span between two points is the segment.
    fn strip_segment(
        &self,
        slot: ChartSlot,
        row: StripLane,
        at: StripPoint,
    ) -> Option<(ShapeSpot, SegmentShapeRow, bool)> {
        let (points, target) = match row {
            StripLane::Automation(t) => (automation_points(&self.strip_events(slot), t), Some(t)),
            StripLane::Tempo => {
                let info = self.sequence_info(self.strip_target(slot)?.seq())?;
                (tempo_points(&info.tempo), None)
            }
            _ => return None,
        };
        let i = points
            .windows(2)
            .position(|w| w[0].tick <= at.tick && at.tick < w[1].tick)?;
        let p = points[i];
        let stepped = match target {
            Some(AutomationTargetRow::PluginParam { slot: s, param }) => self
                .automation_targets()
                .names
                .param(s, param)
                .is_some_and(|p| p.stepped),
            _ => false,
        };
        let spot = match p.id {
            Some(id) => ShapeSpot::Event(id),
            None => ShapeSpot::Tempo(i),
        };
        Some((spot, p.shape, can_curve(target, stepped)))
    }

    /// The shape menu of the segment of `row` at `at`; `None` where there
    /// is no segment (before the first point, after the last, a row with no
    /// curves). `enabled` is false for a row that cannot curve.
    pub fn strip_shape_menu(
        &self,
        slot: ChartSlot,
        row: StripLane,
        at: StripPoint,
    ) -> Option<ShapeMenu> {
        let (_, shape, enabled) = self.strip_segment(slot, row, at)?;
        Some(shape_menu(shape, enabled))
    }

    /// Gives the segment of `row` at `at` the shape `shape`: one undo
    /// step. Whether it changed the document (false: no segment, a row
    /// that cannot curve, no change or a refusal).
    pub fn strip_set_shape(
        &mut self,
        slot: ChartSlot,
        row: StripLane,
        at: StripPoint,
        shape: SegmentShapeRow,
    ) -> bool {
        let Some((spot, _, true)) = self.strip_segment(slot, row, at) else {
            return false;
        };
        let cmd = match spot {
            ShapeSpot::Event(id) => set_shape_command(vec![id], shape),
            ShapeSpot::Tempo(i) => {
                let Some(seq) = self.strip_target(slot).map(|t| t.seq()) else {
                    return false;
                };
                let Some(info) = self.sequence_info(seq) else {
                    return false;
                };
                match tempo_shape_command(seq, &info.tempo, i, shape) {
                    Some(c) => c,
                    None => return false,
                }
            }
        };
        self.edit(cmd)
    }
}

/// An Option drag on a segment of an automation row: it bends, as in the
/// arrangement's lanes. Nothing is sent before the release.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StripBend {
    /// The row pressed and what it showed.
    pub row: usize,
    lane: StripLane,
    /// The segment's first point.
    pub id: u64,
    from_y: f32,
    height: f32,
    start: SegmentShapeRow,
    /// The shape the drag makes.
    pub shape: SegmentShapeRow,
}

impl StripBend {
    /// How far up or down content `y` is from the press.
    pub fn travel(&self, y: f32) -> f32 {
        (y - self.from_y).abs()
    }

    /// The pointer moved to content `y`.
    pub fn moved_to(&mut self, y: f32) {
        self.shape = bend_from_drag(self.start, y - self.from_y, self.height);
    }
}

impl DocumentModel {
    /// Whether an Option press on `row` bends (an automation row) instead
    /// of starting a stroke on the selected events.
    pub fn strip_row_bends(&self, slot: ChartSlot, row: usize) -> bool {
        matches!(
            self.strip_rows(slot).get(row),
            Some(StripLane::Automation(_))
        )
    }

    /// The bend an Option press at `at`, content `y`, on `row` starts;
    /// `None` outside every segment and on a row that cannot curve.
    pub fn strip_bend(
        &self,
        slot: ChartSlot,
        frame: &StripFrame,
        row: usize,
        at: StripPoint,
        y: f32,
    ) -> Option<StripBend> {
        let lane = *self.strip_rows(slot).get(row)?;
        let (ShapeSpot::Event(id), start, true) = self.strip_segment(slot, lane, at)? else {
            return None;
        };
        let s = frame.scale(row, lane);
        Some(StripBend {
            row,
            lane,
            id,
            from_y: y,
            height: (s.height - 2. * s.inset).max(1.),
            start,
            shape: start,
        })
    }

    /// Whether the chart's track is locked, so that a bend held there must
    /// end.
    pub fn strip_bend_locked(&self, slot: ChartSlot) -> bool {
        let track = self.strip_lane(slot);
        track.is_some_and(|(seq, lane)| self.lane_locked(seq, lane))
    }

    /// Whether the bend that now starts to move, or is held, is refused:
    /// the chart's track is locked, and the status line says so.
    pub fn strip_bend_refused(&mut self, slot: ChartSlot) -> bool {
        let track = self.strip_lane(slot);
        track.is_some_and(|t| self.refuse_locked(&[t]))
    }

    /// The bend ends: one undo step. Whether it changed the document
    /// (false: the shape is as it was, or the row or the point went).
    pub fn strip_bend_ended(&mut self, slot: ChartSlot, b: StripBend) -> bool {
        let StripLane::Automation(t) = b.lane else {
            return false;
        };
        let there = self.strip_rows(slot).get(b.row) == Some(&b.lane)
            && automation_points(&self.strip_events(slot), t)
                .iter()
                .any(|p| p.id == Some(b.id));
        there && b.shape != b.start && self.edit(set_shape_command(vec![b.id], b.shape))
    }
}

// MARK: Strokes

impl DocumentModel {
    /// The stroke in progress in `slot`'s chart.
    pub fn strip_stroke(&self, slot: ChartSlot) -> Option<&StripStroke> {
        self.strip_chart(slot).stroke.as_ref()
    }

    /// Every later stroke in `slot` seeds its random line with `seed`.
    pub fn set_strip_seed_for_test(&mut self, slot: ChartSlot, seed: u64) {
        if let Some(c) = self.strip_chart_mut(slot) {
            c.seed = Some(seed);
        }
    }

    /// `slot`'s chart is on screen: the pane's or a window's while its
    /// detail is a Strip Chart; the Controllers' while it has a track.
    fn strip_showing(&self, slot: ChartSlot) -> bool {
        match slot {
            ChartSlot::Pane => self.slot_shows_chart(DetailSlot::Pane),
            ChartSlot::Window(id) => self.slot_shows_chart(DetailSlot::Window(id)),
            ChartSlot::Controllers => self.strip_state(slot).is_some(),
        }
    }

    fn slot_shows_chart(&self, slot: DetailSlot) -> bool {
        self.detail_in(slot)
            .is_some_and(|d| d.kind == DetailEditorKind::StripChart)
    }

    /// The open gesture is `s`'s own.
    fn owns(&self, s: &StripStroke) -> bool {
        s.open && s.serial.is_some() && self.gesture_serial() == s.serial
    }

    /// The pointer went down on row `row` at `p` (`selected_only`: ⌥, Alt
    /// off macOS). A stroke still held (its release was lost) is
    /// cancelled first; nothing opens before the pointer moves
    /// (`M/StripChartModel.swift:333-342`).
    pub fn strip_stroke_began(
        &mut self,
        slot: ChartSlot,
        row: usize,
        p: StripPoint,
        selected_only: bool,
    ) {
        if self.strip_stroke(slot).is_some() {
            self.strip_stroke_cancelled(slot);
        }
        if !self.strip_showing(slot) || self.strip_lane(slot).is_none() {
            return;
        }
        let Some(&lane) = self.strip_rows(slot).get(row) else {
            return;
        };
        let set = *self.strip_settings();
        let seed = self.strip_chart(slot).seed.unwrap_or_else(fresh_seed);
        let track = self.strip_lane(slot);
        let Some(chart) = self.strip_chart_mut(slot) else {
            return;
        };
        chart.stroke = Some(StripStroke {
            track,
            row,
            lane,
            start: p,
            current: p,
            points: vec![p],
            mode: set.mode,
            compress: set.mode == StripMode::Modify && set.op == StripOp::Compress,
            selected_only,
            seed,
            open: false,
            serial: None,
        });
    }

    /// The pointer moved past the view's dead zone: the first move opens
    /// the gesture, each one re-sends the stroke's full command
    /// (`M/StripChartModel.swift:344-358`).
    pub fn strip_stroke_moved(&mut self, slot: ChartSlot, p: StripPoint) {
        let Some(mut s) = self.strip_chart_mut(slot).and_then(|c| c.stroke.take()) else {
            return;
        };
        if !self.strip_showing(slot) {
            if self.owns(&s) {
                self.cancel_gesture();
            }
            return;
        }
        s.current = p;
        s.points.push(p);
        if s.open {
            // Its gesture went under it (its track was removed).
            if !self.owns(&s) {
                return;
            }
        } else if !self.open_stroke(slot, &mut s) {
            return;
        }
        let cmd = self.stroke_command(&s);
        if let Some(c) = self.strip_chart_mut(slot) {
            c.stroke = Some(s);
        }
        self.update_gesture(cmd);
    }

    /// The pointer went up at `p`: the stroke's final command closes its
    /// gesture as one undo step. A click in Draw or Erase is a one-tick
    /// gesture; in Modify it does nothing
    /// (`M/StripChartModel.swift:360-370`). A Draw click on a note-value
    /// row moves onto the start of the note nearest the pointer (B-012).
    pub fn strip_stroke_ended(&mut self, slot: ChartSlot, p: StripPoint) {
        self.strip_stroke_ended_in(slot, p, None);
    }

    /// [`Self::strip_stroke_ended`] with what the view shows at the
    /// release: a Draw click on a note-value row picks among the notes
    /// in view by the pointer's unsnapped tick (`None`: every note of the
    /// track, by `p`'s tick).
    pub fn strip_stroke_ended_in(
        &mut self,
        slot: ChartSlot,
        p: StripPoint,
        view: Option<StripView>,
    ) {
        let Some(mut s) = self.strip_chart_mut(slot).and_then(|c| c.stroke.take()) else {
            return;
        };
        if !self.strip_showing(slot) {
            if self.owns(&s) {
                self.cancel_gesture();
            }
            return;
        }
        s.current = p;
        if s.points.last() != Some(&p) {
            s.points.push(p);
        }
        if s.open {
            if !self.owns(&s) {
                return;
            }
        } else {
            if s.mode == StripMode::Modify {
                return;
            }
            if s.mode == StripMode::Draw && s.lane.is_note_value() {
                let Some(tick) = self.nearest_note(slot, &s, view) else {
                    return;
                };
                s.start.tick = tick;
                s.current.tick = tick;
                for q in &mut s.points {
                    q.tick = tick;
                }
            }
            if !self.open_stroke(slot, &mut s) {
                return;
            }
        }
        let cmd = self.stroke_command(&s);
        self.end_gesture(cmd);
    }

    /// The start of the note on `s`'s row nearest the pointer (B-012):
    /// among the notes starting in view (with ⌥, the selected ones), by
    /// distance from the pointer's tick, the earlier on a tie; `None` with
    /// no such note.
    fn nearest_note(
        &self,
        slot: ChartSlot,
        s: &StripStroke,
        view: Option<StripView>,
    ) -> Option<i64> {
        let at = view.map_or(s.current.tick, |v| v.pointer);
        let selected = &self.selection().events;
        self.strip_values(slot, s.lane)
            .iter()
            .filter(|v| view.is_none_or(|w| (w.from..=w.to).contains(&v.tick)))
            .filter(|v| !s.selected_only || v.id.is_some_and(|id| selected.contains(&id)))
            .map(|v| v.tick)
            .min_by_key(|&t| (t.abs_diff(at), t))
    }

    /// Escape, or the chart went away: no undo step
    /// (`M/StripChartModel.swift:372-376`).
    pub fn strip_stroke_cancelled(&mut self, slot: ChartSlot) {
        if let Some(s) = self.strip_chart_mut(slot).and_then(|c| c.stroke.take())
            && self.owns(&s)
        {
            self.cancel_gesture();
        }
    }

    /// The slots changed from `before`, for the pane and every window: a
    /// stroke whose slot no longer shows that Strip Chart (another editor,
    /// another target, or none) is cancelled (Review Focus 1). A window's
    /// chart goes when it stops showing one (or the window goes), and a
    /// fresh one is made when it starts to (`M/DocumentModel.swift:
    /// 376-385`). Only that slot's stroke ends.
    pub(crate) fn strip_slots_changed(&mut self, before: &SlotStates) {
        let mut slots: Vec<DetailSlot> = vec![DetailSlot::Pane];
        slots.extend(before.keys().copied().filter(|s| *s != DetailSlot::Pane));
        slots.extend(
            self.strip_charts
                .windows
                .keys()
                .map(|id| DetailSlot::Window(*id)),
        );
        slots.extend(
            self.editor_windows()
                .iter()
                .map(|w| DetailSlot::Window(w.id)),
        );
        slots.sort();
        slots.dedup();
        for slot in slots {
            let chart = ChartSlot::from(slot);
            let now = self.detail_in(slot).map(|d| (d.kind, d.target));
            let showing = self.slot_shows_chart(slot);
            let same = before.get(&slot).is_some_and(|b| Some(*b) == now);
            if self.strip_stroke(chart).is_some() && (!same || !showing) {
                self.strip_stroke_cancelled(chart);
            }
            if let DetailSlot::Window(id) = slot {
                if showing {
                    self.strip_charts.windows.entry(id).or_default();
                } else {
                    self.strip_charts.windows.remove(&id);
                }
            }
        }
    }

    /// The stroke's command (`M/StripChartModel.swift:378-392`): the
    /// bar's settings now, with the stroke's own mode.
    fn stroke_command(&self, s: &StripStroke) -> Option<EditCommand> {
        let mut set = *self.strip_settings();
        set.mode = s.mode;
        match s.mode {
            StripMode::Erase => erase_command(s.lane, s.start.tick, s.current.tick),
            StripMode::Modify if s.compress => Some(compress_command(
                s.lane,
                s.start,
                s.current,
                set.step,
                s.selected_only,
            )),
            _ => {
                let line = stroke_line(s.lane, s.start, s.current, &s.points, &set, s.seed);
                Some(line_command(
                    s.lane,
                    stroke_op(s.lane, &set),
                    line,
                    s.selected_only,
                ))
            }
        }
    }

    /// Opens the stroke's gesture on its tracks (Plan 4d Ruling 22,
    /// `M/StripChartModel.swift:362-393`): Modify keeps the selection's
    /// tracks when there are any, else the shown track. Only a stroke
    /// that opened moves the selection to its track. Hidden tracks the
    /// chart does not show, and their events, are left out of it; a track
    /// that hid since the press takes no stroke, nor does another.
    fn open_stroke(&mut self, slot: ChartSlot, s: &mut StripStroke) -> bool {
        let Some(lane) = self.strip_lane(slot) else {
            return false;
        };
        if s.mode == StripMode::Erase && s.lane.erase_rule(0, 0).is_none() {
            self.say(ERASE_NOTES.into());
            return false;
        }
        if let Some((seq, lane)) = s.track
            && self.refuse_hidden(seq, lane)
        {
            return false;
        }
        let sel = (*self.acted_selection()).clone();
        let keep = s.mode == StripMode::Modify && !sel.lanes.is_empty();
        let lanes: Vec<(u64, u64)> = if keep {
            sel.lanes.iter().map(|r| (r.seq, r.lane)).collect()
        } else {
            vec![lane]
        };
        // The tempo is the sequence's, not the track's. Of several tracks
        // the core decides, unless all are locked.
        if s.lane != StripLane::Tempo
            && lanes.iter().all(|&(s, l)| self.lane_locked(s, l))
            && self.refuse_locked(&lanes)
        {
            return false;
        }
        let mut set = *self.strip_settings();
        set.mode = s.mode;
        let label = if s.mode == StripMode::Erase {
            "Erase Events"
        } else {
            let op = if s.compress {
                LineOpRow::Compress
            } else {
                stroke_op(s.lane, &set)
            };
            stroke_label(s.lane, op)
        };
        let pending = self.gesture().is_some();
        if !self.begin_gesture_from(label, lanes, GestureOrigin::StripChart) {
            if pending {
                self.say(GESTURE_OPEN.into());
            }
            return false;
        }
        let r = LaneRef {
            seq: lane.0,
            lane: lane.1,
        };
        let stroked = SelectionRow {
            lanes: if keep { sel.lanes } else { vec![r] },
            ..sel
        };
        if stroked != *self.selection() {
            self.set_selection(stroked);
        }
        s.open = true;
        s.serial = self.gesture_serial();
        true
    }
}
