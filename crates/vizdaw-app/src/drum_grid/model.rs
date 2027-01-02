//! What the bottom pane's Drum Grid shows, per document
//! (`M/DrumGridModel.swift:5-180,373-399`, `M/DocumentModel.swift:393-428`):
//! the drum tracks of the target's sequence, read once per snapshot; their
//! layout; the selected row; and opening a track, which gives a MIDI or
//! Instrument track its default drum layout (one undo step). Each slot
//! (the pane, or a torn-off window) has a grid of its own (Ruling 2); the
//! `*_in` methods take the slot, and the plain names are the pane's.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard};

use vizdaw_ffi::VizError;
use vizdaw_ffi::drum::{
    DrumEdit, DrumGridLayoutRow, DrumGridSettingsRow, DrumHitRow, DrumLaneRow, DrumRowRow,
    DrumSpotRow, drum_grid_cells, drum_grid_hits_at, drum_grid_layout, drum_grid_spot,
};
use vizdaw_ffi::edit::{EditCommand, LaneRef};
use vizdaw_ffi::selection::{SelectionRow, TickRange};
use vizdaw_ffi::snapshot::LaneRow;
use vizdaw_ffi::tracks::TrackKindRow;

use super::{DrumGridSettings, DrumView};
use crate::alerts::error_message;
use crate::document::DocumentModel;
use crate::editor::{DetailEditorKind, DetailSlot, EditorTarget, SlotStates};
use crate::pattern_hits::LanePatterns;

/// A drum row by track and row ID (`M/DrumGridModel.swift:5-14`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DrumRowKey {
    pub lane: u64,
    pub row: u64,
}

/// The drum tracks read at a snapshot version.
struct LanesCache {
    seq: u64,
    version: u64,
    /// The grid's own track, shown even when hidden.
    own: Option<u64>,
    lanes: Arc<[DrumLaneRow]>,
}

/// A layout and what it was computed from.
struct LayoutCache {
    shapes: Vec<Vec<bool>>,
    settings: DrumGridSettingsRow,
    layout: Arc<DrumGridLayoutRow>,
}

/// One slot's Drum Grid; not saved (the bar's settings are the layout's,
/// `EditorLayout.drum_grid`, one for every grid).
#[derive(Default)]
pub struct DrumGridModel {
    /// The row the row commands act on.
    pub(super) selected: Option<DrumRowKey>,
    lanes: Mutex<Option<LanesCache>>,
    /// A read that failed at `(seq, version)`: not retried there.
    failure: Mutex<Option<(u64, u64)>>,
    /// The failure's message, for the status line on the next idle
    /// (Ruling 11: reads are `&self`).
    message: Mutex<Option<String>>,
    layout: Mutex<Option<LayoutCache>>,
    /// The stroke in progress (`stroke.rs`).
    pub(super) stroke: Option<super::stroke::DrumStroke>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the Drum Grid can edit `row`: a MIDI or Instrument track
/// (`M/DrumGridModel.swift:382`).
pub fn drum_grid_offers(row: &LaneRow) -> bool {
    row.kind != TrackKindRow::Audio
}

/// `row`'s hits, less those their region hides: they are drawn, and no
/// press or stroke finds them.
pub(super) fn heard_hits(row: &DrumRowRow) -> Vec<DrumHitRow> {
    row.hits.iter().filter(|h| !h.hidden).copied().collect()
}

impl DocumentModel {
    /// `slot`'s grid: the pane's always; a window's while it shows one.
    pub(super) fn drum_grid_in(&self, slot: DetailSlot) -> Option<&DrumGridModel> {
        self.drum_grids.get(slot)
    }

    pub(super) fn drum_grid_mut(&mut self, slot: DetailSlot) -> Option<&mut DrumGridModel> {
        self.drum_grids.get_mut(slot)
    }

    /// The pane's detail shows the Drum Grid.
    pub fn drum_showing(&self) -> bool {
        self.drum_showing_in(DetailSlot::Pane)
    }

    /// `slot` shows the Drum Grid (a closed window shows nothing).
    pub fn drum_showing_in(&self, slot: DetailSlot) -> bool {
        self.drum_target(slot).is_some()
    }

    fn drum_target(&self, slot: DetailSlot) -> Option<EditorTarget> {
        self.detail_in(slot)
            .filter(|d| d.kind == DetailEditorKind::DrumGrid)
            .map(|d| d.target)
    }

    /// The shown Drum Grid's sequence.
    pub fn drum_seq(&self) -> Option<u64> {
        self.drum_seq_in(DetailSlot::Pane)
    }

