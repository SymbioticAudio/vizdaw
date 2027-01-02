//! The document's editing side (Swift `EditorModel`'s selection, edit and
//! detail parts): the parts of the editor state that need the session or
//! the selection. The state itself is [`EditorModel`].

use std::collections::{BTreeMap, BTreeSet};

use core_model::command::NOTES_HIDDEN;
use core_model::command::event::PATTERNS_LEFT;
use core_model::command::region::NOTHING_TO_SPLIT;
use vizdaw_ffi::VizError;
use vizdaw_ffi::blocks::{BlockKind, BlockRow};
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef, RegionEdit, ViewFilterRow};
use vizdaw_ffi::mixer::{DestRow, StripRow};
use vizdaw_ffi::selection::{SelectionRow, TickRange};
use vizdaw_ffi::snapshot::{DocSnapshot, LaneRow};

use super::{DocumentModel, RegionWindow, empty_selection};
use crate::alerts::error_message;
use crate::arrangement::bar_at;
use crate::editor::{
    DetailEditorKind, DetailSlot, EditorLayout, EditorModel, EditorTarget, GESTURE_OPEN, MainView,
    PaneView, SlotStates, Tool,
};
use crate::view::StripFocus;

/// What the core's refusals start with (`ModelError::Invalid`).
const INVALID: &str = "invalid: ";

/// The status line when an edit of notes met only patterns.
pub const PATTERNS_UNCHANGED: &str = "Patterns were not changed";

/// What an edit had to say, in one line: a full stop after each but the
/// last, unless it has one.
pub fn sentences(notes: &[String]) -> String {
    let mut line = String::new();
    for note in notes {
        if !line.is_empty() {
            let ended = line.ends_with(['.', '!', '?']);
            line.push_str(if ended { " " } else { ". " });
        }
        line.push_str(note);
    }
    line
}

/// The status line for the refusal `message`: the core's words, but
/// shortly when an edit of notes met only patterns, and alone when it met
/// only notes their region hides.
fn refusal_status(message: String) -> String {
    if message.contains(PATTERNS_LEFT) {
        PATTERNS_UNCHANGED.to_owned()
    } else if message.strip_prefix(INVALID) == Some(NOTES_HIDDEN) {
        NOTES_HIDDEN.to_owned()
    } else {
        message
    }
}

/// The words of the refusal `message`.
pub(crate) fn plain_refusal(message: &str) -> String {
    message.strip_prefix(INVALID).unwrap_or(message).to_owned()
}

impl DocumentModel {
    pub fn editor(&self) -> &EditorModel {
        &self.editor
    }

    pub fn tool(&self) -> Tool {
        self.editor.tool
    }

    pub fn set_tool(&mut self, tool: Tool) {
        self.editor.tool = tool;
    }

    pub fn layout(&self) -> &EditorLayout {
        self.editor.layout()
    }

    /// Changes the layout; the next save writes it.
    pub fn update_layout(&mut self, change: impl FnOnce(&mut EditorLayout)) {
        let rule = self.layout().block_rule;
        self.editor.update_layout(change);
        if self.layout().block_rule != rule {
            self.reset_block_reads();
        }
    }

    /// A drag holds an open edit: edits, undo and redo wait.
    pub fn gesture_open(&self) -> bool {
        self.editor.gesture_open() || self.looper_drag_open()
    }

    /// A failure of a user action, in the status line.
    pub(crate) fn report(&mut self, e: &VizError) {
        self.say(refusal_status(error_message(e)));
    }

    /// Sends one editor command (one undo step): its snapshot is applied
    /// and the selection re-read. A refusal is the status; refused while a
    /// drag or a Normalize is open. Whether it applied.
    pub fn edit(&mut self, cmd: EditCommand) -> bool {
        self.change(|s| s.edit(cmd))
    }

