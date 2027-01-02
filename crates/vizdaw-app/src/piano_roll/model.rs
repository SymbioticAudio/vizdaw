//! One piano roll (Swift `PianoRollModel`, `EditorModel+Pencil`): which
//! tracks it shows, which one new notes go to, track colours, the notes
//! and the selection it makes. The state lives in the document's editor
//! model (one roll per slot: the pane's and each window's); the
//! operations are `DocumentModel`'s, since they read and edit the
//! document. The shown tracks' notes are built from the document's
//! cached reads, once per snapshot version, target and shown-track list.

use std::collections::HashSet;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

use vizdaw_ffi::blocks::BlockKind;
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef};
use vizdaw_ffi::events::{EventKindRow, EventRow};
use vizdaw_ffi::selection::{SelectionRow, TickRange};
use vizdaw_ffi::snapshot::LaneRow;
use vizdaw_ffi::tracks::TrackKindRow;

use crate::arrangement::bar_at;
use crate::audition::AuditionNote;
use crate::document::DocumentModel;
use crate::editor::{DetailEditorKind, DetailSlot, EditorTarget, SlotStates, Tool};
use crate::pattern_hits::LanePatterns;
use crate::piano_roll::{AuditionRequest, Pencil};

/// A request that the roll showing `target` scroll to `tick`; a new
/// `serial` is a new request, so asking again scrolls again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PianoRollReveal {
    pub target: EditorTarget,
    pub tick: i64,
    pub serial: u64,
}

/// One shown track and its notes, in time order, with the longest
/// note's duration (the hit tests' search bound).
#[derive(Debug, Clone, PartialEq)]
pub struct LaneNotes {
    pub lane: LaneRef,
    notes: Arc<[EventRow]>,
    longest: i64,
    patterns: Arc<LanePatterns>,
}

impl LaneNotes {
    /// `notes` must be in time order (as the core gives them).
    pub fn new(lane: LaneRef, notes: Arc<[EventRow]>) -> Self {
        debug_assert!(
            notes.windows(2).all(|w| w[0].tick <= w[1].tick),
            "a track's notes must be in time order"
        );
        let longest = notes.iter().map(|n| n.duration.max(0)).max().unwrap_or(0);
        LaneNotes {
            lane,
            notes,
            longest,
            patterns: Arc::default(),
        }
    }

    /// With what the track's patterns play: shown, never among the notes.
    pub fn with_patterns(self, patterns: Arc<LanePatterns>) -> Self {
        LaneNotes { patterns, ..self }
    }

    pub fn patterns(&self) -> &LanePatterns {
        &self.patterns
    }

    pub fn notes(&self) -> &Arc<[EventRow]> {
        &self.notes
    }

    /// The longest note's duration in ticks (0 for none).
    pub fn longest(&self) -> i64 {
        self.longest
    }
}

#[derive(Clone, PartialEq)]
struct RollKey {
    version: u64,
    target: EditorTarget,
    lanes: Option<Vec<u64>>,
}

/// The roll's own state: the chosen track, the pending reveal and the
/// cached shown tracks. Not saved.
pub struct PianoRollModel {
    /// The track of the last pressed, selected or chosen note.
    pub(crate) chosen_lane: Option<LaneRef>,
    pub(crate) reveal: Option<PianoRollReveal>,
    reveal_serial: u64,
    /// The note sounding under the pointer: the one source of truth.
    pub(crate) sounding: Option<AuditionNote>,
    /// The roll's canvas has the keyboard: Delete and Forward Delete are
    /// its own (Swift `PianoRollView.keyDown`).
    focused: bool,
    /// The serial of the gesture this roll last opened: Escape and
    /// detach cancel the open gesture only while it is this one, so one
    /// slot's roll never aborts another slot's stroke.
    pub(crate) serial: Option<u64>,
    built: Mutex<Option<(RollKey, Arc<[LaneNotes]>)>>,
    builds: Mutex<u64>,
}

impl Default for PianoRollModel {
    fn default() -> Self {
        PianoRollModel {
            chosen_lane: None,
            reveal: None,
            reveal_serial: 0,
            sounding: None,
            focused: false,
            serial: None,
            built: Mutex::new(None),
            builds: Mutex::new(0),
        }
    }
}

