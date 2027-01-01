//! Hidden tracks in the arrangement, on real sessions: they leave the rows
//! and the selection, no edit reaches what is on them from there, an
//! editor open on one keeps working, and exports keep them.

mod support;

use std::sync::Arc;

use support::{ext_dest, strip_row};
use vizdaw_app::arrangement::{
    ArrangementHit, DisplayRow, LanePress, MachineEvent, Modifiers, Point, TimeAxis,
};
use vizdaw_app::automation_lane::{LaneHit, LaneView};
use vizdaw_app::clipboard::{self, EditPane};
use vizdaw_app::editor::{DetailEditorKind, DetailSlot, EditorTarget, NudgeDirection, Tool};
use vizdaw_app::hidden_tracks::NOT_CHANGED;
use vizdaw_app::select_modify::{ConditionKind, PanelTask};
use vizdaw_app::step_entry::TRACK_HIDDEN;
use vizdaw_app::strip_chart::{ChartSlot, StripMode, StripPoint};
use vizdaw_app::testing::JobRequest;
use vizdaw_app::{DocSession, DocumentModel};
use vizdaw_ffi::Session;
use vizdaw_ffi::blocks::BlockRule;
use vizdaw_ffi::dawproject::RegionGainRow;
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneEdit, LaneRef, RegionEdit, SequenceEdit};
use vizdaw_ffi::events::{AutomationRow, EventKindRow, EventRow, SegmentShapeRow};
use vizdaw_ffi::mixer::StripKindRow;
use vizdaw_ffi::modify::ModifyRow;
use vizdaw_ffi::selection::{SelectionRow, TickRange};
use vizdaw_ffi::strip::{LineOpRow, LineRow, LineShapeRow, LineTargetRow, SeriesRow};
use vizdaw_ffi::tracks::TrackKindRow;

const Q: i64 = 15_360;
const BAR: i64 = 4 * Q;

/// Four MIDI tracks; each has one region over bars 1 and 2 with two notes.
struct Song {
    session: Arc<Session>,
    d: DocumentModel,
    seq: u64,
    lanes: Vec<u64>,
}

fn song() -> Song {
    let session = Session::new_empty().unwrap();
    let seq = session.snapshot().unwrap().sequences[0].id;
    let old: Vec<u64> = session.lanes(seq).unwrap().iter().map(|l| l.id).collect();
    for lane in old {
        session
            .edit(
                EditCommand::Lane {
                    edit: LaneEdit::Remove { seq, lane },
                },
                None,
            )
            .unwrap();
    }
    let mut after = None;
    for _ in 0..4 {
        session.new_track(seq, TrackKindRow::Midi, after).unwrap();
        after = session.lanes(seq).unwrap().last().map(|l| l.id);
    }
    let lanes: Vec<u64> = session.lanes(seq).unwrap().iter().map(|l| l.id).collect();
    assert_eq!(lanes.len(), 4);
    let mut d = DocumentModel::new(session.clone() as Arc<dyn DocSession>).unwrap();
    d.select(Some(seq));
    for (i, &lane) in lanes.iter().enumerate() {
        let note = |tick| EventRow {
            pitch: 60 + i as u8,
            velocity: 0x8000,
            duration: 960,
            ..EventRow::blank(0, tick, EventKindRow::Note)
        };
        assert!(d.edit(EditCommand::Region {
            edit: RegionEdit::Insert {
                seq,
                lane,
                tick: 0,
                length: 2 * BAR,
                name: None,
                events: vec![note(0), note(BAR)],
            },
        }));
    }
    d.clear_selection();
    Song {
        session,
        d,
        seq,
        lanes,
    }
}

fn hide_cmd(seq: u64, lanes: &[u64], hidden: bool) -> EditCommand {
    EditCommand::Lane {
        edit: LaneEdit::SetHidden {
            seq,
            lanes: lanes.to_vec(),
            hidden,
        },
    }
}

type Shape = Vec<(u64, i64, u8)>;

impl Song {
    /// Hides (or shows) the tracks at places `at`, through the command.
    fn hide(&mut self, at: &[usize], hidden: bool) {
        let lanes: Vec<u64> = at.iter().map(|i| self.lanes[*i]).collect();
        assert!(
            self.d.edit(hide_cmd(self.seq, &lanes, hidden)),
            "{:?}",
            self.d.status()
        );
    }

    /// Everything on the track at `at`: IDs, ticks and pitches.
    fn on(&self, at: usize) -> Shape {
        self.d
            .lane_events(self.seq, self.lanes[at])
            .iter()
            .map(|e| (e.id, e.tick, e.pitch))
            .collect()
    }

    /// Everything on the track at `at`, whole.
    fn full(&self, at: usize) -> Vec<EventRow> {
        self.d.lane_events(self.seq, self.lanes[at]).to_vec()
    }

    /// The editor `kind` of the whole sequence, with the keys.
    fn whole(&mut self, kind: DetailEditorKind) {
        self.d
            .open_detail(EditorTarget::Sequence { seq: self.seq }, Some(kind));
        self.d.set_edit_pane(EditPane::Detail(DetailSlot::Pane));
    }

    fn all(&self) -> Vec<Shape> {
        (0..4).map(|i| self.on(i)).collect()
    }

    fn region(&self, at: usize) -> u64 {
        self.d.blocks(self.lanes[at])[0].region.unwrap()
    }

    fn notes(&self, at: usize) -> Vec<u64> {
        self.d
            .lane_events(self.seq, self.lanes[at])
            .iter()
            .filter(|e| e.kind == EventKindRow::Note)
            .map(|e| e.id)
            .collect()
    }

    fn lane(&self, at: usize) -> LaneRef {
        LaneRef {
            seq: self.seq,
            lane: self.lanes[at],
        }
    }

    /// Selects the regions of the tracks at `at`, as clicks do.
    fn pick(&mut self, at: &[usize]) {
        self.d.clear_selection();
        for i in at {
            let block = self.d.blocks(self.lanes[*i])[0].clone();
            self.d.select_block(self.lanes[*i], &block, true);
        }
    }

    fn select(&mut self, at: &[usize], events: Vec<u64>) {
        let lanes = at.iter().map(|i| self.lane(*i)).collect();
        self.d.set_selection(SelectionRow {
            time_range: None,
            lanes,
            events,
        });
    }

    /// The Piano Roll of the track at `at`, with the keys.
    fn roll(&mut self, at: usize) {
        self.d.open_detail(
            EditorTarget::Lane {
                seq: self.seq,
                lane: self.lanes[at],
            },
            Some(DetailEditorKind::PianoRoll),
        );
        self.d.set_edit_pane(EditPane::Detail(DetailSlot::Pane));
    }

    fn run(&mut self, id: &str) -> Result<(), String> {
        clipboard::run(id, &[], &mut self.d)
            .map(|_| ())
            .map_err(|e| e.message)
    }

    /// A second sequence, not shown.
    fn other(&mut self) -> u64 {
        assert!(self.d.edit(EditCommand::Sequence {
            edit: SequenceEdit::New {
                name: "Other".into()
            },
        }));
        let all = &self.d.snapshot().sequences;
        all.iter().find(|q| q.id != self.seq).unwrap().id
    }

    fn rows(&self) -> Vec<u64> {
        self.d.arrange_rows().iter().map(DisplayRow::lane).collect()
    }
}

// ---- The selection ----

#[test]
fn hiding_a_selected_track_deselects_it() {
    let mut s = song();
    let before = s.all();
    s.pick(&[1, 2]);
    s.hide(&[1], true);
    assert_eq!(s.d.selected_lanes(), [s.lanes[2]]);
    assert_eq!(s.d.selection().events, [s.region(2)]);
    // Delete takes only what is left in sight.
    assert!(s.d.arrangement_delete_selected());
    assert_eq!(s.on(1), before[1]);
    assert!(s.on(2).is_empty());

    // A hidden track alone: nothing is left to delete.
    s.pick(&[3]);
    s.hide(&[3], true);
    assert!(s.d.selection().events.is_empty() && s.d.selection().lanes.is_empty());
    assert!(!s.d.arrangement_delete_selected());
    assert_eq!(s.on(3), before[3]);
}

#[test]
fn undo_that_hides_a_selected_track_deselects_it() {
    let mut s = song();
    s.hide(&[1], true);
    s.hide(&[1], false);
    let before = s.all();
    s.pick(&[0, 1]);
    s.d.undo();
    assert!(s.d.lanes()[1].hidden);
    assert_eq!(s.d.selected_lanes(), [s.lanes[0]]);
    assert!(s.d.arrangement_delete_selected());
    assert_eq!(s.on(1), before[1]);
    assert!(s.on(0).is_empty());
}

/// Co-Producer's change arrives with the next idle, not through an edit.
#[test]
fn a_track_hidden_elsewhere_is_deselected_when_the_song_arrives() {
    let mut s = song();
    let before = s.all();
    s.pick(&[0, 1]);
    let hidden = s
        .session
        .edit(hide_cmd(s.seq, &[s.lanes[1]], true), None)
        .unwrap();
    s.d.apply(hidden);
    assert_eq!(s.d.selected_lanes(), [s.lanes[0]]);
    assert_eq!(
        s.session.selection().unwrap(),
        *s.d.selection(),
        "the session holds the same"
    );
    assert!(s.d.arrangement_delete_selected());
    assert_eq!(s.on(1), before[1]);
}

