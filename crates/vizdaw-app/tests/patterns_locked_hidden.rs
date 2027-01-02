//! Patterns on locked and hidden tracks: no way in changes a pattern of a
//! locked track, a press or a command says so once, and a hidden track's
//! pattern is left out by everything but an editor open on it. And a preset
//! loaded beside an open Step Editor.

use std::sync::Arc;
use std::time::{Duration, Instant};

use core_control::registry::ArgValue;
use core_control::{ErrorCode, pattern};
use vizdaw_app::clipboard::{self, EditPane};
use vizdaw_app::commands::{self, run};
use vizdaw_app::editor::{DetailEditorKind, DetailSlot, EditorTarget};
use vizdaw_app::{DocSession, DocumentModel, presets};
use vizdaw_ffi::Session;
use vizdaw_ffi::edit::{EditCommand, LaneEdit, RegionEdit};
use vizdaw_ffi::events::{EventKindRow, EventRow};
use vizdaw_ffi::selection::SelectionRow;
use vizdaw_ffi::snapshot::{PluginFormatTag, PluginRefRow, SlotStatus};
use vizdaw_ffi::step::StepInputRow;
use vizdaw_ffi::tracks::TrackKindRow;

const BAR: i64 = 61_440;
const PANE: DetailSlot = DetailSlot::Pane;
const LOCKED: &str = "Bass is locked. Nothing was changed.";

/// "Keys" and "Bass": each has a pattern over bars 1 and 2 (kick on the
/// first step) and a region with one note in bar 5.
struct Song {
    s: Arc<Session>,
    d: DocumentModel,
    seq: u64,
    lanes: Vec<u64>,
    patterns: Vec<u64>,
    regions: Vec<u64>,
}

fn int(name: &str, v: u64) -> (String, ArgValue) {
    (name.into(), ArgValue::Int(v as i64))
}

fn text(name: &str, v: &str) -> (String, ArgValue) {
    (name.into(), ArgValue::Text(v.into()))
}

fn song() -> Song {
    vizdaw_ffi::host::force_offline();
    let s = Session::new_empty().unwrap();
    let seq = s.snapshot().unwrap().sequences[0].id;
    let lane_edit = |edit| s.edit(EditCommand::Lane { edit }, None).unwrap();
    let ids = || -> Vec<u64> { s.lanes(seq).unwrap().iter().map(|l| l.id).collect() };
    for lane in ids() {
        lane_edit(LaneEdit::Remove { seq, lane });
    }
    for name in ["Keys", "Bass"] {
        let after = ids().last().copied();
        s.new_track(seq, TrackKindRow::Midi, after).unwrap();
        let (lane, name) = (*ids().last().unwrap(), name.to_owned());
        lane_edit(LaneEdit::Rename { seq, lane, name });
    }
    let lanes = ids();
    let mut d = DocumentModel::new(s.clone() as Arc<dyn DocSession>).unwrap();
    d.select(Some(seq));
    for &lane in &lanes {
        let args = [
            int("track", lane),
            int("tick", 0),
            int("length", 2 * BAR as u64),
        ];
        run("pattern.create", &args, &mut d).unwrap();
        assert!(d.edit(EditCommand::Region {
            edit: RegionEdit::Insert {
                seq,
                lane,
                tick: 4 * BAR,
                length: BAR,
                name: None,
                events: vec![EventRow {
                    pitch: 60,
                    velocity: 0x8000,
                    duration: 960,
                    ..EventRow::blank(0, 4 * BAR, EventKindRow::Note)
                }],
            },
        }));
    }
    let of = |pattern: bool| -> Vec<u64> {
        let on = |l: &u64| {
            let events = d.lane_events(seq, *l);
            let mut regions = events.iter().filter(|e| e.kind == EventKindRow::MidiRegion);
            regions.find(|e| e.pattern.is_some() == pattern).unwrap().id
        };
        lanes.iter().map(on).collect()
    };
    let (patterns, regions) = (of(true), of(false));
    for &region in &patterns {
        let row = s.pattern(region).unwrap().unwrap().rows[0].id;
        let steps = format!("64{}", " .".repeat(15));
        let args = [
            int("region", region),
            int("row", row),
            text("steps", &steps),
        ];
        run("pattern.set_steps", &args, &mut d).unwrap();
    }
    d.clear_selection();
    Song {
        s,
        d,
        seq,
        lanes,
        patterns,
        regions,
    }
}

impl Song {
    fn flag(&mut self, edit: LaneEdit) {
        assert!(self.d.edit(EditCommand::Lane { edit }));
    }

    fn lock(&mut self, at: usize, locked: bool) {
        let (seq, lanes) = (self.seq, vec![self.lanes[at]]);
        self.flag(LaneEdit::SetLocked { seq, lanes, locked });
    }

