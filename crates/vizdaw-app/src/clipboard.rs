//! Cut, Copy, Paste, Duplicate and Select All for the song's events: notes
//! and other MIDI events, automation points, and MIDI and audio regions.
//!
//! They act on the selected events and never on a shaded time range. The
//! pane that has the keys ([`EditPane`]) says which track Paste puts them
//! on and what Select All selects. The clipboard is the app's: every open
//! song shares it. Text fields keep the system's own.

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use core_control::ControlError;
use core_control::registry::ArgValue;
use core_model::command::NOTES_HIDDEN;
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef, PasteTrackRow};
use vizdaw_ffi::events::{AutomationTargetRow, EventKindRow, EventRow};
use vizdaw_ffi::pattern::PatternRow;
use vizdaw_ffi::selection::SelectionRow;

use crate::commands::{Ran, check_names, failed, ran, unavailable};
use crate::document::DocumentModel;
use crate::editor::{DetailEditorKind, DetailSlot, GESTURE_OPEN};
use crate::position::Bbu;
use crate::strip_chart::ChartSlot;

pub const CUT: &str = "edit.cut";
pub const COPY: &str = "edit.copy";
pub const PASTE: &str = "edit.paste";
pub const DUPLICATE: &str = "edit.duplicate";
pub const REPEAT: &str = "edit.repeat";
pub const SELECT_ALL: &str = "edit.select_all";
/// The commands [`run`] handles, in menu order.
pub const CLIPBOARD_COMMANDS: &[&str] = &[CUT, COPY, PASTE, DUPLICATE, REPEAT, SELECT_ALL];

/// The status with nothing selected.
pub const NOTHING_SELECTED: &str = "Select notes, points or regions first.";
/// The dialog Repeat asks how many copies with, and its sheet's title.
pub const REPEAT_DIALOG: &str = "Repeat";
/// The most copies one Repeat makes.
pub const MAX_REPEATS: i64 = 99;
/// The refusal of a count that is no number from 1 to [`MAX_REPEATS`].
pub const BAD_COUNT: &str = "Repeat takes a whole number of copies from 1 to 99.";
/// The status of a Paste with an empty clipboard.
pub const EMPTY: &str = "There is nothing to paste: copy something first.";
/// The status of a Paste with no track to put it on.
pub const NO_TRACK: &str = "Select a track to paste onto.";
/// The status of a Paste of several tracks too near the last one.
pub const TOO_FEW_TRACKS: &str = "There are not enough tracks below the selected one.";
/// The status of a Paste of what belongs to the song it came from.
pub const OTHER_SONG: &str =
    "Audio regions, sequence blocks and automation can be pasted only into their own song.";
/// What a Paste adds to its status when rows of a pattern lost an
/// instrument of the song they came from.
pub const ROWS_ON_TRACK: &str = "Rows with an instrument of their own now play on the track.";
/// The status of a Paste of a pattern with two rows that would become one.
pub const ROWS_CLASH: &str = "Two rows of a pattern play the same note on different instruments, \
     and on this track they would be one. Change one row's note, or convert the pattern to notes, \
     then copy it again.";
/// The status of a Select All that found nothing.
pub const NOTHING_HERE: &str = "There is nothing to select here.";

/// The pane that has the keys: what Paste and Select All act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EditPane {
    /// The arrange window (and the track headers).
    #[default]
    Arrange,
    /// The editor of the bottom pane or of an editor window.
    Detail(DetailSlot),
    /// The Controllers pane's Strip Chart.
    Controllers,
    /// The Audio Editor.
    Audio,
}

/// What Copy took from one track.
#[derive(Debug, Clone, PartialEq)]
struct ClipTrack {
    lane: LaneRef,
    /// How many tracks below the first copied one it was.
    below: usize,
    /// Its events, with their IDs and owners.
    rows: Vec<EventRow>,
}

/// Copied events.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// The song they came from.
    home: u64,
    tracks: Vec<ClipTrack>,
    /// The first event's tick.
    start: i64,
    /// How far Duplicate moves them.
    span: i64,
}

