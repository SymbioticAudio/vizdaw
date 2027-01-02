//! What each Step Editor has selected, and its drags. A drag is one undo
//! step through the open edit every editor uses: each move sends the whole
//! change from the press on, and it stops at the last value the core
//! takes. A stroke stays on the row it was pressed on, by region and row,
//! and touches only the gesture it opened itself.

use std::collections::HashMap;
use std::sync::Mutex;

use core_model::pattern::{MAX_REPEATS, MAX_STEPS, NEW_HIT, StepSize};
use core_model::time::Tick;
use vizdaw_ffi::edit::EditCommand;
use vizdaw_ffi::pattern::{
    PatternEdit, PatternRow, StepCell, StepRowRow, StepValueRow, pattern_of,
};

use super::{BarFrame, Hits, LowerLane, StepEditorView, beats};
use crate::arrangement::{MeterBars, beat_ticks};
use crate::document::{DocumentModel, plain_refusal};
use crate::editor::{
    DetailEditorKind, DetailSlot, EditorTarget, GESTURE_OPEN, SlotModels, SlotStates,
};
use crate::select_modify::GestureOrigin;

/// A drag's undo step, as the core names the same edits.
const STEPS_LABEL: &str = "Change Steps";
const ROW_LABEL: &str = "Change Row";

/// The Step Editors of a document.
#[derive(Default)]
pub(crate) struct StepEditors {
    slots: SlotModels<StepEditorModel>,
    /// The one used last, which the commands act on.
    active: Option<DetailSlot>,
    /// The drag in progress. There is one: it holds the open edit.
    stroke: Option<StepStroke>,
    /// What it last said of an edit.
    said: Option<String>,
    /// The hits last worked out, by region, with the song's version.
    hits: Mutex<HashMap<u64, (u64, Hits)>>,
}

impl StepEditors {
    /// `region`'s hits at `version`, worked out by `read` once.
    pub(super) fn hits(&self, region: u64, version: u64, read: impl FnOnce() -> Hits) -> Hits {
        let mut all = self.hits.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|_, (v, _)| *v == version);
        let entry = all.entry(region).or_insert_with(|| (version, read()));
        entry.1.clone()
    }
}

/// One Step Editor's own state.
#[derive(Debug, Clone, Default)]
struct StepEditorModel {
    /// As last chosen; [`DocumentModel::step_view`] fits it to the pattern
    /// as it is now.
    view: Option<StepEditorView>,
    /// The selected row's place, for the row that follows a removed one.
    row_at: usize,
    /// How many hits Spread places in a row, once chosen: region, row,
    /// hits.
    spread: Option<(u64, u64, u32)>,
}

/// The pattern an editor shows, with where its region is.
#[derive(Debug, Clone)]
pub(super) struct OpenPattern {
    pub seq: u64,
    pub lane: u64,
    pub region: u64,
    pub name: String,
    pub muted: bool,
    pub start: i64,
    /// At least 1.
    pub length: i64,
    pub rows: PatternRow,
    pub meters: MeterBars,
    /// Read at this version of the song: not a busy core's older rows.
    pub fresh: bool,
}

impl OpenPattern {
    pub fn row(&self, id: u64) -> Option<&StepRowRow> {
        self.rows.rows.iter().find(|r| r.id == id)
    }

    /// How far into row `r` the region starts, in ticks from the row's
    /// first step.
    pub fn row_phase(&self, r: &StepRowRow) -> i64 {
        self.rows.phase.rem_euclid(row_ticks(r))
    }

    /// The step of row `r` that sounds at `tick`.
    pub fn step_at(&self, r: &StepRowRow, tick: i64) -> u32 {
        let size = StepSize::from(r.size).ticks();
        let into = (tick - self.start + self.row_phase(r)).rem_euclid(row_ticks(r));
        (into / size) as u32
    }

    /// Where row `r` first starts over in the region (or past its end).
    pub fn first_end(&self, r: &StepRowRow) -> i64 {
        self.start + row_ticks(r) - self.row_phase(r)
    }

    /// The end of row `r` that a drag takes: only the pattern's own start
    /// stays where it is while the row changes.
    pub fn dragged_end(&self, r: &StepRowRow) -> Option<i64> {
        (self.rows.phase == 0).then(|| self.first_end(r))
    }

    fn last_bar(&self) -> i64 {
        self.meters.bar_at(self.start + self.length - 1).number
    }

    fn first_bar(&self) -> i64 {
        self.meters.bar_at(self.start).number
    }

