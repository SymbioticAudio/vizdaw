//! The pattern commands in the app (step sequencer plan Task 7), over the
//! real core: the read, the add and an edit run on the document, a refusal
//! changes nothing, what is not offered shows only beside a pattern, and
//! an edit of notes that meets only patterns says so in the status line.

use std::sync::Arc;

use core_control::ErrorCode;
use core_control::pattern::OFFERED;
use core_control::registry::{ArgValue, InSong};
use vizdaw_app::commands::{perform_from_menu, run};
use vizdaw_app::document::PATTERNS_UNCHANGED;
use vizdaw_app::editor::{DetailEditorKind, DetailSlot, EditorTarget, GESTURE_OPEN};
use vizdaw_app::list::ListKind;
use vizdaw_app::manual_view::ManualModel;
use vizdaw_app::pattern_commands::get;
use vizdaw_app::pattern_hits::{PATTERN_GONE, PATTERN_REFUSAL, PATTERNS_NOT_LISTED};
use vizdaw_app::strip_chart::ChartSlot;
use vizdaw_app::testing::demo_fake;
use vizdaw_app::{DocSession, DocumentModel};
use vizdaw_ffi::edit::{EditCommand, SequenceEdit};
use vizdaw_ffi::modify::{ModifyRow, SelectModeRow};
use vizdaw_ffi::record::RecordSpecRow;
use vizdaw_ffi::session::RECORDING_LANES;
use vizdaw_ffi::tracks::TrackKindRow;

const BAR: u64 = 61_440;

fn int(name: &str, v: u64) -> (String, ArgValue) {
    (name.into(), ArgValue::Int(v as i64))
}

fn text(name: &str, v: &str) -> (String, ArgValue) {
    (name.into(), ArgValue::Text(v.into()))
}

/// A demo song with an instrument track of a pattern and a region of
/// notes after it, and an empty one.
struct Song {
    s: Arc<vizdaw_ffi::Session>,
    seq: u64,
    pattern: u64,
    notes: u64,
    empty: u64,
    audio: u64,
}

fn song() -> (Song, DocumentModel) {
    vizdaw_ffi::host::force_offline();
    let s = vizdaw_ffi::Session::new_demo_audio().unwrap();
    let seq = s.snapshot().unwrap().sequences[0].id;
    let new_track = |kind| {
        let ids = || -> Vec<u64> { s.lanes(seq).unwrap().iter().map(|l| l.id).collect() };
        let before = ids();
        s.new_track(seq, kind, None).unwrap();
        ids().into_iter().find(|l| !before.contains(l)).unwrap()
    };
    let track = new_track(TrackKindRow::Instrument);
    let empty = new_track(TrackKindRow::Instrument);
    let audio = new_track(TrackKindRow::Audio);
    let regions = || s.regions(seq, Some(track)).unwrap();
    let create = |tick, name| {
        use vizdaw_ffi::co_producer_fixture::{int, text};
        let place = vec![
            int("track", track),
            int("tick", tick),
            int("length", BAR),
            text("name", name),
        ];
        s.run_translated("pattern.create".into(), place).unwrap();
    };
    create(0, "Beat");
    let pattern = regions()[0].event;
    create(BAR, "Notes");
    let notes = regions().last().unwrap().event;
    let to_notes = vec![vizdaw_ffi::co_producer_fixture::int("region", notes)];
    s.run_translated("pattern.to_notes".into(), to_notes)
        .unwrap();
    let doc = DocumentModel::new(s.clone() as Arc<dyn DocSession>).unwrap();
    let song = Song {
        s,
        seq,
        pattern,
        notes,
        empty,
        audio,
    };
    (song, doc)
}