impl Clip {
    /// Whether it holds what only its own song knows: media, sequences or
    /// automation targets.
    fn needs_home(&self) -> bool {
        self.rows().any(|r| {
            matches!(
                r.kind,
                EventKindRow::AudioRegion | EventKindRow::Reference | EventKindRow::Automation
            )
        })
    }

    /// Its patterns.
    fn patterns(&self) -> impl Iterator<Item = &PatternRow> {
        self.rows().filter_map(|r| r.pattern.as_ref())
    }

    /// The one value its automation points are of, when it holds only
    /// those, from one track.
    fn one_value(&self) -> Option<AutomationTargetRow> {
        let [track] = self.tracks.as_slice() else {
            return None;
        };
        let of = |r: &EventRow| r.automation.map(|a| a.target);
        let first = track.rows.first().and_then(of)?;
        track
            .rows
            .iter()
            .all(|r| r.kind == EventKindRow::Automation && of(r) == Some(first))
            .then_some(first)
    }

    fn rows(&self) -> impl Iterator<Item = &EventRow> {
        self.tracks.iter().flat_map(|t| &t.rows)
    }
}

/// The app's clipboard: each document holds the same one.
#[derive(Debug, Clone, Default)]
pub struct Clipboard(Arc<Mutex<Option<Arc<Clip>>>>);

impl Clipboard {
    fn get(&self) -> Option<Arc<Clip>> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set(&self, clip: Clip) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(clip));
    }

    pub fn is_empty(&self) -> bool {
        self.get().is_none()
    }
}

