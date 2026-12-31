//! Tap tempo: counting one run of taps, and the tempo change it makes.

mod support;

use std::sync::Arc;

use core_control::ErrorCode;
use support::{FakeSession, demo_fake, four_four, lane_row};
use vizdaw_app::DocumentModel;
use vizdaw_app::commands::{enabled, perform_from_menu, run as run_command};
use vizdaw_app::tap_tempo::{TAPS_AVERAGED, TAPS_NEEDED, TapRun, Tapped};
use vizdaw_app::testing::audio_fake;
use vizdaw_app::transport_fields::{READOUT_ELSEWHERE, READOUT_GONE, READOUT_RECORDING};
use vizdaw_ffi::edit::{EditCommand, LaneInputRow, SequenceEdit};
use vizdaw_ffi::events::{SegmentShapeRow, TempoPointRow};

const MS: u64 = 1_000_000;

/// A run whose beat is `quarters_per_beat` long, tapped at these milliseconds.
/// Every tap after the first must count.
fn run_in(quarters_per_beat: f64, at_ms: &[u64]) -> TapRun {
    let mut run = TapRun::start(at_ms[0] * MS, quarters_per_beat);
    for &at in &at_ms[1..] {
        assert_eq!(run.tap(at * MS), Tapped::Counted, "tap at {at} ms");
    }
    run
}

/// One quarter per beat.
fn run(at_ms: &[u64]) -> TapRun {
    run_in(1.0, at_ms)
}

#[test]
fn the_speed_shows_from_the_second_tap() {
    assert_eq!(run(&[0]).bpm(), None);
    assert_eq!(run(&[0, 500]).bpm(), Some(120.0));
    // 60_000 / 623.33, to 0.1.
    assert_eq!(run(&[0, 623, 1247, 1870]).bpm(), Some(96.3));
}

#[test]
fn four_taps_are_needed_for_a_result() {
    assert_eq!(TAPS_NEEDED, 4);
    assert_eq!(run(&[0, 500, 1000]).result(), None);
    assert_eq!(run(&[0, 500, 1000, 1500]).result(), Some(120.0));
}

#[test]
fn only_the_last_eight_taps_are_averaged() {
    assert_eq!(TAPS_AVERAGED, 8);
    // Two slow taps, then eight at 500 ms.
    let run = run(&[0, 900, 1800, 2300, 2800, 3300, 3800, 4300, 4800, 5300]);
    assert_eq!(run.bpm(), Some(120.0));
    assert_eq!(run.count(), 10);
    // The oldest interval in the window is 600 ms: 7 beats in 3600 ms.
    let run = self::run(&[0, 900, 1800, 2400, 2900, 3400, 3900, 4400, 4900, 5400]);
    assert_eq!(run.bpm(), Some(116.7));
}

#[test]
fn one_tap_is_one_beat_of_the_meter() {
    // 6/8: eighths.
    assert_eq!(run_in(0.5, &[0, 250, 500, 750]).bpm(), Some(120.0));
    // 2/2: halves.
    assert_eq!(run_in(2.0, &[0, 1000, 2000, 3000]).bpm(), Some(120.0));
}

#[test]
fn exactly_two_seconds_still_counts() {
    assert_eq!(run(&[0, 2000, 4000, 6000]).result(), Some(30.0));
}

#[test]
fn two_seconds_is_the_most_a_run_waits() {
    assert_eq!(TapRun::start(0, 1.0).tap(2000 * MS + 1), Tapped::RunOver);
    // Two beats of 1.5 s are 3 s; the run ends at 2 s all the same.
    assert_eq!(run(&[0, 1500]).tap(3500 * MS + 1), Tapped::RunOver);
}

#[test]
fn a_bounce_is_one_tap() {
    let mut run = TapRun::start(0, 1.0);
    assert_eq!(run.tap(20 * MS), Tapped::Ignored);
    assert_eq!(run.tap(500 * MS), Tapped::Counted);
    assert_eq!(run.count(), 2);
    assert_eq!(run.bpm(), Some(120.0));
    // Under 40 ms is a bounce; 40 ms is a tap.
    assert_eq!(run.tap(540 * MS - 1), Tapped::Ignored);
    assert_eq!(run.tap(540 * MS), Tapped::Counted);
}

#[test]
fn a_tap_past_two_beats_is_a_new_run() {
    let run = run(&[0, 500, 1000, 1500]);
    assert_eq!(run.clone().tap(2500 * MS), Tapped::Counted);
    let mut late = run;
    assert_eq!(late.tap(2501 * MS), Tapped::RunOver);
    // That tap is not in the run.
    assert_eq!(late.count(), 4);
    assert_eq!(late.result(), Some(120.0));
}