/// Hidden while another sequence is shown, too.
#[test]
fn a_track_hidden_in_a_sequence_not_shown_is_deselected() {
    let mut s = song();
    let other_seq = s.other();
    s.pick(&[0, 1]);
    s.d.select(Some(other_seq));
    s.hide(&[1], true);
    assert_eq!(s.d.selection().lanes, [s.lane(0)]);
    assert_eq!(s.d.selection().events.len(), 1);
}

#[test]
fn select_all_leaves_hidden_tracks_out() {
    let mut s = song();
    s.hide(&[0, 1, 3], true);
    s.run(clipboard::SELECT_ALL).unwrap();
    assert_eq!(s.d.status(), Some("3 hidden tracks left out"));
    assert_eq!(s.d.selected_lanes(), [s.lanes[2]]);

    s.hide(&[0, 3], false);
    s.run(clipboard::SELECT_ALL).unwrap();
    assert_eq!(s.d.status(), Some("1 hidden track left out"));
    assert_eq!(s.d.selected_lanes(), [s.lanes[0], s.lanes[2], s.lanes[3]]);

    // Moving the selection leaves theirs in place.
    let before = s.all();
    let settings = s.d.nudge_settings().clone();
    assert!(s.d.nudge(NudgeDirection::Later, &settings));
    assert_eq!(s.on(1), before[1]);
    for i in [0, 2, 3] {
        assert_ne!(s.on(i), before[i], "track {i} moved");
    }
}

#[test]
fn a_ruler_drag_selects_the_tracks_in_sight() {
    let mut s = song();
    s.hide(&[1], true);
    let before = s.all();
    s.d.select_range(TickRange {
        start: 0,
        end: 2 * BAR,
    });
    assert_eq!(s.d.selected_lanes(), [s.lanes[0], s.lanes[2], s.lanes[3]]);
    assert!(s.d.make_reference_from_selection(s.seq));
    assert_eq!(s.on(1), before[1]);
    assert_ne!(s.on(0), before[0]);
}

// ---- Edits from the arrangement ----

#[test]
fn select_and_modify_leaves_hidden_tracks_out() {
    let mut s = song();
    s.hide(&[1], true);
    let before = s.all();
    // The hidden track is in the selection, as an editor on it leaves it.
    let events = vec![s.notes(0)[0], s.notes(1)[0]];
    s.select(&[0, 1], events.clone());
    let rule = |s: &mut Song| {
        s.d.open_modify(PanelTask::SelectByRule, None);
        s.d.select_modify_mut().config.select.conditions.clear();
        s.d.add_modify_condition(ConditionKind::Kind);
        assert!(s.d.apply_modify(), "{:?}", s.d.status());
        s.d.selection().events.clone()
    };
    assert_eq!(rule(&mut s), s.notes(0), "by rule");

    s.select(&[0, 1], events.clone());
    s.d.open_modify(PanelTask::Transpose, None);
    s.d.select_modify_mut().config.modify.op = ModifyRow::TransposeInterval { semitones: 2 };
    assert!(s.d.apply_modify(), "{:?}", s.d.status());
    assert_eq!(s.on(1), before[1]);
    assert_ne!(s.on(0), before[0]);
    // Modify Again too.
    s.select(&[0, 1], events);
    s.d.modify_again().unwrap();
    assert_eq!(s.on(1), before[1]);

    // An editor open on the hidden track still selects its own notes.
    s.roll(1);
    s.select(&[1], vec![]);
    assert_eq!(rule(&mut s), s.notes(1), "in its editor");
}

#[test]
fn split_at_playhead_leaves_hidden_tracks_alone() {
    let mut s = song();
    s.hide(&[1], true);
    let before = s.all();
    s.d.locate(BAR / 2);
    assert!(s.d.split_at_playhead(), "{:?}", s.d.status());
    assert_eq!(s.on(1), before[1]);
    for i in [0, 2, 3] {
        assert_eq!(s.d.blocks(s.lanes[i]).len(), 2, "track {i} is cut");
    }
}

/// Whatever left a hidden track's region in the selection, the
/// arrangement's edits do not reach it.
#[test]
fn no_edit_in_the_arrangement_reaches_a_hidden_track() {
    let mut s = song();
    s.hide(&[1], true);
    let before = s.on(1);
    let both = |s: &mut Song| {
        let events = vec![s.region(0), s.region(1)];
        s.select(&[0, 1], events);
        assert_eq!(s.d.selection().events.len(), 2);
    };
    let settings = s.d.nudge_settings().clone();

    both(&mut s);
    assert_eq!(s.d.selected_regions(), [s.region(0)]);
    let moved = s.on(0);
    assert!(s.d.nudge(NudgeDirection::Later, &settings));
    assert_ne!(s.on(0), moved);
    assert_eq!(s.on(1), before, "nudge");

    for id in [clipboard::DUPLICATE, clipboard::CUT] {
        both(&mut s);
        s.run(id).unwrap();
        assert_eq!(s.on(1), before, "{id}");
        s.d.undo();
    }

    both(&mut s);
    let block = s.d.blocks(s.lanes[0])[0].clone();
    assert!(s.d.toggle_region_mute(&block));
    assert!(!s.d.blocks(s.lanes[1])[0].muted, "mute");
    both(&mut s);
    assert!(s.d.set_region_loop(&block, 2));
    assert_eq!(s.d.blocks(s.lanes[1])[0].loops, 1, "loop");
    // A looped region does not split.
    s.d.undo();
    both(&mut s);
    let at = block.start + BAR / 2;
    assert!(s.d.split_click(s.lanes[0], 0, at, false));
    assert_eq!(s.on(1), before, "split");

    // The hidden one alone: refused, with a word why.
    let only = vec![s.region(1)];
    s.select(&[1], only);
    s.d.set_status(None);
    assert!(!s.d.nudge(NudgeDirection::Later, &settings));
    assert_eq!(s.d.status(), Some("1 hidden track left out"));
    assert!(s.run(clipboard::CUT).is_err());
    assert_eq!(s.d.selected_lane(), None, "no track command takes it");
    assert_eq!(s.on(1), before);
}

#[test]
fn a_paste_skips_hidden_tracks() {
    let mut s = song();
    s.pick(&[0, 1]);
    s.run(clipboard::COPY).unwrap();
    s.hide(&[1], true);
    let before = s.all();
    s.d.select_track(s.lanes[0], false);
    s.d.locate(4 * BAR);
    s.run(clipboard::PASTE).unwrap();
    assert_eq!(s.on(1), before[1]);
    assert!(s.on(0).len() > before[0].len());
    assert!(s.on(2).len() > before[2].len(), "the next one in sight");

    // Copied around a hidden track: as far apart as they were shown.
    s.pick(&[0, 2]);
    s.run(clipboard::COPY).unwrap();
    let before = s.all();
    s.d.select_track(s.lanes[2], false);
    s.d.locate(8 * BAR);
    s.run(clipboard::PASTE).unwrap();
    assert!(s.on(2).len() > before[2].len() && s.on(3).len() > before[3].len());
    assert_eq!(s.on(1), before[1]);

    // Back where it came from only while that is in sight.
    s.pick(&[3]);
    s.run(clipboard::COPY).unwrap();
    s.hide(&[3], true);
    s.d.clear_selection();
    let before = s.all();
    assert!(s.run(clipboard::PASTE).is_err());
    assert_eq!(s.all(), before);
}

/// The automation lane last worked in was on it.
#[test]
fn points_are_not_pasted_into_a_hidden_tracks_lane() {
    let mut s = song();
    for i in [0, 1] {
        s.d.toggle_arrange_lanes(s.seq, s.lanes[i]);
    }
    let target = s.d.arrange_lanes(s.seq, s.lanes[0])[0];
    let point = EventRow {
        automation: Some(AutomationRow {
            target,
            value: 0.5,
            shape: SegmentShapeRow::Straight,
        }),
        ..EventRow::blank(0, BAR, EventKindRow::Automation)
    };
    assert!(s.d.edit(EditCommand::Event {
        edit: EventEdit::Insert {
            seq: s.seq,
            lane: s.lanes[0],
            events: vec![point],
        },
    }));
    let click = |s: &mut Song, at: usize, hit: LaneHit| {
        s.d.lane_click(s.seq, s.lanes[at], 0, hit, Tool::Arrow, Modifiers::NONE);
    };
    click(&mut s, 0, LaneHit::Point(0));
    s.run(clipboard::COPY).unwrap();
    let empty = LaneHit::Empty {
        tick: 2 * BAR,
        value: 0.,
    };
    click(&mut s, 1, empty);
    s.hide(&[1], true);
    let before = s.all();
    s.run(clipboard::PASTE).unwrap();
    assert_eq!(s.on(1), before[1]);
    assert_eq!(s.on(0).len(), before[0].len() + 1, "back where it was");
}

// ---- An editor on a hidden track ----

#[test]
fn an_editor_on_a_hidden_track_keeps_working() {
    let mut s = song();
    s.roll(1);
    s.hide(&[1], true);
    let before = s.all();
    s.run(clipboard::SELECT_ALL).unwrap();
    assert_eq!(s.d.selection().events, s.notes(1));
    let settings = s.d.nudge_settings().clone();
    assert!(s.d.nudge(NudgeDirection::Up, &settings));
    assert_ne!(s.on(1), before[1], "its notes move");
    // Another change of the song leaves its selection alone.
    s.d.toggle_mute(s.lanes[0]);
    assert_eq!(s.d.selection().events, s.notes(1));
    s.run(clipboard::COPY).unwrap();
    s.d.locate(BAR / 2);
    s.run(clipboard::PASTE).unwrap();
    assert_eq!(s.notes(1).len(), 4, "a paste stays on its track");
    s.run(clipboard::SELECT_ALL).unwrap();
    assert!(s.d.roll_delete_selected());
    assert!(s.notes(1).is_empty());
    for i in [0, 2, 3] {
        assert_eq!(s.on(i), before[i]);
    }
}

