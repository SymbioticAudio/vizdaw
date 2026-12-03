//! The destination sheets' model (slice 10i Task 3; Swift
//! `M/SynthSheets.swift`, `T/SynthSheetsTests.swift`): Track Synth, New
//! MIDI Destination and Edit Destination, on `synth_fake()`. The GPUI hands
//! the MIDI ports in; nothing here reads them.

use std::sync::Arc;

use vizdaw_app::destination_sheets::*;
use vizdaw_app::testing::{FakeSession, lane_row, synth_fake};
use vizdaw_app::{DocSession, DocumentModel};
use vizdaw_ffi::VizError;
use vizdaw_ffi::edit::{EditCommand, LaneEdit};
use vizdaw_ffi::snapshot::LaneRow;
use vizdaw_ffi::synth::MeasureRow;

/// Fake Synth (7, 12 ms) is an external MIDI destination that Chords (31)
/// plays; Groove (30) plays none.
fn demo() -> (Arc<FakeSession>, DocumentModel) {
    let f = synth_fake();
    let mut chords = lane_row(31, "Chords", false);
    chords.midi_dest = Some(7);
    f.set_lanes(3, vec![lane_row(30, "Groove", false), chords]);
    let mut rows = f.destinations().unwrap();
    rows[1].return_latency_ms = 12.;
    f.set_destinations(rows);
    let f = Arc::new(f);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.select(Some(3));
    (f, m)
}

fn lane(m: &DocumentModel, id: u64) -> LaneRow {
    m.lanes().iter().find(|l| l.id == id).unwrap().clone()
}

fn measure_row(ms: f32) -> MeasureRow {
    MeasureRow {
        return_latency_ms: ms,
        onsets: 5,
        snapshot: vizdaw_app::testing::demo_fake().snapshot().unwrap(),
    }
}

/// `T/SynthSheetsTests.swift:33-60`.
#[test]
fn track_synth_sets_up_the_return_and_stays_open_for_measure() {
    let (f, mut m) = demo();
    let chords = lane(&m, 31);
    let rows = vizdaw_app::destination_commands::external_destinations(&m);
    assert_eq!(synth_of(&chords, &rows).unwrap().name, "Fake Synth");
    let mut d = begin_track_synth(&mut m, 3, &chords, false).unwrap();
    assert_eq!(
        (d.synth_name.as_str(), d.dest, d.channel, d.tracked),
        ("Fake Synth", 7, 1, false)
    );
    d.channel = 3;
    d.stereo = true;
    d.mute_after = true;
    let msg = commit_track_synth(&mut m, &mut d).unwrap();
    assert_eq!(
        f.track_synth_calls().last(),
        Some(&(3, 31, 2, true, false, true))
    );
    assert!(d.tracked, "the sheet stays for Measure");
    assert_eq!(msg, tracked_message("Fake Synth"));
    assert!(msg.starts_with("Fake Synth audio records the return"));
    assert!(commit_track_synth(&mut m, &mut d).is_ok());
    assert_eq!(f.track_synth_calls().len(), 1, "set up once");
    // A refusal keeps the sheet and says why.
    let mut d = begin_track_synth(&mut m, 3, &chords, false).unwrap();
    f.set_synth_error(Some(VizError::Busy {
        message: "Stop recording first.".into(),
    }));
    assert_eq!(
        commit_track_synth(&mut m, &mut d),
        Err("Stop recording first.".into())
    );
    assert!(!d.tracked);
}

/// `T/SynthSheetsTests.swift:62-71`.
#[test]
fn track_synth_needs_an_external_synth_and_no_channel() {
    let (_f, mut m) = demo();
    let groove = lane(&m, 30);
    assert!(begin_track_synth(&mut m, 3, &groove, false).is_none());
    assert_eq!(m.status(), Some(NEEDS_EXTERNAL));
    assert_eq!(
        NEEDS_EXTERNAL,
        "Track Synth needs a track that plays an external MIDI destination."
    );
    let chords = lane(&m, 31);
    assert!(begin_track_synth(&mut m, 3, &chords, true).is_none());
    assert_eq!(m.status(), Some(TRACK_SYNTH_ON_CHANNEL));
    assert!(begin_new_destination(&mut m, 3, &chords, vec![], true).is_none());
    assert_eq!(m.status(), Some(NEW_DESTINATION_ON_CHANNEL));
    m.set_status(None);
    assert!(begin_edit_destination(&mut m, 7, vec![], true).is_none());
    assert_eq!(m.status(), Some(EDIT_DESTINATION_ON_CHANNEL));
}

