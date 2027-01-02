//! Hidden tracks: they leave the arrangement but still play. What acts on
//! "every track" or on a row goes by [`DocumentModel::visible_lanes`];
//! [`DocumentModel::lanes`] stays complete, for looking a track up by ID.
//!
//! A hidden track is deselected the moment it hides. An editor open on it
//! keeps working and may select its events again; an edit made anywhere
//! else leaves those alone ([`DocumentModel::acted_selection`]).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Deref;
use std::sync::{Arc, Mutex};

use vizdaw_ffi::edit::{EditCommand, LaneRef, ViewFilterRow};
use vizdaw_ffi::events::EventRow;
use vizdaw_ffi::mixer::StripRow;
use vizdaw_ffi::selection::SelectionRow;
use vizdaw_ffi::snapshot::LaneRow;
use vizdaw_ffi::tracks::TrackKindRow;

use crate::arrangement::{ArrangementHit, MachineEvent};
use crate::clipboard::EditPane;
use crate::document::DocumentModel;
use crate::editor::{DetailEditorKind, DetailSlot};
use crate::list::ListRow;
use crate::strip_chart::ChartSlot;
use crate::view::StripFocus;

/// What an edit says whose track hid while it was being made.
pub const NOT_CHANGED: &str = "Not changed: its track is hidden.";

/// "3 hidden tracks left out": what an action over every track says.
pub fn left_out_text(count: usize) -> String {
    match count {
        1 => "1 hidden track left out".to_owned(),
        n => format!("{n} hidden tracks left out"),
    }
}

/// "3 hidden, 1 soloed" for the hidden tracks `rows`; `None` for none.
pub fn count_text(rows: &[HiddenTrack]) -> Option<String> {
    let count = rows.len();
    match rows.iter().filter(|r| r.solo).count() {
        _ if count == 0 => None,
        0 => Some(format!("{count} hidden")),
        n => Some(format!("{count} hidden, {n} soloed")),
    }
}

/// A hidden track, as the list of them shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddenTrack {
    pub seq: u64,
    pub lane: u64,
    pub name: String,
    pub kind: TrackKindRow,
    /// It silences others, by its own solo or its channel's (one of its
    /// instrument's extra outputs' too).
    pub solo: bool,
    /// It is silent, by its own mute or its channel's.
    pub mute: bool,
    pub locked: bool,
}

impl HiddenTrack {
    /// "Guitar DI, soloed, muted, locked": its row for a screen reader.
    pub fn label(&self) -> String {
        let states = [
            (self.solo, "soloed"),
            (self.mute, "muted"),
            (self.locked, "locked"),
        ];
        let mut out = self.name.clone();
        for (_, word) in states.iter().filter(|s| s.0) {
            out.push_str(", ");
            out.push_str(word);
        }
        out
    }
}

/// What [`DocumentModel::acted_selection`] answers: the selection itself,
/// or what is left of it without the hidden tracks.
pub enum Acted<'a> {
    Held(&'a SelectionRow),
    Kept(Arc<SelectionRow>),
}

impl Deref for Acted<'_> {
    type Target = SelectionRow;

    fn deref(&self) -> &SelectionRow {
        match self {
            Acted::Held(s) => s,
            Acted::Kept(s) => s,
        }
    }
}

/// The last answer of [`DocumentModel::acted_selection`], with the hidden
/// tracks' events it looked through.
#[derive(Default)]
pub(crate) struct ActedSelection(Mutex<ActedCache>);

#[derive(Default)]
struct ActedCache {
    answer: Option<ActedAnswer>,
    /// By track: its revision and its events then.
    rows: HashMap<LaneRef, (u64, Arc<[EventRow]>)>,
    walks: u64,
    reads: u64,
}

struct ActedAnswer {
    /// The snapshot's version and the selection's serial.
    at: (u64, u64),
    away: Vec<LaneRef>,
    /// `None`: nothing of the selection is out of sight.
    kept: Option<Arc<SelectionRow>>,
}

