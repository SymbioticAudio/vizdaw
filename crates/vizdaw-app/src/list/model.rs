//! One list editor (Swift `ListEditorModel`): its rows, cursor, filter,
//! inserts and edits. The state lives in the document's editor model (one
//! list per slot: the pane's and each window's); the operations are
//! `DocumentModel`'s, since they read and edit the document. Rows are
//! built from the document's cached reads, once per snapshot version,
//! target, filter and columns.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef};
use vizdaw_ffi::events::{AutomationTargetRow, EventKindRow, PerNoteKindRow};
use vizdaw_ffi::mixer::DestRow;
use vizdaw_ffi::selection::SelectionRow;

use super::edit::{ListChange, ListDelete, ListEdit, ListInsert};
use super::rows::{
    ListColumn, ListColumns, ListContext, ListFilter, ListInput, ListKind, ListLane, ListRow,
    ListSource, build_rows,
};
use crate::document::DocumentModel;
use crate::editor::{DetailEditorKind, DetailSlot, EditorTarget, SlotStates};

/// The list preferences (Swift `ListPreferences`, key "VizDAW.list"):
/// the default filter and the optional columns. App-wide; each document
/// holds the app's current copy.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ListPrefs {
    pub default_filter: ListFilter,
    pub columns: ListColumns,
}

/// The statuses Insert and Delete leave (Swift's exact strings).
pub const INSERT_REFERENCE: &str = "References and regions are made in the arrangement.";
pub const INSERT_METER_TAKEN: &str = vizdaw_ffi::chores::METER_TAKEN;
pub use super::edit::{INSERT_BEND_TAKEN, INSERT_NO_NOTE, INSERT_NOTE_EMPTY};
pub const INSERT_NO_TRACK: &str = "There is no track to insert into.";
pub const FIRST_TEMPO_STAYS: &str = "The first tempo change stays.";
pub const FIRST_METER_STAYS: &str = "The first meter change stays.";

/// What Insert Tempo Change and Insert Meter Change insert (slice s88
/// Task 10b; [`DocumentModel::insert_map_change`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapChange {
    Tempo,
    Meter,
}

impl MapChange {
    /// The core chore that inserts it.
    pub fn command_id(self) -> &'static str {
        match self {
            MapChange::Tempo => "transport.insert_tempo",
            MapChange::Meter => "transport.insert_meter",
        }
    }

    /// The chore's value parameter: `bpm` or `meter`.
    pub fn value_name(self) -> &'static str {
        match self {
            MapChange::Tempo => "bpm",
            MapChange::Meter => "meter",
        }
    }

    fn list_kind(self) -> ListKind {
        match self {
            MapChange::Tempo => ListKind::Tempo,
            MapChange::Meter => ListKind::Meter,
        }
    }
}

#[derive(Clone, PartialEq)]
struct RowsKey {
    version: u64,
    shown: Option<u64>,
    target: EditorTarget,
    filter: ListFilter,
    columns: ListColumns,
}

/// What one build produced.
struct Built {
    key: RowsKey,
    rows: Arc<[ListRow]>,
    /// Each row's index in `rows`, by ID.
    index: HashMap<String, usize>,
    context: Arc<ListContext>,
    lanes: usize,
    /// Every track read was this version's (not a busy core's older one).
    fresh: bool,
}

/// The list's own state: the cursor, the last inserted kind and the
/// cached rows.
pub struct ListModel {
    /// The row the keyboard cursor is on.
    pub(crate) cursor: Option<String>,
    pub(crate) last_insert_kind: ListKind,
    built: Mutex<Option<Arc<Built>>>,
    dests: Mutex<Option<(u64, Arc<[DestRow]>)>>,
    builds: Mutex<u64>,
}

impl Default for ListModel {
    fn default() -> Self {
        ListModel {
            cursor: None,
            last_insert_kind: ListKind::Note,
            built: Mutex::new(None),
            dests: Mutex::new(None),
            builds: Mutex::new(0),
        }
    }
}

impl Clone for ListModel {
    /// The cursor and last kind; the caches start empty.
    fn clone(&self) -> Self {
        ListModel {
            cursor: self.cursor.clone(),
            last_insert_kind: self.last_insert_kind,
            ..ListModel::default()
        }
    }
}

impl fmt::Debug for ListModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ListModel")
            .field("cursor", &self.cursor)
            .field("last_insert_kind", &self.last_insert_kind)
            .finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl ListModel {
    pub fn cursor(&self) -> Option<&str> {
        self.cursor.as_deref()
    }

    pub fn last_insert_kind(&self) -> ListKind {
        self.last_insert_kind
    }

    /// How many times rows were built (the cache's tests).
    #[doc(hidden)]
    pub fn builds(&self) -> u64 {
        *lock(&self.builds)
    }

    /// A new target: the cursor's row ids belonged to the old one.
    pub(crate) fn retarget(&mut self) {
        self.cursor = None;
    }
}

