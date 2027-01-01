//! The Inspector's rows and the Region name draft (slice 10m Task 1):
//! Swift `T/LeftPaneTests.swift:97-227` and
//! `T/ProjectSettingsModelTests.swift:71-143`, ported by name.

use std::sync::Arc;

use vizdaw_app::DocumentModel;
use vizdaw_app::inspector::{
    EMPTY_MESSAGE, InspectorRow, InspectorRowKind, REGION_NAME_LABEL, fade_text, rows,
};
use vizdaw_app::testing::{
    FakeSession, audio_fake, audio_media_row, dest_row, editor_fake, lane_row, note_row, strip_row,
};
use vizdaw_ffi::edit::{AudioEdit, EditCommand};
use vizdaw_ffi::events::{EventKindRow, EventRow, FadeShapeRow};
use vizdaw_ffi::mixer::StripKindRow;
use vizdaw_ffi::selection::SelectionRow;
use vizdaw_ffi::{BitDepthRow, ProjectFormatRow, ProjectInfoRow, VizError};

const REGION_LABELS: [&str; 4] = ["Region", "Gain", "Fade In", "Fade Out"];

fn text(label: &str, value: &str) -> InspectorRow {
    InspectorRow::text(label, value)
}

fn name_row(value: &str) -> InspectorRow {
    InspectorRow {
        label: "Region".into(),
        value: value.into(),
        kind: InspectorRowKind::RegionName,
    }
}

/// An audio region of media 7 (Swift `regionRow`).
fn region_row(id: u64, tick: i64, duration: i64, frames: u64, fade_in: i64) -> EventRow {
    let mut r = EventRow::blank(id, tick, EventKindRow::AudioRegion);
    r.duration = duration;
    r.frames = frames;
    r.media = Some(7);
    r.fade_in.length = fade_in;
    r
}

fn info(rate: u32) -> ProjectInfoRow {
    ProjectInfoRow {
        format: ProjectFormatRow {
            sample_rate: rate,
            depth: BitDepthRow::Int24,
        },
        mismatched: 0,
        rate_mismatch: false,
        device_rate: 0.,
    }
}

/// Swift `inspectorDocument`: Song (3) holds "Lane 30" (armed) and "Lane
/// 31"; 3/31 holds `events31`; media 7 is "loop" (at `media_rate` when
/// given); the project's rate is `rate`.
fn inspector_document(
    events31: Vec<EventRow>,
    rate: u32,
    media_rate: Option<u32>,
    media: bool,
) -> DocumentModel {
    let f = editor_fake();
    let mut armed = lane_row(30, "Lane 30", false);
    armed.arm = true;
    f.set_lanes(3, vec![armed, lane_row(31, "Lane 31", false)]);
    f.set_events(3, 31, events31);
    let mut loop_row = audio_media_row();
    loop_row.id = 7;
    loop_row.name = "loop".into();
    if let Some(r) = media_rate {
        loop_row.sample_rate = r;
    }
    f.set_media(if media { vec![loop_row] } else { vec![] });
    f.set_project_info(info(rate));
    DocumentModel::new(Arc::new(f)).unwrap()
}

fn select(m: &mut DocumentModel, events: &[u64]) {
    m.set_selection(SelectionRow {
        time_range: None,
        lanes: vec![],
        events: events.to_vec(),
    });
}

fn no_region_rows(rows: &[InspectorRow]) -> bool {
    rows.iter()
        .all(|r| !REGION_LABELS.contains(&r.label.as_str()))
}

#[test]
fn the_inspector_describes_the_lane_and_region() {
    let mut lane = lane_row(1, "Lane 1", false);
    lane.midi_dest = Some(3);
    let mut ext = dest_row(3, "Ext Synth");
    ext.external = true;
    let r = rows(Some(&lane), None, None, &[ext], &[], 0.);
    assert_eq!(r[0], text("Name", "Lane 1"));
    assert!(r.contains(&text("Plays", "Ext Synth")));
    assert!(rows(None, None, None, &[], &[], 0.).is_empty());
}

#[test]
fn the_inspector_finds_a_region_on_a_lane_other_than_the_followed_one() {
    let mut m = inspector_document(
        vec![region_row(5, 0, 61_440, 96_000, 0)],
        48_000,
        None,
        true,
    );
    select(&mut m, &[5]);
    let r = m.inspector_rows(&[], &[]);
    assert_eq!(r[0], text("Name", "Lane 30")); // the followed (armed) lane
    assert!(r.contains(&name_row("loop")));
}