    pub fn drum_seq_in(&self, slot: DetailSlot) -> Option<u64> {
        self.drum_target(slot).map(|t| t.seq())
    }

    /// A block target's range (at least one tick), scrolled to when shown.
    pub fn drum_focus_range(&self) -> Option<TickRange> {
        self.drum_focus_range_in(DetailSlot::Pane)
    }

    pub fn drum_focus_range_in(&self, slot: DetailSlot) -> Option<TickRange> {
        let target = self.drum_target(slot)?;
        self.target_ticks(&target)
    }

    /// Selects what `slot`'s row `row` of track `lane` shows at tick `at`,
    /// unless one of it is selected already: the hits of the cell in the
    /// matrix, those under `at` in the timeline (`grab`: a hit's least
    /// width). Nothing there keeps the selection.
    pub fn drum_select_hit_in(
        &mut self,
        slot: DetailSlot,
        lane: usize,
        row: usize,
        at: i64,
        grab: i64,
    ) {
        let Some(seq) = self.drum_seq_in(slot) else {
            return;
        };
        let lanes = self.drum_lanes_in(slot);
        let Some(l) = lanes.get(lane) else { return };
        let Some(r) = l.rows.get(row) else { return };
        let set = self.drum_settings();
        let found = match set.view {
            DrumView::Matrix => drum_grid_cells(heard_hits(r), at, at.saturating_add(1), set.step)
                .map(|c| c.into_iter().flat_map(|c| c.hits).collect()),
            DrumView::Timeline => drum_grid_hits_at(heard_hits(r), at, grab),
        };
        let events: Vec<u64> = found.unwrap_or_default();
        if events.is_empty() || events.iter().any(|e| self.selection().events.contains(e)) {
            return;
        }
        self.set_selection(SelectionRow {
            time_range: None,
            lanes: vec![LaneRef { seq, lane: l.lane }],
            events,
        });
    }

    /// Select All in `slot`'s Drum Grid: every hit of its drum tracks in
    /// its scope (a block's or a region's ticks). Whether there was
    /// anything to select.
    pub fn drum_select_all_in(&mut self, slot: DetailSlot) -> bool {
        let Some(seq) = self.drum_seq_in(slot) else {
            return false;
        };
        let mut s = SelectionRow {
            time_range: None,
            lanes: vec![],
            events: vec![],
        };
        let scope = self.drum_focus_range_in(slot);
        let inside = |tick: i64| scope.is_none_or(|r| r.start <= tick && tick < r.end);
        for l in self.drum_lanes_in(slot).iter() {
            let before = s.events.len();
            s.events.extend(l.rows.iter().flat_map(|r| {
                heard_hits(r)
                    .into_iter()
                    .filter(|h| inside(h.tick))
                    .map(|h| h.id)
            }));
            if s.events.len() > before {
                s.lanes.push(LaneRef { seq, lane: l.lane });
            }
        }
        if s.events.is_empty() {
            return false;
        }
        self.set_selection(s);
        true
    }

    /// The drum tracks of the pane's sequence.
    pub fn drum_lanes(&self) -> Arc<[DrumLaneRow]> {
        self.drum_lanes_in(DetailSlot::Pane)
    }

    /// The drum tracks of `slot`'s sequence, read once per snapshot by
    /// that slot's grid (`M/DrumGridModel.swift:88-108`). Busy keeps what
    /// was read before for the same sequence (and reads again next time);
    /// another failure reads as none, is not retried at that version,
    /// forgets the rows read before it and shows once in the status line
    /// on the next idle. A slot with no grid reads none.
    pub fn drum_lanes_in(&self, slot: DetailSlot) -> Arc<[DrumLaneRow]> {
        let (Some(seq), Some(g)) = (self.drum_seq_in(slot), self.drum_grid_in(slot)) else {
            return Arc::from([]);
        };
        let version = self.snapshot().version;
        let own = self.detail_in(slot).and_then(|d| d.target.lane());
        let mut cache = lock(&g.lanes);
        if let Some(c) = cache.as_ref()
            && c.seq == seq
            && c.version == version
            && c.own == own
        {
            return c.lanes.clone();
        }
        if *lock(&g.failure) == Some((seq, version)) {
            return Arc::from([]);
        }
        match self.session.drum_lanes(seq) {
            Ok(rows) => {
                let tracks = self.lane_rows(seq);
                let hidden =
                    |l: u64| own != Some(l) && tracks.iter().any(|t| t.id == l && t.hidden);
                let lanes: Arc<[DrumLaneRow]> =
                    rows.into_iter().filter(|r| !hidden(r.lane)).collect();
                *cache = Some(LanesCache {
                    seq,
                    version,
                    own,
                    lanes: lanes.clone(),
                });
                lanes
            }
            Err(VizError::Busy { .. }) => match cache.as_ref() {
                Some(c) if c.seq == seq => c.lanes.clone(),
                _ => Arc::from([]),
            },
            Err(e) => {
                *lock(&g.failure) = Some((seq, version));
                // A later Busy read must not bring back rows from before
                // the failure.
                *cache = None;
                *lock(&g.message) = Some(error_message(&e));
                Arc::from([])
            }
        }
    }