impl DocumentModel {
    /// The pane's list state (cursor, last inserted kind).
    pub fn list(&self) -> &ListModel {
        &self.editor.lists.pane
    }

    /// `slot`'s list: the pane always answers; a window while it shows a
    /// List (`M/DocumentModel.swift:451-470`).
    pub fn list_in(&self, slot: DetailSlot) -> Option<&ListModel> {
        self.editor.lists.get(slot)
    }

    /// `slot`'s detail while `slot` has a list.
    fn list_detail(&self, slot: DetailSlot) -> Option<&crate::editor::DetailState> {
        self.list_in(slot)?;
        self.detail_in(slot)
    }

    /// The app's list preferences as this document holds them.
    pub fn list_prefs(&self) -> &ListPrefs {
        &self.list_prefs
    }

    /// Takes the app's list preferences (after they changed).
    pub fn set_list_prefs(&mut self, prefs: ListPrefs) {
        self.list_prefs = prefs;
    }

    /// The pane's list target: the detail's.
    pub fn list_target(&self) -> Option<EditorTarget> {
        self.list_target_in(DetailSlot::Pane)
    }

    /// `slot`'s list target: its detail's.
    pub fn list_target_in(&self, slot: DetailSlot) -> Option<EditorTarget> {
        self.list_detail(slot).map(|d| d.target)
    }

    /// A list editor shows in the detail pane.
    pub fn list_open(&self) -> bool {
        self.list_open_in(DetailSlot::Pane)
    }

    /// A list editor shows in `slot`.
    pub fn list_open_in(&self, slot: DetailSlot) -> bool {
        self.list_detail(slot)
            .is_some_and(|d| d.kind == crate::editor::DetailEditorKind::List)
    }

    pub fn list_filter(&self) -> ListFilter {
        self.list_filter_in(DetailSlot::Pane)
    }

    /// `slot`'s own filter, else the default one
    /// (`T/ListEditorModelTests.swift:105-107`).
    pub fn list_filter_in(&self, slot: DetailSlot) -> ListFilter {
        self.list_detail(slot)
            .and_then(|d| d.list_filter.clone())
            .unwrap_or_else(|| self.list_prefs.default_filter.clone())
    }

    pub fn list_columns(&self) -> Vec<ListColumn> {
        self.list_columns_in(DetailSlot::Pane)
    }

    pub fn list_columns_in(&self, slot: DetailSlot) -> Vec<ListColumn> {
        let lanes = self.list_built(slot).map_or(0, |b| b.lanes);
        self.list_prefs.columns.visible(lanes)
    }

    pub fn list_rows(&self) -> Arc<[ListRow]> {
        self.list_rows_in(DetailSlot::Pane)
    }

    /// `slot`'s rows, built once per snapshot version, target, filter and
    /// columns.
    pub fn list_rows_in(&self, slot: DetailSlot) -> Arc<[ListRow]> {
        self.list_built(slot)
            .map_or_else(|| Arc::from([]), |b| b.rows.clone())
    }

    pub fn list_row(&self, id: &str) -> Option<ListRow> {
        self.list_row_in(DetailSlot::Pane, id)
    }

    pub fn list_row_in(&self, slot: DetailSlot, id: &str) -> Option<ListRow> {
        let b = self.list_built(slot)?;
        b.index.get(id).map(|&i| b.rows[i].clone())
    }

    pub fn list_index(&self, id: &str) -> Option<usize> {
        self.list_index_in(DetailSlot::Pane, id)
    }

    /// The row's index in [`list_rows_in`](Self::list_rows_in), by its ID
    /// (a map built with the rows: no scan).
    pub fn list_index_in(&self, slot: DetailSlot, id: &str) -> Option<usize> {
        self.list_built(slot)?.index.get(id).copied()
    }

    pub fn list_cursor_row(&self) -> Option<ListRow> {
        self.list_cursor_row_in(DetailSlot::Pane)
    }

    pub fn list_cursor_row_in(&self, slot: DetailSlot) -> Option<ListRow> {
        self.list_row_in(slot, self.list_in(slot)?.cursor.as_deref()?)
    }

    pub fn list_context(&self) -> Arc<ListContext> {
        self.list_context_in(DetailSlot::Pane)
    }

    /// What cell text needs (names, seconds, meter), built with `slot`'s
    /// rows.
    pub fn list_context_in(&self, slot: DetailSlot) -> Arc<ListContext> {
        self.list_built(slot)
            .map_or_else(|| Arc::new(ListContext::new(0)), |b| b.context.clone())
    }

