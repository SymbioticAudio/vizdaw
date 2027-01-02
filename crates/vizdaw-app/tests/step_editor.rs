//! The Step Editor's model and commands (step sequencer plan Task 10),
//! over the real core: what opens it, the texts, the cells of the bar
//! shown, strokes and drags as one undo step each, the commands on the
//! selected step and row, and a pattern that goes away under the editor.

use std::sync::Arc;

use core_control::ErrorCode;
use core_control::pattern::OFFERED;
use core_control::registry::ArgValue;
use vizdaw_app::clipboard::{EditPane, NOTHING_SELECTED};
use vizdaw_app::commands::{enabled, is_on, perform_from_menu, perform_from_menu_in, run, run_in};
use vizdaw_app::editor::{
    DetailEditorKind, DetailSlot, DetailState, EditorLayout, EditorTarget, PaneSide, PaneView,
    TornId,
};
use vizdaw_app::step_editor::{Cell, LowerLane, StepFrame, create_in, frame, offer};
use vizdaw_app::testing::demo_fake;
use vizdaw_app::{DocSession, DocumentModel};
use vizdaw_ffi::co_producer_fixture::int as ffi_int;
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneEdit, LaneRef, RegionEdit, SequenceEdit};
use vizdaw_ffi::events::{EventKindRow, EventRow, MeterEntryRow};
use vizdaw_ffi::pattern::{
    PatternEdit, PatternRow, StepCell, StepRowRow, StepSizeRow, StepValueRow,
};
use vizdaw_ffi::tracks::TrackKindRow;
use vizdaw_ffi::{Session, TickRange, VizError};

const BAR: u64 = 61_440;
const PANE: DetailSlot = DetailSlot::Pane;
const LIMIT: &str =
    "This pattern would play more than 20,000 notes. Shorten the region or use fewer repeats.";

fn int(name: &str, v: u64) -> (String, ArgValue) {
    (name.into(), ArgValue::Int(v as i64))
}

fn text(name: &str, v: &str) -> (String, ArgValue) {
    (name.into(), ArgValue::Text(v.into()))
}

/// A demo song with a track holding a pattern of `length` at bar 1, and an
/// empty track.
struct Song {
    s: Arc<Session>,
    seq: u64,
    track: u64,
    pattern: u64,
    empty: u64,
}

impl Song {
    fn read(&self) -> PatternRow {
        self.s.pattern(self.pattern).unwrap().unwrap()
    }
    fn json(&self) -> String {
        self.s.debug_document_json()
    }
    /// Row `i`'s steps, as `pattern.set_steps` takes them.
    fn steps(&self, i: usize) -> String {
        self.s.pattern_read(self.pattern).unwrap().rows[i]
            .steps
            .clone()
    }
    fn target(&self) -> EditorTarget {
        EditorTarget::Region {
            seq: self.seq,
            lane: self.track,
            region: self.pattern,
        }
    }
}

fn new_pattern(s: &Session, track: u64, tick: u64, length: u64) {
    use vizdaw_ffi::co_producer_fixture::text;
    let args = vec![
        ffi_int("track", track),
        ffi_int("tick", tick),
        ffi_int("length", length),
        text("name", "Beat"),
    ];
    s.run_translated("pattern.create".into(), args).unwrap();
}

fn song_of(length: u64) -> (Song, DocumentModel) {
    vizdaw_ffi::host::force_offline();
    let s = Session::new_demo_audio().unwrap();
    let seq = s.snapshot().unwrap().sequences[0].id;
    let new_track = || {
        let ids = || -> Vec<u64> { s.lanes(seq).unwrap().iter().map(|l| l.id).collect() };
        let before = ids();
        s.new_track(seq, TrackKindRow::Instrument, None).unwrap();
        ids().into_iter().find(|l| !before.contains(l)).unwrap()
    };
    let track = new_track();
    let empty = new_track();
    new_pattern(&s, track, 0, length);
    let pattern = s.regions(seq, Some(track)).unwrap()[0].event;
    let mut doc = DocumentModel::new(s.clone() as Arc<dyn DocSession>).unwrap();
    doc.select(Some(seq));
    let song = Song {
        s,
        seq,
        track,
        pattern,
        empty,
    };
    (song, doc)
}

/// The song of two bars, the pattern open in the pane.
fn open(length: u64) -> (Song, DocumentModel) {
    let (fx, mut doc) = song_of(length);
    doc.open_detail(fx.target(), None);
    assert_eq!(doc.detail_kind_name(), "step_editor");
    (fx, doc)
}

/// Row `i` becomes `steps` steps of `size`, all off.
fn shape(fx: &Song, doc: &mut DocumentModel, i: usize, steps: u8, size: StepSizeRow) {
    let edit = PatternEdit::SetRow {
        region: fx.pattern,
        row: fx.read().rows[i].id,
        name: None,
        note: None,
        steps: Some(steps),
        size: Some(size),
        hit_len: None,
        mute: None,
    };
    assert!(
        doc.edit(EditCommand::Pattern { edit }),
        "{:?}",
        doc.status()
    );
}

/// Row `i`'s steps from the text of `pattern.set_steps`.
fn write(fx: &Song, doc: &mut DocumentModel, i: usize, steps: &str) {
    let args = [
        int("region", fx.pattern),
        int("row", fx.read().rows[i].id),
        text("steps", steps),
    ];
    run("pattern.set_steps", &args, doc).unwrap();
}

/// Only the first `n` rows stay.
fn keep_rows(fx: &Song, doc: &mut DocumentModel, n: usize) {
    for r in &fx.read().rows[n..] {
        let args = [int("region", fx.pattern), int("row", r.id)];
        run("pattern.remove_row", &args, doc).unwrap();
    }
}

fn meter(fx: &Song, doc: &mut DocumentModel, entries: &[(i64, u8, u8)]) {
    let meter = entries
        .iter()
        .map(|&(tick, num, den)| MeterEntryRow {
            tick,
            num,
            den,
            sharps: 0,
            minor: false,
        })
        .collect();
    let edit = SequenceEdit::SetMeter { seq: fx.seq, meter };
    assert!(doc.edit(EditCommand::Sequence { edit }));
}

fn shown(doc: &DocumentModel) -> StepFrame {
    frame(doc, PANE).unwrap()
}

/// The cells of row `i` in the bar shown.
fn cells(doc: &DocumentModel, i: usize) -> Vec<Cell> {
    let f = shown(doc);
    let row = f.rows[i].id;
    f.cells.into_iter().filter(|c| c.row == row).collect()
}

fn key(id: &str, doc: &mut DocumentModel) {
    if let Err(e) = perform_from_menu(id, doc) {
        panic!("{id}: {}", e.message);
    }
}

/// `doc`'s undo goes back to `before` in one step.
fn one_undo(fx: &Song, doc: &mut DocumentModel, before: &str) {
    assert_ne!(fx.json(), before, "something changed");
    doc.undo();
    assert_eq!(fx.json(), before, "one undo step");
}

// Opening

#[test]
fn double_click_opens_a_pattern_here() {
    let (fx, mut doc) = song_of(BAR);
    let block = doc.blocks(fx.track)[0].clone();
    doc.open_block_detail(fx.track, &block);
    let d = doc.layout().detail.clone().unwrap();
    assert_eq!(d.kind, DetailEditorKind::StepEditor);
    assert_eq!(d.target, fx.target());
    let f = shown(&doc);
    assert_eq!(f.name, "Beat");
    assert_eq!(f.view.region, fx.pattern);
    assert_eq!((f.view.row, f.view.step, f.view.bar), (f.rows[0].id, 0, 0));
    assert_eq!(f.view.lower, LowerLane::Velocity);
    let names: Vec<&str> = f.rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["Kick", "Snare", "Closed Hi-Hat"]);
    // The menu's named editors still open what they say.
    doc.open_block_detail_with(fx.track, &block, Some(DetailEditorKind::PianoRoll));
    assert_eq!(doc.detail_kind_name(), "piano_roll");
}

#[test]
fn command_6_on_a_track_without_a_pattern_offers_create() {
    let (fx, mut doc) = song_of(BAR);
    doc.select_track(fx.empty, false);
    key("editors.step_editor", &mut doc);
    assert_eq!(doc.detail_kind_name(), "step_editor");
    assert!(frame(&doc, PANE).is_none());
    let o = offer(&doc, PANE).unwrap();
    assert_eq!(o.button, "Create Pattern");
    assert_eq!(o.command, "pattern.create");
    assert!(enabled("pattern.create", &doc));
    let before = fx.json();
    key("pattern.create", &mut doc);
    let made = fx.s.regions(fx.seq, Some(fx.empty)).unwrap();
    assert_eq!(made.len(), 1);
    assert_eq!((made[0].tick, made[0].length), (0, 4 * BAR));
    assert_eq!(shown(&doc).view.region, made[0].event);
    assert!(offer(&doc, PANE).is_none());
    // Undo takes it away, and the editor with it.
    one_undo(&fx, &mut doc, &before);
    assert_eq!(doc.detail_kind_name(), "none");
    // On the track with the pattern ⌘6 opens it.
    doc.select_track(fx.track, false);
    key("editors.step_editor", &mut doc);
    assert_eq!(shown(&doc).view.region, fx.pattern);
}

#[test]
fn other_regions_still_open_as_before() {
    let (fx, mut doc) = song_of(BAR);
    new_pattern(&fx.s, fx.track, 2 * BAR, BAR);
    let notes = fx.s.regions(fx.seq, Some(fx.track)).unwrap()[1].event;
    fx.s.run_translated("pattern.to_notes".into(), vec![ffi_int("region", notes)])
        .unwrap();
    doc.apply(fx.s.snapshot().unwrap());
    let blocks = doc.blocks(fx.track).to_vec();
    doc.open_block_detail_with(fx.track, &blocks[1], Some(DetailEditorKind::List));
    // A pattern does not become the last-used editor.
    doc.open_block_detail(fx.track, &blocks[0]);
    assert_eq!(doc.detail_kind_name(), "step_editor");
    assert_eq!(doc.layout().last_kind, DetailEditorKind::List);
    doc.open_block_detail(fx.track, &blocks[1]);
    assert_eq!(doc.detail_kind_name(), "list");
    let w = doc.tear_off(DetailEditorKind::StepEditor).unwrap();
    assert_eq!(doc.layout().last_kind, DetailEditorKind::List);
    doc.set_window_kind(w, DetailEditorKind::PianoRoll);
    doc.set_window_kind(w, DetailEditorKind::StepEditor);
    assert_eq!(doc.layout().last_kind, DetailEditorKind::PianoRoll);
}