/// An editor of a whole sequence shows, selects and adds to the tracks in
/// sight only.
#[test]
fn an_editor_of_the_whole_sequence_leaves_hidden_tracks_out() {
    let mut s = song();
    s.hide(&[0], true);
    let whole = EditorTarget::Sequence { seq: s.seq };
    let shown = [s.lanes[1], s.lanes[2], s.lanes[3]];
    s.d.set_edit_pane(EditPane::Detail(DetailSlot::Pane));

    s.d.open_detail(whole, Some(DetailEditorKind::PianoRoll));
    let roll: Vec<u64> = s.d.roll_shown_lanes().iter().map(|l| l.lane).collect();
    assert_eq!(roll, shown);
    // Asked for by name it shows.
    s.d.roll_toggle_shown(s.lanes[0]);
    assert!(s.d.roll_is_shown(s.lanes[0]));

    s.d.open_detail(whole, Some(DetailEditorKind::List));
    let mut listed: Vec<u64> =
        s.d.list_rows()
            .iter()
            .filter_map(|r| r.lane().map(|l| l.lane))
            .collect();
    listed.sort_unstable();
    listed.dedup();
    assert_eq!(listed, shown);

    s.d.open_detail(whole, Some(DetailEditorKind::StripChart));
    let chart = vizdaw_app::strip_chart::ChartSlot::Pane;
    assert_eq!(s.d.strip_lane(chart), Some((s.seq, s.lanes[1])));

    for lane in s.lanes.clone() {
        assert!(s.d.mark_drum_lane(s.seq, lane, true));
    }
    s.d.open_detail(whole, Some(DetailEditorKind::DrumGrid));
    let drums = |s: &Song| -> Vec<u64> { s.d.drum_lanes().iter().map(|l| l.lane).collect() };
    assert_eq!(drums(&s), shown);
    // Its own grid shows a hidden drum track.
    s.d.drum_open_lane(s.lanes[0]);
    assert!(drums(&s).contains(&s.lanes[0]));
}

#[test]
fn step_entry_ends_with_its_track_unless_an_editor_shows_it() {
    let mut s = song();
    s.hide(&[0], true);
    assert_eq!(s.d.step_lane(), Some(s.lane(1)), "the first in sight");
    s.d.select_track(s.lanes[2], false);
    s.d.start_step_entry().unwrap();
    s.hide(&[2], true);
    assert!(!s.d.step_entry_on());
    assert_eq!(s.d.status(), Some(TRACK_HIDDEN));

    s.roll(3);
    s.d.select_track(s.lanes[3], false);
    s.d.start_step_entry().unwrap();
    s.hide(&[3], true);
    assert!(s.d.step_entry_on());
}

// ---- Rows ----

#[test]
fn track_steps_skip_hidden_tracks() {
    let mut s = song();
    s.hide(&[1], true);
    assert_eq!(s.rows(), [s.lanes[0], s.lanes[2], s.lanes[3]]);
    s.d.select_track(s.lanes[0], false);
    s.d.step_track(true);
    assert_eq!(s.d.selected_lanes(), [s.lanes[2]]);
    s.d.step_track(false);
    assert_eq!(s.d.selected_lanes(), [s.lanes[0]]);
    // The first and the last in sight, too.
    s.hide(&[0, 3], true);
    s.d.clear_selection();
    s.d.step_track(true);
    assert_eq!(s.d.selected_lanes(), [s.lanes[2]]);
    s.d.step_track(true);
    assert_eq!(s.d.selected_lanes(), [s.lanes[2]]);
    // With none in sight nothing is selected.
    s.hide(&[2], true);
    s.d.step_track(true);
    assert!(s.d.selected_lanes().is_empty());
    assert!(s.rows().is_empty());
}

#[test]
fn a_hidden_tracks_open_lanes_hide_and_come_back() {
    let mut s = song();
    s.d.toggle_arrange_lanes(s.seq, s.lanes[1]);
    let open = s.d.arrange_rows();
    assert_eq!(open.len(), 5);
    s.hide(&[1], true);
    assert_eq!(s.rows(), [s.lanes[0], s.lanes[2], s.lanes[3]]);
    s.hide(&[1], false);
    assert_eq!(s.d.arrange_rows(), open);
}

// ---- The count ----

#[test]
fn the_count_says_what_is_soloed() {
    let mut s = song();
    assert_eq!(s.d.hidden_count_text(), None);
    s.hide(&[1], true);
    assert_eq!(s.d.hidden_count_text().as_deref(), Some("1 hidden"));
    s.hide(&[2, 3], true);
    assert_eq!(s.d.hidden_count_text().as_deref(), Some("3 hidden"));
    s.d.set_flags(s.lanes[1], None, Some(true), None);
    assert_eq!(
        s.d.hidden_count_text().as_deref(),
        Some("3 hidden, 1 soloed")
    );
    let hidden: Vec<u64> = s.d.hidden_lanes().map(|l| l.id).collect();
    assert_eq!(hidden, s.lanes[1..]);
    assert_eq!(s.d.visible_lanes().count(), 1);
    // A soloed track in sight is not counted.
    s.d.set_flags(s.lanes[0], None, Some(true), None);
    assert_eq!(
        s.d.hidden_count_text().as_deref(),
        Some("3 hidden, 1 soloed")
    );
    // Another sequence has its own.
    let other_seq = s.other();
    s.d.select(Some(other_seq));
    assert_eq!(s.d.hidden_count_text(), None);
    s.d.select(Some(s.seq));
    assert_eq!(
        s.d.hidden_count_text().as_deref(),
        Some("3 hidden, 1 soloed")
    );
}

/// A channel's solo counts each hidden track that plays through it, once.
#[test]
fn the_count_says_whose_channel_is_soloed() {
    let f = support::mixer_fake();
    let path = 77;
    let mut a = support::lane_row(30, "Vox", false);
    a.audio_out = Some(path);
    a.hidden = true;
    a.solo = true;
    let mut b = support::lane_row(31, "Bass", false);
    b.audio_out = Some(path);
    b.hidden = true;
    let mut c = support::lane_row(32, "Keys", false);
    c.midi_dest = Some(9);
    c.hidden = true;
    f.set_lanes(3, vec![a, b, c]);
    f.set_destinations(vec![ext_dest(9, "Keys", Default::default())]);
    f.edit_mixer(|m| {
        let mut strip = strip_row(500, "Bus", StripKindRow::AudioPath { path });
        strip.solo = false;
        m.strips.push(strip);
    });
    let f = Arc::new(f);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.select(Some(3));
    m.read_hidden_channels();
    assert_eq!(m.hidden_count_text().as_deref(), Some("3 hidden, 1 soloed"));
    f.edit_mixer(|m| m.strips.iter_mut().for_each(|s| s.solo = s.id == 500));
    let mut m = DocumentModel::new(f).unwrap();
    m.read_hidden_channels();
    assert_eq!(m.hidden_count_text().as_deref(), Some("3 hidden, 2 soloed"));
}

// ---- Imports and exports ----

/// A file for the selected track never lands on one out of sight.
#[test]
fn an_import_does_not_land_on_a_hidden_track() {
    let f = support::editor_fake();
    let mut rows = f.lanes_of(3);
    rows[1].hidden = true;
    f.set_lanes(3, rows);
    let f = Arc::new(f);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.set_selection(SelectionRow {
        time_range: None,
        lanes: vec![LaneRef { seq: 3, lane: 31 }],
        events: vec![],
    });
    m.import_audio(vec!["/in/a.wav".into()]);
    let jobs = f.jobs_started();
    let JobRequest::Import { target, .. } = &jobs[0].request else {
        panic!("{:?}", jobs[0].request);
    };
    assert_eq!(target.unwrap().lane, None, "a new track");
}

#[test]
fn exports_keep_hidden_tracks() {
    use vizdaw_app::interchange::ExportKind;
    let mut s = song();
    s.hide(&[1, 2], true);
    // The sheet starts with every track.
    s.d.show_midi_export(ExportKind::Smf);
    let ticked: Vec<u64> = s.d.midi_export().choices().lanes.iter().copied().collect();
    assert_eq!(ticked, s.lanes);
    let hidden: Vec<String> = s.d.hidden_lanes().map(|l| l.name.clone()).collect();
    assert_eq!(hidden.len(), 2);

    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name).display().to_string();
    let smf = vizdaw_ffi::SmfExportRequestRow {
        seq: s.seq,
        lanes: ticked,
        path: at("a.mid"),
        replace: false,
        type0: false,
        ppq: 960,
        mpe: false,
    };
    let report = s.session.export_midi_check(smf).unwrap();
    assert!(report.summary.contains("4 tracks"), "{}", report.summary);
    let package = vizdaw_ffi::DawprojectExportRequestRow {
        seq: s.seq,
        path: at("a.dawproject"),
        replace: false,
        region_gain: RegionGainRow::Apply,
        blocks: BlockRule::WholeLane,
    };
    let report = s.session.export_dawproject_check(package).unwrap();
    assert!(report.summary.contains("4 tracks"), "{}", report.summary);
}