#[test]
fn the_commands_run_on_the_document() {
    let (fx, mut doc) = song();
    let s = fx.s.clone();
    let region = || int("region", fx.pattern);
    let read = get(&[region()], &doc).unwrap();
    assert_eq!(read["name"], "Beat");
    assert_eq!(read["rows"][0]["name"], "Kick");
    assert_eq!(read["rows_meet_every"], 4.0);
    let e = get(&[int("region", fx.notes)], &doc).unwrap_err();
    assert!(e.message.contains("This is not a pattern"), "{e:?}");
    let e = get(&[], &doc).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);

    let steps = ". . . . 100 . . . . . . . 100x2 . . .";
    let row_id = read["rows"][1]["row"].as_u64().unwrap();
    let row = int("row", row_id);
    run(
        "pattern.set_steps",
        &[region(), row, text("steps", steps)],
        &mut doc,
    )
    .unwrap();
    let read = get(&[region()], &doc).unwrap();
    assert_eq!(read["rows"][1]["steps"], steps);

    // Create Pattern is one undo step; without a place it is refused.
    let before = s.debug_document_json();
    let track = || int("track", fx.empty);
    let place = [
        track(),
        int("tick", 0),
        int("length", 61_440),
        text("name", "Two"),
    ];
    let ran = run("pattern.create", &place, &mut doc).unwrap();
    assert_eq!(ran.undo.as_deref(), Some("Create Pattern"));
    doc.undo();
    assert_eq!(s.debug_document_json(), before);
    for missing in 0..3 {
        let mut args = place.to_vec();
        let (name, _) = args.remove(missing);
        let e = run("pattern.create", &args, &mut doc).unwrap_err();
        assert!(e.message.contains(&name), "{e:?}");
    }
    let audio = [int("track", fx.audio), int("tick", 0), int("length", 9)];
    assert!(run("pattern.create", &audio, &mut doc).is_err());
    assert_eq!(s.debug_document_json(), before);
}

#[test]
fn the_document_knows_of_its_patterns() {
    let (fx, mut doc) = song();
    assert!(doc.has_pattern());
    run("pattern.to_notes", &[int("region", fx.pattern)], &mut doc).unwrap();
    assert!(!doc.has_pattern());
    doc.undo();
    assert!(doc.has_pattern());
}

/// Transpose and velocity on a chosen pattern.
#[test]
fn an_edit_of_only_patterns_says_so() {
    let (fx, mut doc) = song();
    let s = fx.s.clone();
    doc.select(Some(fx.seq));
    let mut selection = doc.selection().clone();
    selection.events = vec![fx.pattern];
    selection.lanes = vec![];
    selection.time_range = None;
    doc.set_selection(selection);
    let row = s.pattern_read(fx.pattern).unwrap().rows[0].id;
    let four = [int("region", fx.pattern), int("row", row), int("hits", 4)];
    run("pattern.spread", &four, &mut doc).unwrap();
    let before = s.debug_document_json();
    let transpose = EditCommand::SelectAndModify {
        rule: None,
        mode: SelectModeRow::Select,
        modify: Some(ModifyRow::TransposeInterval { semitones: 2 }),
        to_copy: false,
    };
    assert!(!doc.edit_filtered(transpose, None));
    assert_eq!(doc.status(), Some(PATTERNS_UNCHANGED));
    assert_eq!(s.debug_document_json(), before);
}

/// Modify Again, a command of the menu, says it as shortly.
#[test]
fn modify_again_on_only_patterns_says_so() {
    let (fx, mut doc) = song();
    doc.select(Some(fx.seq));
    let row = fx.s.pattern_read(fx.pattern).unwrap().rows[0].id;
    let four = [int("region", fx.pattern), int("row", row), int("hits", 4)];
    run("pattern.spread", &four, &mut doc).unwrap();
    let new = vizdaw_ffi::edit::EditCommand::Event {
        edit: vizdaw_ffi::edit::EventEdit::Insert {
            seq: fx.seq,
            lane: fx.empty,
            events: vec![vizdaw_ffi::events::EventRow {
                pitch: 60,
                velocity: 0x8000,
                duration: 960,
                ..vizdaw_ffi::events::EventRow::blank(0, 0, vizdaw_ffi::events::EventKindRow::Note)
            }],
        },
    };
    assert!(doc.edit(new), "{:?}", doc.status());
    let note = doc.lane_events(fx.seq, fx.empty);
    let note = note.iter().find(|e| e.pitch == 60).unwrap().id;
    let choose = |doc: &mut DocumentModel, event| {
        let mut selection = doc.selection().clone();
        selection.events = vec![event];
        selection.lanes = vec![];
        selection.time_range = None;
        doc.set_selection(selection);
    };
    choose(&mut doc, note);
    let transpose = EditCommand::SelectAndModify {
        rule: None,
        mode: SelectModeRow::Select,
        modify: Some(ModifyRow::TransposeInterval { semitones: 2 }),
        to_copy: false,
    };
    assert!(doc.edit_filtered(transpose, None), "{:?}", doc.status());
    choose(&mut doc, fx.pattern);
    let e = perform_from_menu("modify.again", &mut doc).unwrap_err();
    assert_eq!(e.message, PATTERNS_UNCHANGED);
    assert_eq!(doc.status(), Some(PATTERNS_UNCHANGED));
}