    /// The instrument list (Destination column and filter), per snapshot;
    /// the last answer while the core cannot give one. Every slot shares
    /// the pane's cache.
    pub fn list_destinations(&self) -> Arc<[DestRow]> {
        let version = self.snapshot().version;
        let mut cache = lock(&self.editor.lists.pane.dests);
        if let Some((v, rows)) = &*cache
            && *v == version
        {
            return rows.clone();
        }
        let rows: Arc<[DestRow]> = match self.session.destinations() {
            Ok(rows) => rows.into(),
            Err(_) => cache
                .as_ref()
                .map_or_else(|| Arc::from([]), |(_, r)| r.clone()),
        };
        *cache = Some((version, rows.clone()));
        rows
    }

    fn list_built(&self, slot: DetailSlot) -> Option<Arc<Built>> {
        let model = self.list_in(slot)?;
        let target = self.list_target_in(slot)?;
        let key = RowsKey {
            version: self.snapshot().version,
            shown: self.selected_seq(),
            target,
            filter: self.list_filter_in(slot),
            columns: self.list_prefs.columns,
        };
        if let Some(b) = &*lock(&model.built)
            && b.key == key
        {
            return Some(b.clone());
        }
        let built = Arc::new(self.build_list(key));
        *lock(&model.builds) += 1;
        // A build from a busy core's older reads is built again next time.
        if built.fresh {
            *lock(&model.built) = Some(built.clone());
        }
        Some(built)
    }

    fn build_list(&self, key: RowsKey) -> Built {
        let t = key.target;
        let seq = t.seq();
        let rows_read = self.lane_rows_read(seq);
        let mut fresh = rows_read.fresh;
        let lane_rows = rows_read.rows;
        let keys: Vec<LaneRef> = match t.lane() {
            Some(lane) => vec![LaneRef { seq, lane }],
            None => lane_rows
                .iter()
                .filter(|l| !l.hidden)
                .map(|l| LaneRef { seq, lane: l.id })
                .collect(),
        };
        let range = self.target_ticks(&t).map(|r| r.start..r.end);
        let info = self.sequence_info(seq).cloned();
        let input = ListInput {
            lanes: keys
                .iter()
                .map(|k| {
                    let events = self.lane_events_read(seq, k.lane);
                    fresh &= events.fresh;
                    ListLane {
                        key: *k,
                        events: events.rows,
                        dest: lane_rows
                            .iter()
                            .find(|l| l.id == k.lane)
                            .and_then(|l| l.midi_dest),
                    }
                })
                .collect(),
            range,
            info: if t.lane().is_none() {
                info.clone()
            } else {
                None
            },
        };
        let rows = build_rows(&input, &key.filter);
        let mut seconds = HashMap::new();
        if key.columns.smpte && !rows.is_empty() {
            let ticks: Vec<i64> = rows.iter().map(ListRow::tick).collect();
            if let Ok(secs) = self.session.seconds_at(seq, ticks)
                && secs.len() == rows.len()
            {
                for (r, s) in rows.iter().zip(secs) {
                    seconds.insert(r.id().to_owned(), s);
                }
            }
        }
        // Which plug-in parameters take whole steps only (no curves); read
        // only when the list shows parameter automation.
        let shows_params = rows.iter().any(|r| {
            r.event()
                .and_then(|e| e.automation)
                .is_some_and(|a| matches!(a.target, AutomationTargetRow::PluginParam { .. }))
        });
        let stepped_targets = if shows_params {
            self.automation_targets()
                .names
                .params
                .iter()
                .flat_map(|(slot, ps)| {
                    ps.iter()
                        .filter(|p| p.stepped)
                        .map(|p| AutomationTargetRow::PluginParam {
                            slot: *slot,
                            param: p.id,
                        })
                })
                .collect()
        } else {
            HashSet::new()
        };
        let session = self.session.clone();
        let context = ListContext {
            stepped_targets,
            seq,
            meter: info.as_ref().map(|i| i.meter.clone()).unwrap_or_default(),
            info,
            lane_names: lane_rows
                .iter()
                .map(|l| (LaneRef { seq, lane: l.id }, l.name.clone()))
                .collect(),
            dest_names: self
                .list_destinations()
                .iter()
                .rev()
                .map(|d| (d.id, d.name.clone()))
                .collect::<BTreeMap<_, _>>(),
            seq_names: self
                .snapshot()
                .sequences
                .iter()
                .rev()
                .map(|q| (q.id, q.name.clone()))
                .collect(),
            seconds: Arc::new(seconds),
            fps: key.columns.fps,
            values: key.columns.values,
            tick_at_seconds: Arc::new(move |s| {
                session
                    .ticks_at(seq, vec![s])
                    .ok()
                    .and_then(|t| t.first().copied())
            }),
        };
        let index = rows
            .iter()
            .enumerate()
            .map(|(i, r)| (r.id().to_owned(), i))
            .collect();
        Built {
            key,
            index,
            rows: rows.into(),
            context: Arc::new(context),
            lanes: keys.len(),
            fresh,
        }
    }