impl Clone for PianoRollModel {
    /// The chosen track and the reveal; the cache starts empty.
    fn clone(&self) -> Self {
        PianoRollModel {
            chosen_lane: self.chosen_lane,
            reveal: self.reveal,
            reveal_serial: self.reveal_serial,
            ..PianoRollModel::default()
        }
    }
}

impl fmt::Debug for PianoRollModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PianoRollModel")
            .field("chosen_lane", &self.chosen_lane)
            .field("reveal", &self.reveal)
            .finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl PianoRollModel {
    /// The track last chosen (by a press, a selection or Insert Into).
    pub fn chosen_lane(&self) -> Option<LaneRef> {
        self.chosen_lane
    }

    /// The note sounding now, if any.
    pub fn sounding(&self) -> Option<AuditionNote> {
        self.sounding
    }

    /// The scroll the Pencil in the arrangement asked for, if any.
    pub fn reveal(&self) -> Option<PianoRollReveal> {
        self.reveal
    }

    /// How many times the shown tracks were built (the cache's tests).
    #[doc(hidden)]
    pub fn builds(&self) -> u64 {
        *lock(&self.builds)
    }
}

/// Whether a track shows when the detail names none: it has an
/// instrument, notes or regions.
fn shown_by_default(row: &LaneRow) -> bool {
    row.midi_dest.is_some()
        || row.midi_event_count > 0
        || row.midi_region_count > 0
        || row.region_count > 0
}

fn notes_of(events: &[EventRow]) -> Arc<[EventRow]> {
    events
        .iter()
        .filter(|e| e.kind == EventKindRow::Note)
        .cloned()
        .collect()
}

impl DocumentModel {
    /// The pane's piano roll (chosen track, reveal).
    pub fn piano_roll(&self) -> &PianoRollModel {
        &self.editor.rolls.pane
    }

    /// `slot`'s piano roll: the pane always answers; a window while it
    /// shows a Piano Roll (`M/DocumentModel.swift:331-341`).
    pub fn piano_roll_in(&self, slot: DetailSlot) -> Option<&PianoRollModel> {
        self.editor.rolls.get(slot)
    }

    /// `slot`'s detail while `slot` has a roll (a closed window, or one
    /// showing another editor, has none).
    fn roll_detail(&self, slot: DetailSlot) -> Option<&crate::editor::DetailState> {
        self.piano_roll_in(slot)?;
        self.detail_in(slot)
    }

    /// The pane's [`roll_lane_notes_in`](Self::roll_lane_notes_in).
    pub fn roll_lane_notes(&self) -> Arc<[LaneNotes]> {
        self.roll_lane_notes_in(DetailSlot::Pane)
    }

    /// The shown tracks with their notes, in sequence order (none with no
    /// detail open). A track target always shows its own track and the
    /// detail's extra ones; a sequence target shows exactly the detail's,
    /// else every track with an instrument, notes or regions.
    pub fn roll_lane_notes_in(&self, slot: DetailSlot) -> Arc<[LaneNotes]> {
        let (Some(d), Some(roll)) = (self.roll_detail(slot), self.piano_roll_in(slot)) else {
            return Arc::from([]);
        };
        let key = RollKey {
            version: self.snapshot().version,
            target: d.target,
            lanes: d.lanes(),
        };
        if let Some((k, built)) = &*lock(&roll.built)
            && *k == key
        {
            return built.clone();
        }
        let (built, fresh) = self.build_roll(&key);
        *lock(&roll.builds) += 1;
        // A build from a busy core's older reads is not this version's:
        // it is built again next time.
        if fresh {
            *lock(&roll.built) = Some((key, built.clone()));
        }
        built
    }