    /// What the patterns of `slot`'s drum tracks play, track by track as
    /// [`drum_lanes_in`](Self::drum_lanes_in) lists them; empty in a song
    /// without patterns.
    pub fn drum_patterns_in(&self, slot: DetailSlot) -> Vec<Arc<LanePatterns>> {
        let Some(seq) = self.drum_seq_in(slot).filter(|_| self.has_pattern()) else {
            return vec![];
        };
        self.drum_lanes_in(slot)
            .iter()
            .map(|l| self.lane_patterns(seq, l.lane))
            .collect()
    }

    /// The names of `slot`'s drum tracks with a pattern that sounds a note
    /// no row of the track plays: the grid cannot show it, so it says so.
    pub fn drum_notes_without_row_in(&self, slot: DetailSlot) -> Vec<String> {
        let patterns = self.drum_patterns_in(slot);
        self.drum_lanes_in(slot)
            .iter()
            .zip(&patterns)
            .filter(|(l, p)| {
                let rows: BTreeSet<_> = l.rows.iter().map(|r| (r.note, r.dest)).collect();
                p.regions().iter().any(|r| !r.sounds().is_subset(&rows))
            })
            .map(|(l, _)| l.name.clone())
            .collect()
    }

    /// A failed drum tracks read's message becomes the status, once, for
    /// every slot's grid (Ruling 11). Whether there was one.
    pub(crate) fn take_drum_failure(&mut self) -> bool {
        let mut grids = vec![&self.drum_grids.pane];
        grids.extend(self.drum_grids.windows.values());
        let mut message = None;
        // Every slot's message is taken; when two failed at once, the
        // last one shows (one status line).
        for g in grids {
            if let Some(m) = lock(&g.message).take() {
                message = Some(m);
            }
        }
        let Some(message) = message else {
            return false;
        };
        self.say(message);
        true
    }

    /// The bands of the pane's tracks.
    pub fn drum_layout(&self) -> Arc<DrumGridLayoutRow> {
        self.drum_layout_in(DetailSlot::Pane)
    }

    /// The bands of `slot`'s tracks (the core's layout), computed once
    /// per row shape and settings (`M/DrumGridModel.swift:134-141`). An
    /// error, or a slot with no grid, is an empty layout.
    pub fn drum_layout_in(&self, slot: DetailSlot) -> Arc<DrumGridLayoutRow> {
        let empty = || {
            Arc::new(DrumGridLayoutRow {
                bands: vec![],
                height: 0.,
            })
        };
        let Some(g) = self.drum_grid_in(slot) else {
            return empty();
        };
        let shapes: Vec<Vec<bool>> = self
            .drum_lanes_in(slot)
            .iter()
            .map(|l| l.rows.iter().map(|r| r.show_velocity).collect())
            .collect();
        let settings = self.drum_settings().row();
        let mut cache = lock(&g.layout);
        if let Some(c) = cache.as_ref()
            && c.shapes == shapes
            && c.settings == settings
        {
            return c.layout.clone();
        }
        let layout = drum_grid_layout(shapes.clone(), settings).map_or_else(|_| empty(), Arc::new);
        *cache = Some(LayoutCache {
            shapes,
            settings,
            layout: layout.clone(),
        });
        layout
    }

    /// What height `y` (content coordinates) is over; an error is nothing.
    pub fn drum_spot(&self, y: f64) -> DrumSpotRow {
        self.drum_spot_in(DetailSlot::Pane, y)
    }

    pub fn drum_spot_in(&self, slot: DetailSlot, y: f64) -> DrumSpotRow {
        drum_grid_spot((*self.drum_layout_in(slot)).clone(), y).unwrap_or(DrumSpotRow::Nothing)
    }

    /// Row `row` of shown track `lane`, while both exist.
    pub fn drum_row(&self, lane: usize, row: usize) -> Option<DrumRowRow> {
        self.drum_row_in(DetailSlot::Pane, lane, row)
    }