#[test]
fn the_end_waits_for_a_late_message() {
    let run = run(&[0, 500, 1000, 1500]);
    assert!(!run.over(2550 * MS));
    assert!(run.over(2551 * MS));
    // A clock read before the last tap is not the end.
    assert!(!run.over(0));
    // A single tap waits the two seconds.
    let one = TapRun::start(0, 1.0);
    assert!(!one.over(2050 * MS));
    assert!(one.over(2050 * MS + 1));
}

#[test]
fn a_tap_timed_before_the_last_is_ignored() {
    let mut run = run(&[1000, 1500]);
    assert_eq!(run.tap(1200 * MS), Tapped::Ignored);
    assert_eq!(run.tap(1500 * MS), Tapped::Ignored, "at the same time");
    assert_eq!(run.count(), 2);
    assert_eq!(run.bpm(), Some(120.0));
}

// The run on a document.

const BAR: i64 = 61_440;
const BEAT: i64 = BAR / 4;
/// Where the taps' clock stands at 0 ms.
const START: u64 = 1_000 * MS;
const TAP: &str = "transport.tap_tempo";

fn point(tick: i64, bpm: f64) -> TempoPointRow {
    TempoPointRow {
        tick,
        bpm,
        shape: SegmentShapeRow::Hold,
    }
}

/// 92 BPM, and 100 from bar 17.
fn two_tempos() -> Vec<TempoPointRow> {
    vec![point(0, 92.), point(16 * BAR, 100.)]
}

/// `f`, its shown sequence 3 with `tempo`, the playhead at `at`.
fn song_on(
    f: FakeSession,
    tempo: Vec<TempoPointRow>,
    at: i64,
) -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(f);
    let mut info = four_four(3);
    info.tempo = tempo;
    f.set_info(3, info);
    f.set_transport(|t| t.tick = at);
    let m = DocumentModel::new(f.clone()).unwrap();
    m.poll_transport().unwrap();
    (f, m)
}

fn song(tempo: Vec<TempoPointRow>, at: i64) -> (Arc<FakeSession>, DocumentModel) {
    song_on(demo_fake(), tempo, at)
}

fn tap(m: &mut DocumentModel, at_ms: &[u64]) {
    for at in at_ms {
        m.tap_tempo(Some(START + at * MS));
    }
}

fn poll(m: &mut DocumentModel, at_ms: u64) {
    m.tap_poll(START + at_ms * MS);
}

/// Four taps at 96.2 BPM.
const FOUR: [u64; 4] = [0, 624, 1248, 1872];

/// [`FOUR`], and the run's end.
fn tap_four(m: &mut DocumentModel) {
    tap(m, &FOUR);
    poll(m, 4000);
}

/// The tempo maps sent, one for each undo step.
fn sent(f: &FakeSession) -> Vec<Vec<TempoPointRow>> {
    let tempo = |e| match e {
        EditCommand::Sequence {
            edit: SequenceEdit::SetTempo { tempo, .. },
        } => tempo,
        other => panic!("{other:?}"),
    };
    f.edits().into_iter().map(tempo).collect()
}

#[test]
fn four_taps_set_the_tempo_once() {
    let (f, mut m) = song(two_tempos(), 19 * BAR);
    assert!(!m.tapping());
    tap(&mut m, &FOUR);
    assert!(m.tapping());
    assert_eq!(m.status(), Some("Tap 4 of at least 4. Esc cancels."));
    // Two beats have not passed.
    poll(&mut m, 3100);
    assert!(m.tapping());
    assert!(sent(&f).is_empty(), "not before the end");
    poll(&mut m, 4000);
    assert!(!m.tapping());
    assert_eq!(sent(&f), [vec![point(0, 92.), point(16 * BAR, 96.2)]]);
    assert_eq!(
        m.status(),
        Some("Tempo from bar 17 set to 96.2 BPM. Undo puts 100 back.")
    );
    poll(&mut m, 5000);
    assert_eq!(sent(&f).len(), 1);
}

#[test]
fn the_place_is_the_first_taps() {
    let (f, mut m) = song(two_tempos(), 15 * BAR);
    tap(&mut m, &FOUR[..2]);
    f.set_transport(|t| t.tick = 17 * BAR);
    m.poll_transport().unwrap();
    tap(&mut m, &FOUR[2..]);
    poll(&mut m, 4000);
    assert_eq!(sent(&f), [vec![point(0, 96.2), point(16 * BAR, 100.)]]);
    assert_eq!(
        m.status(),
        Some("Tempo from bar 1 set to 96.2 BPM. Undo puts 92 back.")
    );
}