#[test]
fn the_strings_are_swifts() {
    assert_eq!(
        TRACK_SYNTH_ON_CHANNEL,
        "Track Synth opens a sheet: use lane.track_synth over the control channel."
    );
    assert_eq!(
        NEW_DESTINATION_ON_CHANNEL,
        "New MIDI Destination opens a sheet: use destination.add_midi over the control channel."
    );
    assert_eq!(
        EDIT_DESTINATION_ON_CHANNEL,
        "Use destination.edit_midi, destination.set_return_latency or destination.measure_return."
    );
    assert_eq!(NAME_NEEDED, "A destination's name is 1 to 255 characters.");
    assert_eq!(MEASURING, "Measuring\u{2026}");
    assert_eq!(
        PORT_AND_CHANNEL,
        "Choose a MIDI port and a channel from 1 to 16."
    );
    assert_eq!(LATENCY_RANGE, "The return latency is 0 to 500 ms.");
    assert_eq!(
        added_message("Sub 37"),
        "Added Sub 37; choose it in the track's destination menu."
    );
    assert_eq!(ms_text(12.), "12");
    assert_eq!(ms_text(12.5), "12.5");
    assert_eq!(ms_text(0.), "0");
    assert_eq!(ms_text(0.1), "0.1");
}

/// `T/SynthSheetsTests.swift:129-144`: the name counts as the core counts
/// it; an added destination that cannot be found again is said.
#[test]
fn new_destination_counts_and_reports_as_the_core_does() {
    let (f, mut m) = demo();
    let chords = lane(&m, 31);
    let mut d =
        begin_new_destination(&mut m, 3, &chords, vec!["Fake Synth".into()], false).unwrap();
    // 40 family emoji: 280 scalars; the core refuses more than 255.
    d.name = "\u{1F469}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}".repeat(40);
    assert!(!can_add(&d));
    d.name = "Sub 37".into();
    assert!(can_add(&d));
    f.set_call_error(
        "destinations",
        Some(VizError::Internal {
            message: "no list".into(),
        }),
    );
    commit_new_destination(&mut m, &d).unwrap();
    assert_eq!(f.added_destinations().len(), 1);
    assert_eq!(
        m.status(),
        Some("Added Sub 37; choose it in the track's destination menu.")
    );
}

/// `T/SynthSheetsTests.swift:146-177`.
#[test]
fn new_destination_adds_it_and_points_the_lane_at_it() {
    let (f, mut m) = demo();
    let chords = lane(&m, 31);
    let ports = vec!["Fake Synth".to_string(), "Second Port".to_string()];
    let mut d = begin_new_destination(&mut m, 3, &chords, ports.clone(), false).unwrap();
    assert_eq!(
        (d.name.as_str(), d.port.as_str(), d.channel, &d.ports),
        ("Fake Synth", "Fake Synth", 1, &ports)
    );
    d.name = "  ".into();
    assert!(!can_add(&d));
    d.name = "  Sub 37 ".into();
    d.port = "Second Port".into();
    d.channel = 2;
    assert!(can_add(&d));
    commit_new_destination(&mut m, &d).unwrap();
    assert_eq!(
        f.added_destinations().last(),
        Some(&("Sub 37".into(), "Second Port".into(), 1))
    );
    let new = f.destinations().unwrap().last().unwrap().id;
    assert_eq!(
        f.edits().last(),
        Some(&EditCommand::Lane {
            edit: LaneEdit::SetDest {
                seq: 3,
                lane: 31,
                dest: Some(new)
            }
        })
    );
    // No MIDI destination connected: nothing to add.
    let d = begin_new_destination(&mut m, 3, &chords, vec![], false).unwrap();
    assert_eq!((d.name.as_str(), d.port.as_str()), ("Synth", ""));
    assert!(!can_add(&d));
}

fn editor(m: &mut DocumentModel, ports: &[&str]) -> EditDestinationDraft {
    let ports = ports.iter().map(|p| p.to_string()).collect();
    begin_edit_destination(m, 7, ports, false).unwrap()
}