    /// How many bars the region touches.
    pub fn bar_count(&self) -> i64 {
        self.last_bar() - self.first_bar() + 1
    }

    /// Bar `index` of the region, cut at the region's ends.
    pub fn bar(&self, index: i64) -> BarFrame {
        let bar = self.meters.bar(self.first_bar() + index);
        let start = bar.start.max(self.start);
        let end = (bar.start + bar.length).min(self.start + self.length);
        let beats = beats(&bar, start, end);
        let beat = beat_ticks(&bar.meter).max(1);
        BarFrame {
            index,
            count: self.bar_count(),
            number: bar.number,
            start,
            end,
            first_beat: beats.first().map_or(1, |t| (t - bar.start) / beat + 1),
            beats,
        }
    }

    /// The bars of the region are all of one length.
    pub fn one_meter(&self) -> bool {
        let first = self.meters.bar_at(self.start).meter;
        let last = self.meters.bar_at(self.start + self.length - 1).meter;
        // An entry can change only the key.
        let same = |m: &vizdaw_ffi::events::MeterEntryRow| (m.num, m.den) == (first.num, first.den);
        same(&last)
            && self
                .meters
                .entries()
                .filter(|m| m.tick > self.start && m.tick < self.start + self.length)
                .all(same)
    }

    /// Bar `from` when it shows step `step` of row `r`; else the nearest
    /// one that does: before it for [`Show::Back`], or else after it, or
    /// else the first of all. `None` when the region ends before it.
    fn bar_of_step(&self, r: &StepRowRow, step: u32, from: i64, show: Show) -> Option<i64> {
        let size = StepSize::from(r.size).ticks();
        let whole = row_ticks(r);
        let end = self.start + self.length;
        // The step's first start whose end is after `t`.
        let next = |t: i64| {
            let at = self.start - self.row_phase(r) + i64::from(step) * size;
            at + (t - at - size).div_euclid(whole) * whole + whole
        };
        let shown = |t: i64| (t < end).then(|| self.meters.bar_at(t.max(self.start)).number);
        let first = self.first_bar();
        let from = self.bar(from);
        // The last pass that ended before the bar.
        let before = next(from.start) - whole + size;
        if show == Show::Back && next(from.start) >= from.end && before > self.start {
            return Some(self.meters.bar_at(before - 1).number - first);
        }
        let from = from.start;
        let at = shown(next(from).max(from)).or_else(|| shown(next(self.start)))?;
        Some(at - first)
    }
}

/// Whether a selected step's bar is brought in, and from which side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Show {
    /// The bar shown stays.
    Stay,
    Next,
    Back,
}

/// How long one pass of `r` is.
pub(super) fn row_ticks(r: &StepRowRow) -> i64 {
    (StepSize::from(r.size).ticks() * r.steps.len() as i64).max(1)
}

/// What a read says of a region's pattern.
enum PatternRead {
    Found(Box<OpenPattern>),
    /// The region is gone, or has no pattern any more.
    Gone,
    /// The core is busy or the read failed, and nothing older is known.
    Unknown,
}

/// What a drag changes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum StrokeKind {
    /// Paint, or erase.
    Paint(bool),
    Lower(LowerLane),
    /// The row's end, taken where it was.
    RowEnd(i64),
}

/// What goes when `row` gets `steps` steps: its hits past the new end.
pub(super) fn loses(row: &StepRowRow, steps: usize) -> Option<String> {
    let cut = row.steps.iter().skip(steps);
    let name = &row.name;
    match cut.filter(|s| s.velocity > 0).count() {
        0 => None,
        1 => Some(format!("{name} loses 1 hit")),
        n => Some(format!("{name} loses {n} hits")),
    }
}

/// The drag in progress and what it was pressed on.
struct StepStroke {
    kind: StrokeKind,
    slot: DetailSlot,
    /// The pattern as it was at the press.
    from: Box<OpenPattern>,
    row: u64,
    /// The row as the drag has it: the last one the core takes.
    now: StepRowRow,
    /// The serial of the gesture it opened.
    serial: u64,
}

impl StepStroke {
    fn was(&self) -> Option<&StepRowRow> {
        self.from.row(self.row)
    }