#[test]
fn a_songs_only_tempo_says_no_bar() {
    let (_, mut m) = song(vec![point(0, 92.)], 19 * BAR);
    tap_four(&mut m);
    assert_eq!(
        m.status(),
        Some("Tempo set to 96.2 BPM. Undo puts 92 back.")
    );
    // One inside a bar is named by its position.
    let inside = vec![point(0, 92.), point(16 * BAR + 2 * BEAT, 100.125)];
    let (_, mut m) = song(inside, 19 * BAR);
    tap_four(&mut m);
    assert_eq!(
        m.status(),
        Some("Tempo from 17.3.0 set to 96.2 BPM. Undo puts 100.125 back.")
    );
}

#[test]
fn the_tempo_that_is_there_changes_nothing() {
    let (f, mut m) = song(vec![point(0, 96.2)], 0);
    tap_four(&mut m);
    assert!(sent(&f).is_empty());
    assert_eq!(
        m.status(),
        Some("Tempo is already 96.2 BPM. Nothing was changed.")
    );
}

#[test]
fn on_a_curve_the_start_changes() {
    let mut curve = two_tempos();
    curve[0].shape = SegmentShapeRow::EaseIn { bend: 500 };
    let (f, mut m) = song(curve.clone(), 8 * BAR);
    tap_four(&mut m);
    curve[0].bpm = 96.2;
    assert_eq!(sent(&f), [curve]);
}

#[test]
fn a_tap_is_a_beat_of_the_meter_at_the_playhead() {
    let f = demo_fake();
    let mut info = four_four(3);
    let mut eighths = info.meter[0];
    (eighths.tick, eighths.num, eighths.den) = (4 * BAR, 6, 8);
    info.meter.push(eighths);
    f.set_info(3, info);
    f.set_transport(|t| t.tick = 5 * BAR);
    let mut m = DocumentModel::new(Arc::new(f)).unwrap();
    tap(&mut m, &[0, 250, 500, 750]);
    assert_eq!(m.tap_readout().as_deref(), Some("\u{2248} 120.0"));
}

#[test]
fn three_taps_change_nothing() {
    let (f, mut m) = song(two_tempos(), 0);
    tap(&mut m, &[0]);
    assert_eq!(m.status(), Some("Tap 1 of at least 4. Esc cancels."));
    assert_eq!(m.tap_readout(), None);
    tap(&mut m, &[624]);
    assert_eq!(m.tap_readout().as_deref(), Some("\u{2248} 96.2"));
    tap(&mut m, &[1248]);
    poll(&mut m, 4000);
    assert!(!m.tapping());
    assert_eq!(m.tap_readout(), None);
    assert!(sent(&f).is_empty());
    assert_eq!(
        m.status(),
        Some("Tap at least 4 times. Nothing was changed.")
    );
}

#[test]
fn a_speed_out_of_range_changes_nothing() {
    // 50 ms apart: 1200 BPM.
    let (f, mut m) = song(two_tempos(), 0);
    tap(&mut m, &[0, 50, 100, 150]);
    poll(&mut m, 4000);
    assert!(sent(&f).is_empty());
    assert!(!m.tapping());
    assert_eq!(m.status(), Some("Tempo must be 5 to 999 BPM."));
}

#[test]
fn cancelled_taps_change_nothing() {
    let (f, mut m) = song(two_tempos(), 0);
    tap(&mut m, &FOUR);
    assert!(m.cancel_taps());
    assert_eq!(m.status(), None);
    assert!(!m.tapping());
    poll(&mut m, 4000);
    assert!(sent(&f).is_empty());
    m.set_status(Some("Another".into()));
    assert!(!m.cancel_taps(), "no run");
    assert_eq!(m.status(), Some("Another"));
}

#[test]
fn a_sequence_with_audio_is_warned() {
    let (f, mut m) = song_on(audio_fake(), vec![point(0, 92.)], 0);
    tap_four(&mut m);
    assert_eq!(sent(&f).len(), 1);
    assert_eq!(
        m.status(),
        Some(
            "Tempo set to 96.2 BPM. Undo puts 92 back. \
             The audio here no longer fits the bars."
        )
    );
}