/// A song's own number, never used again (an ID in a clip from a closed
/// song must not name something in another).
pub(crate) fn new_home() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl DocumentModel {
    /// The pane that has the keys.
    pub fn edit_pane(&self) -> EditPane {
        self.edit_pane
    }

    /// `pane` took the keys.
    pub fn set_edit_pane(&mut self, pane: EditPane) {
        self.edit_pane = pane;
        if let EditPane::Detail(slot) = pane {
            self.step_editor_used(slot);
        }
    }

    /// A Step Editor has the keys.
    pub(crate) fn step_editor_has_keys(&self) -> bool {
        matches!(self.edit_pane, EditPane::Detail(slot) if self.step_showing_in(slot))
    }

    /// Whether Paste has something to paste.
    pub fn can_paste(&self) -> bool {
        !self.clipboard.is_empty()
    }

    /// The selected events as a clip: a selected region brings the events
    /// it owns, hidden ones too; a hidden one selected by itself stays out.
    /// Why there is none, otherwise; also with the keys in a Step Editor,
    /// which selects steps.
    fn selected_clip(&self) -> Result<Clip, &'static str> {
        if self.step_editor_has_keys() {
            return Err(NOTHING_SELECTED);
        }
        let selection = self.acted_selection();
        let mut hidden = false;
        let chosen: HashSet<u64> = selection.events.iter().copied().collect();
        // The events are on one sequence: a selected track's, or the shown
        // one.
        let mut seqs: Vec<u64> = selection.lanes.iter().map(|l| l.seq).collect();
        seqs.extend(self.selected_seq());
        seqs.dedup();
        for seq in seqs {
            let mut tracks: Vec<ClipTrack> = Vec::new();
            let mut first = None;
            for (index, lane) in self.lanes_in_sight(seq).iter().enumerate() {
                let rows: Vec<EventRow> = self
                    .lane_events(seq, lane.id)
                    .iter()
                    .filter(|r| {
                        if r.region.is_some_and(|o| chosen.contains(&o)) {
                            return true;
                        }
                        let picked = chosen.contains(&r.id);
                        hidden |= picked && r.hidden;
                        picked && !r.hidden
                    })
                    .cloned()
                    .collect();
                if rows.is_empty() {
                    continue;
                }
                let first = *first.get_or_insert(index);
                tracks.push(ClipTrack {
                    lane: LaneRef { seq, lane: lane.id },
                    below: index - first,
                    rows,
                });
            }
            if !tracks.is_empty() {
                return Ok(self.clip_of(tracks));
            }
        }
        Err(if hidden {
            NOTES_HIDDEN
        } else {
            NOTHING_SELECTED
        })
    }

    fn clip_of(&self, tracks: Vec<ClipTrack>) -> Clip {
        // What a pasted region owns moves with it: only what stands by
        // itself says where the clip starts and ends.
        let mut start = i64::MAX;
        let mut end = i64::MIN;
        let mut whole = false;
        for t in &tracks {
            let keys: HashSet<u64> = t.rows.iter().map(|r| r.id).collect();
            for r in &t.rows {
                if r.region.is_some_and(|o| keys.contains(&o)) {
                    continue;
                }
                whole |= matches!(
                    r.kind,
                    EventKindRow::MidiRegion | EventKindRow::AudioRegion | EventKindRow::Reference
                );
                start = start.min(r.tick);
                end = end.max(self.end_of(t.lane, r));
            }
        }
        let length = (end - start).max(1);
        // Notes rarely fill their last beat: whole beats keep the copy in
        // time.
        let beat = core_model::time::PPQ;
        let span = if whole {
            length
        } else {
            (length + beat - 1) / beat * beat
        };
        Clip {
            home: self.clip_home,
            tracks,
            start,
            span,
        }
    }

    /// Where `row` ends, in ticks.
    fn end_of(&self, lane: LaneRef, row: &EventRow) -> i64 {
        let block = matches!(
            row.kind,
            EventKindRow::AudioRegion | EventKindRow::Reference
        );
        if block
            && self.selected_seq() == Some(lane.seq)
            && let Some(b) = self
                .blocks(lane.lane)
                .iter()
                .find(|b| b.events.contains(&row.id))
        {
            return b.end;
        }
        row.tick + row.duration.max(0)
    }

    /// Edit > Copy: the selected events. Whether there were any.
    pub fn copy_selection(&mut self) -> bool {
        match self.selected_clip() {
            Ok(clip) => {
                self.clipboard.set(clip);
                true
            }
            Err(why) => self.no_selection(why),
        }
    }

    /// Edit > Cut: Copy, then the events go, as one undo step.
    pub fn cut_selection(&mut self) -> bool {
        let clip = match self.selected_clip() {
            Ok(clip) => clip,
            Err(why) => return self.no_selection(why),
        };
        let events = clip.rows().map(|r| r.id).collect();
        let cut = EditCommand::Event {
            edit: EventEdit::Delete { events },
        };
        // The clipboard changes only when the events went.
        if !self.change(|s| s.edit_all("Cut", vec![cut])) {
            return false;
        }
        self.clipboard.set(clip);
        true
    }

    /// Edit > Duplicate: a copy of the selected events right after them,
    /// on their own tracks. The clipboard stays as it is.
    pub fn duplicate_selection(&mut self) -> bool {
        let clip = match self.selected_clip() {
            Ok(clip) => clip,
            Err(why) => return self.no_selection(why),
        };
        let lanes: Vec<LaneRef> = clip.tracks.iter().map(|t| t.lane).collect();
        self.put(&clip, &lanes, &[clip.span], "Duplicate")
    }

    /// Edit > Repeat: `count` copies of the selected events, one after
    /// another right after them, on their own tracks, as one undo step.
    /// The last copy is selected, so another Repeat goes on from it; the
    /// clipboard stays as it is.
    pub fn repeat_selection(&mut self, count: i64) -> bool {
        if !(1..=MAX_REPEATS).contains(&count) {
            return self.no_clip(BAD_COUNT);
        }
        let clip = match self.selected_clip() {
            Ok(clip) => clip,
            Err(why) => return self.no_selection(why),
        };
        let lanes: Vec<LaneRef> = clip.tracks.iter().map(|t| t.lane).collect();
        let deltas: Vec<i64> = (1..=count).map(|n| clip.span.saturating_mul(n)).collect();
        self.put(&clip, &lanes, &deltas, "Repeat")
    }

    /// Edit > Paste: the clip's first event lands on the playhead, on the
    /// track the pane with the keys edits (in the arrange window the
    /// selected one); more tracks go below it, as far apart as they were,
    /// or, in an editor, back on their own tracks.
    /// Points of one value go into the arrange lane last worked in, as
    /// points of the value it shows, at the same height.
    /// What was pasted is selected.
    pub fn paste_clip(&mut self) -> bool {
        let Some(clip) = self.clipboard.get() else {
            return self.no_clip(EMPTY);
        };
        let used = self
            .used_lane()
            .filter(|_| self.edit_pane == EditPane::Arrange && clip.one_value().is_some());
        // Its points become this song's, whichever song they came from.
        let clip = match used {
            Some(u) => {
                let mut c = Clip::clone(&clip);
                for r in c.tracks.iter_mut().flat_map(|t| &mut t.rows) {
                    *r = self.point_for(r, u.target);
                }
                Arc::new(c)
            }
            None => clip,
        };
        if used.is_none() && clip.home != self.clip_home && clip.needs_home() {
            return self.no_clip(OTHER_SONG);
        }
        let away = clip.home != self.clip_home;
        if away && clip.patterns().any(clashes) {
            return self.no_clip(ROWS_CLASH);
        }
        let lost = away
            && clip
                .patterns()
                .any(|p| p.rows.iter().any(|r| r.dest.is_some()));
        let first = match used {
            Some(u) => Some(LaneRef {
                seq: u.seq,
                lane: u.lane,
            }),
            None => self.paste_lane(&clip),
        };
        let Some(first) = first else {
            return self.no_clip(NO_TRACK);
        };
        let rows = self.lanes_in_sight(first.seq);
        let Some(base) = rows.iter().position(|l| l.id == first.lane) else {
            return self.no_clip(NO_TRACK);
        };
        // An editor of several tracks puts each one's events back on it.
        let own = self.edit_pane != EditPane::Arrange
            && clip.tracks.len() > 1
            && clip.home == self.clip_home
            && clip
                .tracks
                .iter()
                .all(|t| t.lane.seq == first.seq && rows.iter().any(|l| l.id == t.lane.lane));
        let lanes: Option<Vec<LaneRef>> = clip
            .tracks
            .iter()
            .map(|t| {
                if own {
                    return Some(t.lane);
                }
                rows.get(base + t.below).map(|l| LaneRef {
                    seq: first.seq,
                    lane: l.id,
                })
            })
            .collect();
        let Some(lanes) = lanes else {
            return self.no_clip(TOO_FEW_TRACKS);
        };
        let _ = self.poll_transport();
        let t = self.last_transport();
        let at = if t.seq == Some(first.seq) { t.tick } else { 0 };
        if !self.put(&clip, &lanes, &[at - clip.start], "Paste") {
            return false;
        }
        self.pasted_at = Some(at);
        // It may land outside what an editor shows: say where it went.
        let meter = self
            .sequence_info(first.seq)
            .map(|i| i.meter.clone())
            .unwrap_or_default();
        let at = Bbu::of(at, &meter).text();
        match used {
            Some(u) => {
                let value = self.automation_targets().names.title(&u.target);
                self.say(format!("Pasted at {at} into {value}."));
            }
            None if lost => self.say(format!("Pasted at {at}. {ROWS_ON_TRACK}")),
            None => self.say(format!("Pasted at {at}.")),
        }
        true
    }

    /// Where the last Paste landed, for the pane it was made in to
    /// scroll there.
    pub fn pasted_at(&self) -> Option<i64> {
        self.pasted_at
    }

    /// The pitches of the notes a Paste puts down, for the Piano Roll to
    /// scroll to.
    pub fn clip_pitches(&self) -> Vec<u8> {
        self.clipboard.get().map_or_else(Vec::new, |c| {
            c.rows()
                .filter(|r| r.kind == EventKindRow::Note)
                .map(|r| r.pitch)
                .collect()
        })
    }

    /// The track Paste starts on.
    fn paste_lane(&self, clip: &Clip) -> Option<LaneRef> {
        let edited = match self.edit_pane {
            EditPane::Arrange => None,
            EditPane::Audio => self.edited_region().map(|r| LaneRef {
                seq: r.lane.0,
                lane: r.lane.1,
            }),
            EditPane::Controllers => self.chart_lane(ChartSlot::Controllers),
            EditPane::Detail(slot) => {
                let detail = self.detail_in(slot)?;
                let whole = || {
                    let seq = detail.target.seq();
                    match detail.target.lane() {
                        Some(lane) => Some(LaneRef { seq, lane }),
                        None => self
                            .acted_selection()
                            .lanes
                            .iter()
                            .find(|l| l.seq == seq)
                            .copied(),
                    }
                };
                match detail.kind {
                    DetailEditorKind::PianoRoll => self.roll_edit_lane_in(slot),
                    DetailEditorKind::StripChart => self.chart_lane(slot.into()),
                    DetailEditorKind::List | DetailEditorKind::StepEditor => whole(),
                    DetailEditorKind::DrumGrid => whole().or_else(|| {
                        let lane = self.drum_lanes_in(slot).first()?.lane;
                        Some(LaneRef {
                            seq: detail.target.seq(),
                            lane,
                        })
                    }),
                }
            }
        };
        let seq = self.selected_seq();
        edited
            .or_else(|| {
                Some(LaneRef {
                    seq: seq?,
                    lane: self.selected_lane()?,
                })
            })
            // With no track selected, back where it came from.
            .or_else(|| {
                clip.tracks
                    .first()
                    .map(|t| t.lane)
                    .filter(|l| clip.home == self.clip_home && Some(l.seq) == seq)
            })
    }

    fn chart_lane(&self, slot: ChartSlot) -> Option<LaneRef> {
        self.strip_lane(slot)
            .map(|(seq, lane)| LaneRef { seq, lane })
    }

    /// Puts `clip` on `lanes` (one per track of the clip), once moved by
    /// each of `deltas`, as one step named `label`.
    fn put(&mut self, clip: &Clip, lanes: &[LaneRef], deltas: &[i64], label: &str) -> bool {
        let Some(seq) = lanes.first().map(|l| l.seq) else {
            return false;
        };
        let home = clip.home == self.clip_home;
        // A paste each: the copies of a region share its ID in the rows.
        let pastes = deltas
            .iter()
            .map(|d| paste_at(clip, lanes, seq, *d, home))
            .collect();
        self.change(|s| s.edit_all(label, pastes))
    }

    /// Edit > Select All in the pane that has the keys. Whether there was
    /// anything to select.
    pub fn select_all_in_pane(&mut self) -> bool {
        let found = match self.edit_pane {
            EditPane::Arrange => self.lane_select_all() || self.arrangement_select_all(),
            EditPane::Audio => self.audio_select_all(),
            EditPane::Controllers => self.strip_select_all(ChartSlot::Controllers),
            EditPane::Detail(slot) => match self.detail_in(slot).map(|d| d.kind) {
                Some(DetailEditorKind::PianoRoll) => self.roll_select_all_in(slot),
                Some(DetailEditorKind::StripChart) => self.strip_select_all(slot.into()),
                Some(DetailEditorKind::DrumGrid) => self.drum_select_all_in(slot),
                // Steps are not events: there is nothing to select.
                Some(DetailEditorKind::StepEditor) => false,
                Some(DetailEditorKind::List) => {
                    let ids: Vec<String> = self
                        .list_rows_in(slot)
                        .iter()
                        .filter(|r| !r.hidden())
                        .map(|r| r.id().to_owned())
                        .collect();
                    self.list_select_in(slot, &ids);
                    !ids.is_empty()
                }
                None => self.arrangement_select_all(),
            },
        };
        found || self.no_clip(NOTHING_HERE)
    }

    /// Every event the rows of `slot`'s chart show that no region hides.
    fn strip_select_all(&mut self, slot: ChartSlot) -> bool {
        let Some(lane) = self.chart_lane(slot) else {
            return false;
        };
        let mut events: Vec<u64> = Vec::new();
        for row in self.strip_rows(slot) {
            events.extend(self.strip_values(slot, row).iter().filter_map(|v| v.id));
        }
        events.sort_unstable();
        events.dedup();
        let rows = self.lane_events(lane.seq, lane.lane);
        let hidden: HashSet<u64> = rows.iter().filter(|r| r.hidden).map(|r| r.id).collect();
        events.retain(|id| !hidden.contains(id));
        if events.is_empty() {
            return false;
        }
        self.set_selection(SelectionRow {
            time_range: None,
            lanes: vec![lane],
            events,
        });
        true
    }

    /// Nothing to copy: `why`, or only what is on hidden tracks is
    /// selected.
    fn no_selection(&mut self, why: &str) -> bool {
        if self.selection().events.is_empty() || !self.acted_selection().events.is_empty() {
            return self.no_clip(why);
        }
        self.say_left_out();
        false
    }

    fn no_clip(&mut self, why: &str) -> bool {
        self.say(why.to_owned());
        false
    }
}

