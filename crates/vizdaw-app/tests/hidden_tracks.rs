//! Hidden tracks in the arrangement, on real sessions: they leave the rows
//! and the selection, no edit reaches what is on them from there, an
//! editor open on one keeps working, and exports keep them.

mod support;

use std::sync::Arc;

use support::{ext_dest, strip_row};
use vizdaw_app::arrangement::{DisplayRow, Modifiers};
use vizdaw_app::automation_lane::LaneHit;
use vizdaw_app::clipboard::{self, EditPane};
use vizdaw_app::editor::{DetailEditorKind, DetailSlot, EditorTarget, NudgeDirection, Tool};
use vizdaw_app::select_modify::{ConditionKind, PanelTask};
use vizdaw_app::step_entry::TRACK_HIDDEN;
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
    assert_eq!(m.hidden_count_text().as_deref(), Some("3 hidden, 1 soloed"));
    f.edit_mixer(|m| m.strips.iter_mut().for_each(|s| s.solo = s.id == 500));
    let m = DocumentModel::new(f).unwrap();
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