    pub fn list_set_cursor(&mut self, id: Option<String>) {
        self.list_set_cursor_in(DetailSlot::Pane, id);
    }

    /// Moves `slot`'s keyboard cursor (the view's last selected row);
    /// nothing for a slot with no list.
    pub fn list_set_cursor_in(&mut self, slot: DetailSlot, id: Option<String>) {
        if let Some(l) = self.editor.lists.get_mut(slot) {
            l.cursor = id;
        }
    }

    pub fn list_commit(&mut self, text: &str, id: &str, column: ListColumn) -> bool {
        self.list_commit_in(DetailSlot::Pane, text, id, column)
    }

    /// Commits typed text (Return or Tab) in `slot`'s list; false when
    /// refused (the status line says why) or the row is gone.
    pub fn list_commit_in(
        &mut self,
        slot: DetailSlot,
        text: &str,
        id: &str,
        column: ListColumn,
    ) -> bool {
        let Some(r) = self.list_row_in(slot, id) else {
            return false;
        };
        let change = match ListEdit::commit(text, column, &r, &self.list_context_in(slot)) {
            Ok(c) => c,
            Err(e) => {
                self.say(e.0);
                return false;
            }
        };
        let ListChange::Edit(cmd, tick) = change else {
            return true;
        };
        if !self.edit(cmd) {
            return false;
        }
        self.list_follow(slot, &r, tick);
        true
    }

    /// The cursor stays on the edited row: an event keeps its ID (and
    /// becomes the selection); a per-note row is found again by its note,
    /// its per-note kind and tick (its index shifts when points re-sort),
    /// and its note becomes the selection; a map row is found again by
    /// kind and tick.
    fn list_follow(&mut self, slot: DetailSlot, r: &ListRow, tick: i64) {
        if r.event().is_some() {
            self.list_set_cursor_in(slot, Some(r.id().to_owned()));
            self.list_select_in(slot, &[r.id().to_owned()]);
        } else if let ListSource::PerNote { note: old, .. } = &r.source {
            let rows = self.list_rows_in(slot);
            let mine = |x: &&ListRow| {
                x.kind() == ListKind::PerNote
                    && x.note().is_some_and(|n| n.id == old.id)
                    && x.tick() == tick
            };
            // The edited point is the one at `tick` the old note did not
            // hold; one point per kind and offset makes it unique.
            let found = rows
                .iter()
                .filter(mine)
                .find(|x| x.per_note().is_some_and(|(_, p)| !old.per_note.contains(p)))
                .or_else(|| {
                    let kind = r.per_note().map(|(_, p)| p.kind);
                    rows.iter()
                        .filter(mine)
                        .find(|x| x.per_note().map(|(_, p)| p.kind) == kind)
                })
                .or_else(|| rows.iter().find(mine));
            if let Some(found) = found {
                let id = found.id().to_owned();
                self.list_set_cursor_in(slot, Some(id.clone()));
                self.list_select_in(slot, &[id]);
            }
        } else if let Some(found) = self
            .list_rows_in(slot)
            .iter()
            .find(|x| x.kind() == r.kind() && x.tick() == tick)
        {
            let id = found.id().to_owned();
            self.list_set_cursor_in(slot, Some(id));
        }
    }

    pub fn list_insert_kinds(&self) -> Vec<ListKind> {
        self.list_insert_kinds_in(DetailSlot::Pane)
    }

    /// What Insert offers in `slot`: every insertable kind whenever `slot`
    /// has a list target. Swift offered tempo, meter and marker rows only
    /// on a whole sequence; offering them at all times is the owner's
    /// change (2026-12-03).
    pub fn list_insert_kinds_in(&self, slot: DetailSlot) -> Vec<ListKind> {
        if self.list_target_in(slot).is_none() {
            return vec![];
        }
        ListKind::INSERTABLE.to_vec()
    }

    /// Whether a track `slot`'s list covers has a pattern in its range:
    /// the list says it does not show it.
    pub fn list_leaves_patterns_in(&self, slot: DetailSlot) -> bool {
        let Some(t) = self.list_target_in(slot) else {
            return false;
        };
        let lanes: Vec<u64> = match t.lane() {
            Some(lane) => vec![lane],
            None => self.lane_rows(t.seq()).iter().map(|l| l.id).collect(),
        };
        let range = self.target_ticks(&t).map(|r| r.start..r.end);
        self.has_pattern_on(t.seq(), lanes, range)
    }