#[test]
fn older_and_unknown_layouts_open() {
    let old =
        r#"{"detail":{"kind":"drumGrid","target":{"lane":{"seq":3,"lane":31}}},"lastKind":"list"}"#;
    let l = EditorLayout::decode(Some(old));
    assert_eq!(l.detail.unwrap().kind, DetailEditorKind::DrumGrid);
    assert_eq!(l.last_kind, DetailEditorKind::List);
    let newer = r#"{"detail":{"kind":"hologram","target":{"lane":{"seq":3,"lane":31}}},"lastKind":"hologram",
        "windows":[{"id":4,"detail":{"kind":"hologram","target":{"lane":{"seq":3,"lane":31}}}}]}"#;
    let l = EditorLayout::decode(Some(newer));
    assert_eq!(l.detail.unwrap().kind, DetailEditorKind::PianoRoll);
    assert_eq!(l.last_kind, DetailEditorKind::PianoRoll);
    assert_eq!(l.windows.len(), 1);
    assert_eq!(l.windows[0].detail.kind, DetailEditorKind::PianoRoll);
    let target = EditorTarget::Region {
        seq: 3,
        lane: 31,
        region: 7,
    };
    let d = DetailState::new(DetailEditorKind::StepEditor, target);
    let json = serde_json::to_value(&d).unwrap();
    assert_eq!(json["kind"], "stepEditor");
    assert_eq!(serde_json::from_value::<DetailState>(json).unwrap(), d);
    // It is never the last-used editor, whatever a file says.
    let l = EditorLayout::decode(Some(r#"{"lastKind":"stepEditor"}"#));
    assert_eq!(l.last_kind, DetailEditorKind::PianoRoll);
}

#[test]
fn it_shows_only_beside_a_pattern() {
    let kind = DetailEditorKind::StepEditor;
    assert!(kind.is_available(true));
    assert_eq!(kind.is_available(false), OFFERED);
    let views = |doc: &DocumentModel| {
        let row = vizdaw_app::view::layout_row(doc, &[], &[]);
        row.views[0].panes[1].views.clone()
    };
    let (fx, mut doc) = song_of(BAR);
    assert!(views(&doc).contains(&"step_editor".to_owned()));
    assert!(enabled("editors.step_editor", &doc));
    let arg = [int("region", fx.pattern)];
    run("pattern.to_notes", &arg, &mut doc).unwrap();
    assert_eq!(views(&doc).contains(&"step_editor".to_owned()), OFFERED);
    for id in ["editors.step_editor", "editors.step_editor_window"] {
        assert_eq!(enabled(id, &doc), OFFERED, "{id}");
        assert_eq!(perform_from_menu(id, &mut doc).is_ok(), OFFERED, "{id}");
    }
    if !OFFERED {
        assert_eq!(doc.detail_kind_name(), "none");
        assert!(perform_from_menu("pattern.create", &mut doc).is_err());
    }
}

// Texts

#[test]
fn the_header_says_when_the_rows_meet() {
    let (fx, mut doc) = open(12 * BAR);
    keep_rows(&fx, &mut doc, 2);
    let meets = |doc: &DocumentModel| shown(doc).meets;
    shape(&fx, &mut doc, 0, 4, StepSizeRow::Quarter);
    shape(&fx, &mut doc, 1, 6, StepSizeRow::Quarter);
    assert_eq!(meets(&doc), "Rows meet every 3 bars");
    let at: Vec<i64> = [3, 6, 9].map(|b| b * BAR as i64).to_vec();
    assert_eq!(shown(&doc).overview.meets, at);
    meter(&fx, &mut doc, &[(0, 3, 4)]);
    assert_eq!(meets(&doc), "Rows meet every 4 bars");
    meter(&fx, &mut doc, &[(0, 4, 4)]);
    shape(&fx, &mut doc, 0, 5, StepSizeRow::Quarter);
    shape(&fx, &mut doc, 1, 5, StepSizeRow::Quarter);
    assert_eq!(meets(&doc), "Rows meet every 5 beats");
    shape(&fx, &mut doc, 0, 4, StepSizeRow::Quarter);
    shape(&fx, &mut doc, 1, 16, StepSizeRow::Sixteenth);
    assert_eq!(meets(&doc), "Rows meet every bar");
    // 63 and 64 sixteenths: 252 bars.
    shape(&fx, &mut doc, 0, 63, StepSizeRow::Sixteenth);
    shape(&fx, &mut doc, 1, 64, StepSizeRow::Sixteenth);
    assert_eq!(meets(&doc), "Rows rarely meet");
    assert!(shown(&doc).overview.meets.is_empty());
    // Bars of two lengths in the region: beats.
    shape(&fx, &mut doc, 0, 4, StepSizeRow::Quarter);
    shape(&fx, &mut doc, 1, 6, StepSizeRow::Quarter);
    meter(&fx, &mut doc, &[(0, 4, 4), (BAR as i64, 3, 4)]);
    assert_eq!(meets(&doc), "Rows meet every 12 beats");
}

#[test]
fn a_row_says_its_length_in_words() {
    let (fx, mut doc) = open(2 * BAR);
    let words = |doc: &DocumentModel| shown(doc).rows[0].words.clone();
    assert_eq!(words(&doc), "1 bar");
    for (steps, size, want) in [
        (12, StepSizeRow::Sixteenth, "3 beats"),
        (6, StepSizeRow::QuarterT, "6 in a bar"),
        (12, StepSizeRow::QuarterT, "2 bars"),
        (1, StepSizeRow::Quarter, "1 beat"),
        (4, StepSizeRow::QuarterT, "2.67 beats"),
    ] {
        shape(&fx, &mut doc, 0, steps, size);
        assert_eq!(words(&doc), want);
    }
    let r = &shown(&doc).rows[0];
    assert_eq!((r.note, r.note_name.as_str()), (36, "C2"));
    assert_eq!((r.steps, r.size), (4, "1/4T"));
}

#[test]
fn a_cell_says_what_it_is() {
    let (fx, mut doc) = open(2 * BAR);
    write(&fx, &mut doc, 0, ". . . . 100x3 100 . . . . . . . . . .");
    let c = cells(&doc, 0);
    assert_eq!(c[4].name, "Kick step 5, velocity 100, 3 repeats");
    assert_eq!((c[4].velocity, c[4].repeats), (100, 3));
    assert_eq!(c[5].name, "Kick step 6, velocity 100");
    assert_eq!(c[3].name, "Kick step 4, off");
    write(&fx, &mut doc, 0, ". . . . . . . . . . . . . . . .");
    assert_eq!(cells(&doc, 0)[4].name, "Kick step 5, off");
    key("pattern.next_bar", &mut doc);
    assert_eq!(cells(&doc, 0)[4].name, "Kick step 5, off, later pass");
}

// Drawing data

#[test]
fn six_quarters_show_two_later_steps_in_bar_2() {
    let (fx, mut doc) = open(3 * BAR);
    shape(&fx, &mut doc, 0, 6, StepSizeRow::Quarter);
    let of = |doc: &DocumentModel| -> Vec<(u32, bool)> {
        cells(doc, 0)
            .iter()
            .map(|c| (c.step, c.later_pass))
            .collect()
    };
    assert_eq!(of(&doc), [(0, false), (1, false), (2, false), (3, false)]);
    assert_eq!(shown(&doc).rows[0].end, None);
    key("pattern.next_bar", &mut doc);
    assert_eq!(of(&doc), [(4, false), (5, false), (0, true), (1, true)]);
    let q = 15_360;
    assert_eq!(shown(&doc).rows[0].end, Some(6 * q));
    let c = cells(&doc, 0);
    assert_eq!((c[2].start, c[2].end), (6 * q, 7 * q));
    let bar = shown(&doc).bar;
    assert_eq!((bar.index, bar.count, bar.number), (1, 3, 2));
    assert_eq!((bar.start, bar.end), (4 * q, 8 * q));
    assert_eq!(bar.beats, [4 * q, 5 * q, 6 * q, 7 * q]);
}

#[test]
fn a_split_pattern_shows_its_steps_in_place() {
    let (fx, mut doc) = open(2 * BAR);
    write(&fx, &mut doc, 0, "100 . . . . . . . 90 . . . . . . .");
    let edit = RegionEdit::Split {
        regions: vec![fx.pattern],
        at: 30_720,
    };
    assert!(doc.edit(EditCommand::Region { edit }));
    let second = fx.s.regions(fx.seq, Some(fx.track)).unwrap()[1].event;
    assert_eq!(fx.s.pattern(second).unwrap().unwrap().phase, 30_720);
    let select = [int("region", second)];
    run("pattern.select", &select, &mut doc).unwrap();
    assert_eq!(shown(&doc).view.region, second);
    // The first bar is only half in the region.
    let c = cells(&doc, 0);
    let steps: Vec<u32> = c.iter().map(|c| c.step).collect();
    assert_eq!(steps, [8, 9, 10, 11, 12, 13, 14, 15]);
    assert_eq!((c[0].start, c[0].end), (30_720, 34_560));
    assert_eq!(c[0].velocity, 90);
    assert!(c.iter().all(|c| !c.later_pass));
    assert_eq!(shown(&doc).rows[0].end, None);
    key("pattern.next_bar", &mut doc);
    let c = cells(&doc, 0);
    assert_eq!((c[0].step, c[0].start, c[0].velocity), (0, 61_440, 100));
}

#[test]
fn cells_follow_the_songs_bars_over_a_meter_change() {
    let (fx, mut doc) = open(3 * BAR);
    shape(&fx, &mut doc, 0, 4, StepSizeRow::Quarter);
    meter(&fx, &mut doc, &[(0, 4, 4), (BAR as i64, 3, 4)]);
    let q = 15_360;
    let bars = |doc: &DocumentModel| {
        let f = shown(doc);
        let c: Vec<u32> = cells(doc, 0).iter().map(|c| c.step).collect();
        (f.bar.number, f.bar.start, f.bar.end, c)
    };
    assert_eq!(bars(&doc), (1, 0, 4 * q, vec![0, 1, 2, 3]));
    assert_eq!(shown(&doc).bar.count, 4);
    key("pattern.next_bar", &mut doc);
    assert_eq!(bars(&doc), (2, 4 * q, 7 * q, vec![0, 1, 2]));
    key("pattern.next_bar", &mut doc);
    assert_eq!(bars(&doc), (3, 7 * q, 10 * q, vec![3, 0, 1]));
    // The last bar is cut by the region's end, and there is none after it.
    key("pattern.next_bar", &mut doc);
    assert_eq!(bars(&doc), (4, 10 * q, 12 * q, vec![2, 3]));
    key("pattern.next_bar", &mut doc);
    assert_eq!(shown(&doc).bar.number, 4);
    let starts: Vec<i64> = shown(&doc).overview.bars.iter().map(|b| b.start).collect();
    assert_eq!(starts, [0, 4 * q, 7 * q, 10 * q]);
    // A click in the overview.
    doc.show_step_bar(PANE, 0);
    assert_eq!(shown(&doc).bar.number, 1);
}

#[test]
fn a_step_wider_than_the_bars_end_is_cut_there() {
    let (fx, mut doc) = open(2 * BAR);
    shape(&fx, &mut doc, 0, 5, StepSizeRow::QuarterT);
    meter(&fx, &mut doc, &[(0, 5, 8)]);
    // A bar is 38,400 ticks and a step 10,240: the fourth crosses its end.
    let c = cells(&doc, 0);
    assert_eq!((c[3].step, c[3].start, c[3].end), (3, 30_720, 38_400));
    key("pattern.next_bar", &mut doc);
    let c = cells(&doc, 0);
    assert_eq!((c[0].step, c[0].start, c[0].end), (3, 38_400, 40_960));
}

#[test]
fn the_overview_has_the_hits_that_play() {
    let (fx, mut doc) = open(2 * BAR);
    write(&fx, &mut doc, 0, "100x2 . . . . . . . . . . . . . . .");
    write(&fx, &mut doc, 1, ". . . . 80 . . . . . . . . . . .");
    let f = shown(&doc);
    let hits: Vec<(u32, i64, u8)> = f
        .overview
        .hits
        .iter()
        .map(|h| (h.row, h.tick, h.velocity))
        .collect();
    let b = BAR as i64;
    assert_eq!(
        hits,
        [
            (0, 0, 100),
            (0, 1_920, 100),
            (1, 15_360, 80),
            (0, b, 100),
            (0, b + 1_920, 100),
            (1, b + 15_360, 80),
        ]
    );
    assert_eq!((f.overview.start, f.overview.end), (0, 2 * b));
}

// Edits

#[test]
fn a_click_changes_one_step() {
    let (fx, mut doc) = open(2 * BAR);
    let row = fx.read().rows[0].id;
    let before = fx.json();
    doc.begin_step_stroke(PANE, row, 4);
    assert!(doc.gesture_open());
    doc.end_step_gesture();
    assert!(!doc.gesture_open());
    assert_eq!(fx.steps(0), ". . . . 100 . . . . . . . . . . .");
    assert_eq!((shown(&doc).view.row, shown(&doc).view.step), (row, 4));
    assert_eq!(doc.snapshot().undo_label.as_deref(), Some("Change Steps"));
    let on = fx.json();
    doc.begin_step_stroke(PANE, row, 4);
    doc.end_step_gesture();
    assert_eq!(fx.steps(0), ". . . . . . . . . . . . . . . .");
    one_undo(&fx, &mut doc, &on);
    one_undo(&fx, &mut doc, &before);
}

#[test]
fn a_click_on_a_later_pass_changes_the_original() {
    let (fx, mut doc) = open(3 * BAR);
    shape(&fx, &mut doc, 0, 6, StepSizeRow::Quarter);
    key("pattern.next_bar", &mut doc);
    let c = cells(&doc, 0)[3].clone();
    assert!(c.later_pass);
    doc.begin_step_stroke(PANE, c.row, c.step);
    doc.end_step_gesture();
    assert_eq!(fx.steps(0), ". 100 . . . .");
    assert_eq!(shown(&doc).view.bar, 1, "the bar shown stays");
    doc.show_step_bar(PANE, 0);
    assert_eq!(cells(&doc, 0)[1].velocity, 100);
}

#[test]
fn a_paint_over_five_steps_is_one_undo_step() {
    let (fx, mut doc) = open(2 * BAR);
    write(&fx, &mut doc, 0, ". . 70x2 . . . . . . . . . . . . .");
    let row = fx.read().rows[0].id;
    let before = fx.json();
    doc.begin_step_stroke(PANE, row, 0);
    for step in 1..5 {
        doc.extend_step_stroke(PANE, row, step);
    }
    // Back over a painted one, and past the row's end: nothing more.
    doc.extend_step_stroke(PANE, row, 3);
    doc.extend_step_stroke(PANE, row, 64);
    doc.end_step_gesture();
    let painted = "100 100 70x2 100 100 . . . . . . . . . . .";
    assert_eq!(fx.steps(0), painted, "a step that is on keeps its values");
    one_undo(&fx, &mut doc, &before);
    // From a step that is on it erases.
    write(&fx, &mut doc, 0, painted);
    let before = fx.json();
    doc.begin_step_stroke(PANE, row, 1);
    for step in [2, 3, 9] {
        doc.extend_step_stroke(PANE, row, step);
    }
    doc.end_step_gesture();
    assert_eq!(fx.steps(0), "100 . . . 100 . . . . . . . . . . .");
    one_undo(&fx, &mut doc, &before);
}

#[test]
fn a_stroke_stays_on_its_row_and_pattern() {
    let (fx, mut doc) = open(2 * BAR);
    let rows = fx.read().rows;
    doc.begin_step_stroke(PANE, rows[0].id, 0);
    doc.extend_step_stroke(PANE, rows[1].id, 5);
    let w = DetailSlot::Window(TornId(9));
    doc.extend_step_stroke(w, rows[0].id, 2);
    doc.extend_step_stroke(PANE, rows[0].id, 1);
    doc.end_step_gesture();
    assert_eq!(fx.steps(0), "100 100 . . . . . . . . . . . . . .");
    assert_eq!(fx.steps(1), ". . . . . . . . . . . . . . . .");
    // A row this pattern does not have.
    let before = fx.json();
    doc.begin_step_stroke(PANE, 99, 0);
    assert!(!doc.gesture_open());
    doc.begin_step_stroke(PANE, rows[0].id, 16);
    assert!(!doc.gesture_open());
    assert_eq!(fx.json(), before);
}

#[test]
fn a_velocity_drag_is_one_undo_step() {
    let (fx, mut doc) = open(2 * BAR);
    write(&fx, &mut doc, 0, "100 100x2 . 100 . . . . . . . . . . . .");
    let before = fx.json();
    doc.begin_lower_drag(PANE, 0, 0.5);
    assert_eq!(fx.steps(0), "64 100x2 . 100 . . . . . . . . . . . .");
    doc.extend_lower_drag(PANE, 1, 1.0);
    doc.extend_lower_drag(PANE, 2, 1.0);
    doc.extend_lower_drag(PANE, 3, -3.0);
    doc.extend_lower_drag(PANE, 3, f64::NAN);
    doc.end_step_gesture();
    assert_eq!(fx.steps(0), "64 127x2 . 1 . . . . . . . . . . . .");
    assert_eq!(shown(&doc).view.step, 3);
    one_undo(&fx, &mut doc, &before);
    // Repeats, with the lower lane on them.
    key("pattern.show_repeats", &mut doc);
    assert!(is_on("pattern.show_repeats", &doc));
    doc.begin_lower_drag(PANE, 0, 0.37);
    doc.extend_lower_drag(PANE, 1, 0.0);
    doc.end_step_gesture();
    assert_eq!(fx.steps(0), "100x3 100 . 100 . . . . . . . . . . . .");
    let f = shown(&doc);
    assert_eq!(f.lower.lane, LowerLane::Repeats);
    let bars: Vec<(u32, f64, String)> = f
        .lower
        .bars
        .iter()
        .map(|b| (b.step, b.height, b.label.clone()))
        .collect();
    assert_eq!(
        bars,
        [
            (0, 0.375, "3".into()),
            (1, 0.125, "1".into()),
            (3, 0.125, "1".into())
        ]
    );
    one_undo(&fx, &mut doc, &before);
}

#[test]
fn a_row_end_drag_is_one_undo_step() {
    let (fx, mut doc) = open(2 * BAR);
    write(&fx, &mut doc, 0, "100 . . . . . . . . . . . . . . 90");
    let row = fx.read().rows[0].id;
    let before = fx.json();
    let end = shown(&doc).rows[0].end.unwrap();
    assert_eq!(end, BAR as i64);
    doc.begin_row_end_drag(PANE, row);
    doc.extend_row_end_drag(PANE, end - 4 * 3_840 + 100);
    assert_eq!(fx.read().rows[0].steps.len(), 12);
    // Out again: the step that went is back.
    doc.extend_row_end_drag(PANE, end + 2 * 3_840);
    doc.end_step_gesture();
    assert_eq!(fx.steps(0), "100 . . . . . . . . . . . . . . 90 . .");
    assert_eq!(doc.snapshot().undo_label.as_deref(), Some("Change Row"));
    one_undo(&fx, &mut doc, &before);
    for (to, steps) in [(i64::MIN, 1), (i64::MAX, 64)] {
        doc.begin_row_end_drag(PANE, row);
        doc.extend_row_end_drag(PANE, to);
        doc.end_step_gesture();
        assert_eq!(fx.read().rows[0].steps.len(), steps);
        one_undo(&fx, &mut doc, &before);
    }
    // Let go where it was taken: nothing to undo.
    let label = doc.snapshot().undo_label.clone();
    doc.begin_row_end_drag(PANE, row);
    doc.extend_row_end_drag(PANE, end + 3 * 3_840);
    doc.extend_row_end_drag(PANE, end);
    doc.end_step_gesture();
    assert_eq!(doc.snapshot().undo_label, label);
    assert_eq!(fx.json(), before);
}

#[test]
fn escape_puts_the_row_back() {
    let (fx, mut doc) = open(2 * BAR);
    let row = fx.read().rows[0].id;
    let before = fx.json();
    let label = doc.snapshot().undo_label.clone();
    doc.begin_step_stroke(PANE, row, 0);
    doc.extend_step_stroke(PANE, row, 1);
    assert_ne!(fx.json(), before);
    doc.cancel_step_gesture();
    assert_eq!(fx.json(), before);
    assert_eq!(doc.snapshot().undo_label, label);
    // What still comes from that press does nothing.
    doc.extend_step_stroke(PANE, row, 2);
    doc.end_step_gesture();
    assert_eq!(fx.json(), before);
    assert!(!doc.gesture_open());
}

/// The editor closes, or shows something else, under a drag.
#[test]
fn a_drag_ends_with_its_editor() {
    let leave: [fn(&Song, &mut DocumentModel); 2] = [
        |_, doc| doc.close_detail(),
        |fx, doc| doc.open_detail(fx.target(), Some(DetailEditorKind::List)),
    ];
    for leave in leave {
        let (fx, mut doc) = open(2 * BAR);
        let row = fx.read().rows[0].id;
        let before = fx.json();
        doc.begin_step_stroke(PANE, row, 0);
        assert_ne!(fx.json(), before);
        leave(&fx, &mut doc);
        assert!(!doc.gesture_open());
        assert_eq!(fx.json(), before);
        doc.end_step_gesture();
        assert_eq!(fx.json(), before);
    }
}

#[test]
fn a_drag_of_another_editor_is_left_alone() {
    let (fx, mut doc) = open(2 * BAR);
    let row = fx.read().rows[0].id;
    assert!(doc.begin_gesture("Move", vec![(fx.seq, fx.track)]));
    let serial = doc.gesture_serial();
    doc.begin_step_stroke(PANE, row, 0);
    assert_eq!(doc.status(), Some("Finish the drag first."));
    doc.end_step_gesture();
    doc.cancel_step_gesture();
    assert_eq!(doc.gesture_serial(), serial);
    assert_eq!(fx.steps(0), ". . . . . . . . . . . . . . . .");
}

#[test]
fn the_keys_change_the_selected_step() {
    let (fx, mut doc) = open(2 * BAR);
    let first = |fx: &Song| fx.steps(0).split(' ').next().unwrap().to_owned();
    let label = |doc: &DocumentModel| doc.snapshot().undo_label.clone();
    // On a step that is off there is nothing to make louder.
    let before = label(&doc);
    let e = perform_from_menu("pattern.velocity_up", &mut doc).unwrap_err();
    assert_eq!(e.message, "Kick step 1 is off. Turn it on first.");
    assert_eq!(doc.status(), Some(e.message.as_str()));
    assert_eq!(label(&doc), before);
    key("pattern.toggle_step", &mut doc);
    assert_eq!(first(&fx), "100");
    let one = fx.json();
    key("pattern.velocity_up", &mut doc);
    assert_eq!(first(&fx), "105");
    one_undo(&fx, &mut doc, &one);
    for (id, stop) in [
        ("pattern.velocity_up", "127"),
        ("pattern.velocity_down", "1"),
    ] {
        for _ in 0..27 {
            key(id, &mut doc);
        }
        assert_eq!(first(&fx), stop);
        let (json, step) = (fx.json(), doc.snapshot().step);
        key(id, &mut doc);
        assert_eq!((fx.json(), doc.snapshot().step), (json, step), "{id}");
    }
    // The loudest 16-bit velocity is 127 too, and stays as it is.
    let edit = PatternEdit::SetSteps {
        region: fx.pattern,
        row: fx.read().rows[0].id,
        steps: vec![StepValueRow {
            step: 0,
            value: StepCell {
                velocity: u16::MAX,
                repeats: 1,
            },
        }],
    };
    let quiet = fx.json();
    assert!(doc.edit(EditCommand::Pattern { edit }));
    let loud = fx.json();
    key("pattern.velocity_up", &mut doc);
    assert_eq!(fx.json(), loud);
    one_undo(&fx, &mut doc, &quiet);
    key("pattern.repeats_up", &mut doc);
    assert_eq!(first(&fx), "1x2");
    for _ in 0..6 {
        key("pattern.repeats_up", &mut doc);
    }
    assert_eq!(first(&fx), "1x8");
    let step = doc.snapshot().step;
    key("pattern.repeats_up", &mut doc);
    assert_eq!(doc.snapshot().step, step);
    key("pattern.repeats_down", &mut doc);
    assert_eq!(first(&fx), "1x7");
    // Off, and on again as a new hit.
    key("pattern.toggle_step", &mut doc);
    assert_eq!(first(&fx), ".");
    key("pattern.toggle_step", &mut doc);
    assert_eq!(first(&fx), "100");
}

#[test]
fn the_keys_change_the_selected_row_and_the_swing() {
    let (fx, mut doc) = open(2 * BAR);
    key("pattern.next_row", &mut doc);
    let row = |fx: &Song| fx.read().rows[1].clone();
    let before = fx.json();
    key("pattern.longer", &mut doc);
    assert_eq!(row(&fx).steps.len(), 17);
    one_undo(&fx, &mut doc, &before);
    key("pattern.shorter", &mut doc);
    assert_eq!(row(&fx).steps.len(), 15);
    shape(&fx, &mut doc, 1, 1, StepSizeRow::ThirtySecondT);
    let step = doc.snapshot().step;
    key("pattern.shorter", &mut doc);
    assert_eq!(doc.snapshot().step, step, "one step stays");
    key("pattern.next_size", &mut doc);
    assert_eq!(row(&fx).size, StepSizeRow::Quarter, "round to the longest");
    key("pattern.next_size", &mut doc);
    assert_eq!(row(&fx).size, StepSizeRow::QuarterT);
    assert!(!is_on("pattern.mute_row", &doc));
    key("pattern.mute_row", &mut doc);
    assert!(row(&fx).mute && is_on("pattern.mute_row", &doc));
    key("pattern.mute_row", &mut doc);
    assert!(!row(&fx).mute);
    for (id, name, value) in [
        ("pattern.rename_row", "name", text("name", "Rim")),
        ("pattern.change_note", "note", int("note", 37)),
        ("pattern.hit_length", "percent", int("percent", 80)),
    ] {
        let e = perform_from_menu(id, &mut doc).unwrap_err();
        assert_eq!(e.code, ErrorCode::DialogRequired, "{id}");
        assert!(e.message.contains(name), "{}", e.message);
        run(id, &[value], &mut doc).unwrap();
    }
    let r = row(&fx);
    assert_eq!((r.name.as_str(), r.note, r.hit_len), ("Rim", 37, 80));
    // Another row plays that note.
    let e = run("pattern.change_note", &[int("note", 36)], &mut doc).unwrap_err();
    assert!(!e.message.starts_with("invalid"), "{}", e.message);
    assert_eq!(row(&fx).note, 37);

    let before = fx.json();
    assert_eq!(shown(&doc).bottom.swing_text, "Straight");
    let step = doc.snapshot().step;
    key("pattern.swing_down", &mut doc);
    assert_eq!(doc.snapshot().step, step);
    key("pattern.swing_up", &mut doc);
    assert_eq!(fx.read().swing, 51);
    assert_eq!(shown(&doc).bottom.swing_text, "51 %");
    one_undo(&fx, &mut doc, &before);
    for _ in 0..25 {
        key("pattern.swing_up", &mut doc);
    }
    assert_eq!(fx.read().swing, 75);
    let step = doc.snapshot().step;
    key("pattern.swing_up", &mut doc);
    assert_eq!((fx.read().swing, doc.snapshot().step), (75, step));
}

#[test]
fn the_selection_moves() {
    let (fx, mut doc) = open(2 * BAR);
    let rows: Vec<u64> = fx.read().rows.iter().map(|r| r.id).collect();
    let at = |doc: &DocumentModel| {
        let v = shown(doc).view;
        (v.row, v.step, v.bar)
    };
    let label = doc.snapshot().undo_label.clone();
    key("pattern.previous_row", &mut doc);
    assert_eq!(at(&doc), (rows[0], 0, 0));
    for _ in 0..5 {
        key("pattern.next_row", &mut doc);
    }
    assert_eq!(at(&doc), (rows[2], 0, 0));
    key("pattern.previous_step", &mut doc);
    assert_eq!(at(&doc), (rows[2], 15, 0));
    key("pattern.next_step", &mut doc);
    assert_eq!(at(&doc), (rows[2], 0, 0));
    key("pattern.previous_bar", &mut doc);
    assert_eq!(at(&doc).2, 0);
    let args = [int("row", rows[1]), int("step", 5)];
    run("pattern.select", &args, &mut doc).unwrap();
    assert_eq!(at(&doc), (rows[1], 4, 0));
    for (args, code) in [
        ([int("row", 99)], ErrorCode::Failed),
        ([int("step", 17)], ErrorCode::Failed),
        ([int("region", fx.track)], ErrorCode::Failed),
    ] {
        let e = run("pattern.select", &args, &mut doc).unwrap_err();
        assert_eq!(e.code, code, "{e:?}");
        assert_eq!(at(&doc), (rows[1], 4, 0));
    }
    assert_eq!(doc.snapshot().undo_label, label, "no undo step");
    // A step that is not in the bar shown brings its bar.
    shape(&fx, &mut doc, 1, 32, StepSizeRow::Sixteenth);
    run("pattern.select", &[int("step", 20)], &mut doc).unwrap();
    assert_eq!(at(&doc), (rows[1], 19, 1));
    // The step stays inside a row that got shorter.
    shape(&fx, &mut doc, 1, 8, StepSizeRow::Sixteenth);
    assert_eq!(at(&doc).1, 7);
}

/// Task 7's commands without parameters: the row selected here.
#[test]
fn the_row_commands_mean_the_selected_row() {
    let (fx, mut doc) = open(2 * BAR);
    let rows: Vec<u64> = fx.read().rows.iter().map(|r| r.id).collect();
    let order = |fx: &Song| -> Vec<u64> { fx.read().rows.iter().map(|r| r.id).collect() };
    key("pattern.next_row", &mut doc);
    key("pattern.row_up", &mut doc);
    assert_eq!(order(&fx), [rows[1], rows[0], rows[2]]);
    assert_eq!(shown(&doc).view.row, rows[1]);
    run("pattern.row_down", &[], &mut doc).unwrap();
    assert_eq!(order(&fx), rows);
    doc.nudge_spread_hits(PANE, 5);
    assert_eq!(shown(&doc).bottom.hits_text, "5 of 16");
    // They choose a number, and change nothing in the song.
    let (json, step) = (fx.json(), doc.snapshot().step);
    key("pattern.more_hits", &mut doc);
    assert_eq!(shown(&doc).bottom.hits_text, "6 of 16");
    key("pattern.fewer_hits", &mut doc);
    assert_eq!(shown(&doc).bottom.hits_text, "5 of 16");
    assert_eq!((fx.json(), doc.snapshot().step), (json, step));
    key("pattern.spread", &mut doc);
    let on = fx.steps(1).split(' ').filter(|s| *s != ".").count();
    assert_eq!(on, 5);
    let steps = fx.steps(1);
    key("pattern.turn", &mut doc);
    let mut want: Vec<&str> = steps.split(' ').collect();
    want.rotate_right(1);
    assert_eq!(fx.steps(1), want.join(" "));
    key("pattern.add_row", &mut doc);
    assert_eq!(order(&fx).len(), 4);
    assert_eq!(shown(&doc).view.row, order(&fx)[3], "the new row");
    // The row that takes its place is selected.
    run("pattern.select", &[int("row", rows[1])], &mut doc).unwrap();
    key("pattern.remove_row", &mut doc);
    assert_eq!(order(&fx)[..2], [rows[0], rows[2]]);
    assert_eq!(shown(&doc).view.row, rows[2]);
    // One that needs a value says so.
    let e = perform_from_menu("pattern.set_steps", &mut doc).unwrap_err();
    assert_eq!(doc.status(), Some(e.message.as_str()));
    key("pattern.to_notes", &mut doc);
    assert!(fx.s.pattern(fx.pattern).unwrap().is_none());
    assert_eq!(doc.detail_kind_name(), "none");
    // With no editor there is no row.
    let before = fx.json();
    doc.undo();
    let e = perform_from_menu("pattern.remove_row", &mut doc).unwrap_err();
    assert_eq!(e.message, "Open a pattern in the Step Editor first.");
    doc.redo();
    assert_eq!(fx.json(), before);
}

/// Rows of two patterns share their IDs: an edit goes to the pattern of
/// the editor used last, never to its twin's.
#[test]
fn the_editor_used_last_has_the_commands() {
    let (fx, mut doc) = open(2 * BAR);
    let copy = RegionEdit::Copy {
        regions: vec![fx.pattern],
        delta: 4 * BAR as i64,
        to_lane: None,
    };
    assert!(doc.edit(EditCommand::Region { edit: copy }));
    let twin = fx.s.regions(fx.seq, Some(fx.track)).unwrap()[1].event;
    let ids = |r: u64| -> Vec<u64> {
        let p = fx.s.pattern(r).unwrap().unwrap();
        p.rows.iter().map(|r| r.id).collect()
    };
    assert_eq!(ids(twin), ids(fx.pattern));
    let w = doc.tear_off(DetailEditorKind::StepEditor).unwrap();
    let window = DetailSlot::Window(w);
    doc.set_window_target(
        w,
        EditorTarget::Region {
            seq: fx.seq,
            lane: fx.track,
            region: twin,
        },
    );
    let first = |r: u64| fx.s.pattern(r).unwrap().unwrap().rows[0].steps[0].velocity;
    doc.step_editor_used(window);
    key("pattern.toggle_step", &mut doc);
    assert_eq!((first(fx.pattern), first(twin)), (0, 100 << 9));
    doc.step_editor_used(PANE);
    key("pattern.toggle_step", &mut doc);
    key("pattern.toggle_step", &mut doc);
    assert_eq!((first(fx.pattern), first(twin)), (0, 100 << 9));
    // A key pressed in a window means that window.
    perform_from_menu_in("pattern.toggle_step", &mut doc, Some(w)).unwrap();
    assert_eq!((first(fx.pattern), first(twin)), (0, 0));
    run_in("pattern.next_row", &[], &mut doc, Some(w)).unwrap();
    assert_eq!(frame(&doc, window).unwrap().view.row, ids(twin)[1]);
    assert_eq!(shown(&doc).view.row, ids(twin)[0], "each has its own view");
    // The window closed, the pane's is the one left.
    doc.close_window(w);
    key("pattern.toggle_step", &mut doc);
    assert_eq!((first(fx.pattern), first(twin)), (100 << 9, 0));
}

// The pattern goes away

#[test]
fn the_edited_pattern_goes_away() {
    // Deleted.
    let (fx, mut doc) = open(2 * BAR);
    let w = doc.tear_off(DetailEditorKind::StepEditor).unwrap();
    assert!(frame(&doc, DetailSlot::Window(w)).is_some());
    let edit = EventEdit::Delete {
        events: vec![fx.pattern],
    };
    assert!(doc.edit(EditCommand::Event { edit }));
    assert_eq!(doc.detail_kind_name(), "none");
    assert!(doc.editor_window(w).is_none());
    assert!(frame(&doc, PANE).is_none() && offer(&doc, PANE).is_none());

    // Its creation undone, with a stroke in progress.
    let (fx, mut doc) = open(2 * BAR);
    let w = doc.tear_off(DetailEditorKind::StepEditor).unwrap();
    let row = fx.read().rows[0].id;
    doc.begin_step_stroke(PANE, row, 0);
    fx.s.abort_edit().unwrap();
    let gone = fx.s.undo().unwrap();
    let json = fx.json();
    doc.apply(gone);
    assert_eq!(doc.detail_kind_name(), "none");
    assert!(doc.editor_window(w).is_none());
    assert!(!doc.gesture_open(), "the stroke ended");
    doc.extend_step_stroke(PANE, row, 1);
    doc.end_step_gesture();
    assert_eq!(fx.json(), json);

    // Another editor on a region that went shows its track, as before.
    let (fx, mut doc) = open(2 * BAR);
    doc.open_detail(fx.target(), Some(DetailEditorKind::PianoRoll));
    let edit = EventEdit::Delete {
        events: vec![fx.pattern],
    };
    assert!(doc.edit(EditCommand::Event { edit }));
    assert_eq!(doc.detail_kind_name(), "piano_roll");
}

/// Replace splits at both ends of what it recorded and takes the middle
/// (`core-model`, `replace_cuts_the_pattern`).
#[test]
fn after_replace_the_editor_stays_on_the_first_piece() {
    let (fx, mut doc) = open(2 * BAR);
    let row = fx.read().rows[1].id;
    let at = [int("row", row), int("step", 3)];
    run("pattern.select", &at, &mut doc).unwrap();
    for at in [BAR as i64 / 2, BAR as i64] {
        let regions = fx.s.regions(fx.seq, Some(fx.track)).unwrap();
        let cut = regions
            .iter()
            .find(|r| r.tick < at && at < r.tick + r.length as i64);
        let regions = vec![cut.unwrap().event];
        let edit = RegionEdit::Split { regions, at };
        assert!(doc.edit(EditCommand::Region { edit }));
    }
    let middle = fx.s.regions(fx.seq, Some(fx.track)).unwrap()[1].event;
    let edit = EventEdit::Delete {
        events: vec![middle],
    };
    assert!(doc.edit(EditCommand::Event { edit }));
    let f = shown(&doc);
    assert_eq!(f.view.region, fx.pattern);
    assert_eq!((f.view.row, f.view.step), (row, 2));
    assert_eq!((f.overview.start, f.overview.end), (0, BAR as i64 / 2));
    key("pattern.toggle_step", &mut doc);
    assert!(fx.steps(1).starts_with(". . 100 "));
    let last = fx.s.regions(fx.seq, Some(fx.track)).unwrap()[1].event;
    let last = fx.s.pattern(last).unwrap().unwrap();
    assert_eq!(
        last.rows[1].steps[2].velocity, 0,
        "the last piece is its own"
    );
}

#[test]
fn an_edit_past_the_note_limit_is_refused() {
    let (fx, mut doc) = open(100 * BAR);
    write(&fx, &mut doc, 0, &["100x8"; 16].join(" "));
    write(&fx, &mut doc, 1, &["100"; 16].join(" "));
    key("pattern.next_row", &mut doc);
    key("pattern.show_repeats", &mut doc);
    let before = fx.json();
    // 12,800 kicks and 1,600 snares; each full step adds 700.
    doc.begin_lower_drag(PANE, 0, 1.0);
    for step in 1..8 {
        doc.extend_lower_drag(PANE, step, 1.0);
    }
    assert_ne!(doc.status(), Some(LIMIT));
    doc.extend_lower_drag(PANE, 8, 1.0);
    assert_eq!(doc.status(), Some(LIMIT));
    doc.end_step_gesture();
    let full = [["100x8"; 8], ["100"; 8]].concat().join(" ");
    assert_eq!(fx.steps(1), full, "the last good value");
    let at_limit = fx.json();
    let select = [int("step", 9)];
    run("pattern.select", &select, &mut doc).unwrap();
    doc.set_status(None);
    let e = perform_from_menu("pattern.repeats_up", &mut doc).unwrap_err();
    assert_eq!(e.message, LIMIT);
    assert_eq!(doc.status(), Some(LIMIT));
    assert_eq!(fx.json(), at_limit);
    one_undo(&fx, &mut doc, &before);
}

/// The view is not the song's: nothing to save or undo.
#[test]
fn the_view_is_not_in_the_song() {
    let (fx, mut doc) = open(2 * BAR);
    let (json, step) = (fx.json(), doc.snapshot().step);
    for id in [
        "pattern.next_bar",
        "pattern.next_row",
        "pattern.show_repeats",
    ] {
        key(id, &mut doc);
    }
    assert_eq!((fx.json(), doc.snapshot().step), (json, step));
    let layout = doc.layout().encoded();
    assert!(!layout.contains("\"bar\"") && !layout.contains("lower"));
    assert!(doc.layout().views.current().pane(PaneSide::Bottom).shown);
}

// Fix round 1

fn split_at(fx: &Song, doc: &mut DocumentModel, at: i64) -> u64 {
    let edit = RegionEdit::Split {
        regions: vec![fx.pattern],
        at,
    };
    assert!(doc.edit(EditCommand::Region { edit }), "{:?}", doc.status());
    fx.s.regions(fx.seq, Some(fx.track)).unwrap()[1].event
}

fn select(doc: &mut DocumentModel, region: u64) {
    run("pattern.select", &[int("region", region)], doc).unwrap();
}

/// Row 1 of `region` has no end to drag, and − and + say how it moves.
fn no_end_to_drag(fx: &Song, doc: &mut DocumentModel, region: u64, says: [&str; 2]) {
    for bar in 0..shown(doc).bar.count {
        doc.show_step_bar(PANE, bar);
        assert!(shown(doc).rows.iter().all(|r| r.end.is_none()), "bar {bar}");
    }
    let row = shown(doc).rows[0].id;
    let before = fx.json();
    doc.begin_row_end_drag(PANE, row);
    assert!(!doc.gesture_open());
    doc.extend_row_end_drag(PANE, 0);
    doc.end_step_gesture();
    assert_eq!(fx.json(), before);
    let count = || fx.s.pattern(region).unwrap().unwrap().rows[0].steps.len();
    let was = count();
    key("pattern.longer", doc);
    assert_eq!(count(), was + 1);
    assert_eq!(doc.status(), Some(says[0]));
    one_undo(fx, doc, &before);
    key("pattern.shorter", doc);
    assert_eq!(count(), was - 1);
    assert_eq!(doc.status(), Some(says[1]));
}

#[test]
fn a_split_pattern_has_no_row_end_to_drag() {
    let (fx, mut doc) = open(8 * BAR);
    shape(&fx, &mut doc, 0, 4, StepSizeRow::Quarter);
    let second = split_at(&fx, &mut doc, 2 * BAR as i64);
    select(&mut doc, second);
    // 8 quarters in: 8 mod 5 is 3, 8 mod 3 is 2.
    let says = [
        "This pattern was split or trimmed, so Kick now begins here with step 4",
        "This pattern was split or trimmed, so Kick now begins here with step 3",
    ];
    no_end_to_drag(&fx, &mut doc, second, says);
    // The first piece starts with the pattern, and keeps its ends.
    select(&mut doc, fx.pattern);
    assert_eq!(shown(&doc).rows[0].end, Some(BAR as i64));
    key("pattern.longer", &mut doc);
    assert_eq!(doc.status(), None, "nothing moves");
}

#[test]
fn a_left_trimmed_pattern_has_no_row_end_to_drag() {
    let (fx, mut doc) = open(4 * BAR);
    shape(&fx, &mut doc, 0, 4, StepSizeRow::Quarter);
    let q = 15_360;
    let edit = RegionEdit::Trim {
        region: fx.pattern,
        start: 6 * q,
        length: 10 * q,
    };
    assert!(doc.edit(EditCommand::Region { edit }), "{:?}", doc.status());
    assert_eq!(fx.read().phase, 6 * q);
    // 6 mod 5 is 1, 6 mod 3 is 0.
    let says = [
        "This pattern was split or trimmed, so Kick now begins here with step 2",
        "This pattern was split or trimmed, so Kick now begins here with step 1",
    ];
    no_end_to_drag(&fx, &mut doc, fx.pattern, says);
}

#[test]
fn a_cut_cell_knows_its_whole_step() {
    let (fx, mut doc) = open(2 * BAR);
    shape(&fx, &mut doc, 0, 5, StepSizeRow::QuarterT);
    meter(&fx, &mut doc, &[(0, 5, 8)]);
    let whole = |c: &Cell| (c.step, c.start, c.end, c.whole_start, c.whole_end);
    let c = cells(&doc, 0);
    assert_eq!(whole(&c[0]), (0, 0, 10_240, 0, 10_240));
    assert_eq!(whole(&c[3]), (3, 30_720, 38_400, 30_720, 40_960));
    key("pattern.next_bar", &mut doc);
    let c = cells(&doc, 0);
    assert_eq!(whole(&c[0]), (3, 38_400, 40_960, 30_720, 40_960));
}

#[test]
fn a_shift_click_adds_a_repeat() {
    let (fx, mut doc) = open(2 * BAR);
    let row = fx.read().rows[1].id;
    let first = |fx: &Song| fx.steps(1).split(' ').nth(2).unwrap().to_owned();
    for want in [
        "100", "100x2", "100x3", "100x4", "100x5", "100x6", "100x7", "100x8",
    ] {
        let before = fx.json();
        doc.add_step_repeat(PANE, row, 2);
        assert!(!doc.gesture_open());
        assert_eq!(first(&fx), want);
        one_undo(&fx, &mut doc, &before);
        doc.redo();
    }
    assert_eq!((shown(&doc).view.row, shown(&doc).view.step), (row, 2));
    let (json, step) = (fx.json(), doc.snapshot().step);
    doc.add_step_repeat(PANE, row, 2);
    doc.add_step_repeat(PANE, row, 99);
    doc.add_step_repeat(PANE, 99, 2);
    assert_eq!((fx.json(), doc.snapshot().step), (json, step));
}

// What drawing needs (plan Task 11)

#[test]
fn a_rows_ink_says_how_it_sits_in_the_bar() {
    use vizdaw_app::step_editor::RowInk;
    let (fx, mut doc) = open(4 * BAR);
    let ink = |doc: &DocumentModel| shown(doc).rows[0].ink;
    assert_eq!(ink(&doc), RowInk::Bar);
    shape(&fx, &mut doc, 0, 32, StepSizeRow::Sixteenth);
    assert_eq!(ink(&doc), RowInk::Bar);
    shape(&fx, &mut doc, 0, 12, StepSizeRow::Sixteenth);
    assert_eq!(ink(&doc), RowInk::Drifting);
    shape(&fx, &mut doc, 0, 6, StepSizeRow::QuarterT);
    assert_eq!(ink(&doc), RowInk::Triplet);
    shape(&fx, &mut doc, 0, 5, StepSizeRow::QuarterT);
    assert_eq!(ink(&doc), RowInk::Drifting);
}

/// A region that starts inside a bar shows the bar's own beat numbers.
#[test]
fn beats_keep_their_numbers_in_a_cut_bar() {
    let (fx, mut doc) = open(2 * BAR);
    assert_eq!(shown(&doc).bar.first_beat, 1);
    let edit = RegionEdit::Split {
        regions: vec![fx.pattern],
        at: 30_720,
    };
    assert!(doc.edit(EditCommand::Region { edit }));
    let second = fx.s.regions(fx.seq, Some(fx.track)).unwrap()[1].event;
    run("pattern.select", &[int("region", second)], &mut doc).unwrap();
    let bar = shown(&doc).bar;
    assert_eq!((bar.number, bar.first_beat, bar.beats.len()), (1, 3, 2));
}

/// A press on a row's head or its buttons selects it and leaves the bar.
#[test]
fn selecting_a_row_by_hand_keeps_the_bar_shown() {
    let (fx, mut doc) = open(4 * BAR);
    shape(&fx, &mut doc, 1, 64, StepSizeRow::Sixteenth);
    doc.show_step_bar(PANE, 2);
    let row = fx.read().rows[1].id;
    assert!(doc.select_step_row(PANE, row, None));
    let v = shown(&doc).view;
    assert_eq!((v.row, v.bar), (row, 2));
    assert!(doc.select_step_row(PANE, row, Some(60)));
    let v = shown(&doc).view;
    assert_eq!((v.step, v.bar), (60, 2));
    assert!(!doc.select_step_row(PANE, 9_999, None));
    assert_eq!(doc.step_bar_at(PANE, 0), Some(0));
    assert_eq!(doc.step_bar_at(PANE, 3 * BAR as i64), Some(3));
    assert_eq!(doc.step_bar_at(PANE, 4 * BAR as i64), None);
}

/// The size menu says what Next Step Size says.
#[test]
fn a_size_from_the_menu_says_where_the_row_begins() {
    use vizdaw_app::step_editor::RowChange;
    let (fx, mut doc) = open(4 * BAR);
    let second = split_at(&fx, &mut doc, BAR as i64 / 2);
    let row = fx.read().rows[0].id;
    let change = RowChange {
        size: Some(StepSizeRow::Eighth),
        ..RowChange::default()
    };
    assert!(doc.change_step_row(second, row, change));
    assert_eq!(
        doc.status(),
        Some("This pattern was split or trimmed, so Kick now begins here with step 5")
    );
}

/// A dialog changes the row it opened on, not the one selected by then.
#[test]
fn a_change_names_its_row() {
    use vizdaw_app::step_editor::RowChange;
    let (fx, mut doc) = open(BAR);
    let row = fx.read().rows[1].id;
    let before = fx.json();
    let change = RowChange {
        name: Some("Clap".into()),
        ..RowChange::default()
    };
    assert!(doc.change_step_row(fx.pattern, row, change));
    assert_eq!(fx.read().rows[1].name, "Clap");
    one_undo(&fx, &mut doc, &before);
    let change = RowChange {
        note: Some(40),
        ..RowChange::default()
    };
    assert!(!doc.change_step_row(fx.pattern, 9_999, change));
    assert_eq!(fx.json(), before);
    assert!(doc.status().is_some());
}

/// Selects `lanes`, `events` and a time range, as a click would.
fn choose(
    fx: &Song,
    doc: &mut DocumentModel,
    lane: Option<u64>,
    events: &[u64],
    range: Option<(i64, i64)>,
) {
    let mut selection = doc.selection().clone();
    let seq = fx.seq;
    selection.lanes = lane.map(|lane| LaneRef { seq, lane }).into_iter().collect();
    selection.events = events.to_vec();
    selection.time_range = range.map(|(start, end)| TickRange { start, end });
    doc.set_selection(selection);
}

/// Another pattern on `track`; its region.
fn also(fx: &Song, doc: &mut DocumentModel, track: u64, tick: u64, length: u64) -> u64 {
    new_pattern(&fx.s, track, tick, length);
    doc.apply(fx.s.snapshot().unwrap());
    let all = fx.s.regions(fx.seq, Some(track)).unwrap();
    all.iter().find(|r| r.tick == tick as i64).unwrap().event
}

fn delete(doc: &mut DocumentModel, event: u64) {
    let edit = EventEdit::Delete {
        events: vec![event],
    };
    assert!(doc.edit(EditCommand::Event { edit }), "{:?}", doc.status());
}

const FULL_END: &str = "100 . . . . . . . . . . . . . 90x3 80";

/// I1: a shorter row says what goes, by key.
#[test]
fn a_shorter_row_says_what_goes() {
    let (fx, mut doc) = open(2 * BAR);
    write(&fx, &mut doc, 0, FULL_END);
    key("pattern.shorter", &mut doc);
    assert_eq!(doc.status(), Some("Kick loses 1 hit"));
    key("pattern.longer", &mut doc);
    assert_eq!(doc.status(), None, "nothing goes");
    key("pattern.shorter", &mut doc);
    assert_eq!(doc.status(), None, "the empty step");
    key("pattern.shorter", &mut doc);
    assert_eq!(doc.status(), Some("Kick loses 1 hit"));
    // Beside what it says of a split pattern.
    write(&fx, &mut doc, 0, ". . . . . . . . . . . . . 80");
    let second = split_at(&fx, &mut doc, BAR as i64);
    select(&mut doc, second);
    key("pattern.shorter", &mut doc);
    assert_eq!(
        doc.status(),
        Some(
            "Kick loses 1 hit. \
             This pattern was split or trimmed, so Kick now begins here with step 4"
        )
    );
}

/// I1: and while its end is dragged, from the row at the press.
#[test]
fn a_row_end_drag_says_what_goes() {
    let (fx, mut doc) = open(2 * BAR);
    write(&fx, &mut doc, 0, FULL_END);
    let row = fx.read().rows[0].id;
    let end = BAR as i64;
    doc.begin_row_end_drag(PANE, row);
    let mut at = |steps: i64| {
        doc.extend_row_end_drag(PANE, end + steps * 3_840);
        doc.status().map(str::to_owned)
    };
    assert_eq!(at(-5).as_deref(), Some("Kick loses 2 hits"));
    assert_eq!(at(-1).as_deref(), Some("Kick loses 1 hit"));
    assert_eq!(at(0), None);
    assert_eq!(at(2), None);
    assert_eq!(at(-30).as_deref(), Some("Kick loses 2 hits"));
    doc.cancel_step_gesture();
    assert_eq!(doc.status(), None, "Escape");
    doc.begin_row_end_drag(PANE, row);
    doc.extend_row_end_drag(PANE, end - 2 * 3_840);
    doc.end_step_gesture();
    assert_eq!(doc.status(), Some("Kick loses 2 hits"));
    assert_eq!(fx.read().rows[0].steps.len(), 14);
}

/// I2: while patterns are not offered, a song without one shows no Step
/// Editor.
#[test]
fn the_last_pattern_takes_every_step_editor_with_it() {
    let (fx, mut doc) = song_of(BAR);
    doc.select_track(fx.empty, false);
    key("editors.step_editor", &mut doc);
    let w = doc.tear_off(DetailEditorKind::StepEditor).unwrap();
    assert!(offer(&doc, PANE).is_some());
    assert!(offer(&doc, DetailSlot::Window(w)).is_some());
    // Saved so, and opened beside the pattern, it is there.
    let layout = doc.layout().encoded();
    fx.s.set_ui_layout(layout.clone()).unwrap();
    let again = DocumentModel::new(fx.s.clone() as Arc<dyn DocSession>).unwrap();
    assert_eq!(again.detail_kind_name(), "step_editor");
    delete(&mut doc, fx.pattern);
    let shown = |doc: &DocumentModel| {
        (
            doc.detail_kind_name() == "step_editor",
            doc.editor_windows().len(),
        )
    };
    let hidden = if OFFERED { (true, 1) } else { (false, 0) };
    assert_eq!(shown(&doc), hidden);
    fx.s.set_ui_layout(layout).unwrap();
    let mut again = DocumentModel::new(fx.s.clone() as Arc<dyn DocSession>).unwrap();
    assert_eq!(shown(&again), hidden, "a saved layout");
    if OFFERED {
        return;
    }
    again.select(Some(fx.seq));
    let bottom = *again.layout().views.current().pane(PaneSide::Bottom);
    let kind = Some(DetailEditorKind::StepEditor);
    let set = vizdaw_app::view::choose(
        PaneSide::Bottom,
        PaneView::Editor,
        kind,
        Some(!bottom.shown),
        None,
        None,
        &mut again,
    );
    assert!(set.is_err());
    let pane = [text("pane", "bottom"), text("view", "step_editor")];
    assert!(run("ui.pane", &pane, &mut again).is_err());
    for id in ["editors.step_editor", "editors.step_editor_window"] {
        let e = run(id, &[], &mut again).unwrap_err();
        assert_eq!(e.code, ErrorCode::Unavailable, "{id}");
    }
    assert_eq!(shown(&again), hidden);
    let now = *again.layout().views.current().pane(PaneSide::Bottom);
    assert_eq!(now, bottom, "a refusal changes nothing");
}

/// I5: back is back, also over a bar line.
#[test]
fn previous_step_goes_back_a_bar() {
    let (fx, mut doc) = open(8 * BAR);
    shape(&fx, &mut doc, 0, 32, StepSizeRow::Sixteenth);
    let at = |doc: &DocumentModel| (shown(doc).view.step, shown(doc).view.bar);
    run("pattern.select", &[int("step", 17)], &mut doc).unwrap();
    assert_eq!(at(&doc), (16, 1));
    key("pattern.previous_step", &mut doc);
    assert_eq!(at(&doc), (15, 0));
    key("pattern.next_step", &mut doc);
    assert_eq!(at(&doc), (16, 1));
    // In a later pass.
    doc.show_step_bar(PANE, 5);
    key("pattern.previous_step", &mut doc);
    assert_eq!(at(&doc), (15, 4));
    // Before the first step there is only the last one, further on.
    doc.show_step_bar(PANE, 0);
    run("pattern.select", &[int("step", 1)], &mut doc).unwrap();
    key("pattern.previous_step", &mut doc);
    assert_eq!(at(&doc), (31, 1));
}

/// I6: a row's name is one that can be read.
#[test]
fn a_row_cannot_lose_its_name() {
    let (fx, mut doc) = open(BAR);
    let before = fx.json();
    for bad in ["", "  ", "a\nb", "\u{200b}", "a\u{feff}"] {
        let e = run("pattern.rename_row", &[text("name", bad)], &mut doc).unwrap_err();
        assert_eq!(
            e.message,
            "A row's name cannot be empty or hold control or zero-width characters"
        );
        assert_eq!(fx.json(), before, "{bad:?}");
    }
    run("pattern.rename_row", &[text("name", " Rim ")], &mut doc).unwrap();
    assert_eq!(fx.read().rows[0].name, "Rim");
    let step = doc.snapshot().step;
    run("pattern.rename_row", &[text("name", "Rim ")], &mut doc).unwrap();
    assert_eq!(doc.snapshot().step, step);
}

/// I7: Create Pattern means the selected track, but from an editor that
/// offers one means that editor's.
#[test]
fn create_pattern_uses_the_track_the_user_means() {
    let made = |fx: &Song, track: u64| -> Vec<(i64, u64)> {
        let all = fx.s.regions(fx.seq, Some(track)).unwrap();
        all.iter().map(|r| (r.tick, r.length)).collect()
    };
    let b = BAR as i64;
    let first = (0, BAR);
    let marked = (4 * b, BAR);
    let offered = (0, 4 * BAR);
    let setup = || {
        let (fx, mut doc) = song_of(BAR);
        doc.select_track(fx.empty, false);
        key("editors.step_editor", &mut doc);
        assert!(offer(&doc, PANE).is_some());
        choose(&fx, &mut doc, Some(fx.track), &[], Some((4 * b, 5 * b)));
        (fx, doc)
    };
    // The arrange window has the keys.
    let (fx, mut doc) = setup();
    doc.set_edit_pane(EditPane::Arrange);
    key("pattern.create", &mut doc);
    assert_eq!(made(&fx, fx.track), [first, marked]);
    assert!(made(&fx, fx.empty).is_empty());
    // The editor has them.
    let (fx, mut doc) = setup();
    doc.set_edit_pane(EditPane::Detail(PANE));
    key("pattern.create", &mut doc);
    assert_eq!(made(&fx, fx.empty), [offered]);
    assert_eq!(made(&fx, fx.track), [first]);
    assert!(offer(&doc, PANE).is_none());
    // Its button.
    let (fx, mut doc) = setup();
    doc.set_edit_pane(EditPane::Arrange);
    create_in(PANE, &mut doc).unwrap();
    assert_eq!(made(&fx, fx.empty), [offered]);
}

/// M2.
#[test]
fn command_6_follows_the_selected_track() {
    let (fx, mut doc) = open(BAR);
    let later = also(&fx, &mut doc, fx.track, 2 * BAR, BAR);
    let other = also(&fx, &mut doc, fx.empty, 0, BAR);
    doc.select_track(fx.empty, false);
    key("editors.step_editor", &mut doc);
    assert_eq!(shown(&doc).view.region, other);
    // On the open pattern's own track it stays.
    select(&mut doc, later);
    doc.select_track(fx.track, false);
    key("editors.step_editor", &mut doc);
    assert_eq!(shown(&doc).view.region, later);
    // And with a track that has none.
    let none = fx.s.lanes(fx.seq).unwrap()[0].id;
    doc.select_track(none, false);
    key("editors.step_editor", &mut doc);
    assert_eq!(shown(&doc).view.region, later);
}

/// M3: the region selected in the arrange window is not what is selected
/// here.
#[test]
fn cut_and_copy_leave_the_region_alone() {
    let (fx, mut doc) = open(BAR);
    choose(&fx, &mut doc, None, &[fx.pattern], None);
    doc.set_edit_pane(EditPane::Detail(PANE));
    let before = fx.json();
    for id in ["edit.cut", "edit.copy", "edit.duplicate"] {
        let e = perform_from_menu(id, &mut doc).unwrap_err();
        assert_eq!(e.message, NOTHING_SELECTED, "{id}");
        assert_eq!(doc.status(), Some(NOTHING_SELECTED), "{id}");
        assert_eq!(fx.json(), before, "{id}");
    }
    assert!(!doc.arrangement_delete_selected());
    assert_eq!(fx.json(), before);
    assert!(!doc.can_paste());
    doc.set_edit_pane(EditPane::Arrange);
    key("edit.copy", &mut doc);
    assert!(doc.can_paste());
    assert!(doc.arrangement_delete_selected());
}

/// M4: no key changes a step out of sight.
#[test]
fn a_key_shows_the_step_it_changes() {
    let (fx, mut doc) = open(4 * BAR);
    shape(&fx, &mut doc, 0, 64, StepSizeRow::Sixteenth);
    for id in [
        "pattern.toggle_step",
        "pattern.velocity_up",
        "pattern.velocity_down",
        "pattern.repeats_up",
        "pattern.repeats_down",
    ] {
        doc.show_step_bar(PANE, 2);
        key(id, &mut doc);
        assert_eq!(
            (shown(&doc).view.step, shown(&doc).view.bar),
            (0, 0),
            "{id}"
        );
    }
    // One about the row leaves the bar.
    doc.show_step_bar(PANE, 2);
    key("pattern.mute_row", &mut doc);
    assert_eq!(shown(&doc).view.bar, 2);
}

/// M5: the row after a removed one is the one in its place now.
#[test]
fn a_moved_rows_place_is_kept() {
    let (fx, mut doc) = open(BAR);
    let rows: Vec<u64> = fx.read().rows.iter().map(|r| r.id).collect();
    run("pattern.select", &[int("row", rows[2])], &mut doc).unwrap();
    let named = [int("region", fx.pattern), int("row", rows[2])];
    for id in ["pattern.row_up", "pattern.row_up", "pattern.remove_row"] {
        run(id, &named, &mut doc).unwrap();
    }
    assert_eq!(shown(&doc).view.row, rows[0]);
}

/// M6: a busy core's older rows are not kept as the new version's hits.
#[test]
fn the_overview_catches_up_after_a_busy_read() {
    let fake = Arc::new(demo_fake());
    let region = |velocity| {
        let step = |velocity| StepCell {
            velocity,
            repeats: 1,
        };
        let row = StepRowRow {
            id: 1,
            name: "Kick".into(),
            note: 36,
            dest: None,
            mute: false,
            size: StepSizeRow::Quarter,
            hit_len: 50,
            steps: vec![step(100 << 9), step(velocity)],
        };
        EventRow {
            duration: BAR as i64,
            pattern: Some(PatternRow {
                phase: 0,
                swing: 50,
                rows: vec![row],
            }),
            ..EventRow::blank(900, 0, EventKindRow::MidiRegion)
        }
    };
    fake.set_events(3, 30, vec![region(0)]);
    let mut doc = DocumentModel::new(fake.clone() as Arc<dyn DocSession>).unwrap();
    let target = EditorTarget::Region {
        seq: 3,
        lane: 30,
        region: 900,
    };
    doc.open_detail(target, None);
    let hits = |doc: &DocumentModel| shown(doc).overview.hits.len();
    assert_eq!(hits(&doc), 2);
    fake.set_events(3, 30, vec![region(100 << 9)]);
    for _ in 0..12 {
        let message = "busy".to_owned();
        fake.fail_next("lane_events", VizError::Busy { message });
    }
    doc.undo();
    assert_eq!(hits(&doc), 2, "the older rows");
    for _ in 0..12 {
        hits(&doc);
    }
    assert_eq!(hits(&doc), 4);
}

// I8: each holds one thing no other test did.

#[test]
fn the_overview_follows_an_edit() {
    let (_fx, mut doc) = open(2 * BAR);
    let hits = |doc: &DocumentModel| shown(doc).overview.hits.len();
    assert_eq!(hits(&doc), 0);
    key("pattern.toggle_step", &mut doc);
    assert_eq!(hits(&doc), 2);
    key("pattern.repeats_up", &mut doc);
    assert_eq!(hits(&doc), 4);
}

#[test]
fn a_row_without_its_region_is_refused() {
    let (fx, mut doc) = open(BAR);
    let before = fx.json();
    let row = fx.read().rows[0].id;
    let e = run("pattern.remove_row", &[int("row", row)], &mut doc).unwrap_err();
    assert!(e.message.contains("region"), "{}", e.message);
    assert_eq!(fx.json(), before);
}

#[test]
fn a_second_press_ends_the_first_without_an_edit() {
    let (fx, mut doc) = open(BAR);
    let row = fx.read().rows[0].id;
    doc.begin_step_stroke(PANE, row, 0);
    doc.begin_step_stroke(PANE, row, 1);
    doc.end_step_gesture();
    assert_eq!(fx.steps(0), ". 100 . . . . . . . . . . . . . .");
}

#[test]
fn a_press_or_the_keys_make_an_editor_the_one_used_last() {
    let (fx, mut doc) = open(BAR);
    let w = doc.tear_off(DetailEditorKind::StepEditor).unwrap();
    let window = DetailSlot::Window(w);
    let row = fx.read().rows[0].id;
    assert_eq!(doc.step_command_slot(), Some(window));
    doc.begin_step_stroke(PANE, row, 0);
    doc.end_step_gesture();
    assert_eq!(doc.step_command_slot(), Some(PANE));
    doc.set_edit_pane(EditPane::Detail(window));
    assert_eq!(doc.step_command_slot(), Some(window));
}

/// A stroke whose gesture went under it touches no other's.
#[test]
fn a_stale_stroke_leaves_another_drag_alone() {
    for how in ["move", "end", "cancel"] {
        let (fx, mut doc) = open(BAR);
        let row = fx.read().rows[0].id;
        let before = fx.json();
        doc.begin_step_stroke(PANE, row, 0);
        assert!(doc.cancel_gesture());
        assert!(doc.begin_gesture("Move", vec![(fx.seq, fx.track)]));
        let serial = doc.gesture_serial();
        match how {
            "move" => doc.extend_step_stroke(PANE, row, 1),
            "end" => doc.end_step_gesture(),
            _ => doc.cancel_step_gesture(),
        }
        assert_eq!(doc.gesture_serial(), serial, "{how}");
        assert_eq!(fx.json(), before);
    }
}

/// What ⌘6 takes on a track with two patterns.
#[test]
fn command_6_takes_the_pattern_the_user_points_at() {
    let b = BAR as i64;
    let setup = || {
        let (fx, mut doc) = song_of(BAR);
        let second = also(&fx, &mut doc, fx.track, 2 * BAR, BAR);
        (fx, doc, second)
    };
    // The selected one.
    let (fx, mut doc, second) = setup();
    choose(&fx, &mut doc, None, &[second], None);
    key("editors.step_editor", &mut doc);
    assert_eq!(shown(&doc).view.region, second);
    // The one the marked time meets.
    let (fx, mut doc, second) = setup();
    choose(&fx, &mut doc, Some(fx.track), &[], Some((2 * b + 5, 3 * b)));
    key("editors.step_editor", &mut doc);
    assert_eq!(shown(&doc).view.region, second);
    // The one at the playhead.
    let (fx, mut doc, second) = setup();
    doc.select_track(fx.track, false);
    fx.s.play_from(fx.seq, 2 * b + 5, None).unwrap();
    fx.s.stop().unwrap();
    // The engine gets there a moment later.
    let there = (0..400).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(5));
        let at = doc.poll_transport().unwrap();
        at.seq == Some(fx.seq) && (2 * b..3 * b).contains(&at.tick)
    });
    assert!(there, "{:?}", doc.last_transport());
    key("editors.step_editor", &mut doc);
    assert_eq!(shown(&doc).view.region, second);
}