/// The paste of `clip` on `lanes` of sequence `seq`, moved by `delta`;
/// `home`: into the song it came from.
fn paste_at(clip: &Clip, lanes: &[LaneRef], seq: u64, delta: i64, home: bool) -> EditCommand {
    let mut tracks: BTreeMap<u64, Vec<EventRow>> = BTreeMap::new();
    for (t, lane) in clip.tracks.iter().zip(lanes) {
        tracks
            .entry(lane.lane)
            .or_default()
            .extend(t.rows.iter().map(|r| EventRow {
                tick: r.tick.saturating_add(delta),
                // Another song's destinations are not this one's.
                dest: r.dest.filter(|_| home),
                pattern: match &r.pattern {
                    Some(p) if !home => Some(on_track(p)),
                    p => p.clone(),
                },
                ..r.clone()
            }));
    }
    let tracks = tracks
        .into_iter()
        .map(|(lane, events)| PasteTrackRow { lane, events })
        .collect();
    EditCommand::Event {
        edit: EventEdit::Paste { seq, tracks },
    }
}

/// `p` with every row on its track's instrument.
fn on_track(p: &PatternRow) -> PatternRow {
    let mut p = p.clone();
    for row in &mut p.rows {
        row.dest = None;
    }
    p
}

/// Whether two rows of `p` differ only in where they play.
fn clashes(p: &PatternRow) -> bool {
    let mut notes = HashSet::new();
    p.rows.iter().any(|r| !notes.insert(r.note))
}