    /// The shown tracks' notes, and whether every read was fresh.
    fn build_roll(&self, key: &RollKey) -> (Arc<[LaneNotes]>, bool) {
        let seq = key.target.seq();
        let extra = key.lanes.as_deref();
        let wanted = |row: &LaneRow| match (key.target.lane(), extra) {
            (Some(lane), _) => row.id == lane || extra.is_some_and(|e| e.contains(&row.id)),
            // Named in the Tracks menu: a hidden track shows on purpose.
            (None, Some(exact)) => exact.contains(&row.id),
            (None, None) => !row.hidden && shown_by_default(row),
        };
        let rows = self.lane_rows_read(seq);
        let mut fresh = rows.fresh;
        let built = rows
            .rows
            .iter()
            .filter(|r| wanted(r))
            .map(|r| {
                let events = self.lane_events_read(seq, r.id);
                let (patterns, read) = self.lane_patterns_read(seq, r.id);
                fresh &= events.fresh && read;
                LaneNotes::new(LaneRef { seq, lane: r.id }, notes_of(&events.rows))
                    .with_patterns(patterns)
            })
            .collect();
        (built, fresh)
    }

    /// The pane's shown tracks, in sequence order.
    pub fn roll_shown_lanes(&self) -> Vec<LaneRef> {
        self.roll_shown_lanes_in(DetailSlot::Pane)
    }

    /// `slot`'s shown tracks, in sequence order.
    pub fn roll_shown_lanes_in(&self, slot: DetailSlot) -> Vec<LaneRef> {
        self.roll_lane_notes_in(slot)
            .iter()
            .map(|l| l.lane)
            .collect()
    }

    pub fn roll_is_shown(&self, lane: u64) -> bool {
        self.roll_is_shown_in(DetailSlot::Pane, lane)
    }

    pub fn roll_is_shown_in(&self, slot: DetailSlot, lane: u64) -> bool {
        self.roll_lane_notes_in(slot)
            .iter()
            .any(|l| l.lane.lane == lane)
    }

    /// The pane's [`roll_toggle_shown_in`](Self::roll_toggle_shown_in).
    pub fn roll_toggle_shown(&mut self, lane: u64) {
        self.roll_toggle_shown_in(DetailSlot::Pane, lane);
    }

    /// Shows or hides `lane` in `slot`'s roll (the "Tracks" menu); the
    /// target's own track always shows. Written to the slot's detail's
    /// `lanes`: a track target with no extras writes none.
    pub fn roll_toggle_shown_in(&mut self, slot: DetailSlot, lane: u64) {
        let Some(d) = self.roll_detail(slot) else {
            return;
        };
        let target = d.target;
        if target.lane() == Some(lane) {
            return;
        }
        let mut set: HashSet<u64> = match target.lane() {
            None => self
                .roll_shown_lanes_in(slot)
                .iter()
                .map(|l| l.lane)
                .collect(),
            Some(_) => d.lanes().unwrap_or_default().into_iter().collect(),
        };
        if !set.remove(&lane) {
            set.insert(lane);
        }
        let ordered: Vec<u64> = self
            .lane_rows(target.seq())
            .iter()
            .map(|r| r.id)
            .filter(|id| set.contains(id))
            .collect();
        let lanes = (!ordered.is_empty() || target.lane().is_none()).then_some(ordered);
        self.update_detail_in(slot, |d| d.set_lanes(lanes));
    }

    pub fn roll_edit_lane(&self) -> Option<LaneRef> {
        self.roll_edit_lane_in(DetailSlot::Pane)
    }

    /// The track the Pencil inserts into in `slot`'s roll: the chosen one
    /// while it shows, else the target's own, else the first shown.
    pub fn roll_edit_lane_in(&self, slot: DetailSlot) -> Option<LaneRef> {
        let target = self.roll_detail(slot)?.target;
        let shown = self.roll_shown_lanes_in(slot);
        if let Some(c) = self.piano_roll_in(slot)?.chosen_lane
            && shown.contains(&c)
        {
            return Some(c);
        }
        if let Some(lane) = target.lane() {
            return Some(LaneRef {
                seq: target.seq(),
                lane,
            });
        }
        shown.first().copied()
    }

    pub fn roll_set_edit_lane(&mut self, lane: LaneRef) {
        self.roll_set_edit_lane_in(DetailSlot::Pane, lane);
    }

    /// "Insert Into": new notes go to `lane` while it shows in `slot`.
    pub fn roll_set_edit_lane_in(&mut self, slot: DetailSlot, lane: LaneRef) {
        self.roll_choose(slot, lane);
    }