    pub fn list_insert(&mut self, kind: Option<ListKind>) {
        self.list_insert_in(DetailSlot::Pane, kind);
    }

    /// Inserts `kind`, or `slot`'s last inserted kind, into `slot`'s list.
    /// A tempo, meter or marker row goes into the target's sequence. Swift
    /// refused one on a single track's list; the owner's change
    /// (2026-12-03) inserts it there too, and once the edit succeeds that
    /// list shows the whole sequence with its cursor on the new row.
    pub fn list_insert_in(&mut self, slot: DetailSlot, kind: Option<ListKind>) {
        let Some(t) = self.list_target_in(slot) else {
            return;
        };
        let Some(last) = self.list_in(slot).map(|l| l.last_insert_kind) else {
            return;
        };
        let k = kind.unwrap_or(last);
        if matches!(k, ListKind::Reference | ListKind::AudioRegion) {
            self.say(INSERT_REFERENCE.into());
            return;
        }
        if k == ListKind::PerNote {
            self.list_insert_per_note(slot);
            return;
        }
        let tick = self.list_insert_tick(slot);
        let seq = t.seq();
        let lane = match t.lane() {
            Some(lane) => Some(LaneRef { seq, lane }),
            None => self
                .list_cursor_row_in(slot)
                .and_then(|r| r.lane())
                .or_else(|| {
                    self.lane_rows(seq)
                        .iter()
                        .find(|l| !l.hidden)
                        .map(|l| LaneRef { seq, lane: l.id })
                }),
        };
        let info = self.sequence_info(seq).cloned();
        let Some(cmd) = ListInsert::command(k, tick, lane, seq, info.as_ref()) else {
            self.status = Some(
                if k == ListKind::Meter {
                    INSERT_METER_TAKEN
                } else {
                    INSERT_NO_TRACK
                }
                .into(),
            );
            return;
        };
        if k == ListKind::Note
            && let Some(l) = lane
            && let Some(region) = self.pattern_refusing(l.seq, l.lane, tick)
        {
            self.refuse_in_pattern(l.seq, l.lane, region);
            return;
        }
        let before: BTreeSet<u64> = self
            .list_rows_in(slot)
            .iter()
            .filter_map(|r| r.event().map(|e| e.id))
            .collect();
        if !self.edit(cmd) {
            return;
        }
        if let Some(l) = self.editor.lists.get_mut(slot) {
            l.last_insert_kind = k;
        }
        if k.event_kind().is_none() && t.lane().is_some() {
            self.list_show_sequence_in(slot, seq);
        }
        let rows = self.list_rows_in(slot);
        let made = if k.event_kind().is_none() {
            rows.iter().find(|r| r.kind() == k && r.tick() >= tick)
        } else {
            rows.iter()
                .find(|r| r.event().is_some_and(|e| !before.contains(&e.id)))
        };
        if let Some(made) = made {
            let id = made.id().to_owned();
            let is_event = made.event().is_some();
            self.list_set_cursor_in(slot, Some(id.clone()));
            if is_event {
                self.list_select_in(slot, &[id]);
            }
        }
    }

    /// Insert Per-Note: a pitch bend at the start of the cursor's note (or
    /// of the note a per-note row belongs to). It edits a note, so the
    /// list's target and lanes stay as they are.
    fn list_insert_per_note(&mut self, slot: DetailSlot) {
        let Some(note) = self
            .list_cursor_row_in(slot)
            .and_then(|r| r.note().cloned())
        else {
            self.say(INSERT_NO_NOTE.into());
            return;
        };
        let cmd = match ListInsert::per_note(&note) {
            Ok(cmd) => cmd,
            Err(refusal) => {
                self.say(refusal.into());
                return;
            }
        };
        if !self.edit(cmd) {
            return;
        }
        if let Some(l) = self.editor.lists.get_mut(slot) {
            l.last_insert_kind = ListKind::PerNote;
        }
        let made = self
            .list_rows_in(slot)
            .iter()
            .find(|r| {
                r.per_note().is_some_and(|(n, p)| {
                    n.id == note.id && p.kind == PerNoteKindRow::PitchBend && p.offset == 0
                })
            })
            .map(|r| r.id().to_owned());
        if let Some(id) = made {
            self.list_set_cursor_in(slot, Some(id));
        }
    }