    /// The whole change since the press; `None` when there is none.
    fn command(&self) -> Option<EditCommand> {
        let was = self.was()?;
        let (region, row) = (self.from.region, self.row);
        let edit = if was.steps.len() != self.now.steps.len() {
            PatternEdit::SetRow {
                region,
                row,
                name: None,
                note: None,
                steps: u8::try_from(self.now.steps.len()).ok(),
                size: None,
                hit_len: None,
                mute: None,
            }
        } else {
            let steps: Vec<StepValueRow> = (0u32..)
                .zip(was.steps.iter().zip(&self.now.steps))
                .filter(|(_, (a, b))| a != b)
                .map(|(step, (_, value))| StepValueRow {
                    step,
                    value: *value,
                })
                .collect();
            if steps.is_empty() {
                return None;
            }
            PatternEdit::SetSteps { region, row, steps }
        };
        Some(EditCommand::Pattern { edit })
    }

    /// Why the core would refuse the pattern with its row as `row`.
    fn refusal(&self, row: &StepRowRow) -> Option<String> {
        let mut rows = self.from.rows.clone();
        *rows.rows.iter_mut().find(|r| r.id == self.row)? = row.clone();
        let refused = pattern_of(&rows).check(Tick(self.from.length)).err()?;
        Some(plain_refusal(&refused.to_string()))
    }
}

const OFF: StepCell = StepCell {
    velocity: 0,
    repeats: 1,
};

/// A step turned on or off; one that is so already stays as it is.
pub(super) fn switched(s: StepCell, on: bool) -> StepCell {
    match (s.velocity > 0, on) {
        (true, true) | (false, false) => s,
        (false, true) => StepCell {
            velocity: NEW_HIT,
            repeats: 1,
        },
        (true, false) => OFF,
    }
}

impl DocumentModel {
    fn read_pattern(&self, seq: u64, lane: u64, region: u64) -> PatternRead {
        use crate::document::RegionWindow;
        let window = self.region_window(seq, lane, region);
        if window == RegionWindow::Gone {
            return PatternRead::Gone;
        }
        let events = self.lane_events(seq, lane);
        let found = events.iter().find(|e| e.id == region);
        let Some((e, rows)) = found.and_then(|e| Some((e, e.pattern.clone()?))) else {
            return match window {
                RegionWindow::Found(_) => PatternRead::Gone,
                _ => PatternRead::Unknown,
            };
        };
        let name = e.region_name.clone().unwrap_or_else(|| {
            let lanes = self.lane_rows(seq);
            let track = lanes.iter().find(|l| l.id == lane);
            track.map_or_else(String::new, |l| l.name.clone())
        });
        let meter = self.sequence_info(seq).map(|i| i.meter.as_slice());
        PatternRead::Found(Box::new(OpenPattern {
            seq,
            lane,
            region,
            name,
            muted: e.mute,
            start: e.tick,
            length: e.duration.max(1),
            rows,
            meters: MeterBars::new(meter.unwrap_or_default()),
            fresh: matches!(window, RegionWindow::Found(_)),
        }))
    }

    /// Pattern `region` on track `lane`, as the song has it.
    pub(super) fn open_pattern(
        &self,
        seq: u64,
        lane: u64,
        region: u64,
    ) -> Option<Box<OpenPattern>> {
        match self.read_pattern(seq, lane, region) {
            PatternRead::Found(p) => Some(p),
            PatternRead::Gone | PatternRead::Unknown => None,
        }
    }

    /// `slot` shows a Step Editor.
    pub fn step_showing_in(&self, slot: DetailSlot) -> bool {
        self.detail_in(slot)
            .is_some_and(|d| d.kind == DetailEditorKind::StepEditor)
    }

    /// The pattern `slot`'s Step Editor shows.
    pub(super) fn step_pattern(&self, slot: DetailSlot) -> Option<Box<OpenPattern>> {
        let d = self.detail_in(slot)?;
        let EditorTarget::Region { seq, lane, region } = d.target else {
            return None;
        };
        if d.kind != DetailEditorKind::StepEditor {
            return None;
        }
        self.open_pattern(seq, lane, region)
    }

    /// `t` is a region that holds a pattern.
    pub(crate) fn is_pattern(&self, t: EditorTarget) -> bool {
        matches!(t, EditorTarget::Region { seq, lane, region }
            if matches!(self.read_pattern(seq, lane, region), PatternRead::Found(_)))
    }

    /// The song has the track `t` is on, if it is on one.
    pub(crate) fn has_track_of(&self, t: EditorTarget) -> bool {
        let revs = &self.snapshot().lane_revs;
        t.lane()
            .is_none_or(|lane| revs.iter().any(|r| (r.seq, r.lane) == (t.seq(), lane)))
    }