#[test]
fn a_new_pattern_takes_the_marked_time() {
    let (fx, mut doc) = song_of(BAR);
    let b = BAR as i64;
    choose(&fx, &mut doc, Some(fx.empty), &[], Some((b, 3 * b)));
    key("pattern.create", &mut doc);
    let made = fx.s.regions(fx.seq, Some(fx.empty)).unwrap();
    assert_eq!((made[0].tick, made[0].length), (b, 2 * BAR));
}

#[test]
fn a_new_pattern_opens_in_the_window_that_offered_it() {
    let (fx, mut doc) = song_of(BAR);
    doc.select_track(fx.empty, false);
    let w = doc.tear_off(DetailEditorKind::StepEditor).unwrap();
    let window = DetailSlot::Window(w);
    assert!(offer(&doc, window).is_some());
    perform_from_menu_in("pattern.create", &mut doc, Some(w)).unwrap();
    let made = fx.s.regions(fx.seq, Some(fx.empty)).unwrap()[0].event;
    assert_eq!(frame(&doc, window).unwrap().view.region, made);
    assert_eq!(doc.detail_kind_name(), "none");
}

#[test]
fn the_overview_marks_meetings_of_a_split_pattern_in_place() {
    let (fx, mut doc) = open(12 * BAR);
    keep_rows(&fx, &mut doc, 2);
    shape(&fx, &mut doc, 0, 4, StepSizeRow::Quarter);
    shape(&fx, &mut doc, 1, 6, StepSizeRow::Quarter);
    let b = BAR as i64;
    let second = split_at(&fx, &mut doc, 4 * b);
    select(&mut doc, second);
    assert_eq!(shown(&doc).overview.meets, [6 * b, 9 * b]);
}