    /// `lane` becomes `slot`'s chosen track (nothing for a slot with no
    /// roll).
    pub(crate) fn roll_choose(&mut self, slot: DetailSlot, lane: LaneRef) {
        if let Some(r) = self.editor.rolls.get_mut(slot) {
            r.chosen_lane = Some(lane);
        }
    }

    /// The track's colour index: its position in its sequence (0 when
    /// missing). The palette cycles every 8.
    pub fn roll_color_index(&self, key: LaneRef) -> usize {
        self.lane_rows(key.seq)
            .iter()
            .position(|r| r.id == key.lane)
            .unwrap_or(0)
    }

    pub fn roll_row(&self, key: LaneRef) -> Option<LaneRow> {
        self.lane_rows(key.seq)
            .iter()
            .find(|r| r.id == key.lane)
            .cloned()
    }

    pub fn roll_notes(&self, key: LaneRef) -> Arc<[EventRow]> {
        self.roll_notes_in(DetailSlot::Pane, key)
    }

    /// The track's notes, in time order (`slot`'s cached ones when it
    /// shows the track).
    pub fn roll_notes_in(&self, slot: DetailSlot, key: LaneRef) -> Arc<[EventRow]> {
        if let Some(l) = self.roll_lane_notes_in(slot).iter().find(|l| l.lane == key) {
            return l.notes.clone();
        }
        notes_of(&self.lane_events(key.seq, key.lane))
    }

    pub fn roll_focus_range(&self) -> Option<TickRange> {
        self.roll_focus_range_in(DetailSlot::Pane)
    }

    /// A block target's range, or a region's current window (at least
    /// one tick).
    pub fn roll_focus_range_in(&self, slot: DetailSlot) -> Option<TickRange> {
        let target = self.roll_detail(slot)?.target;
        self.target_ticks(&target)
    }

    /// Where a note sounds: its own destination, else its track's.
    pub fn roll_dest(&self, note: &EventRow, key: LaneRef) -> Option<u64> {
        note.dest
            .or_else(|| self.roll_row(key).and_then(|r| r.midi_dest))
    }

    pub fn roll_sound(&mut self, pitch: u8, velocity: u16, dest: Option<u64>) {
        self.roll_sound_in(DetailSlot::Pane, pitch, velocity, dest);
    }

    /// Sounds `pitch` in `slot`'s roll (ending its previous note); no
    /// destination is silence only. The same note again does nothing, as
    /// does a slot with no roll.
    pub fn roll_sound_in(&mut self, slot: DetailSlot, pitch: u8, velocity: u16, dest: Option<u64>) {
        let Some(roll) = self.piano_roll_in(slot) else {
            return;
        };
        let next = dest.map(|dest| AuditionNote { dest, pitch });
        if next == roll.sounding {
            return;
        }
        self.roll_silence_in(slot);
        let Some(next) = next else {
            return;
        };
        self.audition_on(next, velocity);
        if let Some(r) = self.editor.rolls.get_mut(slot) {
            r.sounding = Some(next);
        }
    }

    pub fn roll_silence(&mut self) {
        self.roll_silence_in(DetailSlot::Pane);
    }

    /// Ends `slot`'s sounding note, if any.
    pub fn roll_silence_in(&mut self, slot: DetailSlot) {
        let held = self
            .editor
            .rolls
            .get_mut(slot)
            .and_then(|r| r.sounding.take());
        if let Some(s) = held {
            self.audition_off(s);
        }
    }

    pub fn roll_key_sound(&mut self, pitch: u8) {
        self.roll_key_sound_in(DetailSlot::Pane, pitch);
    }

    /// The keyboard strip: a press on `pitch`'s key sounds it at the
    /// Pencil's velocity through the edit track's destination (silence
    /// with no edit track or no destination).
    pub fn roll_key_sound_in(&mut self, slot: DetailSlot, pitch: u8) {
        let dest = self
            .roll_edit_lane_in(slot)
            .and_then(|l| self.roll_row(l))
            .and_then(|r| r.midi_dest);
        self.roll_sound_in(slot, pitch, Pencil::VELOCITY, dest);
    }

    pub fn roll_key_release(&mut self) {
        self.roll_silence_in(DetailSlot::Pane);
    }