    pub fn drum_row_in(&self, slot: DetailSlot, lane: usize, row: usize) -> Option<DrumRowRow> {
        self.drum_lanes_in(slot).get(lane)?.rows.get(row).cloned()
    }

    /// The selected row's key (it may no longer exist).
    pub fn drum_selected_row(&self) -> Option<DrumRowKey> {
        self.drum_selected_row_in(DetailSlot::Pane)
    }

    pub fn drum_selected_row_in(&self, slot: DetailSlot) -> Option<DrumRowKey> {
        self.drum_grid_in(slot)?.selected
    }

    /// The selected row and its track, while the row still exists.
    pub fn drum_selected(&self) -> Option<(DrumLaneRow, DrumRowRow)> {
        self.drum_selected_in(DetailSlot::Pane)
    }

    pub fn drum_selected_in(&self, slot: DetailSlot) -> Option<(DrumLaneRow, DrumRowRow)> {
        let key = self.drum_selected_row_in(slot)?;
        let lanes = self.drum_lanes_in(slot);
        let l = lanes.iter().find(|l| l.lane == key.lane)?;
        let r = l.rows.iter().find(|r| r.id == key.row)?;
        Some((l.clone(), r.clone()))
    }

    /// Selects row `row` of shown track `lane`; indexes that do not exist
    /// do nothing.
    pub fn drum_select(&mut self, lane: usize, row: usize) {
        self.drum_select_in(DetailSlot::Pane, lane, row);
    }

    pub fn drum_select_in(&mut self, slot: DetailSlot, lane: usize, row: usize) {
        let lanes = self.drum_lanes_in(slot);
        if let Some(l) = lanes.get(lane)
            && let Some(r) = l.rows.get(row)
            && let Some(g) = self.drum_grid_mut(slot)
        {
            g.selected = Some(DrumRowKey {
                lane: l.lane,
                row: r.id,
            });
        }
    }

    /// The track the track controls act on: the selected row's, else the
    /// first.
    pub fn drum_current_lane(&self) -> Option<DrumLaneRow> {
        self.drum_current_lane_in(DetailSlot::Pane)
    }

    pub fn drum_current_lane_in(&self, slot: DetailSlot) -> Option<DrumLaneRow> {
        self.drum_selected_in(slot)
            .map(|(l, _)| l)
            .or_else(|| self.drum_lanes_in(slot).first().cloned())
    }

    /// The bar's settings: one for every grid (README 96).
    pub fn drum_settings(&self) -> &DrumGridSettings {
        &self.layout().drum_grid
    }

    /// Changes the bar's settings; the next save writes them.
    pub fn update_drum_settings(&mut self, change: impl FnOnce(&mut DrumGridSettings)) {
        self.update_layout(|l| change(&mut l.drum_grid));
    }

    /// A ruler drag: the time range over the shown drum tracks, no events
    /// (`E/DrumGridView.swift:55-58`).
    pub fn drum_select_range(&mut self, range: TickRange) {
        self.drum_select_range_in(DetailSlot::Pane, range);
    }

    pub fn drum_select_range_in(&mut self, slot: DetailSlot, range: TickRange) {
        let Some(seq) = self.drum_seq_in(slot) else {
            return;
        };
        let lanes = self
            .drum_lanes_in(slot)
            .iter()
            .map(|l| LaneRef { seq, lane: l.lane })
            .collect();
        self.set_selection(SelectionRow {
            time_range: Some(range),
            lanes,
            events: vec![],
        });
    }

    /// The shown sequence's tracks the grid can open (MIDI and
    /// Instrument), for the empty state (`M/DrumGridModel.swift:112-115`).
    pub fn drum_tracks(&self) -> Vec<LaneRow> {
        self.drum_tracks_in(DetailSlot::Pane)
    }

    pub fn drum_tracks_in(&self, slot: DetailSlot) -> Vec<LaneRow> {
        let Some(seq) = self.drum_seq_in(slot) else {
            return vec![];
        };
        self.lane_rows(seq)
            .iter()
            .filter(|l| drum_grid_offers(l))
            .cloned()
            .collect()
    }

    /// Opens track `lane` of the pane's sequence in the pane's grid.
    pub fn drum_open_lane(&mut self, lane: u64) {
        self.drum_open_lane_in(DetailSlot::Pane, lane);
    }