// ---- Regions, the Media Pool and inputs ----

/// What is left of the selection is worked out once for the song, the
/// selection and the tracks out of sight, and a hidden track's events are
/// read again only when that track changed.
#[test]
fn hidden_tracks_are_looked_through_once() {
    let mut s = song();
    s.hide(&[1, 2], true);
    let (seen, unseen) = (s.notes(0), s.notes(1));
    let (walks, reads) = s.d.hidden_walks();
    s.select(&[0], seen.clone());
    for _ in 0..3 {
        assert_eq!(s.d.acted_selection().events, seen);
    }
    assert_eq!(s.d.hidden_walks(), (walks + 1, reads + 2));
    // An edit of a track in sight.
    let rename = |lane, name: &str| EditCommand::Lane {
        edit: LaneEdit::Rename {
            seq: s.seq,
            lane,
            name: name.into(),
        },
    };
    let (first, second) = (rename(s.lanes[0], "A"), rename(s.lanes[1], "B"));
    assert!(s.d.edit(first));
    assert_eq!(s.d.acted_selection().events, seen);
    assert_eq!(s.d.hidden_walks(), (walks + 2, reads + 2));
    // Of a hidden one: that track alone is read again.
    assert!(s.d.edit(second));
    assert_eq!(s.d.acted_selection().events, seen);
    assert_eq!(s.d.hidden_walks(), (walks + 3, reads + 3));
    // Another selection, with a hidden track's events: they are left out,
    // and come back with the editor that shows them, and go with it.
    let both = [seen.clone(), unseen.clone()].concat();
    s.select(&[0, 1], both.clone());
    for _ in 0..3 {
        let acted = s.d.acted_selection();
        assert_eq!(acted.events, seen);
        assert_eq!(acted.lanes, [s.lane(0)]);
    }
    assert_eq!(s.d.hidden_walks(), (walks + 4, reads + 3));
    s.roll(1);
    s.select(&[0, 1], both.clone());
    assert_eq!(s.d.acted_selection().events, both);
    s.d.set_edit_pane(EditPane::Arrange);
    assert_eq!(s.d.acted_selection().events, seen);
    // Shown again, they count; an Undo hides the track and drops them.
    s.hide(&[1], false);
    assert_eq!(s.d.acted_selection().events, both);
    s.d.undo();
    assert_eq!(s.d.acted_selection().events, seen);
}

/// The Region menu acts on the selection too.
#[test]
fn the_region_commands_leave_hidden_tracks_alone() {
    use vizdaw_app::region_commands;
    let f = support::region_out_fake();
    let mut rows = f.lanes_of(3);
    rows.iter_mut().find(|l| l.id == 33).unwrap().hidden = true;
    f.set_lanes(3, rows);
    let f = Arc::new(f);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.set_selection(SelectionRow {
        time_range: None,
        lanes: vec![LaneRef { seq: 3, lane: 33 }],
        events: vec![8],
    });
    assert!(region_commands::selected_region(&m).is_none());
    for id in ["region.fade_in_to_cursor", "region.remove_fades"] {
        assert!(!region_commands::enabled(id, &m), "{id}");
        assert!(region_commands::run(id, &[], &mut m).is_err(), "{id}");
    }
    assert!(f.edits().is_empty());
}

#[test]
fn the_media_pool_selects_the_regions_in_sight() {
    let f = Arc::new(support::region_out_fake());
    let user = |lane: u64, event: u64| vizdaw_ffi::MediaUseRow {
        seq: 3,
        sequence: "S".into(),
        lane,
        lane_name: "Track".into(),
        event,
        tick: 0,
    };
    f.set_media_users(5, vec![user(33, 8), user(34, 9)]);
    let mut row = support::lane_row(34, "Away", false);
    row.hidden = true;
    let mut rows = f.lanes_of(3);
    rows.push(row);
    f.set_lanes(3, rows);
    f.set_events(
        3,
        34,
        vec![EventRow::blank(9, 0, EventKindRow::AudioRegion)],
    );
    let mut m = DocumentModel::new(f).unwrap();
    vizdaw_app::media_pool::select_users(&mut m, 5);
    assert_eq!(m.selection().events, [8]);
    assert_eq!(m.selected_lanes(), [33]);
    assert_eq!(m.status(), Some("1 hidden track left out"));
}

/// A strip's input is its armed track's, else one in sight; a path that
/// only hidden tracks use still has one.
#[test]
fn an_input_is_a_visible_tracks_first() {
    let f = support::demo_fake();
    let mut rows: Vec<_> = [41, 42]
        .iter()
        .map(|id| support::lane_row(*id, "Track", false))
        .collect();
    rows.iter_mut().for_each(|l| l.audio_out = Some(7));
    rows[0].hidden = true;
    f.set_lanes(3, rows.clone());
    let m = DocumentModel::new(Arc::new(f)).unwrap();
    assert_eq!(m.input_lane(7).map(|l| l.id), Some(42));
    let f = support::demo_fake();
    rows[1].hidden = true;
    f.set_lanes(3, rows);
    let m = DocumentModel::new(Arc::new(f)).unwrap();
    assert_eq!(m.input_lane(7).map(|l| l.id), Some(41));
}

// ---- Edits a hidden track was still in reach of ----

/// A stroke in a chart of a track in sight, with a hidden track and its
/// notes in the selection.
#[test]
fn a_chart_stroke_leaves_hidden_tracks_alone() {
    let cases = [
        (StripMode::Modify, false),
        (StripMode::Modify, true),
        (StripMode::Draw, false),
        (StripMode::Draw, true),
    ];
    let mut reached = vec![];
    for (mode, option) in cases {
        let mut s = song();
        s.hide(&[1], true);
        let target = EditorTarget::Lane {
            seq: s.seq,
            lane: s.lanes[0],
        };
        s.d.open_detail(target, Some(DetailEditorKind::StripChart));
        s.d.set_edit_pane(EditPane::Detail(DetailSlot::Pane));
        s.d.update_strip_settings(|x| x.mode = mode);
        let events = [s.notes(0), s.notes(1)].concat();
        s.select(&[0, 1], events);
        let before = [s.full(0), s.full(1)];
        let at = |tick, value| StripPoint { tick, value };
        s.d.strip_stroke_began(ChartSlot::Pane, 0, at(0, 1000), option);
        s.d.strip_stroke_moved(ChartSlot::Pane, at(BAR, 2000));
        s.d.strip_stroke_ended(ChartSlot::Pane, at(2 * BAR, 3000));
        if s.full(1) != before[1] {
            reached.push((mode, option));
        }
        let hidden = s.full(1);
        assert_ne!(s.full(0), before[0], "{mode:?}, option {option}");
        if s.d.selected_lanes().contains(&s.lanes[1]) {
            reached.push((mode, option));
        }

        // In its own chart a stroke does change it.
        let target = EditorTarget::Lane {
            seq: s.seq,
            lane: s.lanes[1],
        };
        s.d.open_detail(target, Some(DetailEditorKind::StripChart));
        let events = s.notes(1);
        s.select(&[1], events);
        s.d.strip_stroke_began(ChartSlot::Pane, 0, at(0, 40_000), option);
        s.d.strip_stroke_moved(ChartSlot::Pane, at(BAR, 45_000));
        s.d.strip_stroke_ended(ChartSlot::Pane, at(2 * BAR, 50_000));
        assert_ne!(s.full(1), hidden, "{mode:?}, its own chart");
    }
    assert!(reached.is_empty(), "{reached:?}");
}

/// A chart of the whole sequence: the track pressed on hides before the
/// stroke moves. Neither it nor the one shown in its place changes.
#[test]
fn a_chart_stroke_ends_when_its_track_hides() {
    let mut s = song();
    s.whole(DetailEditorKind::StripChart);
    s.d.update_strip_settings(|x| x.mode = StripMode::Draw);
    let before: Vec<_> = (0..4).map(|i| s.full(i)).collect();
    let at = |tick, value| StripPoint { tick, value };
    s.d.strip_stroke_began(ChartSlot::Pane, 0, at(0, 1000), false);
    s.hide(&[0], true);
    s.d.strip_stroke_moved(ChartSlot::Pane, at(BAR, 2000));
    s.d.strip_stroke_ended(ChartSlot::Pane, at(2 * BAR, 3000));
    let after: Vec<_> = (0..4).map(|i| s.full(i)).collect();
    assert_eq!(after, before);
    assert_eq!(s.d.status(), Some(NOT_CHANGED));
}

const VIEW_TPP: f64 = 384.;

fn lane_view() -> LaneView {
    LaneView {
        axis: TimeAxis::new(VIEW_TPP, 0),
        top: 0.,
        height: 100.,
        min: 0.,
        max: 1.,
    }
}

/// The song with a lane open on the second track and points at bars 2, 3
/// and 4.
fn with_points() -> Song {
    let mut s = song();
    s.d.toggle_arrange_lanes(s.seq, s.lanes[1]);
    let target = s.d.arrange_lanes(s.seq, s.lanes[1])[0];
    let point = |tick, value| EventRow {
        automation: Some(AutomationRow {
            target,
            value,
            shape: SegmentShapeRow::Straight,
        }),
        ..EventRow::blank(0, tick, EventKindRow::Automation)
    };
    assert!(s.d.edit(EditCommand::Event {
        edit: EventEdit::Insert {
            seq: s.seq,
            lane: s.lanes[1],
            events: vec![point(BAR, 0.5), point(2 * BAR, 0.25), point(3 * BAR, 0.5)],
        },
    }));
    s.d.clear_selection();
    s
}