    /// A pass records or counts in (as last read): Insert Tempo Change and
    /// Insert Meter Change wait (slice s88 final review I1).
    pub(crate) fn map_change_waits(&self) -> bool {
        self.record().is_recording() || self.counting_in()
    }

    /// [`Self::map_change_waits`] with the record state read fresh: when
    /// it waits, the status line says [`READOUT_RECORDING`] and this is
    /// true.
    ///
    /// [`READOUT_RECORDING`]: crate::transport_fields::READOUT_RECORDING
    pub(crate) fn refuse_map_change_while_recording(&mut self) -> bool {
        self.refresh_record(true);
        let waits = self.map_change_waits();
        if waits {
            self.set_status(Some(crate::transport_fields::READOUT_RECORDING.into()));
        }
        waits
    }

    /// Inserts a tempo (meter) change in `seq` at `tick` through the
    /// core's chore: one undo step, "Insert Tempo Change" ("Insert Meter
    /// Change"); a meter change goes on the barline at or after `tick`.
    /// With `value` None (the value is left to type: the menu and the
    /// ruler), the pane's detail then shows the List on the whole sequence,
    /// with its cursor on the new row: the Tempo row at `tick`, or the
    /// first Meter row at or after it. False, with the status saying why,
    /// when refused (while recording or counting in too); nothing opens
    /// then.
    pub fn insert_map_change(
        &mut self,
        kind: MapChange,
        seq: u64,
        tick: i64,
        value: Option<String>,
    ) -> bool {
        self.insert_map_change_shaped(kind, seq, tick, value, None)
    }

    /// [`Self::insert_map_change`] with the `shape` (a name of
    /// `transport.insert_tempo`) of the new tempo point's segment; a
    /// meter change takes none.
    pub fn insert_map_change_shaped(
        &mut self,
        kind: MapChange,
        seq: u64,
        tick: i64,
        value: Option<String>,
        shape: Option<String>,
    ) -> bool {
        if self.refuse_map_change_while_recording() {
            return false;
        }
        use vizdaw_ffi::control::{ControlArg, ControlValue};
        let int = |name: &str, value: i64| ControlArg {
            name: name.into(),
            value: ControlValue::Int { value },
        };
        let reveal = value.is_none();
        let mut args = vec![
            int("seq", i64::try_from(seq).unwrap_or(i64::MAX)),
            int("tick", tick),
        ];
        if let Some(value) = value {
            args.push(ControlArg {
                name: kind.value_name().into(),
                value: ControlValue::Text { value },
            });
        }
        if let Some(value) = shape {
            args.push(ControlArg {
                name: "shape".into(),
                value: ControlValue::Text { value },
            });
        }
        if !self.change(|s| s.run_chore(kind.command_id().into(), args)) {
            return false;
        }
        if reveal {
            let slot = DetailSlot::Pane;
            self.open_detail(EditorTarget::Sequence { seq }, Some(DetailEditorKind::List));
            let k = kind.list_kind();
            let made = self
                .list_rows_in(slot)
                .iter()
                .find(|r| {
                    r.kind() == k
                        && match kind {
                            MapChange::Tempo => r.tick() == tick,
                            MapChange::Meter => r.tick() >= tick,
                        }
                })
                .map(|r| r.id().to_owned());
            if let Some(id) = made {
                self.list_set_cursor_in(slot, Some(id));
            }
        }
        true
    }

    /// `slot`'s detail shows the whole of sequence `seq`, with no track
    /// filter and no cursor (through `update_detail_in`, then
    /// `slots_changed(before)`).
    pub(crate) fn list_show_sequence_in(&mut self, slot: DetailSlot, seq: u64) {
        let before = self.slot_states();
        self.update_detail_in(slot, |d| {
            d.target = EditorTarget::Sequence { seq };
            d.set_lanes(None);
        });
        self.list_set_cursor_in(slot, None);
        self.slots_changed(before);
    }

    /// The cursor row's tick, else the stopped transport's when it lies in
    /// the target and is on this list's own sequence, else the target's
    /// start.
    fn list_insert_tick(&self, slot: DetailSlot) -> i64 {
        if let Some(r) = self.list_cursor_row_in(slot) {
            return r.tick();
        }
        let Some(t) = self.list_target_in(slot) else {
            return 0;
        };
        let range = self.target_ticks(&t).map(|r| r.start..r.end);
        let transport = self.last_transport();
        if !transport.playing
            && transport.seq == Some(t.seq())
            && range.as_ref().is_none_or(|r| r.contains(&transport.tick))
        {
            return transport.tick;
        }
        range.map_or(0, |r| r.start)
    }