/// The song with a track that can record.
fn armed() -> FakeSession {
    let f = demo_fake();
    let mut l = lane_row(30, "Vocal", false);
    l.arm = true;
    l.input = Some(LaneInputRow::Audio {
        first: 0,
        stereo: true,
        return_of: None,
    });
    f.set_lanes(3, vec![l]);
    f
}

/// The first tap starts nothing, and `why` is told, however it is made.
fn refused(m: &mut DocumentModel, why: &str) {
    m.set_status(None);
    tap(m, &[0]);
    assert!(!m.tapping());
    assert_eq!(m.status(), Some(why));
    assert!(!enabled(TAP, m));
    m.set_status(None);
    let e = perform_from_menu(TAP, m).unwrap_err();
    assert_eq!((e.code, e.message.as_str()), (ErrorCode::Unavailable, why));
    assert_eq!(m.status(), Some(why));
    assert!(run_command(TAP, &[], m).is_err());
    assert!(!m.tapping());
}

#[test]
fn taps_are_refused_while_recording() {
    let (f, mut m) = song_on(armed(), two_tempos(), 0);
    assert!(enabled(TAP, &m));
    m.toggle_record().unwrap();
    refused(&mut m, READOUT_RECORDING);
    m.toggle_record().unwrap();
    f.set_transport(|t| t.counting_in = true);
    refused(&mut m, READOUT_RECORDING);
}

#[test]
fn taps_are_refused_while_another_sequence_plays() {
    let (f, mut m) = song(two_tempos(), 0);
    f.set_transport(|t| {
        t.playing = true;
        t.seq = Some(1);
    });
    refused(&mut m, READOUT_ELSEWHERE);
}

#[test]
fn the_command_taps_now() {
    let (_, mut m) = song(two_tempos(), 0);
    perform_from_menu(TAP, &mut m).unwrap();
    assert!(m.tapping());
    // The clock is the looper's: the run is over 2 s from now, not before.
    let now = vizdaw_app::looper::host_ns(std::time::Instant::now());
    m.tap_poll(now);
    assert!(m.tapping());
    m.tap_poll(now + 2_100 * MS);
    assert!(!m.tapping());
}

#[test]
fn a_late_tap_ends_one_run_and_starts_another() {
    let (f, mut m) = song(two_tempos(), 0);
    tap(&mut m, &[0, 500, 1000, 1500, 9000]);
    assert_eq!(sent(&f), [vec![point(0, 120.), point(16 * BAR, 100.)]]);
    assert!(m.tapping());
    assert_eq!(m.status(), Some("Tap 1 of at least 4. Esc cancels."));
}

#[test]
fn showing_another_sequence_drops_the_run() {
    let (f, mut m) = song(two_tempos(), 0);
    f.set_info(1, four_four(1));
    tap(&mut m, &FOUR);
    m.select(Some(1));
    poll(&mut m, 4000);
    assert!(!m.tapping());
    assert!(f.edits().is_empty(), "both unchanged");
    assert_eq!(m.status(), Some(READOUT_GONE));
}

#[test]
fn a_drag_or_recording_begun_mid_run_drops_it() {
    let (f, mut m) = song(two_tempos(), 0);
    tap(&mut m, &FOUR);
    assert!(m.begin_gesture("Move", vec![(3, 30)]));
    poll(&mut m, 4000);
    assert!(!m.tapping());
    assert_eq!(m.status(), Some("Finish the drag first."));
    m.cancel_gesture();
    poll(&mut m, 5000);
    assert!(f.edits().is_empty(), "it does not come back");

    let (f, mut m) = song_on(armed(), two_tempos(), 0);
    tap(&mut m, &FOUR);
    m.toggle_record().unwrap();
    poll(&mut m, 4000);
    assert!(!m.tapping());
    assert_eq!(m.status(), Some(READOUT_RECORDING));
    m.toggle_record().unwrap();
    poll(&mut m, 5000);
    assert!(f.edits().is_empty());
}

/// The demo on a real session, at 92 BPM, then `tempo` set in a step of
/// its own; the playhead is in bar 2.
fn real(tempo: Vec<TempoPointRow>) -> DocumentModel {
    let session = vizdaw_ffi::Session::new_demo().unwrap();
    let mut m = DocumentModel::new(session).unwrap();
    set_map(&mut m, vec![point(0, 92.)]);
    set_map(&mut m, tempo);
    m.move_to(BAR + BEAT).unwrap();
    m
}

fn set_map(m: &mut DocumentModel, tempo: Vec<TempoPointRow>) {
    let seq = m.selected_seq().unwrap();
    let edit = SequenceEdit::SetTempo { seq, tempo };
    assert!(m.edit(EditCommand::Sequence { edit }), "{:?}", m.status());
}