/// Each kind of drag on a lane: its press and where it goes.
fn lane_drags() -> Vec<(&'static str, LanePress, (f32, f32))> {
    let x = |tick: i64| (tick as f64 / VIEW_TPP) as f32;
    let press = |tool, modifiers, hit, from| LanePress {
        hit,
        from,
        tool,
        modifiers,
    };
    let empty = |tick, value| LaneHit::Empty { tick, value };
    let none = Modifiers::NONE;
    let middle = (x(BAR + BAR / 2), 62.);
    let start = (x(BAR / 2), 10.);
    let body = empty(BAR / 2, 0.9);
    let segment = LaneHit::Segment(0);
    let point = press(Tool::Arrow, none, LaneHit::Point(0), (x(BAR), 50.));
    vec![
        ("point", point, (x(BAR + Q), 20.)),
        (
            "segment",
            press(Tool::Arrow, none, segment, middle),
            (middle.0, 30.),
        ),
        (
            "bend",
            press(Tool::Arrow, Modifiers::OPTION, segment, middle),
            (middle.0, 30.),
        ),
        (
            "Pencil",
            press(Tool::Pencil, none, body, start),
            (x(3 * BAR), 80.),
        ),
        (
            "Eraser",
            press(Tool::Eraser, none, body, start),
            (x(3 * BAR + Q), 80.),
        ),
        (
            "rubber band",
            press(Tool::Arrow, none, body, start),
            (x(3 * BAR + Q), 100.),
        ),
    ]
}

/// What a lane drag can change: the points and the selection.
fn drag_state(s: &Song) -> (Vec<EventRow>, Vec<u64>) {
    (s.full(1), s.d.selection().events.clone())
}

#[test]
fn a_lane_drag_is_dropped_when_its_track_hides() {
    let mut reached = vec![];
    for (name, press, to) in lane_drags() {
        let view = lane_view();
        let half = ((press.from.0 + to.0) / 2., (press.from.1 + to.1) / 2.);
        let drag = |s: &mut Song, to| {
            s.d.lane_drag(s.seq, s.lanes[1], 0, press, to, &view);
        };
        // Shown throughout, it does something.
        let mut s = with_points();
        let before = drag_state(&s);
        drag(&mut s, half);
        drag(&mut s, to);
        s.d.lane_release(to, &view);
        assert_ne!(drag_state(&s), before, "{name}: a drag");

        // Hidden before the release; before a move; and shown again.
        for (moves, shown) in [(false, false), (true, false), (true, true)] {
            let case = format!("{name}, moves {moves}, shown again {shown}");
            let mut s = with_points();
            let before = s.full(1);
            drag(&mut s, half);
            s.hide(&[1], true);
            if moves {
                drag(&mut s, to);
            }
            if shown {
                s.hide(&[1], false);
                drag(&mut s, to);
            }
            let changed = s.d.lane_release(to, &view);
            if changed || s.full(1) != before || !s.d.selection().events.is_empty() {
                reached.push(case.clone());
            }
            assert!(s.d.lane_drag_state().is_none(), "{case}");
        }

        // Undo of a Show hides it too.
        let mut s = with_points();
        s.hide(&[1], true);
        s.hide(&[1], false);
        let before = s.full(1);
        drag(&mut s, half);
        s.d.undo();
        assert!(s.d.lanes()[1].hidden);
        if s.d.lane_release(to, &view) || s.full(1) != before {
            reached.push(format!("{name}, undo"));
        }
    }
    assert!(reached.is_empty(), "{reached:#?}");
}

/// A click and a shape menu on the lane of a track that hid meanwhile.
#[test]
fn a_hidden_tracks_lane_takes_no_click() {
    let mut s = with_points();
    s.hide(&[1], true);
    let before = s.full(1);
    let (seq, lane) = (s.seq, s.lanes[1]);
    let none = Modifiers::NONE;
    let empty = LaneHit::Empty {
        tick: 5 * BAR,
        value: 0.5,
    };
    assert!(!s.d.lane_click(seq, lane, 0, empty, Tool::Pencil, none));
    let point = LaneHit::Point(0);
    assert!(!s.d.lane_click(seq, lane, 0, point, Tool::Eraser, none));
    let at = BAR + Q;
    assert!(!s.d.lane_set_shape(seq, lane, 0, at, SegmentShapeRow::Hold));
    assert_eq!(s.full(1), before);
}

fn line_op(target: LineTargetRow, start: i64, end: i64) -> ModifyRow {
    ModifyRow::Line {
        target,
        op: LineOpRow::Draw,
        line: LineRow {
            from: 0,
            to: BAR,
            start,
            end,
            step: Q,
            shape: LineShapeRow::Straight,
        },
    }
}

/// Modify's Line writes no points on a hidden track, by Apply or by
/// Modify Again; its own editor may.
#[test]
fn modifys_line_leaves_hidden_tracks_alone() {
    let mut s = song();
    s.hide(&[1], true);
    let before = [s.full(0), s.full(1)];
    s.select(&[0, 1], vec![]);
    s.d.open_modify(PanelTask::Change, None);
    let series = LineTargetRow::Series {
        series: SeriesRow::Controller { index: 1 },
    };
    s.d.select_modify_mut().config.modify.op = line_op(series, 0, 1 << 30);
    assert!(s.d.apply_modify(), "{:?}", s.d.status());
    let mut reached = vec![];
    if s.full(1) != before[1] {
        reached.push("Apply");
    }
    let drawn = s.full(0);
    assert_ne!(drawn, before[0]);

    s.d.undo();
    s.select(&[0, 1], vec![]);
    s.d.modify_again().unwrap();
    if s.full(1) != before[1] {
        reached.push("Modify Again");
    }
    assert!(reached.is_empty(), "{reached:?}");
    assert_eq!(s.full(0).len(), drawn.len());

    // The hidden track alone: refused.
    s.select(&[1], vec![]);
    assert!(s.d.modify_again().is_err());
    assert_eq!(s.full(1), before[1]);

    s.roll(1);
    s.select(&[1], vec![]);
    s.d.modify_again().unwrap();
    assert_ne!(s.full(1), before[1], "in its editor");
}

#[test]
fn a_tempo_line_works_with_a_hidden_track_selected() {
    let mut s = song();
    s.hide(&[1], true);
    s.select(&[1], vec![]);
    s.d.open_modify(PanelTask::Change, None);
    s.d.select_modify_mut().config.modify.op = line_op(LineTargetRow::Tempo, 90_000, 150_000);
    let before = s.d.tempo_lane_rows(s.seq);
    assert!(s.d.apply_modify(), "{:?}", s.d.status());
    let drawn = s.d.tempo_lane_rows(s.seq);
    assert_ne!(drawn, before);
    s.d.undo();
    s.select(&[0, 1], vec![]);
    s.d.modify_again().unwrap();
    assert_eq!(s.d.tempo_lane_rows(s.seq), drawn);
}

/// Cut, Copy, Duplicate and Repeat are dimmed, and say what Nudge says.
#[test]
fn the_edit_commands_say_what_was_left_out() {
    let mut s = song();
    s.hide(&[1], true);
    let only = vec![s.region(1)];
    s.select(&[1], only);
    let ids = [
        clipboard::CUT,
        clipboard::COPY,
        clipboard::DUPLICATE,
        clipboard::REPEAT,
    ];
    for id in ids {
        s.d.set_status(None);
        assert!(!clipboard::enabled(id, &s.d), "{id}");
        assert_eq!(s.run(id), Err("1 hidden track left out".into()), "{id}");
        assert_eq!(s.d.status(), Some("1 hidden track left out"), "{id}");
    }
    assert!(!s.d.repeat_selection(2));
    assert_eq!(s.d.status(), Some("1 hidden track left out"));
    s.d.clear_selection();
    for id in ids {
        let said = s.run(id).unwrap_err();
        assert_eq!(said, clipboard::NOTHING_SELECTED, "{id}");
    }
}

/// The button went down on a region, its track hid, the pointer moves or
/// the button comes up: nothing there is dragged, cut or deleted.
#[test]
fn a_press_on_a_track_that_hid_does_nothing() {
    let mut s = song();
    let none = Modifiers::NONE;
    let (from, to) = (Point { x: 0., y: 0. }, Point { x: 50., y: 0. });
    let events = |lane: u64| {
        let hit = ArrangementHit::Block { lane, index: 0 };
        vec![
            MachineEvent::Begin {
                hit: hit.clone(),
                from,
                modifiers: none,
            },
            MachineEvent::Move {
                hit: hit.clone(),
                from,
                to,
                modifiers: none,
            },
            MachineEvent::Click {
                hit,
                at: from,
                clicks: 1,
                modifiers: none,
            },
        ]
    };
    // An editor open on it does not make the arrangement show it.
    s.roll(1);
    s.hide(&[1], true);
    let shown = events(s.lanes[0]);
    assert_eq!(s.d.drop_hidden_presses(shown.clone()), shown);
    let left = s.d.drop_hidden_presses(events(s.lanes[1]));
    assert!(matches!(left[..], [MachineEvent::Move { .. }]), "{left:?}");
    assert_eq!(s.d.status(), Some(NOT_CHANGED));
}