#[test]
fn the_overview_says_which_hits_are_muted() {
    let (fx, mut doc) = open(BAR);
    write(&fx, &mut doc, 0, "100 . . . . . . . . . . . . . . .");
    write(&fx, &mut doc, 1, "100 . . . . . . . . . . . . . . .");
    key("pattern.mute_row", &mut doc);
    let f = shown(&doc);
    let muted: Vec<_> = f.overview.hits.iter().map(|h| (h.row, h.muted)).collect();
    assert_eq!(muted, [(0, true), (1, false)]);
}

#[test]
fn a_long_overview_marks_every_second_bar() {
    let indexes = |bars: u64| -> Vec<i64> {
        let (_fx, doc) = open(bars * BAR);
        shown(&doc).overview.bars.iter().map(|b| b.index).collect()
    };
    assert_eq!(indexes(256), (0..256).collect::<Vec<_>>());
    let every_second: Vec<i64> = (0..300).step_by(2).collect();
    assert_eq!(indexes(300), every_second);
}

#[test]
fn a_step_in_the_bar_shown_keeps_the_bar() {
    let (_fx, mut doc) = open(4 * BAR);
    doc.show_step_bar(PANE, 2);
    key("pattern.next_step", &mut doc);
    assert_eq!((shown(&doc).view.step, shown(&doc).view.bar), (1, 2));
}