    /// [`DocumentModel::edit`] through a view's filter (`None`: nothing
    /// hidden): what it hides is left alone.
    pub fn edit_filtered(&mut self, cmd: EditCommand, filter: Option<ViewFilterRow>) -> bool {
        self.change(|s| s.edit_filtered(cmd, filter))
    }

    /// Runs `cmds` as one undo step named `label`: all of them or none.
    /// One command is a plain edit, named after itself; none is done.
    pub fn edit_all(&mut self, mut cmds: Vec<EditCommand>, label: &str) -> bool {
        match cmds.len() {
            0 => true,
            1 => self.edit(cmds.remove(0)),
            _ => self.change(|s| s.edit_all(label, cmds)),
        }
    }

    /// Runs one session change (one undo step) under the edit guards: its
    /// snapshot is applied and the selection re-read; a refusal is the
    /// status. Whether it applied.
    pub(crate) fn change(
        &mut self,
        body: impl FnOnce(&dyn crate::DocSession) -> Result<DocSnapshot, VizError>,
    ) -> bool {
        if self.gesture_open() {
            self.say(GESTURE_OPEN.into());
            return false;
        }
        if self.refuse_while_normalizing() {
            return false;
        }
        match body(self.session.as_ref()) {
            Ok(snapshot) => {
                self.apply(snapshot);
                self.refresh_selection();
                true
            }
            Err(e) => {
                self.report(&e);
                false
            }
        }
    }

    /// Makes `s` the selection. The model then holds exactly what the
    /// session kept (it drops lanes and events that do not exist); a
    /// refusal is the status, and the model goes back to what the session
    /// holds.
    pub fn set_selection(&mut self, s: SelectionRow) {
        self.arrange_lanes.leave();
        let before = self.selection.clone();
        self.hold(s.clone());
        match self.session.set_selection(s) {
            Ok(()) => {
                self.refresh_selection();
                let seq = self.selected_seq;
                let tracks = |s: &SelectionRow| -> Vec<u64> {
                    s.lanes
                        .iter()
                        .filter(|r| Some(r.seq) == seq)
                        .map(|r| r.lane)
                        .collect()
                };
                let now = tracks(&self.selection);
                if now != tracks(&before) {
                    self.select_strips_of(&now);
                }
            }
            Err(e) => {
                self.report(&e);
                let held = self.session.selection().unwrap_or(before);
                self.hold(held);
            }
        }
    }

    /// The mixer's selected strips become the ones `tracks` (of the shown
    /// sequence) play through, so the surfaces show them. Tracks with no
    /// strip (an external destination, none) leave the strips as they are.
    /// The mixer is read from the session only when none was made.
    fn select_strips_of(&mut self, tracks: &[u64]) {
        let lanes: Vec<&LaneRow> = tracks
            .iter()
            .filter_map(|id| self.lanes().iter().find(|l| l.id == *id))
            .collect();
        if lanes.is_empty() {
            return;
        }
        let strips_of = |dests: &[DestRow], strips: &[StripRow]| -> BTreeSet<u64> {
            lanes
                .iter()
                .filter_map(|l| StripFocus::strip_of(l, dests, strips))
                .collect()
        };
        let strips = match self.mixer() {
            Some(m) => strips_of(m.destinations(), &m.snapshot().strips),
            None => match (self.session.mixer(), self.session.destinations()) {
                (Ok(mixer), Ok(dests)) => strips_of(&dests, &mixer.strips),
                _ => return,
            },
        };
        if !strips.is_empty() {
            self.set_selected_strips(strips);
        }
    }

    pub fn clear_selection(&mut self) {
        self.set_selection(empty_selection());
    }