/// No drag opens on a hidden track that no editor shows.
#[test]
fn no_gesture_opens_on_a_track_out_of_sight() {
    let mut s = song();
    s.hide(&[1], true);
    let (seq, lane) = (s.seq, s.lanes[1]);
    assert!(!s.d.begin_gesture("Move Region", vec![(seq, s.lanes[0]), (seq, lane)]));
    assert_eq!(s.d.status(), Some(NOT_CHANGED));
    assert!(s.d.gesture().is_none());
    s.roll(1);
    assert!(s.d.begin_gesture("Move Notes", vec![(seq, lane)]));
    s.d.cancel_gesture();
}

/// A Piano Roll and a Drum Grid of the whole sequence: the track of the
/// note or hit pressed hides before the pointer moves.
#[test]
fn a_press_in_an_editor_ends_when_its_track_hides() {
    use vizdaw_app::piano_roll::{NoteHit, NoteZone, PitchAxis, RollHit};
    let mut s = song();
    s.whole(DetailEditorKind::PianoRoll);
    let row = s.full(0).into_iter().find(|e| e.kind == EventKindRow::Note);
    let hit = RollHit::Note(Box::new(NoteHit {
        lane: s.lane(0),
        row: row.unwrap(),
        zone: NoteZone::Move,
    }));
    s.hide(&[0], true);
    let before = s.full(0);
    let (from, to) = (Point { x: 0., y: 0. }, Point { x: 80., y: 0. });
    let modifiers = Modifiers::NONE;
    let (axis, pitch) = (TimeAxis::new(96., 0), PitchAxis::new(10., 0.));
    let frame = s.d.roll_frame(axis, pitch, 800., 400.);
    for tool in [Tool::Eraser, Tool::Arrow] {
        s.d.set_tool(tool);
        let click = MachineEvent::Click {
            hit: hit.clone(),
            at: from,
            clicks: 1,
            modifiers,
        };
        let drag = [
            MachineEvent::Begin {
                hit: hit.clone(),
                from,
                modifiers,
            },
            MachineEvent::Move {
                hit: hit.clone(),
                from,
                to,
                modifiers,
            },
            MachineEvent::End {
                hit: hit.clone(),
                from,
                to,
                modifiers,
            },
        ];
        let mut held = None;
        s.d.roll_drag_events(&frame, &mut held, &[click]);
        s.d.roll_drag_events(&frame, &mut held, &drag);
        assert_eq!(s.full(0), before, "{tool:?}");
    }
    s.d.set_tool(Tool::Arrow);

    assert!(s.d.mark_drum_lane(s.seq, s.lanes[2], true));
    s.whole(DetailEditorKind::DrumGrid);
    let before = s.full(2);
    for erase in [false, true] {
        s.d.drum_stroke_began(0, 0, BAR / 2, BAR / 2, 1, None, erase);
        assert!(s.d.drum_stroke().is_some());
        s.hide(&[2], true);
        s.d.drum_stroke_moved(BAR, 1, None);
        s.d.drum_stroke_ended(BAR, 1, None);
        assert_eq!(s.full(2), before, "erase {erase}");
        s.hide(&[2], false);
    }
}