    /// What a Step Editor on `t` shows now: its pattern, also on another
    /// track. `None`, and it closes, when the pattern is gone (a delete,
    /// an undo, a conversion), or when the song has none and the app does
    /// not offer the editor.
    pub(crate) fn kept_step_target(&self, t: EditorTarget) -> Option<EditorTarget> {
        if !DetailEditorKind::StepEditor.is_available(self.has_pattern()) {
            return None;
        }
        let EditorTarget::Region { seq, lane, region } = t else {
            return Some(t);
        };
        if self.has_track_of(t)
            && !matches!(self.read_pattern(seq, lane, region), PatternRead::Gone)
        {
            return Some(t);
        }
        let mut kept = None;
        for lane in self.lane_rows(seq).iter().map(|l| l.id) {
            match self.read_pattern(seq, lane, region) {
                PatternRead::Found(_) => return Some(EditorTarget::Region { seq, lane, region }),
                // It may be here: the next change looks again.
                PatternRead::Unknown => kept = Some(t),
                PatternRead::Gone => {}
            }
        }
        kept
    }

    /// The pattern among the selected regions of the shown sequence.
    fn selected_pattern(&self) -> Option<EditorTarget> {
        let seq = self.selected_seq()?;
        let of = |lane: u64, region: u64| EditorTarget::Region { seq, lane, region };
        self.selected_regions().into_iter().find_map(|r| {
            let lanes = self.lanes().iter();
            let lane = lanes
                .map(|l| l.id)
                .find(|l| self.blocks(*l).iter().any(|b| b.region == Some(r)))?;
            Some(of(lane, r)).filter(|t| self.is_pattern(*t))
        })
    }

    /// What a Step Editor opened with no target of its own shows: the
    /// selected pattern, else `open` (what the editor beside it shows)
    /// when that is one, else the selection's track, else `open`.
    pub(crate) fn step_editor_target(&self, open: Option<EditorTarget>) -> Option<EditorTarget> {
        self.selected_pattern()
            .or_else(|| open.filter(|t| self.is_pattern(*t)))
            .or_else(|| self.detail_target().filter(|t| t.lane().is_some()))
            .or(open)
            .or_else(|| self.detail_target())
    }

    /// What ⌘6 shows: the selected pattern, else one of the selected
    /// track (`open`, when that is one of them), else as
    /// [`Self::step_editor_target`].
    pub(crate) fn shown_step_target(&self, open: Option<EditorTarget>) -> Option<EditorTarget> {
        let on_track = || {
            let track = self.detail_target()?;
            let lane = (track.seq(), track.lane()?);
            open.filter(|t| (t.seq(), t.lane()) == (lane.0, Some(lane.1)))
                .into_iter()
                .chain([self.step_target(track)])
                .find(|t| self.is_pattern(*t))
        };
        self.selected_pattern()
            .or_else(on_track)
            .or_else(|| self.step_editor_target(open))
    }

    /// `t` as a Step Editor takes it: a track, or a span of one, is its
    /// pattern there: the one the span meets, else the one at the
    /// playhead, else the first. Without one it is the track.
    pub(crate) fn step_target(&self, t: EditorTarget) -> EditorTarget {
        if self.is_pattern(t) {
            return t;
        }
        let Some(lane) = t.lane() else { return t };
        let seq = t.seq();
        let track = EditorTarget::Lane { seq, lane };
        if matches!(t, EditorTarget::Region { .. }) {
            return track;
        }
        let events = self.lane_events(seq, lane);
        let patterns: Vec<(i64, i64, u64)> = events
            .iter()
            .filter(|e| e.pattern.is_some())
            .map(|e| (e.tick, e.tick + e.duration, e.id))
            .collect();
        let chosen = if let EditorTarget::Block { start, end, .. } = t {
            // A span over notes only offers a new pattern there.
            patterns.iter().find(|(a, b, _)| *a < end && start < *b)
        } else {
            let play = self.last_transport();
            let at = if play.seq == Some(seq) { play.tick } else { 0 };
            let here = patterns.iter().find(|(a, b, _)| (*a..*b).contains(&at));
            here.or(patterns.first())
        };
        chosen.map_or(track, |&(_, _, region)| EditorTarget::Region {
            seq,
            lane,
            region,
        })
    }