/// The Repeat sheet's typed count; `None` for anything but a whole number
/// from 1 to [`MAX_REPEATS`].
pub fn parse_count(text: &str) -> Option<i64> {
    let count = text.trim().parse().ok()?;
    (1..=MAX_REPEATS).contains(&count).then_some(count)
}

/// Whether `id` can run now.
pub fn enabled(id: &str, doc: &DocumentModel) -> bool {
    if doc.selected_seq().is_none() || doc.gesture_open() {
        return false;
    }
    match id {
        PASTE => doc.can_paste(),
        SELECT_ALL => true,
        _ => !doc.acted_selection().events.is_empty(),
    }
}

/// Runs one of [`CLIPBOARD_COMMANDS`] for the menu, a key or the channel;
/// a refusal is in plain words (the status line says them too).
pub fn run(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    check_names(id, args)?;
    if doc.gesture_open() {
        return Err(unavailable(GESTURE_OPEN));
    }
    let done = match id {
        CUT => doc.cut_selection(),
        COPY => doc.copy_selection(),
        PASTE => doc.paste_clip(),
        DUPLICATE => doc.duplicate_selection(),
        REPEAT => {
            if doc.acted_selection().events.is_empty() {
                doc.no_selection(NOTHING_SELECTED);
                return Err(refused(doc));
            }
            let Some((_, ArgValue::Int(count))) = args.iter().find(|(n, _)| n == "count") else {
                return Err(ControlError::dialog(REPEAT_DIALOG, &["count"]));
            };
            doc.repeat_selection(*count)
        }
        _ => doc.select_all_in_pane(),
    };
    if done {
        return Ok(ran(doc));
    }
    Err(refused(doc))
}

/// The status line's words as the refusal.
fn refused(doc: &DocumentModel) -> ControlError {
    failed(doc.status().unwrap_or(NOTHING_SELECTED).to_owned())
}
