//! The pattern commands in the app (step sequencer plan Task 7), over the
//! real core: the read, the add and an edit run on the document, a refusal
//! changes nothing, what is not offered shows only beside a pattern, and
//! an edit of notes that meets only patterns says so in the status line.

use std::sync::Arc;

use core_control::ErrorCode;
use core_control::pattern::OFFERED;
use core_control::registry::{ArgValue, InSong};
use vizdaw_app::commands::run;
use vizdaw_app::document::PATTERNS_UNCHANGED;
use vizdaw_app::manual_view::ManualModel;
use vizdaw_app::pattern_commands::get;
use vizdaw_app::{DocSession, DocumentModel};
use vizdaw_ffi::edit::EditCommand;
use vizdaw_ffi::modify::{ModifyRow, SelectModeRow};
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
    s.create_pattern(track, 0, BAR, Some("Beat".into()))
        .unwrap();
    let pattern = regions()[0].event;
    s.create_pattern(track, BAR, BAR, None).unwrap();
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