#[test]
fn a_row_end_back_where_it_was_brings_the_steps_back() {
    let (fx, mut doc) = open(2 * BAR);
    write(&fx, &mut doc, 0, FULL_END);
    let (row, before) = (fx.read().rows[0].id, fx.json());
    let end = BAR as i64;
    doc.begin_row_end_drag(PANE, row);
    doc.extend_row_end_drag(PANE, end - 6 * 3_840);
    assert_eq!(fx.read().rows[0].steps.len(), 10);
    doc.extend_row_end_drag(PANE, end);
    assert_eq!(fx.steps(0), FULL_END);
    doc.end_step_gesture();
    assert_eq!(fx.json(), before);
}

#[test]
fn the_lower_lane_stays_from_pattern_to_pattern() {
    let (fx, mut doc) = open(BAR);
    let second = also(&fx, &mut doc, fx.track, 2 * BAR, BAR);
    key("pattern.show_repeats", &mut doc);
    let target = EditorTarget::Region {
        seq: fx.seq,
        lane: fx.track,
        region: second,
    };
    doc.open_detail(target, None);
    let v = shown(&doc).view;
    assert_eq!((v.region, v.lower), (second, LowerLane::Repeats));
}

#[test]
fn a_row_end_on_a_bar_line_is_in_the_bar_before() {
    let (_fx, mut doc) = open(2 * BAR);
    assert_eq!(shown(&doc).rows[0].end, Some(BAR as i64));
    doc.show_step_bar(PANE, 1);
    assert_eq!(shown(&doc).rows[0].end, None);
}