    /// Selects a block of track `lane` (of the shown sequence): its
    /// events, its track and its time range (at least one tick). `adding`
    /// unites them with the current selection.
    pub fn select_block(&mut self, lane: u64, block: &BlockRow, adding: bool) {
        let Some(seq) = self.selected_seq else { return };
        let mut s = if adding {
            self.selection.clone()
        } else {
            empty_selection()
        };
        for id in &block.events {
            if !s.events.contains(id) {
                s.events.push(*id);
            }
        }
        let r = LaneRef { seq, lane };
        if !s.lanes.contains(&r) {
            s.lanes.push(r);
        }
        let range = TickRange {
            start: block.start,
            end: block.end.max(block.start + 1),
        };
        s.time_range = Some(match s.time_range {
            Some(old) if adding => TickRange {
                start: old.start.min(range.start),
                end: old.end.max(range.end),
            },
            _ => range,
        });
        self.set_selection(s);
    }

    /// Delete in the arrangement: the selected events of the shown
    /// sequence's blocks and the selected points of its open lanes go, as one "Delete Events" step (as the Piano
    /// Roll's Delete); nothing selected there does nothing. Whether an
    /// edit applied.
    pub fn arrangement_delete_selected(&mut self) -> bool {
        if self.step_editor_has_keys() {
            return false;
        }
        let shown: BTreeSet<u64> = self
            .visible_lanes()
            .flat_map(|l| {
                self.blocks(l.id)
                    .iter()
                    .flat_map(|b| b.events.clone())
                    .collect::<Vec<_>>()
            })
            .chain(self.lane_selection())
            .collect();
        let ids: Vec<u64> = self
            .selection()
            .events
            .iter()
            .copied()
            .filter(|id| shown.contains(id))
            .collect();
        if ids.is_empty() {
            return false;
        }
        self.edit(EditCommand::Event {
            edit: EventEdit::Delete { events: ids },
        })
    }

    /// Select All in the arrangement: every event of every track of the
    /// shown sequence that is not hidden, with the tracks that have events
    /// and their whole time range. The status line says how many hidden
    /// tracks it left out. Whether there was anything to select.
    pub fn arrangement_select_all(&mut self) -> bool {
        let Some(seq) = self.selected_seq else {
            return false;
        };
        let mut s = empty_selection();
        for lane in self.visible_lanes().map(|l| l.id).collect::<Vec<_>>() {
            let mut any = false;
            for b in self.blocks(lane).iter() {
                for id in &b.events {
                    if !s.events.contains(id) {
                        s.events.push(*id);
                    }
                }
                any |= !b.events.is_empty();
                let range = TickRange {
                    start: b.start,
                    end: b.end.max(b.start + 1),
                };
                s.time_range = Some(match s.time_range {
                    Some(old) => TickRange {
                        start: old.start.min(range.start),
                        end: old.end.max(range.end),
                    },
                    None => range,
                });
            }
            if any {
                s.lanes.push(LaneRef { seq, lane });
            }
        }
        if s.events.is_empty() {
            return false;
        }
        self.set_selection(s);
        self.say_left_out();
        true
    }

    /// Every event of `block` is selected (an empty block never is).
    pub fn is_selected(&self, block: &BlockRow) -> bool {
        !block.events.is_empty()
            && block
                .events
                .iter()
                .all(|e| self.selected_events.contains(e))
    }

    pub fn is_event_selected(&self, id: u64) -> bool {
        self.selected_events.contains(&id)
    }

    /// What a detail editor opens on: the selection's single track (with
    /// its range when there is one), else the shown sequence.
    pub fn detail_target(&self) -> Option<EditorTarget> {
        if let [l] = self.selection.lanes.as_slice() {
            return Some(match self.selection.time_range {
                Some(r) => EditorTarget::Block {
                    seq: l.seq,
                    lane: l.lane,
                    start: r.start,
                    end: r.end,
                },
                None => EditorTarget::Lane {
                    seq: l.seq,
                    lane: l.lane,
                },
            });
        }
        self.selected_seq.map(|seq| EditorTarget::Sequence { seq })
    }