    /// Deletes rows: mixed rows (events, tempo, meter, markers) are one
    /// undo step "Delete", all or nothing; the first tempo and meter
    /// changes stay, and the status says so.
    pub fn list_delete(&mut self, ids: &[String]) {
        self.list_delete_in(DetailSlot::Pane, ids);
    }

    /// [`list_delete`](Self::list_delete) in `slot`'s list.
    pub fn list_delete_in(&mut self, slot: DetailSlot, ids: &[String]) {
        let Some(t) = self.list_target_in(slot) else {
            return;
        };
        let set: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let chosen: Vec<ListRow> = self
            .list_rows_in(slot)
            .iter()
            .filter(|r| set.contains(r.id()))
            .cloned()
            .collect();
        let first = chosen.iter().find_map(|r| match r.source {
            ListSource::Tempo { index: 0, .. } => Some(FIRST_TEMPO_STAYS),
            ListSource::Meter { index: 0, .. } => Some(FIRST_METER_STAYS),
            _ => None,
        });
        let info = self.sequence_info(t.seq()).cloned();
        let cmds = ListDelete::commands(&chosen, t.seq(), info.as_ref());
        // Removing per-note points is a `Replace` of their note: even one
        // is the "Delete" step, not a plain edit named after itself.
        let points = cmds.iter().any(|c| {
            matches!(
                c,
                EditCommand::Event {
                    edit: EventEdit::Replace { .. }
                }
            )
        });
        let done = if points {
            self.change(|s| s.edit_all("Delete", cmds))
        } else {
            self.edit_all(cmds, "Delete")
        };
        if !done {
            return;
        }
        if let Some(first) = first {
            self.say(first.into());
        }
        self.list_set_cursor_in(slot, None);
    }

    /// Selected rows become the document selection (their events and
    /// tracks); the time range goes.
    pub fn list_select(&mut self, ids: &[String]) {
        self.list_select_in(DetailSlot::Pane, ids);
    }

    /// `slot`'s selected rows become the document selection.
    pub fn list_select_in(&mut self, slot: DetailSlot, ids: &[String]) {
        let rows = self.list_rows_in(slot);
        let set: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let chosen: Vec<&ListRow> = rows.iter().filter(|r| set.contains(r.id())).collect();
        let mut lanes: Vec<LaneRef> = vec![];
        for r in &chosen {
            if let Some(l) = r.lane()
                && !lanes.contains(&l)
            {
                lanes.push(l);
            }
        }
        // A per-note row stands for its note; each event once.
        let mut seen = HashSet::new();
        let events = chosen
            .iter()
            .filter_map(|r| match &r.source {
                ListSource::PerNote { note, .. } => Some(note.id),
                _ => r.event().map(|e| e.id),
            })
            .filter(|id| seen.insert(*id))
            .collect();
        self.set_selection(SelectionRow {
            time_range: None,
            lanes,
            events,
        });
    }

    /// A reference row opens its sequence in `slot`'s list (Swift
    /// `ListEditorModel.openReference`): the parent goes on the Back trail,
    /// the sequence is shown, and the list shows it with no track filter
    /// and no cursor. False for another kind of row, or a sequence that is
    /// gone.
    pub fn list_open_reference_in(&mut self, slot: DetailSlot, id: &str) -> bool {
        let Some(seq) = self.list_row_in(slot, id).and_then(|r| {
            r.event()
                .filter(|e| e.kind == EventKindRow::Reference)?
                .ref_seq
        }) else {
            return false;
        };
        if !self.snapshot().sequences.iter().any(|q| q.id == seq) {
            return false;
        }
        if let Some(current) = self.selected_seq() {
            self.navigation.push(current);
        }
        self.select(Some(seq));
        self.update_detail_in(slot, |d| {
            d.target = EditorTarget::Sequence { seq };
            d.set_lanes(None);
        });
        self.list_set_cursor_in(slot, None);
        true
    }

    pub fn list_set_filter(&mut self, filter: ListFilter) {
        self.list_set_filter_in(DetailSlot::Pane, filter);
    }

    /// Gives `slot`'s list its own filter (in its detail); nothing for a
    /// slot with no list.
    pub fn list_set_filter_in(&mut self, slot: DetailSlot, filter: ListFilter) {
        if self.list_in(slot).is_none() {
            return;
        }
        self.update_detail_in(slot, |d| d.list_filter = Some(filter));
    }

    pub fn list_toggle_kind(&mut self, kind: ListKind) {
        self.list_toggle_kind_in(DetailSlot::Pane, kind);
    }

    pub fn list_toggle_kind_in(&mut self, slot: DetailSlot, kind: ListKind) {
        let mut f = self.list_filter_in(slot);
        if !f.hidden_kinds.remove(&kind) {
            f.hidden_kinds.insert(kind);
        }
        self.list_set_filter_in(slot, f);
    }