// Fix round 2.

fn set_row(fx: &Song, doc: &mut DocumentModel, region: u64, rest: &[(String, ArgValue)]) {
    let row = fx.s.pattern(region).unwrap().unwrap().rows[0].id;
    let mut args = vec![int("region", region), int("row", row)];
    args.extend_from_slice(rest);
    let ran = run("pattern.set_row", &args, doc).unwrap();
    assert_eq!(
        ran.status.as_deref(),
        doc.status(),
        "the answer says it too"
    );
}

/// N1: by the command that names its row, open or not.
#[test]
fn change_row_says_what_goes() {
    for is_open in [true, false] {
        let (fx, mut doc) = open(2 * BAR);
        write(&fx, &mut doc, 0, FULL_END);
        if !is_open {
            doc.close_detail();
        }
        set_row(&fx, &mut doc, fx.pattern, &[int("steps", 14)]);
        assert_eq!(doc.status(), Some("Kick loses 2 hits"), "open: {is_open}");
        set_row(&fx, &mut doc, fx.pattern, &[int("steps", 16)]);
        assert_eq!(doc.status(), None, "nothing goes");
        write(&fx, &mut doc, 0, FULL_END);
        let both = [text("name", "Rim"), int("steps", 15)];
        set_row(&fx, &mut doc, fx.pattern, &both);
        assert_eq!(doc.status(), Some("Rim loses 1 hit"));
        let second = split_at(&fx, &mut doc, BAR as i64);
        set_row(&fx, &mut doc, second, &[int("steps", 14)]);
        assert_eq!(
            doc.status(),
            Some(
                "Rim loses 1 hit. \
                 This pattern was split or trimmed, so Rim now begins here with step 3"
            )
        );
    }
}