    /// Shows `target` in the detail pane, in `kind` or the last-used
    /// editor.
    pub fn open_detail(&mut self, target: EditorTarget, kind: Option<DetailEditorKind>) {
        let main = self.layout().views.main;
        self.open_detail_in(target, kind, main);
    }

    /// [`DocumentModel::open_detail`] in `main`'s bottom pane. When that
    /// pane shows something other than the editor (the mixer), its text
    /// edits end first: a strip rename is committed, not dropped (Swift
    /// `EditorModel.openDetail`).
    pub fn open_detail_in(
        &mut self,
        target: EditorTarget,
        kind: Option<DetailEditorKind>,
        main: MainView,
    ) {
        if self.layout().views.setup(main).bottom.view != PaneView::Editor {
            self.end_pane_edits();
        }
        let before = self.slot_states();
        // A pattern opens in its own editor.
        let kind = kind.or_else(|| {
            self.is_pattern(target)
                .then_some(DetailEditorKind::StepEditor)
        });
        // Opening a track in the Drum Grid gives it a drum layout first
        // (`M/EditorModel.swift:413`).
        let target = self.prepared_target(self.editor.opening_kind(kind), target);
        self.editor.open_detail_in(target, kind, main);
        self.slots_changed(before);
    }

    /// ⌘1–⌘4 and ⌘6: the detail pane shows `kind`, on its current target or on
    /// the selection; nothing to show opens nothing. ⌘2 (the List) with no
    /// track selected shows the whole shown sequence over a track's open
    /// detail: Swift kept the open detail's target
    /// (`S/AppCommands.swift:194-197`); this is the owner's change
    /// (2026-12-03). A block the user opened (a sequence's, too) stays.
    pub fn show_detail(&mut self, kind: DetailEditorKind) {
        let open = self.layout().detail.as_ref().map(|d| d.target);
        if kind == DetailEditorKind::StepEditor {
            if let Some(t) = self.shown_step_target(open) {
                self.open_detail(t, Some(kind));
            }
            return;
        }
        let on_track = open.is_none_or(|t| matches!(t, EditorTarget::Lane { .. }));
        let whole = (kind == DetailEditorKind::List && self.selection.lanes.is_empty() && on_track)
            .then_some(self.selected_seq)
            .flatten()
            .map(|seq| EditorTarget::Sequence { seq });
        let target = whole.or(open).or_else(|| self.detail_target());
        if let Some(t) = target {
            self.open_detail(t, Some(kind));
        }
    }

    /// A double-clicked events block of track `lane` (of the shown
    /// sequence): the detail opens on it in the last-used editor (the
    /// Piano Roll at first), which stays the last-used one.
    pub fn open_block_detail(&mut self, lane: u64, block: &BlockRow) {
        self.open_block_detail_with(lane, block, None);
    }

    /// [`DocumentModel::open_block_detail`] in `kind` (`None`: the
    /// last-used editor; the block menu's "Open in …" names one).
    pub fn open_block_detail_with(
        &mut self,
        lane: u64,
        block: &BlockRow,
        kind: Option<DetailEditorKind>,
    ) {
        if let Some(target) = self.block_target(lane, block) {
            self.open_detail(target, kind);
        }
    }

    /// What block `block` of track `lane` (of the shown sequence) opens
    /// on: a MIDI region scopes to the region (its window read live), any
    /// other block to its ticks. `None` with no sequence shown.
    pub fn block_target(&self, lane: u64, block: &BlockRow) -> Option<EditorTarget> {
        let seq = self.selected_seq?;
        Some(match block.region {
            Some(region) if block.kind == BlockKind::MidiRegion => {
                EditorTarget::Region { seq, lane, region }
            }
            _ => EditorTarget::Block {
                seq,
                lane,
                start: block.start,
                end: block.end,
            },
        })
    }