/// Several things to say are sentences of their own.
#[test]
fn the_status_line_keeps_its_sentences_apart() {
    let (fx, mut doc) = song();
    let mut snapshot = fx.s.snapshot().unwrap();
    snapshot.edit_notes = vec![
        "4 hits moved onto steps".into(),
        "Convert them.".into(),
        "2 notes changed length".into(),
    ];
    doc.apply(snapshot);
    assert_eq!(
        doc.status(),
        Some("4 hits moved onto steps. Convert them. 2 notes changed length")
    );
}

/// Create Pattern and an edit wait while a drag is open, and while the
/// song records.
#[test]
fn pattern_commands_wait_for_a_drag_and_for_stop() {
    let fake = Arc::new(demo_fake());
    let mut doc = DocumentModel::new(fake.clone()).unwrap();
    let new = [int("track", 30), int("tick", 0), int("length", BAR)];
    let turn = [int("region", 1), int("row", 1), int("by", 1)];
    let both = |doc: &mut DocumentModel, code, message: &str| {
        for (id, args) in [("pattern.create", &new), ("pattern.turn", &turn)] {
            let e = run(id, args, doc).unwrap_err();
            assert_eq!((e.code, e.message.as_str()), (code, message), "{id}");
        }
    };
    assert!(doc.begin_gesture("Drag", vec![]));
    let calls = fake.calls();
    both(&mut doc, ErrorCode::Unavailable, GESTURE_OPEN);
    assert_eq!(fake.calls(), calls, "the core was not asked");
    assert!(doc.cancel_gesture());
    let spec = RecordSpecRow {
        replace: true,
        punch: None,
        looped: false,
        count_in_bars: 0,
        pre_roll_bars: 0,
        passes_as_takes: true,
    };
    let mut lanes = fake.lanes_of(3);
    lanes[0].arm = true;
    lanes[0].input = Some(vizdaw_ffi::LaneInputRow::Midi {
        port: None,
        channel: None,
    });
    fake.set_lanes(3, lanes);
    fake.record(3, spec).unwrap();
    doc.refresh_record(false);
    let calls = fake.calls();
    both(&mut doc, ErrorCode::Busy, RECORDING_LANES);
    assert_eq!(fake.calls(), calls, "the core was not asked");
}

/// The Manual lists, finds and opens the Step Editor's page only beside a
/// pattern, and leaves it when the pattern goes.
#[test]
fn the_manual_tells_of_patterns_beside_one() {
    let listed = |m: &ManualModel| m.pages().iter().any(|p| p.slug == "step-editor");
    let mut m = ManualModel::new();
    m.set_query("pattern.turn");
    assert_eq!(m.results.is_empty(), !OFFERED);
    assert_eq!(listed(&m), OFFERED);
    assert_eq!(m.open("step-editor", "").is_ok(), OFFERED);
    m.set_in_song(InSong {
        pattern: true,
        ..InSong::default()
    });
    assert!(listed(&m));
    assert!(m.results.iter().any(|h| h.page == "step-editor"));
    m.open("step-editor", "steps").unwrap();
    m.set_in_song(InSong::default());
    assert_eq!(m.page == "step-editor", OFFERED);
}

// MARK: Shown in the other editors (plan Task 9)

/// List › Insert Note at bar 1, in the pattern; the song stays as it was.
fn insert_into_the_pattern(fx: &Song, doc: &mut DocumentModel) {
    let lane = fx.s.pattern_read(fx.pattern).unwrap().lane;
    let target = EditorTarget::Lane { seq: fx.seq, lane };
    doc.select(Some(fx.seq));
    doc.open_detail(target, Some(DetailEditorKind::List));
    let before = fx.s.debug_document_json();
    doc.list_insert(Some(ListKind::Note));
    assert_eq!(doc.status(), Some(PATTERN_REFUSAL));
    assert_eq!(fx.s.debug_document_json(), before);
}