    /// What is selected and shown in `slot`'s Step Editor, fitted to the
    /// pattern as it is now: another pattern starts at its first row, a
    /// row that is gone gives way to the one in its place.
    pub fn step_view(&self, slot: DetailSlot) -> Option<StepEditorView> {
        let p = self.step_pattern(slot)?;
        self.fitted_view(slot, &p)
    }

    pub(super) fn fitted_view(&self, slot: DetailSlot, p: &OpenPattern) -> Option<StepEditorView> {
        let m = self.step_editors.slots.get(slot);
        let kept = m.and_then(|m| Some((m.view.filter(|v| v.region == p.region)?, m.row_at)));
        let rows = &p.rows.rows;
        let first = rows.first()?;
        let Some((mut v, at)) = kept else {
            return Some(StepEditorView {
                region: p.region,
                row: first.id,
                step: 0,
                bar: 0,
                // The lane chosen stays from pattern to pattern.
                lower: m
                    .and_then(|m| m.view)
                    .map_or_else(LowerLane::default, |v| v.lower),
            });
        };
        let row = p.row(v.row).or_else(|| rows.get(at)).or(rows.last())?;
        v.row = row.id;
        v.step = v.step.min(row.steps.len().saturating_sub(1) as u32);
        v.bar = v.bar.clamp(0, p.bar_count() - 1);
        Some(v)
    }

    /// Keeps `v` as `slot`'s view.
    pub(super) fn set_step_view(&mut self, slot: DetailSlot, p: &OpenPattern, v: StepEditorView) {
        let m = match slot {
            DetailSlot::Pane => &mut self.step_editors.slots.pane,
            DetailSlot::Window(id) => self.step_editors.slots.ensure(id),
        };
        m.row_at = p.rows.rows.iter().position(|r| r.id == v.row).unwrap_or(0);
        m.view = Some(v);
    }

    /// The song changed: where each selected row is now.
    pub(crate) fn step_rows_changed(&mut self) {
        let slots = self.slot_states().into_iter();
        for slot in slots.filter(|(_, s)| s.0 == DetailEditorKind::StepEditor) {
            let slot = slot.0;
            let place = self.step_pattern(slot).and_then(|p| {
                let v = self.step_editors.slots.get(slot)?.view?;
                let rows = &p.rows.rows;
                (v.region == p.region)
                    .then(|| rows.iter().position(|r| r.id == v.row))
                    .flatten()
            });
            if let (Some(at), Some(m)) = (place, self.step_editors.slots.get_mut(slot)) {
                m.row_at = at;
            }
        }
    }

    /// Selects row `row` (default: the selected one) and its step `step`
    /// (default: the selected one) in `slot`. `show`: whether a step that is
    /// not in the bar shown brings its bar. Whether the pattern has them.
    pub(super) fn select_step(
        &mut self,
        slot: DetailSlot,
        row: Option<u64>,
        step: Option<u32>,
        show: Show,
    ) -> bool {
        let Some(p) = self.step_pattern(slot) else {
            return false;
        };
        let Some(mut v) = self.fitted_view(slot, &p) else {
            return false;
        };
        let Some(r) = p.row(row.unwrap_or(v.row)) else {
            return false;
        };
        let last = r.steps.len().saturating_sub(1) as u32;
        v.row = r.id;
        v.step = match step {
            Some(s) if s > last => return false,
            Some(s) => s,
            None => v.step.min(last),
        };
        if show != Show::Stay
            && let Some(bar) = p.bar_of_step(r, v.step, v.bar, show)
        {
            v.bar = bar;
        }
        self.set_step_view(slot, &p, v);
        true
    }

    /// Shows bar `bar` of the pattern in `slot` (a click in the overview),
    /// the nearest there is.
    pub fn show_step_bar(&mut self, slot: DetailSlot, bar: i64) {
        self.change_step_view(slot, |p, v| v.bar = bar.clamp(0, p.bar_count() - 1));
    }

    /// The bar of `slot`'s pattern at `tick`; `None` outside its region.
    pub fn step_bar_at(&self, slot: DetailSlot, tick: i64) -> Option<i64> {
        let p = self.step_pattern(slot)?;
        let inside = (p.start..p.start + p.length).contains(&tick);
        inside.then(|| p.meters.bar_at(tick).number - p.first_bar())
    }

    /// Row `row` and its step `step` (default: the selected one) are chosen
    /// by hand in `slot`, whose editor is then the one used last. The bar
    /// shown stays. Whether the pattern has them.
    pub fn select_step_row(&mut self, slot: DetailSlot, row: u64, step: Option<u32>) -> bool {
        self.step_editor_used(slot);
        self.select_step(slot, Some(row), step, Show::Stay)
    }