#[test]
fn a_selected_note_or_reference_gives_no_region_rows() {
    let mut reference = note_row(6, 0, 60);
    reference.kind = EventKindRow::Reference;
    let mut m = inspector_document(vec![note_row(5, 0, 60), reference], 48_000, None, true);
    for id in [5, 6] {
        select(&mut m, &[id]);
        let r = m.inspector_rows(&[], &[]);
        assert!(!r.is_empty());
        assert!(no_region_rows(&r));
    }
}

#[test]
fn two_selected_events_give_no_region_rows() {
    let mut m = inspector_document(
        vec![
            region_row(5, 0, 61_440, 96_000, 0),
            region_row(6, 61_440, 61_440, 96_000, 0),
        ],
        48_000,
        None,
        true,
    );
    select(&mut m, &[5, 6]);
    let r = m.inspector_rows(&[], &[]);
    assert!(!r.is_empty()); // the followed lane's rows still show
    assert!(no_region_rows(&r));
}

#[test]
fn the_inspectors_fades_use_the_project_rate() {
    let f = editor_fake();
    let mut armed = lane_row(30, "Lane 30", false);
    armed.arm = true;
    f.set_lanes(3, vec![armed, lane_row(31, "Lane 31", false)]);
    f.set_events(3, 31, vec![region_row(5, 0, 61_440, 96_000, 4410)]);
    let mut loop_row = audio_media_row();
    loop_row.id = 7;
    loop_row.sample_rate = 0;
    f.set_media(vec![loop_row]);
    f.set_project_info(info(44_100));
    let f = Arc::new(f);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    select(&mut m, &[5]);
    assert!(
        m.inspector_rows(&[], &[])
            .contains(&text("Fade In", "100 ms"))
    );
    // The project's info refused and read again: no rate at all.
    f.fail_next(
        "project_info",
        VizError::Model {
            message: "refused".into(),
        },
    );
    m.refresh_project_info();
    assert!(
        m.inspector_rows(&[], &[])
            .contains(&text("Fade In", "4410 frames"))
    );
}

#[test]
fn the_inspector_shows_fades_at_the_files_rate() {
    // A 44.1 kHz file in a 48 kHz project: 11 025 frames are 250 ms.
    let mut m = inspector_document(
        vec![region_row(5, 0, 61_440, 96_000, 11_025)],
        48_000,
        Some(44_100),
        true,
    );
    select(&mut m, &[5]);
    let expected = fade_text(11_025, 44_100.);
    assert_eq!(expected, "250 ms");
    assert!(
        m.inspector_rows(&[], &[])
            .contains(&text("Fade In", &expected))
    );
    // With the media row missing, the project rate is used (229.7 ms).
    let mut bare = inspector_document(
        vec![region_row(5, 0, 61_440, 96_000, 11_025)],
        48_000,
        None,
        false,
    );
    select(&mut bare, &[5]);
    assert!(
        bare.inspector_rows(&[], &[])
            .contains(&text("Fade In", "230 ms"))
    );
}

#[test]
fn the_inspector_names_an_audio_path_and_a_region() {
    let mut ev = EventRow::blank(5, 0, EventKindRow::AudioRegion);
    ev.media = Some(1);
    ev.frames = 48_000;
    ev.gain_db = -3.5;
    ev.fade_in.length = 480;
    let mut lane = lane_row(1, "Lane 1", false);
    lane.audio_out = Some(7);
    let strips = [strip_row(
        10,
        "Strip 10",
        StripKindRow::AudioPath { path: 7 },
    )];
    let r = rows(
        Some(&lane),
        Some(&ev),
        Some("Take.wav"),
        &[],
        &strips,
        48_000.,
    );
    assert!(r.contains(&text("Plays", "Audio: Strip 10")));
    assert!(r.contains(&name_row("Take.wav")));
    assert!(r.contains(&text("Gain", "-3.5 dB")));
    assert!(r.contains(&text("Fade In", "10 ms")));
    assert!(r.contains(&text("Fade Out", "0 ms")));
}