#[test]
fn drawing_into_a_pattern_leaves_the_song_as_it_was() {
    let (fx, mut doc) = song();
    insert_into_the_pattern(&fx, &mut doc);
    // The Drum Grid makes the track a drum track, then paints nothing.
    let target = doc.layout().detail.as_ref().unwrap().target;
    doc.open_detail(target, Some(DetailEditorKind::DrumGrid));
    let track = fx.s.pattern_read(fx.pattern).unwrap().lane;
    let lanes = doc.drum_lanes();
    let at = lanes.iter().position(|l| l.lane == track).unwrap();
    let names: Vec<_> = lanes[at].rows.iter().map(|r| r.name.as_str()).collect();
    assert!(names.contains(&"Kick"), "a pattern's rows: {names:?}");
    let before = fx.s.debug_document_json();
    doc.set_status(None);
    doc.drum_stroke_began(at, 0, 100, 0, 384, None, false);
    doc.drum_stroke_moved(20_000, 384, None);
    doc.drum_stroke_ended(20_000, 384, None);
    assert_eq!(doc.status(), Some(PATTERN_REFUSAL));
    assert_eq!(fx.s.debug_document_json(), before);
}

#[test]
fn the_offer_converts_in_one_undo_step() {
    let (fx, mut doc) = song();
    assert!(!doc.convert_offered_pattern(), "nothing is offered yet");
    insert_into_the_pattern(&fx, &mut doc);
    let before = fx.s.debug_document_json();
    assert_eq!(doc.pattern_offer(), Some(fx.pattern));
    assert!(doc.convert_offered_pattern());
    assert_eq!((doc.pattern_offer(), doc.status()), (None, None));
    assert!(!doc.has_pattern());
    let label = doc.snapshot().undo_label.clone();
    assert_eq!(label.as_deref(), Some("Convert to Notes"));
    // Now it takes the note.
    doc.list_insert(Some(ListKind::Note));
    assert_eq!(doc.status(), None);
    doc.undo();
    doc.undo();
    assert_eq!(fx.s.debug_document_json(), before);
}

/// The offer is of the text shown and the pattern there.
#[test]
fn an_offer_goes_when_its_pattern_does() {
    let (fx, mut doc) = song();
    insert_into_the_pattern(&fx, &mut doc);
    run("pattern.to_notes", &[int("region", fx.pattern)], &mut doc).unwrap();
    doc.set_status(Some(PATTERN_REFUSAL.into()));
    assert_eq!(doc.pattern_offer(), None);
}

#[test]
fn list_and_strip_chart_say_so() {
    let (fx, mut doc) = song();
    let lane = fx.s.pattern_read(fx.pattern).unwrap().lane;
    let slot = DetailSlot::Pane;
    let says = |doc: &mut DocumentModel, target| {
        doc.open_detail(target, Some(DetailEditorKind::List));
        let list = doc.list_leaves_patterns_in(slot);
        doc.open_detail(target, Some(DetailEditorKind::StripChart));
        (list, doc.strip_leaves_patterns(ChartSlot::Pane))
    };
    let seq = fx.seq;
    let on = |lane| EditorTarget::Lane { seq, lane };
    let region = |region| EditorTarget::Region { seq, lane, region };
    assert_eq!(says(&mut doc, on(lane)), (true, true));
    assert_eq!(says(&mut doc, on(fx.empty)), (false, false));
    assert_eq!(says(&mut doc, region(fx.pattern)), (true, true));
    assert_eq!(says(&mut doc, region(fx.notes)), (false, false));
    doc.open_detail(EditorTarget::Sequence { seq }, Some(DetailEditorKind::List));
    assert!(
        doc.list_leaves_patterns_in(slot),
        "one of its tracks has one"
    );
    assert_eq!(
        PATTERNS_NOT_LISTED,
        "Patterns are not listed here. Open the Step Editor."
    );
}