    /// `t`'s ticks `[start, end)`: a region's current window, a block's
    /// start and end, `None` for a track or a sequence. While a read of
    /// a region's track fails (or the core is busy) its window is the one
    /// last read; `None` when it is gone or none was ever read.
    pub fn target_range(&self, t: &EditorTarget) -> Option<(i64, i64)> {
        match *t {
            EditorTarget::Block { start, end, .. } => Some((start, end)),
            EditorTarget::Region { seq, lane, region } => {
                match self.region_window(seq, lane, region) {
                    RegionWindow::Found(w) => Some(w),
                    RegionWindow::Unknown(w) => w,
                    RegionWindow::Gone => None,
                }
            }
            EditorTarget::Lane { .. } | EditorTarget::Sequence { .. } => None,
        }
    }

    /// `t`'s range as the editors read it (at least one tick). A region
    /// with no window known (gone, or never read) is an empty range, so
    /// nothing in the track counts as in scope (⌘A selects nothing,
    /// never the whole track).
    pub(crate) fn target_ticks(&self, t: &EditorTarget) -> Option<TickRange> {
        match self.target_range(t) {
            Some((start, end)) => Some(TickRange {
                start,
                end: end.max(start.saturating_add(1)),
            }),
            None if matches!(t, EditorTarget::Region { .. }) => {
                Some(TickRange { start: 0, end: 0 })
            }
            None => None,
        }
    }

    /// `t`, or its track once a good read shows its region gone; a failed
    /// or busy read keeps it.
    pub(crate) fn live_target(&self, t: EditorTarget) -> EditorTarget {
        match t {
            EditorTarget::Region { seq, lane, region }
                if self.region_window(seq, lane, region) == RegionWindow::Gone =>
            {
                EditorTarget::Lane { seq, lane }
            }
            _ => t,
        }
    }

    /// Every slot whose region is gone (an undo, a delete) shows its
    /// track instead; a Step Editor follows its pattern to another track,
    /// and closes when it is gone. The caller follows with the slots'
    /// change.
    pub(crate) fn drop_gone_regions(&mut self) {
        self.retarget(|d, kind, target| match kind {
            DetailEditorKind::StepEditor => d.kept_step_target(target),
            _ => Some(d.live_target(target)),
        });
    }

    /// The Step Editors whose track is gone show their pattern where it is
    /// now; one without it is left as it is.
    pub(crate) fn follow_moved_patterns(&mut self) {
        self.retarget(|d, kind, target| match kind {
            DetailEditorKind::StepEditor if !d.has_track_of(target) => {
                d.kept_step_target(target).or(Some(target))
            }
            _ => Some(target),
        });
    }

    /// Each editor shows what `now` gives for what it shows, or closes.
    fn retarget(
        &mut self,
        now: impl Fn(&DocumentModel, DetailEditorKind, EditorTarget) -> Option<EditorTarget>,
    ) {
        // What changes: its new target, or none.
        let changed: BTreeMap<DetailSlot, Option<EditorTarget>> = self
            .slot_states()
            .into_iter()
            .filter_map(|(slot, (kind, target))| {
                let now = now(self, kind, target);
                (now != Some(target)).then_some((slot, now))
            })
            .collect();
        if changed.is_empty() {
            return;
        }
        self.editor.update_layout(|l| {
            match changed.get(&DetailSlot::Pane) {
                Some(None) => l.detail = None,
                Some(Some(t)) => {
                    if let Some(d) = l.detail.as_mut() {
                        d.target = *t;
                    }
                }
                None => {}
            }
            l.windows
                .retain_mut(|w| match changed.get(&DetailSlot::Window(w.id)) {
                    Some(None) => false,
                    Some(Some(t)) => {
                        w.detail.target = *t;
                        true
                    }
                    None => true,
                });
        });
    }