#[test]
fn inspector_shows_the_crossfade() {
    let mut r = region_row(5, 0, 61_440, 96_000, 480);
    r.fade_out.length = 4_800;
    r.fade_in.shape = FadeShapeRow::EqualPower;
    r.crossfade = true;
    r.overlap_with = Some(4);
    r.overlap_frames = 9_600;
    let mut m = inspector_document(vec![r], 48_000, None, true);
    select(&mut m, &[5]);
    let rows = m.inspector_rows(&[], &[]);
    assert!(rows.contains(&text("Crossfade", "10 ms, Equal Power")));
    assert!(!rows.iter().any(|r| r.label == "Fade In"));
    assert!(rows.contains(&text("Fade Out", "100 ms")));
    let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(
        labels[labels.len() - 4..],
        ["Region", "Gain", "Crossfade", "Fade Out"]
    );
}

#[test]
fn the_empty_message_and_the_frames_fallback() {
    assert_eq!(EMPTY_MESSAGE, "Select a track or a region.");
    assert_eq!(REGION_NAME_LABEL, "Region name");
    assert_eq!(fade_text(480, 0.), "480 frames");
}

// The Region name field.

/// Swift `document(name:)`: [`audio_fake`] with region 71 selected, named
/// `name`.
fn named(name: Option<&str>) -> (Arc<FakeSession>, DocumentModel) {
    let f = audio_fake();
    let mut r = EventRow::blank(71, 48_000, EventKindRow::AudioRegion);
    r.duration = 61_440;
    r.media = Some(5);
    r.frames = 48_000;
    r.region_name = name.map(str::to_owned);
    f.set_events(3, 30, vec![r]);
    let f = Arc::new(f);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    select(&mut m, &[71]);
    (f, m)
}

fn set_name(event: u64, name: Option<&str>) -> EditCommand {
    EditCommand::Audio {
        edit: AudioEdit::SetName {
            event,
            name: name.map(str::to_owned),
        },
    }
}

#[test]
fn region_name_shows_in_the_inspector() {
    let (_f, m) = named(Some("Take 3"));
    assert!(m.inspector_rows(&[], &[]).contains(&name_row("Take 3")));
    let (_f, plain) = named(None);
    assert!(plain.inspector_rows(&[], &[]).contains(&name_row("tone")));
}

#[test]
fn renaming_a_region_is_one_undo_step() {
    let (f, mut m) = named(None);
    assert!(m.rename_region(71, "Take 4"));
    assert_eq!(f.edits().last(), Some(&set_name(71, Some("Take 4"))));
    assert!(m.rename_region(71, ""));
    assert_eq!(f.edits().last(), Some(&set_name(71, None)));
}

#[test]
fn the_inspectors_name_field_commits_once() {
    let (f, mut m) = named(Some("Take 3"));
    let before = f.edits().len();
    assert_eq!(m.region_name_text(71), "Take 3");
    m.edit_region_name(71, "Take 3");
    m.commit_region_name();
    assert_eq!(f.edits().len(), before, "unchanged");
    m.edit_region_name(71, "  Lead  ");
    assert_eq!(m.region_name_text(71), "  Lead  ");
    assert_eq!(m.region_name_text(72), "", "a draft is its region's own");
    assert_eq!(f.edits().len(), before, "typing sends nothing");
    m.commit_region_name();
    assert_eq!(f.edits().len(), before + 1);
    assert_eq!(f.edits().last(), Some(&set_name(71, Some("Lead"))));
    m.commit_region_name();
    assert_eq!(f.edits().len(), before + 1, "committed once");
    m.edit_region_name(71, "");
    m.cancel_region_name();
    m.commit_region_name();
    assert_eq!(f.edits().len(), before + 1, "cancelled");
    m.edit_region_name(71, " ");
    m.commit_region_name();
    assert_eq!(
        f.edits().last(),
        Some(&set_name(71, None)),
        "cleared: the file's name shows"
    );
}

/// The track hid while the name was typed: the region is deselected by the
/// time the field hands its text over, and still goes by its old name.
#[test]
fn a_name_typed_while_the_track_hid_is_said() {
    let (f, mut m) = named(Some("Take 3"));
    assert!(m.edit(EditCommand::Lane {
        edit: vizdaw_ffi::LaneEdit::SetHidden {
            seq: 3,
            lanes: vec![30],
            hidden: true,
        },
    }));
    m.clear_selection();
    let track = m.hidden_lanes().next().unwrap().name.clone();
    m.edit_region_name(71, "Lead");
    m.commit_region_name();
    assert_eq!(f.edits().last(), Some(&set_name(71, Some("Lead"))));
    let said = format!(
        "Region \u{201C}Take 3\u{201D} on the hidden track {track} is now named \u{201C}Lead\u{201D}."
    );
    assert_eq!(m.status(), Some(said.as_str()));
}