fn map(m: &DocumentModel) -> Vec<TempoPointRow> {
    let info = m.sequence_info(m.selected_seq().unwrap()).unwrap();
    info.tempo.clone()
}

/// The user's Undo and Redo: a key, the menu or a learned button.
fn press(m: &mut DocumentModel, id: &str) {
    perform_from_menu(id, m).unwrap();
}

#[test]
fn the_users_undo_drops_only_the_taps() {
    let mut m = real(vec![point(0, 100.)]);
    tap(&mut m, &FOUR);
    press(&mut m, "edit.undo");
    assert!(!m.tapping());
    assert_eq!(m.status(), None, "as Esc");
    assert_eq!(map(&m), [point(0, 100.)], "the edit before stays");
    poll(&mut m, 4000);
    assert_eq!(map(&m), [point(0, 100.)]);
    press(&mut m, "edit.undo");
    assert_eq!(map(&m), [point(0, 92.)]);
    press(&mut m, "edit.redo");
    assert_eq!(map(&m), [point(0, 100.)], "Redo still reaches it");
}

#[test]
fn undo_drops_taps_with_nothing_else_to_undo() {
    let (f, mut m) = song(two_tempos(), 0);
    assert!(!enabled("edit.undo", &m));
    tap(&mut m, &[0]);
    assert!(enabled("edit.undo", &m));
    press(&mut m, "edit.undo");
    assert!(!m.tapping());
    assert!(!f.calls().iter().any(|c| c == "undo"));
    assert!(!enabled("edit.undo", &m));
}

#[test]
fn redo_drops_the_taps_and_redoes() {
    let mut m = real(vec![point(0, 100.)]);
    press(&mut m, "edit.undo");
    tap(&mut m, &FOUR);
    press(&mut m, "edit.redo");
    assert!(!m.tapping());
    poll(&mut m, 4000);
    assert_eq!(map(&m), [point(0, 100.)]);
}

/// Co-Producer's and the control channel's.
#[test]
fn a_programs_undo_drops_the_taps_and_undoes() {
    let mut m = real(vec![point(0, 100.)]);
    tap(&mut m, &FOUR);
    run_command("edit.undo", &[], &mut m).unwrap();
    assert!(!m.tapping());
    poll(&mut m, 4000);
    assert_eq!(map(&m), [point(0, 92.)]);
    tap(&mut m, &FOUR.map(|t| t + 10_000));
    run_command("edit.redo", &[], &mut m).unwrap();
    assert!(!m.tapping());
    poll(&mut m, 14_000);
    assert_eq!(map(&m), [point(0, 100.)], "Redo still reaches it");
}

#[test]
fn a_tempo_set_mid_run_stays() {
    let mut m = real(vec![point(0, 100.)]);
    tap(&mut m, &FOUR);
    set_map(&mut m, vec![point(0, 130.)]);
    poll(&mut m, 4000);
    assert!(!m.tapping());
    assert_eq!(map(&m), [point(0, 130.)]);
    assert_eq!(
        m.status(),
        Some("The tempo changed while you tapped, so your taps were not used.")
    );
    // An edit elsewhere in the map does not matter; the taps are one step.
    let two = |bpm| vec![point(0, bpm), point(8 * BAR, 80.)];
    tap(&mut m, &FOUR.map(|t| t + 10_000));
    set_map(&mut m, two(130.));
    poll(&mut m, 14_000);
    assert_eq!(map(&m), two(96.2));
    press(&mut m, "edit.undo");
    assert_eq!(map(&m), two(130.));
}

#[test]
fn an_undo_that_removes_the_tempo_change_drops_it() {
    let two = vec![point(0, 92.), point(BAR, 100.)];
    let mut m = real(two.clone());
    tap(&mut m, &FOUR);
    run_command("edit.undo", &[], &mut m).unwrap();
    poll(&mut m, 4000);
    assert!(!m.tapping());
    assert_eq!(map(&m), [point(0, 92.)]);
    // So does an edit that removes it, at the end.
    press(&mut m, "edit.redo");
    assert_eq!(map(&m), two);
    tap(&mut m, &FOUR.map(|t| t + 10_000));
    set_map(&mut m, vec![point(0, 92.)]);
    poll(&mut m, 14_000);
    assert!(!m.tapping());
    assert_eq!(m.status(), Some(READOUT_GONE));
    assert_eq!(map(&m), [point(0, 92.)]);
}