    /// The key is released (or the window left).
    pub fn roll_key_release_in(&mut self, slot: DetailSlot) {
        self.roll_silence_in(slot);
    }

    pub fn roll_audition(&mut self, requests: &[AuditionRequest]) {
        self.roll_audition_in(DetailSlot::Pane, requests);
    }

    /// Acts on what `slot`'s canvas asked of the audition, in order.
    pub fn roll_audition_in(&mut self, slot: DetailSlot, requests: &[AuditionRequest]) {
        for r in requests {
            match *r {
                AuditionRequest::Sound {
                    pitch,
                    velocity,
                    dest,
                } => self.roll_sound_in(slot, pitch, velocity, dest),
                AuditionRequest::Silence => self.roll_silence_in(slot),
            }
        }
    }

    /// A slot's roll goes when its window closes or stops showing a Piano
    /// Roll, silencing its held note; a window that starts showing one
    /// gets a fresh roll (`M/DocumentModel.swift:343-346`). The pane's
    /// roll always stays.
    pub(crate) fn roll_slots_changed(&mut self, _before: &SlotStates) {
        let showing: HashSet<crate::editor::TornId> = self
            .editor_windows()
            .iter()
            .filter(|w| w.detail.kind == DetailEditorKind::PianoRoll)
            .map(|w| w.id)
            .collect();
        for id in self.editor.rolls.window_ids() {
            if !showing.contains(&id) {
                // Its drag goes with it, with no undo step (Review Focus
                // 1): once its model is gone nothing could cancel it.
                if self.roll_owns_gesture(DetailSlot::Window(id)) {
                    self.cancel_gesture();
                }
                self.roll_silence_in(DetailSlot::Window(id));
                self.editor.rolls.remove(id);
                self.waves.drop_roll(DetailSlot::Window(id));
            }
        }
        for id in showing {
            self.editor.rolls.ensure(id);
        }
    }

    pub fn roll_select(&mut self, notes: &[(LaneRef, u64)], adding: bool) {
        self.roll_select_in(DetailSlot::Pane, notes, adding);
    }

    /// Selects `notes` (with their tracks; no time range); `adding` keeps
    /// the selection. The last note's track becomes `slot`'s chosen one.
    pub fn roll_select_in(&mut self, slot: DetailSlot, notes: &[(LaneRef, u64)], adding: bool) {
        let mut s = if adding {
            self.selection().clone()
        } else {
            SelectionRow {
                time_range: None,
                lanes: vec![],
                events: vec![],
            }
        };
        for (lane, id) in notes {
            if !s.events.contains(id) {
                s.events.push(*id);
            }
            if !s.lanes.contains(lane) {
                s.lanes.push(*lane);
            }
        }
        self.set_selection(s);
        if let Some((lane, _)) = notes.last() {
            self.roll_choose(slot, *lane);
        }
    }

    pub fn roll_toggle(&mut self, id: u64, lane: LaneRef) {
        self.roll_toggle_in(DetailSlot::Pane, id, lane);
    }

    /// Shift-click: adds note `id` (with its track, which becomes `slot`'s
    /// chosen one) or removes it (its track stays selected).
    pub fn roll_toggle_in(&mut self, slot: DetailSlot, id: u64, lane: LaneRef) {
        let mut s = self.selection().clone();
        match s.events.iter().position(|e| *e == id) {
            Some(i) => {
                s.events.remove(i);
            }
            None => {
                s.events.push(id);
                if !s.lanes.contains(&lane) {
                    s.lanes.push(lane);
                }
                self.roll_choose(slot, lane);
            }
        }
        self.set_selection(s);
    }

    pub fn roll_focused(&self) -> bool {
        self.roll_focused_in(DetailSlot::Pane)
    }

    /// `slot`'s roll canvas has the keyboard (Delete and Forward Delete
    /// delete its notes, before the key bindings).
    pub fn roll_focused_in(&self, slot: DetailSlot) -> bool {
        self.piano_roll_in(slot).is_some_and(|r| r.focused)
    }

    pub fn set_roll_focused(&mut self, focused: bool) {
        self.set_roll_focused_in(DetailSlot::Pane, focused);
    }