    fn hide(&mut self, at: usize, hidden: bool) {
        let (seq, lanes) = (self.seq, vec![self.lanes[at]]);
        self.flag(LaneEdit::SetHidden { seq, lanes, hidden });
    }

    /// The pattern of track `at` opens in the pane, which has the keys.
    fn open(&mut self, at: usize) {
        let target = EditorTarget::Region {
            seq: self.seq,
            lane: self.lanes[at],
            region: self.patterns[at],
        };
        self.d
            .open_detail(target, Some(DetailEditorKind::StepEditor));
        self.d.set_edit_pane(EditPane::Detail(PANE));
        self.d.select_step_row(PANE, self.row(at, 0), Some(0));
    }

    /// How many edits have been opened, with the one this opens (and drops)
    /// to find out.
    fn edits_begun(&mut self) -> u64 {
        let lane = (self.seq, self.lanes[0]);
        assert!(self.d.begin_gesture("Count", vec![lane]));
        let count = self.d.gesture_serial().unwrap();
        self.d.cancel_gesture();
        count
    }

    fn row(&self, at: usize, i: usize) -> u64 {
        let p = self.s.pattern(self.patterns[at]).unwrap().unwrap();
        p.rows[i].id
    }

    fn events(&self, at: usize) -> Vec<EventRow> {
        self.d.lane_events(self.seq, self.lanes[at]).to_vec()
    }

    fn song(&self) -> Vec<Vec<EventRow>> {
        vec![self.events(0), self.events(1)]
    }
}

type Act = Box<dyn Fn(&mut Song)>;

/// What the mouse does in the Step Editor on Bass.
fn presses() -> Vec<(&'static str, Act)> {
    vec![
        (
            "paint",
            Box::new(|s| {
                let row = s.row(1, 0);
                s.d.begin_step_stroke(PANE, row, 4);
                s.d.extend_step_stroke(PANE, row, 5);
                s.d.end_step_gesture();
            }),
        ),
        (
            "erase",
            Box::new(|s| {
                let row = s.row(1, 0);
                s.d.begin_step_stroke(PANE, row, 0);
                s.d.end_step_gesture();
            }),
        ),
        (
            "add a repeat",
            Box::new(|s| {
                let row = s.row(1, 0);
                s.d.add_step_repeat(PANE, row, 0);
            }),
        ),
        (
            "drag a velocity",
            Box::new(|s| {
                s.d.begin_lower_drag(PANE, 0, 0.9);
                s.d.extend_lower_drag(PANE, 0, 0.1);
                s.d.end_step_gesture();
            }),
        ),
        (
            "drag a row's end",
            Box::new(|s| {
                let row = s.row(1, 0);
                s.d.begin_row_end_drag(PANE, row);
                s.d.extend_row_end_drag(PANE, BAR / 2);
                s.d.end_step_gesture();
            }),
        ),
    ]
}

