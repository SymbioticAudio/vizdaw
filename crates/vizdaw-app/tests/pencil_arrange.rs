//! A Pencil click on a track in the arrangement opens its piano roll at
//! that bar (Swift `PencilArrangeTests`, the model's part; the view's
//! scroll and the arrangement click are the GPUI crate's).

mod support;

use std::sync::Arc;

use support::{FakeSession, lane_row, roll_fake};
use vizdaw_app::editor::{DetailEditorKind, EditorTarget, Tool};
use vizdaw_app::{DocSession, DocumentModel};
use vizdaw_ffi::blocks::BlockKind;
use vizdaw_ffi::edit::LaneRef;
use vizdaw_ffi::tracks::TrackKindRow;

const BAR2: i64 = 61_440;

fn make() -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(roll_fake());
    let mut rows = DocSession::lanes(f.as_ref(), 3).unwrap();
    let mut vocals = lane_row(90, "Vocals", false);
    vocals.kind = TrackKindRow::Audio;
    let mut synth = lane_row(91, "Synth", false);
    synth.kind = TrackKindRow::Instrument;
    rows.extend([vocals, synth]);
    f.set_lanes(3, rows);
    let m = DocumentModel::new(f.clone()).unwrap();
    (f, m)
}

#[test]
fn a_midi_track_opens_its_piano_roll_at_the_clicked_bar_with_the_pencil() {
    let (_, mut m) = make();
    assert!(m.pencil_opens_piano_roll(3, 31, BAR2 + 5_000));
    let d = m.layout().detail.clone().unwrap();
    assert_eq!(d.kind, DetailEditorKind::PianoRoll);
    assert_eq!(d.target, EditorTarget::Lane { seq: 3, lane: 31 });
    assert_eq!(m.tool(), Tool::Pencil);
    assert_eq!(m.selection().lanes, vec![LaneRef { seq: 3, lane: 31 }]);
    assert!(m.selection().events.is_empty());
    assert_eq!(m.selection().time_range, None);
    let r = m.piano_roll().reveal().unwrap();
    assert_eq!(r.tick, BAR2);
    assert_eq!(r.target, EditorTarget::Lane { seq: 3, lane: 31 });
    assert_eq!(m.layout().last_kind, DetailEditorKind::PianoRoll);
}

#[test]
fn an_instrument_track_opens_and_each_request_is_new() {
    let (_, mut m) = make();
    assert!(m.pencil_opens_piano_roll(3, 91, BAR2 + 1));
    let first = m.piano_roll().reveal().unwrap();
    assert!(m.pencil_opens_piano_roll(3, 91, BAR2 + 1));
    let second = m.piano_roll().reveal().unwrap();
    assert_eq!(first.tick, second.tick);
    assert_ne!(first.serial, second.serial, "a new request scrolls again");
}

#[test]
fn bar_one_stays_at_the_start_and_negative_ticks_clamp() {
    let (_, mut m) = make();
    assert!(m.pencil_opens_piano_roll(3, 31, -50));
    assert_eq!(m.piano_roll().reveal().unwrap().tick, 0);
}

#[test]
fn the_bar_follows_the_meter() {
    let (f, mut m) = make();
    let mut info = support::four_four(3);
    info.meter[0].num = 3;
    f.set_info(3, info);
    m.rename_track(31, "Kit");
    assert!(m.pencil_opens_piano_roll(3, 31, 4 * 15_360));
    assert_eq!(
        m.piano_roll().reveal().unwrap().tick,
        3 * 15_360,
        "bar 2 of 3/4"
    );
}

#[test]
fn an_audio_track_or_an_unknown_one_does_nothing() {
    let (f, mut m) = make();
    assert!(!m.pencil_opens_piano_roll(3, 90, BAR2));
    assert!(!m.pencil_opens_piano_roll(3, 12_345, BAR2));
    assert!(!m.pencil_opens_piano_roll(999, 1, BAR2));
    assert!(m.layout().detail.is_none());
    assert!(m.piano_roll().reveal().is_none());
    assert_eq!(m.tool(), Tool::Arrow);
    assert!(m.selection().lanes.is_empty());
    assert!(f.edits().is_empty());
}

#[test]
fn opening_another_editor_drops_the_request() {
    let (_, mut m) = make();
    m.pencil_opens_piano_roll(3, 31, BAR2);
    m.open_detail(
        EditorTarget::Lane { seq: 3, lane: 31 },
        Some(DetailEditorKind::List),
    );
    assert!(m.piano_roll().reveal().is_none());
}

// MARK: The Pencil makes a region (slice midi-regions Task 13)