    pub(super) fn change_step_view(
        &mut self,
        slot: DetailSlot,
        change: impl FnOnce(&OpenPattern, &mut StepEditorView),
    ) {
        if let Some(p) = self.step_pattern(slot)
            && let Some(mut v) = self.fitted_view(slot, &p)
        {
            change(&p, &mut v);
            self.set_step_view(slot, &p, v);
        }
    }

    /// How many hits Spread places in `slot`'s selected row, once chosen.
    pub(super) fn spread_hits(&self, slot: DetailSlot) -> Option<u32> {
        let v = self.step_view(slot)?;
        let (region, row, hits) = self.step_editors.slots.get(slot)?.spread?;
        ((region, row) == (v.region, v.row)).then_some(hits)
    }

    /// The bottom bar's fewer and more hits: `by` more for Spread to
    /// place in the selected row, from what the row has now.
    pub fn nudge_spread_hits(&mut self, slot: DetailSlot, by: i32) {
        let Some(f) = super::frame(self, slot) else {
            return;
        };
        let steps = f.rows.iter().find(|r| r.selected).map_or(0, |r| r.steps);
        let hits = f.bottom.hits.saturating_add_signed(by).min(steps);
        self.set_step_view_spread(slot, (f.view.region, f.view.row, hits));
    }

    fn set_step_view_spread(&mut self, slot: DetailSlot, spread: (u64, u64, u32)) {
        self.change_step_view(slot, |_, _| {});
        if let Some(m) = self.step_editors.slots.get_mut(slot) {
            m.spread = Some(spread);
        }
    }

    /// `slot` was used (a press, or the keyboard went there): the commands
    /// act on its Step Editor from now on.
    pub fn step_editor_used(&mut self, slot: DetailSlot) {
        if self.step_showing_in(slot) {
            self.step_editors.active = Some(slot);
        }
    }

    /// The Step Editor the commands act on: the one used last, else the
    /// pane's, else a window's.
    pub fn step_command_slot(&self) -> Option<DetailSlot> {
        let windows = self.editor_windows().iter();
        self.step_editors
            .active
            .into_iter()
            .chain([DetailSlot::Pane])
            .chain(windows.map(|w| DetailSlot::Window(w.id)))
            .find(|s| self.step_showing_in(*s))
    }

    /// The slots changed from `before`: a drag whose editor closed or shows
    /// something else ends without an edit; an editor that opened is the
    /// one used last; a closed window's state goes.
    pub(crate) fn step_slots_changed(&mut self, before: &SlotStates) {
        let now = self.slot_states();
        if let Some(slot) = self.step_editors.stroke.as_ref().map(|s| s.slot)
            && now.get(&slot) != before.get(&slot)
        {
            self.cancel_step_gesture();
        }
        for id in self.step_editors.slots.window_ids() {
            if !self.step_showing_in(DetailSlot::Window(id)) {
                self.step_editors.slots.remove(id);
            }
        }
        for (slot, shows) in &now {
            let same =
                |b: &(DetailEditorKind, EditorTarget)| b.0 == shows.0 && b.1.same_as(&shows.1);
            if shows.0 == DetailEditorKind::StepEditor && !before.get(slot).is_some_and(same) {
                self.step_editors.active = Some(*slot);
            }
        }
        if let Some(slot) = self.step_editors.active
            && !self.step_showing_in(slot)
        {
            self.step_editors.active = None;
        }
    }

    /// A press of the left button (as for every gesture here) on step
    /// `step` of row `row` in `slot`: it paints when the
    /// step was off and erases when it was on, over every step the pointer
    /// then crosses.
    pub fn begin_step_stroke(&mut self, slot: DetailSlot, row: u64, step: u32) {
        let Some(p) = self.press(slot, row, Some(step)) else {
            return;
        };
        let was_on = p
            .row(row)
            .and_then(|r| r.steps.get(step as usize))
            .is_some_and(|s| s.velocity > 0);
        if self.open_step_stroke(slot, p, row, StrokeKind::Paint(!was_on)) {
            self.extend_step_stroke(slot, row, step);
        }
    }