    pub fn list_shows_dest(&self, dest: u64) -> bool {
        self.list_shows_dest_in(DetailSlot::Pane, dest)
    }

    pub fn list_shows_dest_in(&self, slot: DetailSlot, dest: u64) -> bool {
        self.list_filter_in(slot)
            .shown_dests
            .is_none_or(|d| d.contains(&dest))
    }

    pub fn list_toggle_dest(&mut self, dest: u64) {
        self.list_toggle_dest_in(DetailSlot::Pane, dest);
    }

    /// Shows or hides destination `dest` in `slot`'s list; showing them
    /// all is no destination filter.
    pub fn list_toggle_dest_in(&mut self, slot: DetailSlot, dest: u64) {
        let mut f = self.list_filter_in(slot);
        let all: BTreeSet<u64> = self.list_destinations().iter().map(|d| d.id).collect();
        let mut shown = f.shown_dests.clone().unwrap_or_else(|| all.clone());
        if !shown.remove(&dest) {
            shown.insert(dest);
        }
        f.shown_dests = (shown != all).then_some(shown);
        self.list_set_filter_in(slot, f);
    }

    pub fn list_show_everything(&mut self) {
        self.list_show_everything_in(DetailSlot::Pane);
    }

    /// "Show Everything": no kinds hidden, every destination.
    pub fn list_show_everything_in(&mut self, slot: DetailSlot) {
        self.list_set_filter_in(slot, ListFilter::default());
    }

    /// Some list's table has the keyboard: Return no longer returns to
    /// start (Space still plays).
    pub fn list_focused(&self) -> bool {
        self.list_focused.is_some()
    }

    /// `slot`'s table has the keyboard.
    pub fn list_focused_in(&self, slot: DetailSlot) -> bool {
        self.list_focused == Some(slot)
    }

    pub fn set_list_focused(&mut self, focused: bool) {
        self.set_list_focused_in(DetailSlot::Pane, focused);
    }

    /// `slot`'s table took (`true`) or gave up the keyboard. Taking it
    /// makes `slot` the active list; giving it up clears the focus only
    /// when `slot` holds it, so a blur elsewhere keeps it
    /// (`T/TornFocusTests.swift:24-31`). A slot showing no List is ignored.
    pub fn set_list_focused_in(&mut self, slot: DetailSlot, focused: bool) {
        if focused {
            if self.list_open_in(slot) {
                self.list_focused = Some(slot);
                self.active_list = Some(slot);
            }
        } else if self.list_focused == Some(slot) {
            self.list_focused = None;
        }
    }

    /// The list the keyboard was last in (Insert Event's), if any.
    pub fn active_list(&self) -> Option<DetailSlot> {
        self.active_list
    }

    /// The list Insert Event acts on: the active list while its slot
    /// shows a List (`M/DocumentModel.swift:489-493`), else the pane's
    /// while it is open (10d Ruling 8).
    pub fn list_command_slot(&self) -> Option<DetailSlot> {
        if let Some(slot) = self.active_list
            && self.list_open_in(slot)
        {
            return Some(slot);
        }
        self.list_open().then_some(DetailSlot::Pane)
    }

    /// A slot that stops showing a List loses its list: a window's is
    /// dropped and the pane's retargeted, and the active list and the
    /// focus go when they name it (`M/DocumentModel.swift:472-487`). A
    /// window that starts showing one gets a fresh list; one whose target
    /// changed is retargeted.
    pub(crate) fn list_slots_changed(&mut self, before: &SlotStates) {
        let is_list = |s: Option<&(DetailEditorKind, EditorTarget)>| {
            s.is_some_and(|(k, _)| *k == DetailEditorKind::List)
        };
        let now = self.slot_states();
        if is_list(before.get(&DetailSlot::Pane)) && !is_list(now.get(&DetailSlot::Pane)) {
            self.editor.lists.pane.retarget();
        }
        for id in self.editor.lists.window_ids() {
            if !is_list(now.get(&DetailSlot::Window(id))) {
                self.editor.lists.remove(id);
            }
        }
        for (slot, (kind, target)) in &now {
            let DetailSlot::Window(id) = *slot else {
                continue;
            };
            if *kind != DetailEditorKind::List {
                continue;
            }
            let moved = before.get(slot).is_some_and(|(_, t)| t != target);
            let l = self.editor.lists.ensure(id);
            if moved {
                l.retarget();
            }
        }
        if self.active_list.is_some_and(|s| !self.list_open_in(s)) {
            self.active_list = None;
        }
        if self.list_focused.is_some_and(|s| !self.list_open_in(s)) {
            self.list_focused = None;
        }
    }
}