/// N2.
#[test]
fn undo_takes_the_loss_line_away() {
    let (fx, mut doc) = open(2 * BAR);
    write(&fx, &mut doc, 0, FULL_END);
    key("pattern.shorter", &mut doc);
    assert_eq!(doc.status(), Some("Kick loses 1 hit"));
    doc.undo();
    assert_eq!(fx.steps(0), FULL_END);
    assert_eq!(doc.status(), None);
    // Another's line stays.
    key("pattern.shorter", &mut doc);
    doc.set_status(Some("Saved".into()));
    doc.undo();
    assert_eq!(doc.status(), Some("Saved"));
}

/// N3: a refused move says why; the release says what went.
#[test]
fn a_release_after_a_refused_move_says_what_went() {
    let (fx, mut doc) = open(160 * BAR);
    write(&fx, &mut doc, 0, "100x8 . . . . . . . . . . . . . 90x3 80");
    let (row, before) = (fx.read().rows[0].id, fx.json());
    let end = BAR as i64;
    doc.begin_row_end_drag(PANE, row);
    doc.extend_row_end_drag(PANE, end - 2 * 3_840);
    assert_eq!(doc.status(), Some("Kick loses 2 hits"));
    doc.extend_row_end_drag(PANE, end - 15 * 3_840);
    assert_eq!(doc.status(), Some(LIMIT));
    doc.end_step_gesture();
    assert_eq!(fx.read().rows[0].steps.len(), 14);
    assert_eq!(doc.status(), Some("Kick loses 2 hits"));
    doc.undo();
    assert_eq!(fx.json(), before);
    // Nothing went: why it did not stays.
    doc.begin_row_end_drag(PANE, row);
    doc.extend_row_end_drag(PANE, end - 15 * 3_840);
    doc.end_step_gesture();
    assert_eq!(fx.json(), before);
    assert_eq!(doc.status(), Some(LIMIT));
}