    /// What the slots show changed from `before` (the pane's detail, or
    /// a torn-off window opened, closed or switched): each editor's
    /// per-slot state follows.
    pub(crate) fn slots_changed(&mut self, before: SlotStates) {
        self.strip_slots_changed(&before);
        self.drum_slots_changed(&before);
        self.roll_slots_changed(&before);
        self.list_slots_changed(&before);
        self.step_slots_changed(&before);
    }

    /// Closes the detail; a Strip Chart stroke in it is cancelled.
    pub fn close_detail(&mut self) {
        let before = self.slot_states();
        self.editor.close_detail();
        self.slots_changed(before);
    }

    /// The control channel's detail kind ("none" when nothing is open).
    pub fn detail_kind_name(&self) -> &'static str {
        self.editor.detail_kind_name()
    }

    /// The open detail's title ("Song › Chords, bars 1–2"); empty when
    /// none is open.
    pub fn detail_title(&self) -> String {
        match &self.layout().detail {
            Some(d) => self.target_title(&d.target),
            None => String::new(),
        }
    }

    /// `t`'s title: the sequence; with a track "<Seq> › <Track>"; a block
    /// (or a region, at its current window) adds ", bar N" or ", bars A–B".
    pub fn target_title(&self, t: &EditorTarget) -> String {
        let seq = t.seq();
        let seq_name = self
            .snapshot
            .sequences
            .iter()
            .find(|q| q.id == seq)
            .map_or_else(|| "Sequence".to_owned(), |q| q.name.clone());
        let Some(lane) = t.lane() else {
            return seq_name;
        };
        let name = |rows: &[vizdaw_ffi::snapshot::LaneRow]| {
            rows.iter()
                .find(|l| l.id == lane)
                .map_or_else(|| "Track".to_owned(), |l| l.name.clone())
        };
        let lane_name = name(&self.lane_rows(seq));
        let Some((start, end)) = self.target_range(t) else {
            return format!("{seq_name} \u{203a} {lane_name}");
        };
        let meter = self
            .sequence_info(seq)
            .map(|i| i.meter.clone())
            .unwrap_or_default();
        let first = bar_at(start, &meter).number;
        let last = bar_at(end.saturating_sub(1).max(start), &meter).number;
        let bars = if first == last {
            format!("bar {first}")
        } else {
            format!("bars {first}\u{2013}{last}")
        };
        format!("{seq_name} \u{203a} {lane_name}, {bars}")
    }

    /// Hands the layout to the session, merged into the `ui.json` it holds
    /// (keys this app does not model stay); the next save writes it. A
    /// session that cannot answer merges into what was read last.
    pub(super) fn store_layout(&mut self) {
        let existing = match self.session.ui_layout() {
            Ok(json) => json,
            Err(_) => self.editor.ui_json.clone(),
        };
        let json = self.editor.layout().merge_into(existing.as_deref());
        if self.session.set_ui_layout(json.clone()).is_ok() {
            self.editor.ui_json = Some(json);
        }
    }

    // MARK: The Split tool (slice midi-regions Task 11)

    /// A Split tool click on block `index` of track `lane` at `tick`
    /// (snapped when Snap is on). With `option` the region is cut into
    /// pieces of length (tick − its start); otherwise the clicked region
    /// is cut at the tick, with every selected region when it is among
    /// them. One undo step. A cut outside a region, or the core's
    /// refusal, is the status line's, in plain words. Whether it applied.
    pub fn split_click(&mut self, lane: u64, index: usize, tick: i64, option: bool) -> bool {
        let Some(block) = self.blocks(lane).get(index).cloned() else {
            return false;
        };
        let region = block
            .region
            .filter(|_| matches!(block.kind, BlockKind::MidiRegion | BlockKind::AudioRegion));
        let at = self.split_tick(tick, &self.layout().snap);
        let inside = |b: &BlockRow| b.start < at && at < b.end;
        let edit = match region {
            Some(region) if option && inside(&block) => RegionEdit::SplitEvery {
                region,
                every: at - block.start,
            },
            Some(region) if !option => {
                let regions = if self.selection.events.contains(&region) {
                    self.selected_region_blocks(region)
                } else {
                    vec![block]
                };
                if !regions.iter().any(inside) {
                    return self.nothing_to_split();
                }
                RegionEdit::Split {
                    regions: regions.iter().filter_map(|b| b.region).collect(),
                    at,
                }
            }
            _ => return self.nothing_to_split(),
        };
        self.region_edit(edit)
    }

    /// An empty MIDI region `[tick, tick + length)` on track `lane`, named
    /// `name`: one undo step. The core's refusal is the status line's, in
    /// plain words. Whether it applied.
    pub(crate) fn insert_empty_region(
        &mut self,
        seq: u64,
        lane: u64,
        tick: i64,
        length: i64,
        name: &str,
    ) -> bool {
        self.region_edit(RegionEdit::Insert {
            seq,
            lane,
            tick,
            length,
            name: Some(name.to_owned()).filter(|n| !n.is_empty()),
            events: vec![],
        })
    }

    /// One region edit, one undo step. The core's refusals read
    /// "invalid: …": the status shows the words. Whether it applied.
    fn region_edit(&mut self, edit: RegionEdit) -> bool {
        self.plain_edit(EditCommand::Region { edit })
    }

    /// One edit whose refusal shows as its words only.
    pub(crate) fn plain_edit(&mut self, cmd: EditCommand) -> bool {
        if self.edit(cmd) {
            return true;
        }
        if let Some(plain) = self
            .status()
            .and_then(|s| s.strip_prefix(INVALID))
            .map(str::to_owned)
        {
            self.say(plain);
        }
        false
    }

    /// Edit > Split at Playhead (slice midi-regions Task 12): the selected
    /// regions (MIDI and audio) that the playhead is strictly inside, or
    /// with none selected every region under it on the shown tracks. The
    /// playhead is the transport's tick when it stands on the shown
    /// sequence (else bar 1). Nothing under it says "Nothing to split
    /// here". One undo step. Whether it applied.
    pub fn split_at_playhead(&mut self) -> bool {
        let Some(seq) = self.selected_seq() else {
            return self.nothing_to_split();
        };
        let _ = self.poll_transport();
        let t = self.last_transport();
        let at = if t.seq == Some(seq) { t.tick } else { 0 };
        let regions: Vec<BlockRow> = self
            .visible_lanes()
            .flat_map(|l| self.blocks(l.id).to_vec())
            .filter(|b| matches!(b.kind, BlockKind::MidiRegion | BlockKind::AudioRegion))
            .collect();
        let chosen = |b: &BlockRow| b.region.is_some_and(|r| self.selection.events.contains(&r));
        let any_selected = regions.iter().any(chosen);
        let hit: Vec<u64> = regions
            .iter()
            .filter(|b| !any_selected || chosen(b))
            .filter(|b| b.start < at && at < b.end)
            .filter_map(|b| b.region)
            .collect();
        if hit.is_empty() {
            return self.nothing_to_split();
        }
        self.region_edit(RegionEdit::Split { regions: hit, at })
    }

    /// The selected regions (MIDI and audio) on the shown tracks, each
    /// once, in track and block order.
    pub fn selected_regions(&self) -> Vec<u64> {
        let mut out = Vec::new();
        for l in self.visible_lanes() {
            for b in self.blocks(l.id).iter() {
                if !matches!(b.kind, BlockKind::MidiRegion | BlockKind::AudioRegion) {
                    continue;
                }
                if let Some(r) = b.region.filter(|r| self.selection.events.contains(r))
                    && !out.contains(&r)
                {
                    out.push(r);
                }
            }
        }
        out
    }

    /// The shown block of region `region`, MIDI or audio.
    pub fn region_block(&self, region: u64) -> Option<BlockRow> {
        self.lanes().iter().find_map(|l| {
            self.blocks(l.id)
                .iter()
                .find(|b| {
                    matches!(b.kind, BlockKind::MidiRegion | BlockKind::AudioRegion)
                        && b.region == Some(region)
                })
                .cloned()
        })
    }

    /// The first selected region that is a MIDI one, as its block.
    pub(crate) fn first_selected_midi_region(&self) -> Option<BlockRow> {
        self.selected_regions()
            .into_iter()
            .filter_map(|r| self.region_block(r))
            .find(|b| b.kind == BlockKind::MidiRegion)
    }

    /// Edit > Join and the region menu's Join (MIDI regions Task 19): the
    /// selected regions joined into one, one undo step. Fewer than two
    /// says "Select two or more regions to join"; the core's refusals
    /// (audio, more than one track, a loop) show in the status line.
    /// Whether it applied.
    pub fn join_selected_regions(&mut self) -> bool {
        let regions = self.selected_regions();
        if regions.len() < 2 {
            self.say(core_model::command::region::JOIN_NEEDS_TWO.to_owned());
            return false;
        }
        self.region_edit(RegionEdit::Join { regions })
    }

    /// Region menu > Mute or Unmute for region block `block`: its region
    /// event's mute flips, with every other selected region's when the
    /// block is one of them (all take the block's new state). One undo
    /// step. Whether it applied.
    pub fn toggle_region_mute(&mut self, block: &BlockRow) -> bool {
        let mut events = block.events.clone();
        if let Some(region) = block.region.filter(|r| self.selection.events.contains(r)) {
            events = self
                .selected_region_blocks(region)
                .iter()
                .flat_map(|b| b.events.clone())
                .collect();
        }
        self.edit(EditCommand::Event {
            edit: EventEdit::SetMute {
                events,
                mute: !block.muted,
            },
        })
    }

    /// Region menu > Loop ▸ (MIDI regions Task 18): MIDI region `block`
    /// plays `loops` times (1 once, 0 until the next region), with every
    /// other selected MIDI region when the block is one of them. An audio
    /// region is refused in words. One undo step. Whether it applied.
    pub fn set_region_loop(&mut self, block: &BlockRow, loops: u32) -> bool {
        let Some(region) = block.region.filter(|_| block.kind == BlockKind::MidiRegion) else {
            self.say(core_model::command::region::LOOP_MIDI_ONLY.to_owned());
            return false;
        };
        let mut regions = vec![region];
        if self.selection.events.contains(&region) {
            regions = self
                .selected_region_blocks(region)
                .iter()
                .filter(|b| b.kind == BlockKind::MidiRegion)
                .filter_map(|b| b.region)
                .collect();
        }
        self.region_edit(RegionEdit::SetLoop { regions, loops })
    }

    /// Region menu > Rename… and the Inspector for a MIDI region: the
    /// region's name (blank clears it) through `RegionEdit::SetName`. One
    /// undo step. Whether it applied.
    pub fn rename_region_block(&mut self, region: u64, name: &str) -> bool {
        let name = name.trim();
        self.region_edit(RegionEdit::SetName {
            region,
            name: (!name.is_empty()).then(|| name.to_owned()),
        })
    }

    fn nothing_to_split(&mut self) -> bool {
        self.say(NOTHING_TO_SPLIT.into());
        false
    }

    /// The region blocks of the shown sequence whose region is selected,
    /// `first`'s block first.
    fn selected_region_blocks(&self, first: u64) -> Vec<BlockRow> {
        let mut out: Vec<BlockRow> = self
            .visible_lanes()
            .flat_map(|l| self.blocks(l.id).to_vec())
            .filter(|b| {
                matches!(b.kind, BlockKind::MidiRegion | BlockKind::AudioRegion)
                    && b.region.is_some_and(|r| self.selection.events.contains(&r))
            })
            .collect();
        out.sort_by_key(|b| b.region != Some(first));
        out
    }
}