    /// Opens track `lane` of `slot`'s sequence in that slot's grid: the
    /// pane opens it as its detail; a window retargets itself. It gets a
    /// default drum layout if it has none (`M/DrumGridModel.swift:118-125`);
    /// a locked track cannot get one, so it does not open and the status
    /// line says why.
    pub fn drum_open_lane_in(&mut self, slot: DetailSlot, lane: u64) {
        let Some(seq) = self.drum_seq_in(slot) else {
            return;
        };
        let has_rows = self
            .lane_rows(seq)
            .iter()
            .any(|l| l.id == lane && l.is_drum);
        if !has_rows && self.refuse_locked(&[(seq, lane)]) {
            return;
        }
        let target = EditorTarget::Lane { seq, lane };
        match slot {
            DetailSlot::Pane => self.open_detail(target, Some(DetailEditorKind::DrumGrid)),
            DetailSlot::Window(id) => self.set_window_target(id, target),
        }
    }

    /// A press in `slot`'s grid: it is the one the Drum menu acts on
    /// (Swift `becameActive`, `M/DrumGridModel.swift:71`). A slot that
    /// shows no grid is not taken.
    pub fn drum_grid_pressed(&mut self, slot: DetailSlot) {
        if self.drum_showing_in(slot) && self.drum_grid_in(slot).is_some() {
            self.active_drum_grid = Some(slot);
        }
    }

    /// The grid last pressed in (it may no longer show).
    pub fn active_drum_grid(&self) -> Option<DetailSlot> {
        self.active_drum_grid
    }

    /// The grid the Drum menu acts on: the one last pressed in while it
    /// still shows a Drum Grid, else the pane's while it shows one
    /// (`M/DocumentModel.swift:424-428`, Ruling 7).
    pub fn drum_command_slot(&self) -> Option<DetailSlot> {
        if let Some(slot) = self.active_drum_grid
            && self.drum_showing_in(slot)
            && self.drum_grid_in(slot).is_some()
        {
            return Some(slot);
        }
        self.drum_showing().then_some(DetailSlot::Pane)
    }

    /// Makes track `lane` of `seq` a drum track (rows for its notes) or a
    /// normal track again, as one undo step (`M/DrumGridModel.swift:377-379`).
    pub fn mark_drum_lane(&mut self, seq: u64, lane: u64, on: bool) -> bool {
        self.edit(EditCommand::Drum {
            edit: DrumEdit::MarkLane {
                seq,
                lane,
                drum: on,
            },
        })
    }

    /// Opening `target` in the Drum Grid: a MIDI or Instrument track with
    /// no drum layout gets one (`M/DrumGridModel.swift:393-399`). Audio
    /// tracks, tracks with a layout, locked tracks and sequence targets are
    /// left alone, without a word.
    /// Only this version's tracks decide: a busy core's older rows could
    /// say a track already marked is not, and mark it again.
    pub(crate) fn prepare_drum_grid(&mut self, target: EditorTarget) {
        let Some(lane) = target.lane() else { return };
        let seq = target.seq();
        let read = self.lane_rows_read(seq);
        if !read.fresh {
            return;
        }
        let Some(row) = read.rows.iter().find(|l| l.id == lane) else {
            return;
        };
        if drum_grid_offers(row) && !row.is_drum && !row.locked {
            self.mark_drum_lane(seq, lane, true);
        }
    }

    /// The slots changed from `before`, for the pane and every window
    /// (`M/DocumentModel.swift:401-420`): a change of kind or target, or
    /// the slot going, ends its stroke (only that slot's); a slot that no
    /// longer shows the Drum Grid forgets its selected row and stops being
    /// the grid last pressed in, and a window's grid goes. A window that
    /// starts showing one gets a fresh grid.
    pub(crate) fn drum_slots_changed(&mut self, before: &SlotStates) {
        let mut slots: Vec<DetailSlot> = vec![DetailSlot::Pane];
        slots.extend(before.keys().copied());
        slots.extend(
            self.drum_grids
                .window_ids()
                .into_iter()
                .map(DetailSlot::Window),
        );
        slots.extend(
            self.editor_windows()
                .iter()
                .map(|w| DetailSlot::Window(w.id)),
        );
        slots.sort();
        slots.dedup();
        for slot in slots {
            self.drum_stroke_slot_changed(slot, before);
            let showing = self.drum_showing_in(slot);
            match slot {
                DetailSlot::Pane if !showing => self.drum_grids.pane.selected = None,
                DetailSlot::Window(id) if !showing => {
                    self.drum_grids.remove(id);
                }
                DetailSlot::Window(id) => {
                    self.drum_grids.ensure(id);
                }
                DetailSlot::Pane => {}
            }
            if !showing && self.active_drum_grid == Some(slot) {
                self.active_drum_grid = None;
            }
        }
    }
}