#[test]
fn a_press_in_the_step_editor_of_a_locked_track_changes_nothing() {
    let mut wrong = vec![];
    for (name, act) in presses() {
        let mut s = song();
        s.open(1);
        let before = s.song();
        act(&mut s);
        assert_ne!(s.song(), before, "{name}: on a free track");
        s.d.undo();
        assert_eq!(s.song(), before, "{name}: one step");
        s.lock(1, true);
        let (undo, sets) = (s.d.snapshot().undo_label.clone(), s.d.status_sets());
        let begun = s.edits_begun();
        act(&mut s);
        if s.song() != before || s.d.snapshot().undo_label != undo {
            wrong.push(format!("{name}: changed the song"));
        }
        let said = s.d.status_sets() - sets;
        if s.d.gesture().is_some() || s.edits_begun() != begun + 1 {
            wrong.push(format!("{name}: opened an edit"));
        }
        if said != 1 || s.d.status() != Some(LOCKED) {
            wrong.push(format!("{name}: {said} messages, {:?}", s.d.status()));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// What command `id` needs, for the pattern and the region of Bass.
fn args_of(s: &Song, id: &str) -> Vec<(String, ArgValue)> {
    let (region, row) = (int("region", s.patterns[1]), int("row", s.row(1, 0)));
    match id {
        "pattern.create" => vec![
            int("track", s.lanes[1]),
            int("tick", 8 * BAR as u64),
            int("length", BAR as u64),
        ],
        "pattern.to_notes" => vec![region],
        "pattern.from_notes" => vec![int("region", s.regions[1])],
        "pattern.set_steps" => vec![
            region,
            row,
            text("steps", &format!("64 64{}", " .".repeat(14))),
        ],
        "pattern.set_row" => vec![region, row, text("name", "Thud")],
        "pattern.add_row" => vec![region, int("note", 75), text("name", "Claves")],
        "pattern.remove_row" | "pattern.row_down" => vec![region, row],
        "pattern.row_up" => vec![region, int("row", s.row(1, 1))],
        "pattern.spread" => vec![region, row, int("hits", 5)],
        "pattern.turn" => vec![region, row, int("by", 1)],
        "pattern.set_swing" => vec![region, int("swing", 66)],
        "pattern.rename_row" => vec![text("name", "Thud")],
        "pattern.change_note" => vec![int("note", 77)],
        "pattern.hit_length" => vec![int("percent", 20)],
        _ => vec![],
    }
}

/// Every pattern command, by a key, a pad, the menu or a script: what it
/// changes on a free track it refuses on a locked one.
#[test]
fn no_pattern_command_changes_a_locked_track() {
    // They look, or set what Spread will place.
    let views = [
        "pattern.select",
        "pattern.next_row",
        "pattern.previous_row",
        "pattern.next_step",
        "pattern.previous_step",
        "pattern.next_bar",
        "pattern.previous_bar",
        "pattern.show_repeats",
        "pattern.fewer_hits",
        "pattern.more_hits",
    ];
    let mut wrong = vec![];
    for id in pattern::IDS {
        // The channel's read.
        if *id == "pattern.get" {
            continue;
        }
        let mut s = song();
        s.open(1);
        // Repeats Down needs one to take away.
        if *id == "pattern.repeats_down" {
            let args = args_of(&s, "pattern.repeats_up");
            run("pattern.repeats_up", &args, &mut s.d).unwrap();
        }
        if *id == "pattern.swing_down" {
            run("pattern.swing_up", &[], &mut s.d).unwrap();
        }
        let (args, before) = (args_of(&s, id), s.song());
        if let Err(e) = run(id, &args, &mut s.d) {
            wrong.push(format!("{id}: {} on a free track", e.message));
            continue;
        }
        let changes = s.song() != before;
        if changes == views.contains(id) {
            wrong.push(format!("{id}: changes the song: {changes}"));
        }
        while s.song() != before {
            s.d.undo();
        }
        s.open(1);
        s.lock(1, true);
        let got = run(id, &args, &mut s.d);
        if s.song() != before {
            wrong.push(format!("{id}: changed a locked track"));
        }
        match got {
            Ok(_) if changes => wrong.push(format!("{id}: no refusal")),
            Err(e) if !changes || e.message != LOCKED => {
                wrong.push(format!("{id}: {}", e.message));
            }
            _ => {}
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The Step Editor's own controls, and the offer to convert in the other
/// editors.
#[test]
fn the_other_ways_in_are_refused_too() {
    let mut s = song();
    s.open(1);
    s.lock(1, true);
    let before = s.song();
    let change = vizdaw_app::step_editor::RowChange {
        mute: Some(true),
        ..Default::default()
    };
    let row = s.row(1, 0);
    assert!(!s.d.change_step_row(s.patterns[1], row, change));
    assert_eq!(s.d.status(), Some(LOCKED));
    let cut: fn(&mut Song) -> bool = |s| run(clipboard::CUT, &[], &mut s.d).is_ok();
    let delete: fn(&mut Song) -> bool = |s| s.d.arrangement_delete_selected();
    for (name, act) in [("cut", cut), ("delete", delete)] {
        s.d.set_edit_pane(EditPane::Arrange);
        s.d.set_selection(SelectionRow {
            time_range: None,
            lanes: vec![],
            events: vec![s.patterns[1]],
        });
        s.d.set_status(None);
        assert!(!act(&mut s), "{name}");
        assert_eq!(s.d.status(), Some(LOCKED), "{name}");
    }
    assert_eq!(s.song(), before);
}

/// A played note goes into the pattern under the playhead. Locked, the
/// position stays, also when the step already is as played.
#[test]
fn step_entry_into_a_locked_pattern_is_refused_and_stays() {
    let mut s = song();
    s.open(1);
    s.d.select_track(s.lanes[1], false);
    s.d.locate(0);
    commands::perform_from_menu("step.entry", &mut s.d).unwrap();
    let kick = s.s.pattern(s.patterns[1]).unwrap().unwrap().rows[0].note;
    let played = |on| vizdaw_ffi::NoteInRow {
        pitch: kick,
        velocity: if on { 0x8000 } else { 0 },
        channel: 0,
        on,
    };
    let tick = |s: &Song| s.d.step_state_row().unwrap().tick;
    for _ in 0..2 {
        s.d.locate(0);
        s.d.receive_step_notes(&[played(true), played(false)]);
        assert!(tick(&s) > 0, "{:?}", s.d.status());
    }
    s.d.locate(0);
    s.lock(1, true);
    let (before, at) = (s.song(), tick(&s));
    let sets = s.d.status_sets();
    s.d.receive_step_notes(&[played(true), played(false)]);
    assert_eq!((s.d.status(), s.d.status_sets()), (Some(LOCKED), sets + 1));
    for input in [
        StepInputRow::Rest,
        StepInputRow::Tie,
        StepInputRow::DeleteLast,
    ] {
        assert_eq!(s.d.step_input(input).unwrap_err().message, LOCKED);
    }
    assert_eq!((s.song(), tick(&s)), (before, at));
    assert_eq!(s.d.last_transport().tick, 0);
}

/// Select All, and the edits after it, leave a hidden track's pattern out.
#[test]
fn a_hidden_tracks_pattern_is_left_out() {
    let mut s = song();
    s.hide(1, true);
    run(clipboard::SELECT_ALL, &[], &mut s.d).unwrap();
    assert_eq!(s.d.status(), Some("1 hidden track left out"));
    assert_eq!(s.d.selected_lanes(), [s.lanes[0]]);
    let before = s.song();
    assert!(s.d.arrangement_delete_selected());
    assert!(s.events(0).is_empty());
    assert_eq!(s.events(1), before[1]);
    s.d.undo();

    // Selected all the same (a script did it), nothing in the arrangement
    // reaches it.
    let run = |id: &'static str| -> Act {
        Box::new(move |s| {
            let _ = commands::perform_from_menu(id, &mut s.d);
        })
    };
    let acts: [(&str, Act); 5] = [
        ("cut", run(clipboard::CUT)),
        ("duplicate", run(clipboard::DUPLICATE)),
        ("convert", run("pattern.to_notes")),
        ("make", run("pattern.from_notes")),
        (
            "delete",
            Box::new(|s| {
                s.d.arrangement_delete_selected();
            }),
        ),
    ];
    for (name, act) in acts {
        s.d.set_selection(SelectionRow {
            time_range: None,
            lanes: vec![],
            events: vec![s.patterns[1], s.regions[1]],
        });
        act(&mut s);
        assert_eq!(s.song(), before, "{name}");
    }
}

/// An open Step Editor whose track hides stays open and keeps working, as
/// the Piano Roll does.
#[test]
fn an_open_step_editor_keeps_working_when_its_track_hides() {
    let mut s = song();
    s.open(1);
    s.d.select_track(s.lanes[1], false);
    s.d.start_step_entry().unwrap();
    s.hide(1, true);
    assert!(s.d.step_showing_in(PANE));
    assert!(s.d.step_view(PANE).is_some());
    assert!(s.d.step_entry_on(), "the editor shows its track");
    for (name, act) in presses() {
        let before = s.song();
        act(&mut s);
        assert_ne!(s.events(1), before[1], "{name}: {:?}", s.d.status());
        assert_eq!(s.events(0), before[0], "{name}");
        s.d.undo();
    }
    let before = s.song();
    run("pattern.toggle_step", &[], &mut s.d).unwrap();
    assert_ne!(s.events(1), before[1]);
    s.hide(1, false);
    assert!(s.d.step_showing_in(PANE));
}

/// A load is refused during a drag in the Step Editor, and neither a load
/// nor its undo moves what the editor shows and has selected.
#[test]
fn a_step_editor_stays_as_it_is_beside_a_preset() {
    let mut s = song();
    let strip = s.s.mixer().unwrap().strips[0].id;
    let compressor = PluginRefRow {
        format: PluginFormatTag::Builtin,
        id: "compressor".into(),
        name: "Compressor".into(),
        vendor: "VizDAW".into(),
        version: "1".into(),
    };
    s.s.add_insert(strip, None, compressor).unwrap();
    let slot = s.s.mixer().unwrap().strips[0].inserts[0].id;
    let until = Instant::now() + Duration::from_secs(20);
    let live = |s: &Session| {
        let slots = s.plugin_slots().unwrap();
        slots
            .iter()
            .any(|r| r.id == slot && r.status == SlotStatus::Live)
    };
    while !live(&s.s) {
        assert!(Instant::now() < until, "the effect never ran");
        s.s.idle().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    let snap = s.s.snapshot().unwrap();
    s.d.apply(snap);
    s.open(1);
    let shown = |s: &Song| format!("{:?}", s.d.step_view(PANE));
    let before = s.song();
    let load = |s: &Song| {
        let args = [int("slot", slot), text("preset", "Drum Smash")];
        presets::begin(presets::LOAD, &args, &s.d)
    };

    s.d.begin_step_stroke(PANE, s.row(1, 0), 4);
    assert_eq!(load(&s).unwrap_err().code, ErrorCode::Unavailable);
    s.d.cancel_gesture();
    assert_eq!(s.song(), before);

    let view = shown(&s);
    let work = load(&s).unwrap();
    presets::finish(presets::LOAD, work.run(), &mut s.d).unwrap();
    assert_eq!(s.d.status(), Some("Load Preset"));
    assert_eq!(shown(&s), view);
    s.d.undo();
    assert_eq!((shown(&s), s.song()), (view, before));
}