impl ActedAnswer {
    fn acted<'a>(&self, held: &'a SelectionRow) -> Acted<'a> {
        match &self.kept {
            Some(s) => Acted::Kept(s.clone()),
            None => Acted::Held(held),
        }
    }
}

impl DocumentModel {
    /// Whether the mixer held is behind for the hidden tracks' list, which
    /// says whose channel is soloed or muted. Never with none hidden, nor
    /// at a version a read was refused at.
    pub fn hidden_channels_stale(&self) -> bool {
        self.hidden_lanes().next().is_some()
            && !self.quiet_read_refused()
            && match self.mixer() {
                Some(m) => m.needs_refresh(self),
                None => !self.mixer_refused(),
            }
    }

    /// Reads the mixer for the hidden tracks' list if it is behind: a
    /// mixer view does so only while one shows. A busy core leaves it
    /// behind; a refusal is not said. Not from a draw.
    pub fn read_hidden_channels(&mut self) {
        if self.hidden_channels_stale() {
            self.read_mixer_quietly();
        }
    }

    /// The shown sequence's hidden tracks for their list, in order.
    /// Their channels are as the mixer held has them; nothing is read (see
    /// [`Self::read_hidden_channels`]).
    pub fn hidden_rows(&self) -> Vec<HiddenTrack> {
        let Some(seq) = self.selected_seq() else {
            return vec![];
        };
        let (dests, strips): (&[_], &[StripRow]) = match self.mixer() {
            Some(m) => (m.destinations(), &m.snapshot().strips),
            None => (&[], &[]),
        };
        self.hidden_lanes()
            .map(|l| {
                let strip = StripFocus::strip_of(l, dests, strips)
                    .and_then(|id| strips.iter().find(|s| s.id == id));
                let extra = strip.is_some_and(|s| StripFocus::extra_output_solos(s, strips));
                HiddenTrack {
                    seq,
                    lane: l.id,
                    name: l.name.clone(),
                    kind: l.kind,
                    solo: l.solo || extra || strip.is_some_and(|s| s.solo),
                    mute: l.mute || strip.is_some_and(|s| s.mute),
                    locked: l.locked,
                }
            })
            .collect()
    }

    /// The shown sequence's tracks that are not hidden, in order: the
    /// arrangement's.
    pub fn visible_lanes(&self) -> impl Iterator<Item = &LaneRow> {
        self.lanes().iter().filter(|l| !l.hidden)
    }

    /// The shown sequence's hidden tracks, in order.
    pub fn hidden_lanes(&self) -> impl Iterator<Item = &LaneRow> {
        self.lanes().iter().filter(|l| l.hidden)
    }

    /// Of the shown sequence's tracks that `wanted` takes: the first armed
    /// one, else the first. Hidden ones only when no other is wanted.
    pub(crate) fn armed_or_first(&self, wanted: impl Fn(&LaneRow) -> bool) -> Option<&LaneRow> {
        let through = || self.lanes().iter().filter(|l| wanted(l));
        let seen = || through().filter(|l| !l.hidden);
        seen()
            .find(|l| l.arm)
            .or_else(|| seen().next())
            .or_else(|| through().find(|l| l.arm))
            .or_else(|| through().next())
    }

    /// The status line says how many hidden tracks an action left out;
    /// nothing with none hidden.
    pub(crate) fn say_left_out(&mut self) {
        match self.hidden_lanes().count() {
            0 => {}
            n => self.say(left_out_text(n)),
        }
    }

    /// "3 hidden, 1 soloed": the shown sequence's hidden tracks, and how
    /// many of them silence others. `None` with none hidden.
    pub fn hidden_count_text(&self) -> Option<String> {
        count_text(&self.hidden_rows())
    }

    /// The view filter that keeps an edit off the hidden tracks the pane
    /// with the keys does not show; `None` when there are none. It covers
    /// the shown sequence and the selection's.
    pub fn hidden_filter(&self) -> Option<ViewFilterRow> {
        self.with_hidden(None)
    }