/// `T/SynthSheetsTests.swift:211-251`, without Measure's lines.
#[test]
fn the_destination_editor_commits_latency() {
    let (f, mut m) = demo();
    let mut d = editor(&mut m, &["Fake Synth"]);
    assert_eq!(
        (d.dest, d.name.as_str(), d.latency_text.as_str()),
        (7, "Fake Synth", "12")
    );
    for bad in ["abc", "-1", "501", "1\u{0}"] {
        d.latency_text = bad.into();
        assert_eq!(commit_edit(&mut m, &d), Err(LATENCY_RANGE.into()), "{bad}");
    }
    assert!(
        f.return_latencies().is_empty(),
        "no call for a refused value"
    );
    d.latency_text = "12.5".into();
    assert_eq!(commit_edit(&mut m, &d), Ok(()));
    assert!(
        f.edited_destinations().is_empty(),
        "name, port and channel did not change"
    );
    assert_eq!(f.return_latencies(), vec![(7, 12.5)]);
    // Only an external destination opens it.
    m.set_status(None);
    assert!(begin_edit_destination(&mut m, 5, vec![], false).is_none());
    assert_eq!(
        m.status(),
        None,
        "no status for a destination that is not external"
    );
}

/// `T/SynthSheetsTests.swift:252-`.
#[test]
fn the_destination_editor_edits_the_name_port_and_channel() {
    let (f, mut m) = demo();
    let mut d = editor(&mut m, &["Fake Synth", "Second Port"]);
    assert_eq!(
        (
            d.name.as_str(),
            d.title.as_str(),
            d.port.as_str(),
            d.channel
        ),
        ("Fake Synth", "Fake Synth", "Fake Synth", 1)
    );
    assert_eq!(d.port_choices(), vec!["Fake Synth", "Second Port"]);
    assert_eq!(d.port_title("Fake Synth"), "Fake Synth");
    d.name = "   ".into();
    assert_eq!(commit_edit(&mut m, &d), Err(NAME_NEEDED.into()));
    assert!(f.edited_destinations().is_empty() && f.return_latencies().is_empty());
    d.name = "  Synth Two ".into();
    d.port = "Second Port".into();
    d.channel = 10;
    d.latency_text = "20".into();
    assert_eq!(commit_edit(&mut m, &d), Ok(()));
    assert_eq!(
        f.edited_destinations().last(),
        Some(&(7, "Synth Two".into(), "Second Port".into(), 9))
    );
    assert_eq!(f.return_latencies().last(), Some(&(7, 20.)));
    let calls = f.calls();
    let at = |c: &str| calls.iter().position(|x| x.starts_with(c)).unwrap();
    assert!(
        at("edit_midi_destination") < at("set_return_latency"),
        "the edit, then the latency"
    );
    // An empty port or a channel out of range comes before the latency.
    d.port = String::new();
    d.latency_text = "x".into();
    assert_eq!(commit_edit(&mut m, &d), Err(PORT_AND_CHANNEL.into()));
    d.port = "Second Port".into();
    d.channel = 17;
    assert_eq!(commit_edit(&mut m, &d), Err(PORT_AND_CHANNEL.into()));
    d.channel = 10;
    assert_eq!(commit_edit(&mut m, &d), Err(LATENCY_RANGE.into()));
    // The core's refusal says why and skips the latency.
    d.name = "Synth Three".into();
    d.latency_text = "21".into();
    f.set_call_error(
        "edit_midi_destination",
        Some(VizError::Model {
            message: "no MIDI destination named \"Second Port\"".into(),
        }),
    );
    assert_eq!(
        commit_edit(&mut m, &d),
        Err("no MIDI destination named \"Second Port\"".into())
    );
    assert_eq!(f.return_latencies().len(), 1);
    f.set_call_error("edit_midi_destination", None);
    // A port no longer connected is kept as a choice, marked offline.
    let d = editor(&mut m, &["Fake Synth"]);
    assert_eq!((d.port.as_str(), d.channel), ("Second Port", 10));
    assert_eq!(d.port_choices(), vec!["Fake Synth", "Second Port"]);
    assert_eq!(d.port_title("Second Port"), "Second Port (offline)");
}

/// A destination an older build saved by its port's short name: the port
/// is connected, so it shows by its full name, not as offline, and Done
/// changes nothing.
#[test]
fn the_destination_editor_knows_a_short_named_port() {
    let (f, mut m) = demo();
    let mut d = editor(&mut m, &["Box A Fake Synth", "Second Port"]);
    d.current_full = Some("Box A Fake Synth".into());
    assert_eq!(d.port, "Fake Synth");
    let titles: Vec<String> = d.port_choices().iter().map(|p| d.port_title(p)).collect();
    assert_eq!(titles, ["Box A Fake Synth", "Second Port"]);
    assert_eq!(d.port_choices(), ["Fake Synth", "Second Port"]);
    assert_eq!(commit_edit(&mut m, &d), Ok(()));
    assert!(f.edited_destinations().is_empty(), "no step for opening it");
}