    pub fn set_roll_focused_in(&mut self, slot: DetailSlot, focused: bool) {
        if let Some(r) = self.editor.rolls.get_mut(slot) {
            r.focused = focused;
        }
    }

    pub fn roll_delete_selected(&mut self) -> bool {
        self.roll_delete_selected_in(DetailSlot::Pane)
    }

    /// Delete: the selected notes of `slot`'s shown tracks, as one
    /// "Delete Events" step; nothing selected there sends nothing.
    /// Whether an edit applied.
    pub fn roll_delete_selected_in(&mut self, slot: DetailSlot) -> bool {
        let shown: HashSet<u64> = self
            .roll_lane_notes_in(slot)
            .iter()
            .flat_map(|l| l.notes.iter().map(|n| n.id))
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

    /// Select All in `slot`'s Piano Roll: every note of its shown tracks
    /// in its scope (a block's or a region's ticks) that no region hides.
    /// Whether there was anything to select.
    pub fn roll_select_all_in(&mut self, slot: DetailSlot) -> bool {
        let mut s = SelectionRow {
            time_range: None,
            lanes: vec![],
            events: vec![],
        };
        let scope = self.roll_focus_range_in(slot);
        let inside = |tick: i64| scope.is_none_or(|r| r.start <= tick && tick < r.end);
        for l in self.roll_lane_notes_in(slot).iter() {
            let before = s.events.len();
            s.events.extend(
                l.notes
                    .iter()
                    .filter(|n| !n.hidden && inside(n.tick))
                    .map(|n| n.id),
            );
            if s.events.len() > before {
                s.lanes.push(l.lane);
            }
        }
        if s.events.is_empty() {
            return false;
        }
        self.set_selection(s);
        true
    }

    /// A Pencil click in the arrangement on track `lane` of `seq` at
    /// `tick`: a MIDI or instrument track is selected and its piano roll
    /// opens with the Pencil, asked to show the clicked bar, scoped to the
    /// MIDI region under the click (made there on empty space), else to
    /// the track. An audio or unknown track changes nothing. Whether it
    /// opened.
    pub fn pencil_opens_piano_roll(&mut self, seq: u64, lane: u64, tick: i64) -> bool {
        let rows = self.lane_rows(seq);
        let Some(row) = rows.iter().find(|r| r.id == lane) else {
            return false;
        };
        if row.kind == TrackKindRow::Audio {
            return false;
        }
        let meter = self
            .sequence_info(seq)
            .map(|i| i.meter.clone())
            .unwrap_or_default();
        let bar = bar_at(tick.max(0), &meter);
        let start = bar.start;
        // Empty space gets a one-bar region named after the track, as one
        // undo step; a click on a region only opens the roll. The roll
        // opens on the region (Task 14), else on the track: a refused
        // region (said in plain words) still opens it (ruling R-T14a).
        // Of overlapping regions, the one starting latest (as drawing's).
        let at = tick.max(0);
        let before = self.blocks(lane);
        let covered = before.iter().any(|b| b.start <= at && at < b.end);
        let region = if covered {
            before
                .iter()
                .filter(|b| b.kind == BlockKind::MidiRegion && b.start <= at && at < b.end)
                .max_by_key(|b| b.start)
                .and_then(|b| b.region)
        } else if self.insert_empty_region(seq, lane, start, bar.length, &row.name) {
            let old: HashSet<u64> = before.iter().filter_map(|b| b.region).collect();
            self.blocks(lane)
                .iter()
                .filter(|b| b.kind == BlockKind::MidiRegion)
                .filter_map(|b| b.region)
                .find(|r| !old.contains(r))
        } else {
            None
        };
        self.set_tool(Tool::Pencil);
        self.set_selection(SelectionRow {
            time_range: None,
            lanes: vec![LaneRef { seq, lane }],
            events: vec![],
        });
        let target = match region {
            Some(region) => EditorTarget::Region { seq, lane, region },
            None => EditorTarget::Lane { seq, lane },
        };
        self.open_detail(target, Some(DetailEditorKind::PianoRoll));
        let roll = &mut self.editor.rolls.pane;
        roll.reveal_serial += 1;
        roll.reveal = Some(PianoRollReveal {
            target,
            tick: start,
            serial: roll.reveal_serial,
        });
        true
    }
}