/// What a press in the whole song's Piano Roll began, for its Insert Into
/// track, does not go to another track when that one hides, or is no
/// longer Insert Into, before the first move or the release.
#[test]
fn a_press_for_insert_into_does_not_reach_another_track() {
    use vizdaw_app::piano_roll::{ExpressionFrame, ExpressionStroke, PitchAxis, RollPointer, SIDE};
    const PANE: DetailSlot = DetailSlot::Pane;
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Then {
        Nothing,
        Hide,
        Choose,
    }
    let axis = TimeAxis::new(96., 0);
    let at = |x, y| Point { x, y };
    let mut wrong = vec![];
    for (into, chosen) in [(0, None), (2, Some(2))] {
        for then in [Then::Nothing, Then::Hide, Then::Choose] {
            for pencil in [false, true] {
                for drag in [false, true] {
                    let mut s = song();
                    s.whole(DetailEditorKind::PianoRoll);
                    s.d.set_tool(Tool::Pencil);
                    if let Some(i) = chosen {
                        let lane = s.lane(i);
                        s.d.roll_set_edit_lane(lane);
                    }
                    assert_eq!(s.d.roll_edit_lane(), Some(s.lane(into)));
                    let change = |s: &mut Song| match then {
                        Then::Nothing => {}
                        Then::Hide => s.hide(&[into], true),
                        Then::Choose => {
                            let lane = s.lane(1);
                            s.d.roll_set_edit_lane(lane);
                        }
                    };
                    let before: Vec<_> = (0..4).map(|i| s.full(i)).collect();
                    if pencil {
                        let frame = s.d.roll_frame(axis, PitchAxis::new(10., 0.), 800., 400.);
                        let (from, to) = (at(200., 25.), at(300., 25.));
                        let mut p = RollPointer::default();
                        s.d.roll_mouse_down(&mut p, &frame, from, 1, Modifiers::NONE);
                        change(&mut s);
                        if drag {
                            s.d.roll_mouse_drag(&mut p, &frame, to, Modifiers::NONE);
                        }
                        let end = if drag { to } else { from };
                        s.d.roll_mouse_up(&mut p, &frame, end, Modifiers::NONE);
                    } else {
                        let frame = ExpressionFrame { axis, height: 96. };
                        let mut p = ExpressionStroke::default();
                        s.d.expression_began_in(PANE, &mut p, at(SIDE + 2., 20.));
                        change(&mut s);
                        if drag {
                            s.d.expression_moved_in(PANE, &mut p, &frame, at(SIDE + 40., 60.));
                        }
                        s.d.expression_ended_in(PANE, &mut p, &frame);
                    }
                    assert!(s.d.gesture().is_none());
                    let changed: Vec<usize> = (0..4).filter(|i| s.full(*i) != before[*i]).collect();
                    let wanted = match then {
                        Then::Nothing => vec![into],
                        _ => vec![],
                    };
                    let said = s.d.status() == Some(NOT_CHANGED);
                    if changed != wanted || said != (then == Then::Hide) {
                        let what = if pencil { "note" } else { "expression" };
                        wrong.push(format!(
                            "{what}, into {into}, {then:?}, drag {drag}: changed {changed:?}, said {said}"
                        ));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// An Exact Mode drag of notes on two tracks, one of which hides while
/// the panel is open: Apply moves the other one's only.
#[test]
fn exact_mode_leaves_a_track_that_hid_alone() {
    use vizdaw_app::piano_roll::{NoteHit, NoteZone, PitchAxis, RollHit};
    let mut s = song();
    s.whole(DetailEditorKind::PianoRoll);
    s.d.set_tool(Tool::Arrow);
    s.d.set_exact_mode(true);
    let events = vec![s.notes(0)[0], s.notes(1)[0]];
    s.select(&[0, 1], events.clone());
    let row = s.full(0).into_iter().find(|e| e.id == events[0]);
    let hit = RollHit::Note(Box::new(NoteHit {
        lane: s.lane(0),
        row: row.unwrap(),
        zone: NoteZone::Move,
    }));
    let before = s.all();
    let (from, to) = (Point { x: 0., y: 0. }, Point { x: 160., y: 0. });
    let modifiers = Modifiers::NONE;
    let axis = TimeAxis::new(96., 0);
    let frame = s.d.roll_frame(axis, PitchAxis::new(10., 0.), 800., 400.);
    let drag = [
        MachineEvent::Begin {
            hit: hit.clone(),
            from,
            modifiers,
        },
        MachineEvent::Move {
            hit: hit.clone(),
            from,
            to,
            modifiers,
        },
        MachineEvent::End {
            hit,
            from,
            to,
            modifiers,
        },
    ];
    s.d.roll_drag_events(&frame, &mut None, &drag);
    assert!(s.d.select_modify().is_open() && s.d.modify_acts_on_dragged_events());
    assert_eq!(s.all(), before);

    s.hide(&[1], true);
    assert!(s.d.apply_modify(), "{:?}", s.d.status());
    assert_eq!(s.on(1), before[1]);
    let tick = |shape: &Shape| shape.iter().find(|e| e.0 == events[0]).unwrap().1;
    assert_eq!(tick(&s.on(0)), tick(&before[0]) + Q);
}

/// Select Next and Previous Track have nothing to go to with every track
/// hidden.
#[test]
fn stepping_through_tracks_needs_one_in_sight() {
    use vizdaw_app::commands;
    let mut s = song();
    s.hide(&[0, 1, 2, 3], true);
    let mut wrong = vec![];
    for id in commands::TRACK_STEPS {
        if commands::enabled(id, &s.d) {
            wrong.push(format!("{id} is enabled"));
        }
        let said = commands::run(id, &[], &mut s.d)
            .map(|_| ())
            .map_err(|e| e.message);
        if said != Err("Every track is hidden.".to_owned()) {
            wrong.push(format!("{id}: {said:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(s.d.selected_lanes().is_empty());

    s.hide(&[2], false);
    for id in commands::TRACK_STEPS {
        assert!(commands::enabled(id, &s.d), "{id}");
        s.d.clear_selection();
        commands::run(id, &[], &mut s.d).unwrap();
        assert_eq!(s.d.selected_lanes(), [s.lanes[2]], "{id}");
    }
}

/// A fade menu or a gain click whose region's track hid.
#[test]
fn region_handles_leave_a_hidden_track_alone() {
    use vizdaw_app::audio_editor::handles::{FADE_SHAPES, RegionHandle};
    use vizdaw_app::region_handles::FadePick;
    let f = support::region_out_fake();
    let mut rows = f.lanes_of(3);
    rows.iter_mut().find(|l| l.id == 33).unwrap().hidden = true;
    f.set_lanes(3, rows);
    let f = Arc::new(f);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    let lane = LaneRef { seq: 3, lane: 33 };
    for shape in FADE_SHAPES {
        m.pick_fade(lane, 8, RegionHandle::FadeOut, FadePick::Shape(shape.0));
    }
    assert!(f.edits().is_empty());
    assert_eq!(m.status(), Some(NOT_CHANGED));
}

// ---- Typed text ----

/// A name typed before the track hid is kept: it was typed for it.
#[test]
fn a_typed_name_goes_to_the_track_that_hid() {
    let mut s = song();
    let region = s.region(1);
    s.pick(&[1]);
    s.d.edit_region_name(region, "Verse");
    s.hide(&[1], true);
    s.d.commit_region_name();
    let name = |s: &Song| s.d.blocks(s.lanes[1])[0].name.clone();
    assert_eq!(name(&s).as_deref(), Some("Verse"));
    // The status line says what was renamed, by its old name and its track.
    let track = s.d.lanes()[1].name.clone();
    let said = |s: &Song| s.d.status().map(str::to_owned);
    assert_eq!(
        said(&s),
        Some(format!(
            "A region without a name on the hidden track {track} is now named \u{201C}Verse\u{201D}."
        ))
    );
    s.d.edit_region_name(region, "Chorus");
    s.d.commit_region_name();
    assert_eq!(name(&s).as_deref(), Some("Chorus"));
    assert_eq!(
        said(&s),
        Some(format!(
            "Region \u{201C}Verse\u{201D} on the hidden track {track} is now named \u{201C}Chorus\u{201D}."
        ))
    );
    s.d.edit_region_name(region, " ");
    s.d.commit_region_name();
    assert_eq!(name(&s), None);
    assert_eq!(
        said(&s),
        Some(format!(
            "Region \u{201C}Chorus\u{201D} on the hidden track {track} has no name of its own now."
        ))
    );
    // In sight again, the name shows by itself.
    s.hide(&[1], false);
    s.d.set_status(None);
    s.d.edit_region_name(region, "Bridge");
    s.d.commit_region_name();
    assert_eq!(name(&s).as_deref(), Some("Bridge"));
    assert_eq!(said(&s), None);

    // A drum row's.
    assert!(s.d.mark_drum_lane(s.seq, s.lanes[2], true));
    s.whole(DetailEditorKind::DrumGrid);
    let l = s.d.drum_lanes()[0].clone();
    let key = vizdaw_app::drum_grid::DrumRowKey {
        lane: l.lane,
        row: l.rows[0].id,
    };
    s.hide(&[2], true);
    assert!(s.d.drum_rename(key, "Rim"));
    let rows = s.session.drum_lanes(s.seq).unwrap();
    assert_eq!(rows[0].rows[0].name, "Rim");
}

// ---- The list of hidden tracks, and the header's menu ----

/// The list has each hidden track with its kind and state, by the track's
/// own flags or its channel's, and agrees with the count.
#[test]
fn the_list_has_each_hidden_track() {
    let f = support::mixer_fake();
    let mut a = support::lane_row(30, "Guitar DI", false);
    a.kind = TrackKindRow::Audio;
    a.audio_out = Some(77);
    let seen = support::lane_row(31, "Bass", false);
    let mut b = support::lane_row(32, "Vocal guide", true);
    b.kind = TrackKindRow::Audio;
    b.solo = true;
    let mut c = support::lane_row(33, "Strings old", false);
    c.kind = TrackKindRow::Instrument;
    c.locked = true;
    for l in [&mut a, &mut b, &mut c] {
        l.hidden = true;
    }
    f.set_lanes(3, vec![a, seen, b, c]);
    f.edit_mixer(|m| {
        let mut strip = strip_row(500, "DI", StripKindRow::AudioPath { path: 77 });
        (strip.solo, strip.mute) = (true, true);
        m.strips.push(strip);
    });
    let mut m = DocumentModel::new(Arc::new(f)).unwrap();
    m.select(Some(3));
    let check = |m: &DocumentModel| {
        let rows = m.hidden_rows();
        let labels: Vec<String> = rows.iter().map(|r| r.label()).collect();
        assert_eq!(
            labels,
            [
                "Guitar DI, soloed, muted",
                "Vocal guide, soloed, muted",
                "Strings old, locked"
            ]
        );
        let ids: Vec<_> = rows.iter().map(|r| (r.seq, r.lane, r.kind)).collect();
        assert_eq!(
            ids,
            [
                (3, 30, TrackKindRow::Audio),
                (3, 32, TrackKindRow::Audio),
                (3, 33, TrackKindRow::Instrument)
            ]
        );
        assert_eq!(m.hidden_count_text().as_deref(), Some("3 hidden, 2 soloed"));
    };
    m.read_hidden_channels();
    check(&m);
}

/// Show in the list shows one track, in one undo step.
#[test]
fn show_brings_one_track_back() {
    use vizdaw_app::track_flags;
    let mut s = song();
    s.hide(&[1, 2], true);
    track_flags::show(s.seq, s.lanes[2], &mut s.d);
    let hidden: Vec<u64> = s.d.hidden_rows().iter().map(|r| r.lane).collect();
    assert_eq!(hidden, [s.lanes[1]]);
    s.d.undo();
    assert_eq!(s.d.hidden_rows().len(), 2, "one step");
}

/// The header menu acts on the clicked track, or on the whole selection
/// when the track is part of it; the selection stays.
#[test]
fn the_menu_acts_on_the_clicked_track_or_the_selection() {
    use vizdaw_app::track_flags::{self, targets};
    let mut s = song();
    let l = s.lanes.clone();
    s.d.select_track(l[0], false);
    s.d.select_track(l[1], true);
    assert_eq!(targets(&s.d, l[2]), [l[2]]);
    assert_eq!(targets(&s.d, l[1]), [l[0], l[1]]);
    let locked = |s: &Song| s.d.lanes().iter().map(|l| l.locked).collect::<Vec<_>>();
    assert_eq!(track_flags::lock_title_on(&s.d, &[l[2]]), "Lock Track");
    track_flags::perform_on("track.lock", &[l[2]], &mut s.d).unwrap();
    assert_eq!(locked(&s), [false, false, true, false]);
    assert_eq!(s.d.selected_lanes(), l[..2]);
    assert_eq!(track_flags::lock_title_on(&s.d, &[l[2]]), "Unlock Track");
    let both = targets(&s.d, l[0]);
    track_flags::perform_on("track.lock", &both, &mut s.d).unwrap();
    assert_eq!(locked(&s), [true, true, true, false]);
    s.d.undo();
    assert_eq!(locked(&s), [false, false, true, false], "one step");
    track_flags::perform_on("track.hide", &[l[3]], &mut s.d).unwrap();
    assert_eq!(s.d.hidden_rows()[0].lane, l[3]);
    assert_eq!(s.d.selected_lanes(), l[..2]);
}

/// Nothing is offered in a song without hidden or locked tracks until the
/// switch is on; a song that has one gets the ways to undo it.
#[test]
fn hide_and_lock_are_offered_where_a_track_has_them() {
    use vizdaw_app::track_flags::offered_in;
    let on = core_control::track_flags::OFFERED;
    let mut s = song();
    assert_eq!(offered_in(&s.d), on);
    s.hide(&[1], true);
    assert!(offered_in(&s.d));
    s.hide(&[1], false);
    assert_eq!(offered_in(&s.d), on);
    vizdaw_app::track_flags::perform_on("track.lock", &[s.lanes[0]], &mut s.d).ok();
    assert!(offered_in(&s.d));
}

/// A locked track's name does not change, and a name already typed is told.
#[test]
fn a_locked_track_is_not_renamed() {
    let mut s = song();
    let lane = s.lanes[0];
    let name = s.d.lanes()[0].name.clone();
    s.d.select_track(lane, false);
    assert!(vizdaw_app::commands::enabled("track.rename", &s.d));
    assert!(s.d.edit(EditCommand::Lane {
        edit: LaneEdit::SetLocked {
            seq: s.seq,
            lanes: vec![lane],
            locked: true,
        },
    }));
    assert!(!vizdaw_app::commands::enabled("track.rename", &s.d));
    let e = vizdaw_app::commands::perform_from_menu("track.rename", &mut s.d).unwrap_err();
    assert_eq!(e.dialog, None, "no field opens");
    let said = format!("{name} is locked. Nothing was changed.");
    assert_eq!(s.d.status(), Some(said.as_str()));
    s.d.rename_track(lane, " Verse ");
    let said = format!("{name} is locked. The new name \u{201C}Verse\u{201D} was not kept.");
    assert_eq!(s.d.status(), Some(said.as_str()));
    assert_eq!(s.d.lanes()[0].name, name);
    // Nothing typed, nothing said.
    s.d.set_status(None);
    s.d.rename_track(lane, &name);
    assert_eq!(s.d.status(), None);
}

/// The count and the list follow the channel of a hidden track by the
/// document's versions, whoever changed it, and through Undo.
#[test]
fn a_hidden_tracks_channel_is_followed() {
    use vizdaw_ffi::control::{ControlArg, ControlValue};
    let mut s = song();
    let after = s.lanes.last().copied();
    let next = s.session.new_track(s.seq, TrackKindRow::Audio, after);
    s.d.apply(next.unwrap());
    s.lanes.push(s.d.lanes().last().unwrap().id);
    assert!(!s.d.hidden_channels_stale(), "none is hidden");
    s.d.read_hidden_channels();
    assert!(s.d.mixer().is_none(), "nothing is read for none");
    s.hide(&[4], true);
    assert!(s.d.hidden_channels_stale());
    s.d.read_hidden_channels();
    let path = s.d.lanes()[4].audio_out.expect("a channel");
    let strips = &s.d.mixer().unwrap().snapshot().strips;
    let kind = StripKindRow::AudioPath { path };
    let strip = strips.iter().find(|x| x.kind == kind).unwrap().id;
    let look = |s: &mut Song| {
        assert!(s.d.hidden_channels_stale(), "the document moved");
        s.d.read_hidden_channels();
        assert!(!s.d.hidden_channels_stale());
        let row = s.d.hidden_rows().remove(0);
        (row.solo, row.mute)
    };
    let set = |s: &mut Song, what: &str, on: bool| {
        let arg = |name: &str, value| ControlArg {
            name: name.into(),
            value,
        };
        let id = ControlValue::Int {
            value: strip as i64,
        };
        let args = vec![
            arg("strip", id),
            arg(what, ControlValue::Flag { value: on }),
        ];
        let next = s.d.session().run_mixer("mixer.set_strip", args).unwrap();
        s.d.apply(next);
    };
    set(&mut s, "solo", true);
    assert_eq!(look(&mut s), (true, false));
    assert_eq!(s.d.hidden_count_text().unwrap(), "1 hidden, 1 soloed");
    s.d.undo();
    assert_eq!(look(&mut s), (false, false), "undone");
    assert_eq!(s.d.hidden_count_text().unwrap(), "1 hidden");
    set(&mut s, "mute", true);
    assert_eq!(look(&mut s), (false, true));
    set(&mut s, "mute", false);
    assert_eq!(look(&mut s), (false, false));
}

/// Make Mine changes the track, so a lock dims it.
#[test]
fn make_mine_is_off_on_a_locked_track() {
    for locked in [false, true] {
        let f = support::mixer_fake();
        let mut l = support::lane_row(30, "Strings", false);
        (l.co_producer, l.locked) = (true, locked);
        f.set_lanes(3, vec![l]);
        let mut m = DocumentModel::new(Arc::new(f)).unwrap();
        m.select(Some(3));
        m.select_track(30, false);
        let on = vizdaw_app::commands::enabled("track.make_mine", &m);
        assert_eq!(on, !locked);
    }
}

/// Deleting the track is refused, so a lock dims Delete Track too.
#[test]
fn delete_track_is_off_on_a_locked_track() {
    let mut s = song();
    s.pick(&[1]);
    let on = |s: &Song| vizdaw_app::commands::enabled("track.delete", &s.d);
    assert!(on(&s));
    vizdaw_app::commands::run("track.lock", &[], &mut s.d).unwrap();
    assert!(!on(&s));
    vizdaw_app::commands::run("track.lock", &[], &mut s.d).unwrap();
    assert!(on(&s));
}

/// Vox (30) hidden on path 77's channel (strip 500), on a fake whose
/// mixer can be refused.
fn channel_doc() -> (Arc<support::FakeSession>, DocumentModel) {
    let f = support::mixer_fake();
    let mut vox = support::lane_row(30, "Vox", false);
    vox.audio_out = Some(77);
    vox.hidden = true;
    f.set_lanes(3, vec![vox, support::lane_row(31, "Bass", false)]);
    let kind = StripKindRow::AudioPath { path: 77 };
    f.edit_mixer(|m| m.strips.push(strip_row(500, "DI", kind)));
    let f = Arc::new(f);
    let mut d = DocumentModel::new(f.clone()).unwrap();
    d.select(Some(3));
    (f, d)
}

/// The list's own read is refused: no alert, no second try at that
/// version, and a mixer opened there still asks for itself and says so.
#[test]
fn a_refused_background_read_is_quiet() {
    let refused = || {
        Some(vizdaw_ffi::VizError::Model {
            message: "No.".into(),
        })
    };
    let title = |d: &DocumentModel| d.alert.as_ref().map(|a| a.title.clone());
    let said = Some(vizdaw_app::mixer::MIXER_UNAVAILABLE.to_owned());

    // No mixer was made yet.
    let (f, mut d) = channel_doc();
    f.set_call_error("mixer", refused());
    assert!(d.hidden_channels_stale());
    d.read_hidden_channels();
    assert_eq!(title(&d), None);
    assert!(!d.hidden_channels_stale(), "not again at this version");
    assert!(!d.mixer_refused(), "a mixer may ask");
    assert!(!d.ensure_mixer());
    assert_eq!(title(&d), said);
    assert!(d.mixer_refused());

    // One was read before, and the document moves.
    let (f, mut d) = channel_doc();
    d.read_hidden_channels();
    f.edit_mixer(|m| m.strips.last_mut().unwrap().solo = true);
    f.set_call_error("mixer", refused());
    d.rename_track(31, "Low");
    d.read_hidden_channels();
    assert_eq!(title(&d), None);
    assert!(!d.hidden_channels_stale());
    assert!(d.mixer().unwrap().needs_refresh(&d), "behind, and says so");
    let reads = f.mixer_reads();
    d.read_hidden_channels();
    assert_eq!(f.mixer_reads(), reads);
    d.with_mixer(|m, d| m.refresh_if_needed(d));
    assert_eq!(title(&d), said);

    // It is asked again once the document moves.
    d.alert = None;
    f.set_call_error("mixer", None);
    d.rename_track(31, "Lower");
    assert!(d.hidden_channels_stale());
    d.read_hidden_channels();
    assert_eq!(d.hidden_count_text().as_deref(), Some("1 hidden, 1 soloed"));
}

/// An instrument's extra outputs are its track's channels too. However
/// many of them are soloed, the track counts once; a VCA never does.
#[test]
fn a_soloed_extra_output_counts_for_its_track() {
    let kinds = [
        StripKindRow::Instrument { dest: 8 },
        StripKindRow::InstrumentOutput { dest: 8, index: 1 },
        StripKindRow::InstrumentOutput { dest: 8, index: 2 },
        StripKindRow::InstrumentOutput { dest: 9, index: 1 },
    ];
    let count = |soloed: &[u64]| {
        let f = support::mixer_fake();
        let mut keys = support::lane_row(30, "Keys", false);
        keys.midi_dest = Some(8);
        keys.hidden = true;
        // Plays instrument 9 only by name: its sound goes to a path.
        let mut vox = support::lane_row(31, "Vox", false);
        (vox.midi_dest, vox.audio_out) = (Some(9), Some(77));
        vox.hidden = true;
        f.set_lanes(3, vec![keys, vox]);
        let plugin = |id, name: &str| {
            let mut d = support::dest_row(id, name);
            d.plugin = Some(vizdaw_ffi::snapshot::PluginRefRow {
                format: vizdaw_ffi::snapshot::PluginFormatTag::Clap,
                id: name.into(),
                name: name.into(),
                vendor: String::new(),
                version: String::new(),
            });
            d
        };
        f.set_destinations(vec![plugin(8, "Piano"), plugin(9, "Drums")]);
        f.edit_mixer(|m| {
            for (id, kind) in (500..).zip(kinds.clone()) {
                let mut s = strip_row(id, "Out", kind);
                s.solo = soloed.contains(&id);
                m.strips.push(s);
            }
            let mut vca = support::vca_row(1, "All", &[500, 501, 502], 0.0);
            vca.solo = true;
            m.vcas = vec![vca];
        });
        let mut d = DocumentModel::new(Arc::new(f)).unwrap();
        d.select(Some(3));
        d.read_hidden_channels();
        let solo: Vec<bool> = d.hidden_rows().iter().map(|r| r.solo).collect();
        assert!(!solo[1], "{soloed:?}: not its channel");
        d.hidden_count_text().unwrap()
    };
    assert_eq!(count(&[]), "2 hidden", "the VCA is not counted");
    assert_eq!(count(&[501]), "2 hidden, 1 soloed");
    assert_eq!(count(&[500, 501, 502]), "2 hidden, 1 soloed");
    assert_eq!(count(&[503]), "2 hidden");
}

/// The list after a read that failed with `e` and what `then` does: read
/// again, as it is owed.
fn read_again_after(e: vizdaw_ffi::VizError, then: fn(&support::FakeSession, &mut DocumentModel)) {
    let (f, mut d) = channel_doc();
    d.read_hidden_channels();
    f.edit_mixer(|m| m.strips.last_mut().unwrap().solo = true);
    d.rename_track(31, "Low");
    f.set_call_error("mixer", Some(e));
    d.read_hidden_channels();
    then(&f, &mut d);
    assert!(d.hidden_channels_stale(), "owed");
    f.set_call_error("mixer", None);
    d.read_hidden_channels();
    assert_eq!(d.hidden_count_text().as_deref(), Some("1 hidden, 1 soloed"));
}

#[test]
fn a_busy_background_read_is_no_refusal() {
    let message = "No.".into();
    read_again_after(vizdaw_ffi::VizError::Busy { message }, |_, _| {});
}

/// A plug-in that finishes loading may be what it waited for.
#[test]
fn a_refused_background_read_is_tried_when_the_plugins_change() {
    let message = "No.".into();
    read_again_after(vizdaw_ffi::VizError::Model { message }, |f, d| {
        assert!(!d.hidden_channels_stale());
        f.set_idle_slots_changed();
        d.idle();
    });
}