/// Review Focus 3: Done commits against the destination as it is now.
#[test]
fn the_editor_commits_against_the_destination_now() {
    let (f, mut m) = demo();
    let mut d = editor(&mut m, &["Fake Synth"]);
    let mut rows = f.destinations().unwrap();
    rows[1].name = "Renamed".into();
    rows[1].return_latency_ms = 30.;
    f.set_destinations(rows.clone());
    // The draft's name differs from the row's now: one edit, with it.
    assert_eq!(commit_edit(&mut m, &d), Ok(()));
    assert_eq!(
        f.edited_destinations(),
        vec![(7, "Fake Synth".into(), "Fake Synth".into(), 0)]
    );
    // The latency text still says 12, the old one; the latency now is 30.
    assert_eq!(f.return_latencies(), vec![(7, 12.)]);
    // Only the latency text equal to the old 12, the name now matching.
    let mut rows = f.destinations().unwrap();
    rows[1].return_latency_ms = 30.;
    f.set_destinations(rows);
    d.name = "Fake Synth".into();
    assert_eq!(commit_edit(&mut m, &d), Ok(()));
    assert_eq!(f.edited_destinations().len(), 1, "the name did not change");
    assert_eq!(f.return_latencies(), vec![(7, 12.), (7, 12.)]);
    // The destination is gone: the core refuses, and no latency is sent.
    let rows = f
        .destinations()
        .unwrap()
        .into_iter()
        .filter(|r| r.id != 7)
        .collect();
    f.set_destinations(rows);
    f.set_call_error(
        "edit_midi_destination",
        Some(VizError::Model {
            message: "no destination 7".into(),
        }),
    );
    assert_eq!(commit_edit(&mut m, &d), Err("no destination 7".into()));
    assert_eq!(f.return_latencies().len(), 2);
}

/// Review Focus 3: a Measure fills only its own editor.
#[test]
fn a_measure_fills_only_its_own_editor() {
    let (_f, mut m) = demo();
    let mut d = editor(&mut m, &[]);
    let r = Ok(measure_row(14.5));
    let msg = measured(Some(&mut d), 9, &r);
    assert_eq!(d.latency_text, "12");
    assert_eq!(msg, "Return latency 14.5 ms (5 of 5 notes heard).");
    measured(Some(&mut d), 7, &r);
    assert_eq!(d.latency_text, "14.5");
    // A failure says the core's words and leaves the field.
    let e = Err(VizError::Model {
        message: "No signal on the synth's return input".into(),
    });
    d.latency_text = "3".into();
    assert_eq!(
        measured(Some(&mut d), 7, &e),
        "No signal on the synth's return input"
    );
    assert_eq!(d.latency_text, "3");
    assert_eq!(
        measured(None, 7, &r),
        "Return latency 14.5 ms (5 of 5 notes heard)."
    );
}

#[test]
fn the_track_synth_channel_follows_stereo() {
    let (_f, mut m) = demo();
    let chords = lane(&m, 31);
    let mut d = begin_track_synth(&mut m, 3, &chords, false).unwrap();
    assert_eq!(d.max_channel, 256, "no device: 256");
    d.max_channel = 8;
    assert_eq!(channel_range(&d), 1..=8);
    d.stereo = true;
    assert_eq!(channel_range(&d), 1..=7);
    d.channel = 3;
    assert_eq!(channel_text(&d), "In 3+4");
    d.stereo = false;
    assert_eq!(channel_text(&d), "In 3");
    d.max_channel = 1;
    d.stereo = true;
    assert_eq!(channel_range(&d), 1..=1);
}

#[test]
fn begin_reads_the_session_once() {
    let (f, mut m) = demo();
    let chords = lane(&m, 31);
    let before = f.destination_reads();
    begin_track_synth(&mut m, 3, &chords, false).unwrap();
    assert_eq!(f.destination_reads(), before + 1);
    begin_edit_destination(&mut m, 7, vec![], false).unwrap();
    assert_eq!(f.destination_reads(), before + 2);
}