#[test]
fn a_draft_commits_to_its_own_region_when_the_selection_changes() {
    let (f, mut m) = named(Some("Take 3"));
    m.edit_region_name(71, "Lead");
    select(&mut m, &[]);
    assert_eq!(m.region_name_text(71), "Lead", "still typed");
    m.region_selection_changed();
    assert_eq!(f.edits().last(), Some(&set_name(71, Some("Lead"))));
    assert_eq!(m.region_name_draft(), None);
    assert_eq!(m.region_name_text(71), "");
    // Typed back to its own name: nothing to send.
    select(&mut m, &[71]);
    let n = f.edits().len();
    m.edit_region_name(71, "Take 3x");
    m.edit_region_name(71, "Take 3");
    m.region_selection_changed();
    assert_eq!(f.edits().len(), n);
}

#[test]
fn a_draft_for_a_deleted_region_is_dropped() {
    let (f, mut m) = named(Some("Take 3"));
    m.edit_region_name(71, "Lead");
    assert_eq!(m.region_name_draft(), Some((71, "Lead")));
    f.set_events(3, 30, vec![]);
    let mut s = f.snap();
    s.version += 1;
    for r in &mut s.lane_revs {
        if (r.seq, r.lane) == (3, 30) {
            r.rev = s.version;
        }
    }
    f.bump(s);
    m.undo();
    let n = f.edits().len();
    m.region_selection_changed();
    assert_eq!(f.edits().len(), n);
    assert_eq!(m.region_name_draft(), None);
    assert!(m.alert.is_none());
}

// A MIDI region's name (slice midi-regions Task 12).

fn set_region_name(region: u64, name: Option<&str>) -> EditCommand {
    EditCommand::Region {
        edit: vizdaw_ffi::edit::RegionEdit::SetName {
            region,
            name: name.map(str::to_owned),
        },
    }
}

/// Song with MIDI regions 81 (named) and 82 on lane 30.
fn midi_regions() -> (Arc<FakeSession>, DocumentModel) {
    let f = audio_fake();
    let mut a = EventRow::blank(81, 0, EventKindRow::MidiRegion);
    a.duration = 61_440;
    a.region_name = Some("Verse".into());
    let mut b = EventRow::blank(82, 122_880, EventKindRow::MidiRegion);
    b.duration = 61_440;
    f.set_events(3, 30, vec![a, b]);
    let f = Arc::new(f);
    let m = DocumentModel::new(f.clone()).unwrap();
    (f, m)
}

#[test]
fn the_inspector_renames_a_midi_region() {
    let (f, mut m) = midi_regions();
    // No selection: no Region row. One MIDI region: its name, or "Region".
    assert!(
        !m.inspector_rows(&[], &[])
            .iter()
            .any(|r| r.kind == InspectorRowKind::RegionName)
    );
    select(&mut m, &[81]);
    assert!(m.inspector_rows(&[], &[]).contains(&name_row("Verse")));
    select(&mut m, &[82]);
    assert!(m.inspector_rows(&[], &[]).contains(&name_row("Region")));
    // Two selected: none.
    select(&mut m, &[81, 82]);
    assert!(
        !m.inspector_rows(&[], &[])
            .iter()
            .any(|r| r.kind == InspectorRowKind::RegionName)
    );
    select(&mut m, &[81]);
    assert_eq!(m.inspected_region(), Some((81, "Region".to_owned())));
    assert_eq!(m.region_name_text(81), "Verse");
    // Typing sends nothing; Return is one RegionEdit::SetName.
    let before = f.edits().len();
    m.edit_region_name(81, "  Lead ");
    assert_eq!(m.region_name_text(81), "  Lead ");
    assert_eq!(f.edits().len(), before);
    m.commit_region_name();
    assert_eq!(f.edits().len(), before + 1);
    assert_eq!(f.edits().last(), Some(&set_region_name(81, Some("Lead"))));
    // The same text again, and an unchanged name, send nothing.
    m.edit_region_name(81, "Verse");
    m.commit_region_name();
    assert_eq!(f.edits().len(), before + 1);
    // A blank clears it.
    assert!(m.rename_region(81, ""));
    assert_eq!(f.edits().last(), Some(&set_region_name(81, None)));
    // An audio region still renames through the audio edit.
    let (f, mut m) = named(None);
    assert!(m.rename_region(71, "Take 4"));
    assert_eq!(f.edits().last(), Some(&set_name(71, Some("Take 4"))));
}