    /// A Shift-click on step `step` of row `row`: an off step turns on, an
    /// on step gets one more repeat, up to the most. One undo step.
    pub fn add_step_repeat(&mut self, slot: DetailSlot, row: u64, step: u32) {
        let Some(p) = self.press(slot, row, Some(step)) else {
            return;
        };
        let cell = p.row(row).and_then(|r| r.steps.get(step as usize));
        let Some(&cell) = cell else { return };
        let mut value = switched(cell, true);
        if cell.velocity > 0 {
            value.repeats = (cell.repeats + 1).min(MAX_REPEATS);
        }
        if value != cell {
            let edit = PatternEdit::SetSteps {
                region: p.region,
                row,
                steps: vec![StepValueRow { step, value }],
            };
            self.plain_edit(EditCommand::Pattern { edit });
        }
    }

    /// Undo ran: what an edit did is no news any more.
    pub(crate) fn step_edit_undone(&mut self) {
        self.step_note(None);
    }

    /// Says `text` in the status line; `None` takes away what this said
    /// last, if it still shows.
    pub(crate) fn step_note(&mut self, text: Option<String>) {
        let last = std::mem::replace(&mut self.step_editors.said, text.clone());
        if text.is_some() || (last.is_some() && self.status() == last.as_deref()) {
            self.set_status(text);
        }
    }

    /// A drag that did nothing takes no hits.
    fn drop_note(&mut self, kind: StrokeKind) {
        if matches!(kind, StrokeKind::RowEnd(_)) {
            self.step_note(None);
        }
    }

    /// The pointer is on step `step` of row `row`. The stroke stays on the
    /// row it was pressed on: another row's steps do nothing.
    pub fn extend_step_stroke(&mut self, slot: DetailSlot, row: u64, step: u32) {
        self.move_step_stroke(slot, |s| {
            let StrokeKind::Paint(on) = s.kind else {
                return None;
            };
            if s.row != row {
                return None;
            }
            let mut now = s.now.clone();
            let cell = now.steps.get_mut(step as usize)?;
            *cell = switched(*cell, on);
            Some((now, Some(step)))
        });
    }

    /// A press in the lower lane under step `step`, at `value` of its
    /// height (0 to 1): the selected row's velocity or repeats there, as
    /// the lane shows. A step that is off stays off.
    pub fn begin_lower_drag(&mut self, slot: DetailSlot, step: u32, value: f64) {
        let Some(v) = self.step_view(slot) else {
            return;
        };
        let Some(p) = self.press(slot, v.row, Some(step)) else {
            return;
        };
        if self.open_step_stroke(slot, p, v.row, StrokeKind::Lower(v.lower)) {
            self.extend_lower_drag(slot, step, value);
        }
    }

    /// The pointer is over step `step`, at `value` of the lane's height.
    pub fn extend_lower_drag(&mut self, slot: DetailSlot, step: u32, value: f64) {
        if value.is_nan() {
            return;
        }
        let value = value.clamp(0., 1.);
        self.move_step_stroke(slot, |s| {
            let StrokeKind::Lower(lane) = s.kind else {
                return None;
            };
            let mut now = s.now.clone();
            let cell = now.steps.get_mut(step as usize)?;
            if cell.velocity > 0 {
                match lane {
                    LowerLane::Velocity => {
                        cell.velocity = ((value * 127.).round().max(1.) as u16) << 9;
                    }
                    LowerLane::Repeats => cell.repeats = (value * 8.).round().max(1.) as u8,
                }
            }
            Some((now, Some(step)))
        });
    }

    /// A press on the end of row `row`; nothing without one
    /// ([`super::RowFrame::end`]).
    pub fn begin_row_end_drag(&mut self, slot: DetailSlot, row: u64) {
        let Some(p) = self.press(slot, row, None) else {
            return;
        };
        let Some(end) = p.row(row).and_then(|r| p.dragged_end(r)) else {
            return;
        };
        self.open_step_stroke(slot, p, row, StrokeKind::RowEnd(end));
    }

    /// The row's end is dragged to `tick`: the row gets the number of
    /// steps that ends nearest to it, 1 to 64. New steps are off; steps
    /// that went come back when the end does.
    pub fn extend_row_end_drag(&mut self, slot: DetailSlot, tick: i64) {
        self.move_step_stroke(slot, |s| {
            let StrokeKind::RowEnd(end) = s.kind else {
                return None;
            };
            let was = s.was()?;
            let size = StepSize::from(was.size).ticks();
            let by = tick.saturating_sub(end).saturating_add(size / 2);
            let by = by.div_euclid(size);
            let steps = by.saturating_add(was.steps.len() as i64);
            let steps = steps.clamp(1, MAX_STEPS as i64) as usize;
            let mut now = was.clone();
            now.steps.resize(steps, OFF);
            Some((now, None))
        });
    }