    /// `filter` (a list's hidden kinds) with [`Self::hidden_filter`]'s
    /// tracks.
    pub(crate) fn with_hidden(&self, filter: Option<ViewFilterRow>) -> Option<ViewFilterRow> {
        let away = self.out_of_sight();
        if away.is_empty() {
            return filter;
        }
        let mut f = filter.unwrap_or(ViewFilterRow {
            hidden_kinds: vec![],
            hidden_lanes: vec![],
        });
        f.hidden_lanes.extend(away.iter().map(|l| l.lane));
        Some(f)
    }

    /// [`DocumentModel::edit`], for a command that acts on the core's
    /// selection: hidden tracks out of sight stay as they are.
    pub(crate) fn edit_in_sight(&mut self, cmd: EditCommand) -> bool {
        match self.hidden_filter() {
            None => self.edit(cmd),
            filter => self.edit_filtered(cmd, filter),
        }
    }

    /// The selection an edit acts on: without the hidden tracks, and their
    /// events, that the pane with the keys does not show. Every menu item's
    /// state asks for it in every frame, so the answer is kept until the
    /// song, the selection or the tracks out of sight change.
    pub fn acted_selection(&self) -> Acted<'_> {
        let s = self.selection();
        if s.lanes.is_empty() && s.events.is_empty() {
            return Acted::Held(s);
        }
        let away = self.out_of_sight();
        if away.is_empty() {
            return Acted::Held(s);
        }
        let mut cache = self.acted.0.lock().unwrap_or_else(|e| e.into_inner());
        let at = (self.snapshot().version, self.selection_serial);
        if let Some(a) = cache.answer.as_ref()
            && a.at == at
            && a.away == away
        {
            return a.acted(s);
        }
        let (unseen, whole) = match s.events.is_empty() {
            true => (HashSet::new(), true),
            false => self.unseen_events(&away, &mut cache),
        };
        let gone: HashSet<LaneRef> = away.iter().copied().collect();
        let kept = (!unseen.is_empty() || s.lanes.iter().any(|l| gone.contains(l))).then(|| {
            let mut s = s.clone();
            s.lanes.retain(|l| !gone.contains(l));
            s.events.retain(|id| !unseen.contains(id));
            Arc::new(s)
        });
        let answer = ActedAnswer { at, away, kept };
        let acted = answer.acted(s);
        // A busy core's older rows are asked for again next time.
        cache.answer = whole.then_some(answer);
        acted
    }

    /// The selected events on the tracks `away`, and whether every track's
    /// events were read at this version. A track the song did not change
    /// since the last look is not read again.
    fn unseen_events(&self, away: &[LaneRef], cache: &mut ActedCache) -> (HashSet<u64>, bool) {
        cache.walks += 1;
        let listed = self.snapshot().lane_revs.iter();
        let revs: HashMap<LaneRef, u64> = listed
            .map(|r| {
                let on = LaneRef {
                    seq: r.seq,
                    lane: r.lane,
                };
                (on, r.rev)
            })
            .collect();
        let mut before = std::mem::take(&mut cache.rows);
        let mut unseen = HashSet::new();
        let mut whole = true;
        for l in away {
            let rev = revs.get(l).copied();
            let rows = match before.remove(l) {
                Some((at, rows)) if Some(at) == rev => rows,
                _ => {
                    cache.reads += 1;
                    let read = self.lane_events_read(l.seq, l.lane);
                    whole &= read.fresh;
                    // A failed read's empty rows hold for this version only.
                    if !read.fresh || self.events_failed(l.seq, l.lane) {
                        unseen.extend(self.selected_of(&read.rows));
                        continue;
                    }
                    read.rows
                }
            };
            unseen.extend(self.selected_of(&rows));
            if let Some(rev) = rev {
                cache.rows.insert(*l, (rev, rows));
            }
        }
        (unseen, whole)
    }

    fn selected_of<'a>(&'a self, rows: &'a [EventRow]) -> impl Iterator<Item = u64> + 'a {
        let ids = rows.iter().map(|e| e.id);
        ids.filter(|id| self.is_event_selected(*id))
    }

    /// How often [`Self::acted_selection`] went through the hidden tracks'
    /// events, and how many tracks it asked for them.
    #[doc(hidden)]
    pub fn hidden_walks(&self) -> (u64, u64) {
        let cache = self.acted.0.lock().unwrap_or_else(|e| e.into_inner());
        (cache.walks, cache.reads)
    }

    /// Sequence `seq`'s tracks a copy or a paste counts: all but the
    /// hidden ones out of sight.
    pub(crate) fn lanes_in_sight(&self, seq: u64) -> Vec<LaneRow> {
        let away = self.out_of_sight_in(seq);
        self.lane_rows(seq)
            .iter()
            .filter(|l| !away.contains(&l.id))
            .cloned()
            .collect()
    }

    /// Whether the arrangement or an open editor shows track `lane`.
    pub(crate) fn lane_in_sight(&self, seq: u64, lane: u64) -> bool {
        let on = (seq, lane);
        !self.lane_hidden(seq, lane)
            || self
                .slot_states()
                .keys()
                .any(|slot| self.slot_lanes(*slot).contains(&on))
            || self.strip_lane(ChartSlot::Controllers) == Some(on)
            || self.edited_region().is_some_and(|r| r.lane == on)
    }

    pub(crate) fn lane_hidden(&self, seq: u64, lane: u64) -> bool {
        self.lane_rows(seq).iter().any(|l| l.id == lane && l.hidden)
    }

    /// Whether an edit begun on track `lane` must not go on: the track hid
    /// meanwhile, and no editor shows it. The status line says so.
    pub(crate) fn refuse_hidden(&mut self, seq: u64, lane: u64) -> bool {
        let refused = !self.lane_in_sight(seq, lane);
        if refused {
            self.say(NOT_CHANGED.to_owned());
        }
        refused
    }

    /// Whether `slot`'s roll no longer inserts into `pressed`, its Insert
    /// Into track when the button went down: what the press began must not
    /// go to another track. The status line says so when that track hid.
    pub(crate) fn insert_into_moved(&mut self, slot: DetailSlot, pressed: Option<LaneRef>) -> bool {
        if self.roll_edit_lane_in(slot) == pressed {
            return false;
        }
        if pressed.is_some_and(|l| self.lane_hidden(l.seq, l.lane)) {
            self.say(NOT_CHANGED.to_owned());
        }
        true
    }

    /// `events` of the arrangement without the clicks and drag begins on a
    /// track that hid while the button was down (an editor that shows the
    /// track does not matter: the arrangement does not).
    pub fn drop_hidden_presses(
        &mut self,
        mut events: Vec<MachineEvent<ArrangementHit>>,
    ) -> Vec<MachineEvent<ArrangementHit>> {
        let Some(seq) = self.selected_seq() else {
            return events;
        };
        let count = events.len();
        events.retain(|e| match e {
            MachineEvent::Click { hit, .. } | MachineEvent::Begin { hit, .. } => {
                hit.lane().is_none_or(|l| !self.lane_hidden(seq, l))
            }
            _ => true,
        });
        if events.len() < count {
            self.say(NOT_CHANGED.to_owned());
        }
        events
    }

    /// Whether `row` left `slot`'s list because its track hid.
    pub fn list_row_hid(&self, slot: DetailSlot, row: &ListRow) -> bool {
        self.list_row_in(slot, row.id()).is_none()
            && row.lane().is_some_and(|l| self.lane_hidden(l.seq, l.lane))
    }

    /// The sequences the selection's events can be on: its tracks', and
    /// the shown one.
    fn selection_seqs(&self) -> BTreeSet<u64> {
        let lanes = self.selection().lanes.iter().map(|l| l.seq);
        lanes.chain(self.selected_seq()).collect()
    }

    /// The hidden tracks of those sequences that the pane with the keys
    /// does not show.
    fn out_of_sight(&self) -> Vec<LaneRef> {
        self.selection_seqs()
            .into_iter()
            .flat_map(|seq| {
                let lanes = self.out_of_sight_in(seq);
                lanes.into_iter().map(move |lane| LaneRef { seq, lane })
            })
            .collect()
    }

    fn out_of_sight_in(&self, seq: u64) -> Vec<u64> {
        let rows = self.lane_rows(seq);
        if !rows.iter().any(|l| l.hidden) {
            return vec![];
        }
        let edited = self.edited_lanes();
        rows.iter()
            .filter(|l| l.hidden && !edited.contains(&(seq, l.id)))
            .map(|l| l.id)
            .collect()
    }

    /// The tracks (sequence, track) the editor with the keys is on; none
    /// for the arrangement.
    fn edited_lanes(&self) -> Vec<(u64, u64)> {
        match self.edit_pane() {
            EditPane::Arrange => vec![],
            EditPane::Audio => self.edited_region().map(|r| r.lane).into_iter().collect(),
            EditPane::Controllers => self
                .strip_lane(ChartSlot::Controllers)
                .into_iter()
                .collect(),
            EditPane::Detail(slot) => self.slot_lanes(slot),
        }
    }

    /// The tracks `slot`'s editor is on. One of a whole sequence names
    /// none by itself.
    fn slot_lanes(&self, slot: DetailSlot) -> Vec<(u64, u64)> {
        let Some(d) = self.detail_in(slot) else {
            return vec![];
        };
        match d.kind {
            DetailEditorKind::PianoRoll => self
                .roll_shown_lanes_in(slot)
                .iter()
                .map(|l| (l.seq, l.lane))
                .collect(),
            DetailEditorKind::StripChart => self.strip_lane(slot.into()).into_iter().collect(),
            DetailEditorKind::List | DetailEditorKind::DrumGrid | DetailEditorKind::StepEditor => {
                let seq = d.target.seq();
                d.target.lane().map(|l| (seq, l)).into_iter().collect()
            }
        }
    }

    /// The hidden tracks the selection was made beside: selecting on one
    /// of them (in its editor) is meant.
    pub(crate) fn note_hidden(&mut self) {
        self.hidden_seen = self.hidden_beside_selection();
    }

    fn hidden_beside_selection(&self) -> BTreeSet<(u64, u64)> {
        let mut out = BTreeSet::new();
        for seq in self.selection_seqs() {
            let rows = self.lane_rows(seq);
            out.extend(rows.iter().filter(|l| l.hidden).map(|l| (seq, l.id)));
        }
        out
    }

    /// A newer song arrived: tracks it hides, and their events, leave the
    /// selection, whoever hid them.
    pub(crate) fn drop_newly_hidden(&mut self) {
        self.drop_stopped_lane_drag();
        let now = self.hidden_beside_selection();
        let seen = std::mem::replace(&mut self.hidden_seen, now);
        let new: Vec<LaneRef> = self
            .hidden_seen
            .difference(&seen)
            .map(|&(seq, lane)| LaneRef { seq, lane })
            .collect();
        if new.is_empty() {
            return;
        }
        let Ok(held) = self.session.selection() else {
            return;
        };
        let mut s = held.clone();
        s.lanes.retain(|l| !new.contains(l));
        if !s.events.is_empty() {
            // What is found on another track stays: an event not found
            // anywhere (a read failed) must not stay selected.
            let mut stay: HashSet<u64> = HashSet::new();
            for seq in self.selection_seqs() {
                for l in self.lane_rows(seq).iter() {
                    if !new.contains(&LaneRef { seq, lane: l.id }) {
                        stay.extend(self.lane_events(seq, l.id).iter().map(|e| e.id));
                    }
                }
            }
            s.events.retain(|id| stay.contains(id));
        }
        if s == held {
            return;
        }
        match self.session.set_selection(s) {
            Ok(()) => self.refresh_selection(),
            Err(e) => self.report(&e),
        }
    }
}