/// A real session: an empty song with a MIDI track and an audio track, the
/// model on it. (model, seq, midi lane, midi track's name, audio lane)
fn real() -> (DocumentModel, u64, u64, String, u64) {
    let session = vizdaw_ffi::Session::new_empty().unwrap();
    let seq = session.snapshot().unwrap().sequences[0].id;
    session.new_track(seq, TrackKindRow::Midi, None).unwrap();
    session.new_track(seq, TrackKindRow::Audio, None).unwrap();
    let m = DocumentModel::new(session as Arc<dyn DocSession>).unwrap();
    let rows = m.lane_rows(seq);
    let midi = rows.iter().find(|r| r.kind == TrackKindRow::Midi).unwrap();
    let audio = rows.iter().find(|r| r.kind == TrackKindRow::Audio).unwrap();
    let ids = (midi.id, midi.name.clone(), audio.id);
    (m, seq, ids.0, ids.1, ids.2)
}

#[test]
fn pencil_on_empty_space_makes_a_one_bar_region_and_opens_it() {
    let (mut m, seq, lane, name, _) = real();
    let undo_before = m.undo_title();
    assert!(m.pencil_opens_piano_roll(seq, lane, BAR2 + 5_000));
    let blocks = m.blocks(lane);
    assert_eq!(blocks.len(), 1);
    let b = &blocks[0];
    assert_eq!(
        (b.kind, b.start, b.end),
        (BlockKind::MidiRegion, BAR2, BAR2 + 61_440)
    );
    // Named after the track.
    assert_eq!(b.name.as_deref(), Some(name.as_str()));
    // The piano roll opened on the new region (Task 14), with the reveal.
    let d = m.layout().detail.clone().unwrap();
    assert_eq!(d.kind, DetailEditorKind::PianoRoll);
    let region = b.region.unwrap();
    assert_eq!(d.target, EditorTarget::Region { seq, lane, region });
    assert_eq!(m.piano_roll().reveal().unwrap().tick, BAR2);
    // One undo step undoes the region (and nothing else).
    assert_ne!(m.undo_title(), undo_before);
    m.undo();
    assert!(m.blocks(lane).is_empty());
    assert_eq!(m.undo_title(), undo_before);
}

#[test]
fn a_second_pencil_click_in_the_same_bar_adds_no_region() {
    let (mut m, seq, lane, _, _) = real();
    assert!(m.pencil_opens_piano_roll(seq, lane, BAR2 + 5_000));
    let title = m.undo_title();
    assert!(m.pencil_opens_piano_roll(seq, lane, BAR2 + 9_000));
    assert_eq!(m.blocks(lane).len(), 1);
    assert_eq!(m.undo_title(), title, "opening adds no undo step");
}

#[test]
fn pencil_on_an_audio_track_still_does_nothing() {
    let (mut m, seq, _, _, audio) = real();
    let title = m.undo_title();
    assert!(!m.pencil_opens_piano_roll(seq, audio, BAR2));
    assert!(m.blocks(audio).is_empty());
    assert!(m.layout().detail.is_none());
    assert_eq!(m.undo_title(), title);
}

// MARK: The Pencil opens the region's scope (slice midi-regions Task 14)

#[test]
fn pencil_opens_the_new_region_scope() {
    let (mut m, seq, lane, _, _) = real();
    assert!(m.pencil_opens_piano_roll(seq, lane, BAR2 + 5_000));
    let region = m.blocks(lane)[0].region.unwrap();
    let target = EditorTarget::Region { seq, lane, region };
    assert_eq!(m.layout().detail.as_ref().unwrap().target, target);
    assert_eq!(m.target_range(&target), Some((BAR2, BAR2 + 61_440)));
    let reveal = m.piano_roll().reveal().unwrap();
    assert_eq!((reveal.target, reveal.tick), (target, BAR2));
    // A click on that region again opens it too.
    m.close_detail();
    assert!(m.pencil_opens_piano_roll(seq, lane, BAR2 + 9_000));
    assert_eq!(m.layout().detail.as_ref().unwrap().target, target);
}

/// Controller ruling R-T14a: a refused bar region still opens the piano
/// roll on the track, and the refusal stays in the status line in plain
/// words. (Overlapping regions are allowed, so a real song refuses only
/// rarely; the fake refuses the edit.)
#[test]
fn a_refused_pencil_region_still_opens_the_track() {
    let (f, mut m) = make();
    f.set_edit_error(Some(vizdaw_ffi::VizError::Model {
        message: "invalid: Nothing to make here".into(),
    }));
    let far = 40 * BAR2;
    assert!(m.pencil_opens_piano_roll(3, 91, far + 100));
    assert!(m.blocks(91).iter().all(|b| b.end <= far), "no region made");
    let d = m.layout().detail.clone().unwrap();
    assert_eq!(d.kind, DetailEditorKind::PianoRoll);
    assert_eq!(d.target, EditorTarget::Lane { seq: 3, lane: 91 });
    assert_eq!(m.tool(), Tool::Pencil);
    assert_eq!(m.piano_roll().reveal().unwrap().tick, far);
    assert_eq!(m.status(), Some("Nothing to make here"));
}