    /// The pointer went up: what the drag did is one undo step, or none
    /// when it changed nothing.
    pub fn end_step_gesture(&mut self) {
        let Some(s) = self.step_editors.stroke.take() else {
            return;
        };
        if self.gesture_serial() != Some(s.serial) {
            self.drop_note(s.kind);
            return;
        }
        match s.command() {
            Some(cmd) => {
                self.end_gesture(Some(cmd));
                // A refused move said why it did not count.
                let lost = s.was().and_then(|was| loses(was, s.now.steps.len()));
                if lost.is_some() && self.holds_row(&s) {
                    self.step_note(lost);
                }
            }
            None => {
                self.cancel_gesture();
            }
        }
    }

    /// The song has the row as drag `s` left it: its end was not refused.
    fn holds_row(&self, s: &StepStroke) -> bool {
        let p = &s.from;
        matches!(self.read_pattern(p.seq, p.lane, p.region),
            PatternRead::Found(p) if p.row(s.row) == Some(&s.now))
    }

    /// Escape, or the editor went away: the row is as it was. Only the
    /// drag's own gesture is cancelled.
    pub fn cancel_step_gesture(&mut self) {
        let Some(s) = self.step_editors.stroke.take() else {
            return;
        };
        self.drop_note(s.kind);
        if self.gesture_serial() == Some(s.serial) {
            self.cancel_gesture();
        }
    }

    /// A press on row `row` in `slot`: its editor is the one used last,
    /// and the row (and `step`) are selected. The pattern, if it has them.
    /// A drag whose release was lost is cancelled first.
    fn press(&mut self, slot: DetailSlot, row: u64, step: Option<u32>) -> Option<Box<OpenPattern>> {
        self.cancel_step_gesture();
        self.step_editor_used(slot);
        self.select_step(slot, Some(row), step, Show::Stay)
            .then(|| self.step_pattern(slot))
            .flatten()
    }

    fn open_step_stroke(
        &mut self,
        slot: DetailSlot,
        from: Box<OpenPattern>,
        row: u64,
        kind: StrokeKind,
    ) -> bool {
        let Some(now) = from.row(row).cloned() else {
            return false;
        };
        let label = match kind {
            StrokeKind::RowEnd(_) => ROW_LABEL,
            StrokeKind::Paint(_) | StrokeKind::Lower(_) => STEPS_LABEL,
        };
        let pending = self.gesture().is_some();
        let track = vec![(from.seq, from.lane)];
        if !pending && self.refuse_locked(&track) {
            return false;
        }
        if !self.begin_gesture_from(label, track, GestureOrigin::Other) {
            if pending {
                self.say(GESTURE_OPEN.into());
            }
            return false;
        }
        let Some(serial) = self.gesture_serial() else {
            return false;
        };
        self.step_editors.stroke = Some(StepStroke {
            kind,
            slot,
            from,
            row,
            now,
            serial,
        });
        true
    }

    /// Moves the drag in `slot` to the row `next` gives, and selects the
    /// step it gives. A row the core would refuse says why, and the drag
    /// stays at the last good one.
    fn move_step_stroke(
        &mut self,
        slot: DetailSlot,
        next: impl FnOnce(&StepStroke) -> Option<(StepRowRow, Option<u32>)>,
    ) {
        let Some(s) = self.step_editors.stroke.as_ref().filter(|s| s.slot == slot) else {
            return;
        };
        // Its gesture went under it: nothing it sends may join another's.
        if self.gesture_serial() != Some(s.serial) {
            let kind = s.kind;
            self.step_editors.stroke = None;
            self.drop_note(kind);
            return;
        }
        let Some((row, step)) = next(s) else { return };
        if let Some(why) = s.refusal(&row) {
            self.say(why);
            return;
        }
        let id = s.row;
        let Some(s) = self.step_editors.stroke.as_mut() else {
            return;
        };
        s.now = row;
        let command = s.command();
        let end = matches!(s.kind, StrokeKind::RowEnd(_));
        let note = s.was().and_then(|was| loses(was, s.now.steps.len()));
        self.update_gesture(command);
        if end {
            self.step_note(note);
        }
        if step.is_some() {
            self.select_step(slot, Some(id), step, Show::Stay);
        }
    }
}