/// N4, N5: the button of an editor is that editor's.
#[test]
fn the_offer_button_is_its_own_editors() {
    let (fx, mut doc) = song_of(BAR);
    doc.select_track(fx.empty, false);
    key("editors.step_editor", &mut doc);
    let w = doc.tear_off(DetailEditorKind::StepEditor).unwrap();
    let window = DetailSlot::Window(w);
    assert_eq!(doc.step_command_slot(), Some(window));
    create_in(PANE, &mut doc).unwrap();
    let made = fx.s.regions(fx.seq, Some(fx.empty)).unwrap()[0].event;
    assert_eq!(shown(&doc).view.region, made);
    assert!(offer(&doc, window).is_some(), "the other still offers");
    // Pressed again, or in a window that closed: no offer, no pattern.
    doc.select_track(fx.track, false);
    doc.close_window(w);
    let before = fx.json();
    for slot in [PANE, window] {
        let e = create_in(slot, &mut doc).unwrap_err();
        assert_eq!(e.code, ErrorCode::Unavailable);
        assert_eq!(doc.status(), Some(e.message.as_str()));
        assert_eq!(fx.json(), before);
    }
}

/// A pattern dragged to another track takes its editors along.
#[test]
fn the_editors_follow_a_pattern_to_another_track() {
    let (fx, mut doc) = open(2 * BAR);
    let w = doc.tear_off(DetailEditorKind::StepEditor).unwrap();
    let window = DetailSlot::Window(w);
    let row = fx.read().rows[2].id;
    run(
        "pattern.select",
        &[int("row", row), int("step", 5)],
        &mut doc,
    )
    .unwrap();
    doc.step_editor_used(PANE);
    run(
        "pattern.select",
        &[int("row", row), int("step", 7)],
        &mut doc,
    )
    .unwrap();
    doc.show_step_bar(PANE, 1);
    let views = |doc: &DocumentModel| [PANE, window].map(|s| frame(doc, s).unwrap().view);
    let before = views(&doc);
    let check = |doc: &DocumentModel, lane: u64, what: &str| {
        for slot in [PANE, window] {
            let target = doc.detail_in(slot).unwrap().target;
            assert_eq!(target.lane(), Some(lane), "{what}");
        }
        assert_eq!(views(doc), before, "{what}");
        assert_eq!(doc.step_command_slot(), Some(PANE), "{what}");
    };
    let to = |delta: i64, lane: u64| {
        let lane = LaneRef { seq: fx.seq, lane };
        let edit = RegionEdit::Move {
            regions: vec![fx.pattern],
            delta,
            to_lane: Some(lane),
        };
        Some(EditCommand::Region { edit })
    };
    let tracks = vec![(fx.seq, fx.track), (fx.seq, fx.empty)];
    assert!(doc.begin_gesture("Move", tracks.clone()));
    doc.update_gesture(to(0, fx.empty));
    check(&doc, fx.empty, "during the drag");
    assert!(doc.cancel_gesture());
    check(&doc, fx.track, "Escape");
    assert!(doc.begin_gesture("Move", tracks));
    doc.update_gesture(to(BAR as i64, fx.empty));
    doc.end_gesture(to(BAR as i64, fx.empty));
    check(&doc, fx.empty, "released");
    doc.undo();
    check(&doc, fx.track, "Undo");
    doc.redo();
    check(&doc, fx.empty, "Redo");
    delete(&mut doc, fx.pattern);
    assert_eq!(doc.detail_kind_name(), "none", "deleted, it closes");
    assert!(doc.editor_window(w).is_none());
}

#[test]
fn next_step_size_says_how_a_split_row_begins() {
    let (fx, mut doc) = open(2 * BAR);
    key("pattern.next_size", &mut doc);
    assert_eq!(doc.status(), None, "a whole pattern begins at step 1");
    doc.undo();
    let second = split_at(&fx, &mut doc, BAR as i64);
    select(&mut doc, second);
    key("pattern.next_size", &mut doc);
    assert_eq!(
        doc.status(),
        Some("This pattern was split or trimmed, so Kick now begins here with step 9")
    );
}

// Pads (Task 12)

fn step_command(n: usize, doc: &mut DocumentModel) {
    key(&format!("pattern.step_{n}"), doc);
}

#[test]
fn step_5_toggles_the_fifth_step_of_the_bar_shown() {
    let (fx, mut doc) = open(2 * BAR);
    let before = fx.json();
    step_command(5, &mut doc);
    assert_eq!(fx.steps(0), ". . . . 100 . . . . . . . . . . .");
    assert_eq!(shown(&doc).view.step, 4, "and selects it");
    one_undo(&fx, &mut doc, &before);
    doc.redo();
    step_command(5, &mut doc);
    assert_eq!(fx.json(), before, "off again");
    // Six quarters: in bar 2 the row's step 5 comes first.
    shape(&fx, &mut doc, 0, 6, StepSizeRow::Quarter);
    doc.show_step_bar(PANE, 1);
    step_command(1, &mut doc);
    assert_eq!(fx.steps(0), ". . . . 100 .");
    let view = shown(&doc).view;
    assert_eq!((view.step, view.bar), (4, 1), "the bar shown stays");
    // The third there starts the row over.
    step_command(3, &mut doc);
    assert_eq!(fx.steps(0), "100 . . . 100 .");
    assert_eq!(shown(&doc).view.bar, 1);
}

#[test]
fn a_missing_step_changes_nothing() {
    let (fx, mut doc) = open(2 * BAR);
    let refused = |doc: &mut DocumentModel, n: usize| {
        let before = fx.json();
        let view = shown(doc).view;
        let e = perform_from_menu(&format!("pattern.step_{n}"), doc).unwrap_err();
        assert_eq!(e.code, ErrorCode::Unavailable);
        assert_eq!(doc.status(), Some(e.message.as_str()));
        assert_eq!((fx.json(), shown(doc).view), (before, view));
        e.message
    };
    shape(&fx, &mut doc, 0, 4, StepSizeRow::Quarter);
    for n in [5, 16] {
        assert_eq!(refused(&mut doc, n), "Kick has only 4 steps in this bar");
    }
    step_command(4, &mut doc);
    assert_eq!(fx.steps(0), ". . . 100");
    // A bar of one step.
    meter(&fx, &mut doc, &[(0, 1, 4)]);
    assert_eq!(refused(&mut doc, 2), "Kick has only 1 step in this bar");
}

/// A step that goes on from the bar before is that bar's.
#[test]
fn a_step_counts_in_the_bar_it_starts_in() {
    let (fx, mut doc) = open(2 * BAR);
    meter(&fx, &mut doc, &[(0, 3, 8)]);
    shape(&fx, &mut doc, 0, 16, StepSizeRow::Quarter);
    doc.show_step_bar(PANE, 1);
    let inside = cells(&doc, 0);
    assert_eq!(inside[0].step, 1, "it began in bar 1");
    step_command(1, &mut doc);
    assert_eq!(shown(&doc).view.step, 2);
}

#[test]
fn the_step_commands_need_an_open_pattern() {
    let (fx, mut doc) = song_of(BAR);
    let before = fx.json();
    assert!(!enabled("pattern.step_1", &doc));
    let e = perform_from_menu("pattern.step_1", &mut doc).unwrap_err();
    assert_eq!(e.message, vizdaw_app::step_editor::NO_EDITOR);
    assert_eq!(fx.json(), before);
    doc.open_detail(fx.target(), None);
    assert!(enabled("pattern.step_16", &doc));
}

/// Arrows, louder and softer, more and fewer repeats: a held key goes on.
/// One that turns on and off does not.
#[test]
fn a_held_key_repeats_what_moves() {
    use vizdaw_app::step_editor::repeats;
    for id in [
        "pattern.next_step",
        "pattern.previous_step",
        "pattern.next_row",
        "pattern.previous_row",
        "pattern.velocity_up",
        "pattern.velocity_down",
        "pattern.repeats_up",
        "pattern.repeats_down",
    ] {
        assert!(repeats(id), "{id}");
    }
    for id in ["pattern.toggle_step", "pattern.step_1", "pattern.mute_row"] {
        assert!(!repeats(id), "{id}");
    }
}

/// B1: the pattern's old track goes in the change that moves it.
#[test]
fn the_editors_follow_a_pattern_whose_track_goes() {
    let (fx, mut doc) = open(2 * BAR);
    let w = doc.tear_off(DetailEditorKind::StepEditor).unwrap();
    let slots = [PANE, DetailSlot::Window(w)];
    doc.show_step_bar(PANE, 1);
    let before = slots.map(|s| frame(&doc, s).unwrap().view);
    let lane = LaneRef {
        seq: fx.seq,
        lane: fx.empty,
    };
    let edit = RegionEdit::Move {
        regions: vec![fx.pattern],
        delta: 0,
        to_lane: Some(lane),
    };
    fx.s.edit(EditCommand::Region { edit }, None).unwrap();
    let edit = LaneEdit::Remove {
        seq: fx.seq,
        lane: fx.track,
    };
    let s = fx.s.edit(EditCommand::Lane { edit }, None).unwrap();
    // The app hears of both at once.
    doc.apply(s);
    assert_eq!(
        slots.map(|s| frame(&doc, s).map(|f| f.view)),
        before.map(Some)
    );
    for slot in slots {
        assert_eq!(doc.detail_in(slot).unwrap().target.lane(), Some(fx.empty));
    }
    // With the pattern on it, the track takes them along.
    let edit = LaneEdit::Remove {
        seq: fx.seq,
        lane: fx.empty,
    };
    assert!(doc.edit(EditCommand::Lane { edit }));
    assert_eq!(doc.detail_kind_name(), "none");
    assert!(doc.editor_window(w).is_none());
}

/// What was read of a track's patterns goes with the track.
#[test]
fn a_deleted_tracks_patterns_are_let_go() {
    let (fx, mut doc) = open(2 * BAR);
    let other = also(&fx, &mut doc, fx.empty, 0, BAR);
    let read = Arc::downgrade(&doc.lane_patterns(fx.seq, fx.track));
    let edit = LaneEdit::Remove {
        seq: fx.seq,
        lane: fx.track,
    };
    assert!(doc.edit(EditCommand::Lane { edit }));
    assert!(read.upgrade().is_none());
    let kept = doc.lane_patterns(fx.seq, fx.empty);
    assert!(kept.region(other).is_some(), "the other track's stay");
}

/// B2: the core refuses the release; the row keeps its hits.
#[test]
fn a_refused_release_claims_no_loss() {
    let (fx, mut doc) = open(2 * BAR);
    write(&fx, &mut doc, 0, FULL_END);
    let (row, before) = (fx.read().rows[0].id, fx.json());
    doc.begin_row_end_drag(PANE, row);
    doc.extend_row_end_drag(PANE, BAR as i64 - 2 * 3_840);
    assert_eq!(doc.status(), Some("Kick loses 2 hits"));
    // The open edit goes under the drag.
    fx.s.abort_edit().unwrap();
    doc.end_step_gesture();
    assert_eq!(fx.json(), before);
    let said = doc.status().unwrap_or_default();
    assert!(!said.contains("loses"), "{said:?}");
}

/// Sixteen pads learn the sixteen steps, and each press turns its step on
/// or off once. (The learned maps are the app's; no other test here
/// touches them.)
#[test]
fn sixteen_learned_pads_toggle_sixteen_steps() {
    use vizdaw_ffi::surfaces::{SurfaceEventRow, debug_advance, debug_reset, learn_command};
    let (fx, mut doc) = open(2 * BAR);
    debug_reset();
    fx.s.focus_surfaces().unwrap();
    let send = |bytes: [u8; 3]| fx.s.inject_midi("Pads".into(), bytes.to_vec()).unwrap();
    for n in 1..=16u8 {
        learn_command(format!("pattern.step_{n}")).unwrap();
        send([0x99, 35 + n, 100]);
        debug_advance(301);
        fx.s.idle().unwrap();
        send([0x89, 35 + n, 0]);
    }
    fx.s.idle().unwrap();
    fx.s.take_surface_events().unwrap();
    let before = fx.json();
    let mut press = |pad: u8| {
        send([0x99, pad, 90]);
        send([0x89, pad, 0]);
        fx.s.idle().unwrap();
        for e in fx.s.take_surface_events().unwrap() {
            if let SurfaceEventRow::Command { id, .. } = e {
                key(&id, &mut doc);
            }
        }
    };
    for n in 1..=16u8 {
        press(35 + n);
        let on = fx.read().rows[0].steps.clone();
        let on = on.iter().filter(|c| c.velocity > 0).count();
        assert_eq!(on, usize::from(n), "one step for each pad");
    }
    for n in 1..=16u8 {
        press(35 + n);
    }
    assert_eq!(fx.json(), before, "all off again");
    debug_reset();
}