/// A new pattern plays nothing yet, and still is something on its track.
#[test]
fn a_take_with_only_a_pattern_counts() {
    vizdaw_ffi::host::force_offline();
    let s = vizdaw_ffi::Session::new_demo_audio().unwrap();
    let mut doc = DocumentModel::new(s.clone() as Arc<dyn DocSession>).unwrap();
    assert!(doc.edit(EditCommand::Sequence {
        edit: SequenceEdit::New { name: "New".into() },
    }));
    let sequences = &doc.snapshot().sequences;
    let seq = sequences.iter().map(|q| q.id).max().unwrap();
    let new_track = || {
        s.new_track(seq, TrackKindRow::Midi, None).unwrap();
        s.lanes(seq).unwrap().last().unwrap().id
    };
    let (track, blank) = (new_track(), new_track());
    let mut doc = DocumentModel::new(s.clone() as Arc<dyn DocSession>).unwrap();
    doc.select(Some(seq));
    assert!(doc.midi_import_tempo_locked(), "an empty sequence");
    let place = [
        int("track", track),
        int("tick", 0),
        int("length", BAR),
        text("name", "Beat"),
    ];
    run("pattern.create", &place, &mut doc).unwrap();
    let rows = doc.lane_rows(seq);
    // A new track's destination and input aside: what it holds.
    let row = |id| {
        let mut row = rows.iter().find(|l| l.id == id).unwrap().clone();
        (row.input, row.midi_dest, row.audio_out) = (None, None, None);
        row
    };
    assert_eq!(row(track).midi_event_count, 0, "it plays nothing yet");
    assert!(!vizdaw_ffi::tracks::row_is_blank(&row(track)));
    assert!(vizdaw_ffi::tracks::row_is_blank(&row(blank)));
    assert!(!doc.midi_import_tempo_locked());
}

/// Refused in the middle of a drag, converting can be tried again.
#[test]
fn an_offer_refused_for_now_stays() {
    let (fx, mut doc) = song();
    insert_into_the_pattern(&fx, &mut doc);
    fx.s.begin_edit("Drag".into()).unwrap();
    assert!(!doc.convert_offered_pattern());
    let why = doc.status().unwrap().to_owned();
    assert_ne!(why, PATTERN_REFUSAL);
    assert_eq!(doc.pattern_offer(), Some(fx.pattern), "beside {why:?}");
    fx.s.abort_edit().unwrap();
    assert!(doc.convert_offered_pattern());
    assert_eq!((doc.pattern_offer(), doc.status()), (None, None));
}

/// The same words from another command are not the offer's.
#[test]
fn an_offer_goes_with_the_status_it_was_made_with() {
    let (fx, mut doc) = song();
    insert_into_the_pattern(&fx, &mut doc);
    fx.s.begin_edit("Drag".into()).unwrap();
    assert!(!doc.convert_offered_pattern());
    let why = doc.status().unwrap().to_owned();
    assert_eq!(doc.pattern_offer(), Some(fx.pattern));
    doc.set_status(Some("Saved".into()));
    assert_eq!(doc.pattern_offer(), None);
    doc.set_status(Some(why.clone()));
    assert_eq!(doc.pattern_offer(), None, "another command's {why:?}");
    // The words of the first refusal, said again by something else.
    fx.s.abort_edit().unwrap();
    insert_into_the_pattern(&fx, &mut doc);
    assert_eq!(doc.pattern_offer(), Some(fx.pattern));
    doc.set_status(Some(PATTERN_REFUSAL.into()));
    assert_eq!(doc.pattern_offer(), None);
}

#[test]
fn an_offer_goes_when_another_sequence_is_shown() {
    let (fx, mut doc) = song();
    insert_into_the_pattern(&fx, &mut doc);
    doc.select(None);
    assert_eq!((doc.pattern_offer(), doc.status()), (None, None));
    doc.select(Some(fx.seq));
    doc.set_status(Some(PATTERN_REFUSAL.into()));
    assert_eq!(doc.pattern_offer(), None, "not only out of sight");
}

/// The pattern went without the app hearing of it yet.
#[test]
fn converting_a_pattern_that_is_gone_says_so() {
    let (fx, mut doc) = song();
    insert_into_the_pattern(&fx, &mut doc);
    let region = vec![vizdaw_ffi::co_producer_fixture::int("region", fx.pattern)];
    fx.s.run_translated("pattern.to_notes".into(), region)
        .unwrap();
    let before = fx.s.debug_document_json();
    assert!(!doc.convert_offered_pattern());
    assert_eq!(doc.status(), Some(PATTERN_GONE));
    assert_eq!(doc.pattern_offer(), None);
    assert_eq!(fx.s.debug_document_json(), before);
}

/// Only a note is refused: a controller gets a region of its own.
#[test]
fn the_list_puts_a_controller_over_a_pattern() {
    let (fx, mut doc) = song();
    insert_into_the_pattern(&fx, &mut doc);
    doc.set_status(None);
    let before = fx.s.debug_document_json();
    doc.list_insert(Some(ListKind::Cc));
    assert_eq!(doc.status(), None);
    assert_ne!(fx.s.debug_document_json(), before);
}
