mod support;

use std::sync::Arc;
use std::time::Duration;

use support::{FakeSession, demo_fake};
use vizdaw_app::transport::{Clock, PollResult, ReadoutTexts, TransportModel, TransportReadouts};
use vizdaw_app::{DocumentModel, DocumentStore};
use vizdaw_ffi::VizError;
use vizdaw_ffi::events::MeterEntryRow;
use vizdaw_ffi::snapshot::TransportState;

fn store() -> DocumentStore {
    DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(|| Ok(Arc::new(demo_fake()))),
        Box::new(|_| Ok(Arc::new(demo_fake()))),
    )
}

fn setup(f: &Arc<FakeSession>) -> (DocumentModel, TransportModel) {
    let doc = DocumentModel::new(f.clone()).unwrap();
    let t = TransportModel::new(&doc).unwrap();
    (doc, t)
}

#[test]
fn no_device_on_play_becomes_an_alert_and_stays_stopped() {
    let f = Arc::new(demo_fake());
    f.set_play_error(Some(VizError::NoDevice {
        message: "no audio output device".into(),
    }));
    let (doc, mut t) = setup(&f);
    let mut s = store();
    t.play_stop(&doc, &mut s);
    let alert = s.alert().unwrap();
    assert_eq!(alert.title, "Play Failed");
    assert_eq!(alert.message, "No audio output: no audio output device");
    assert!(!t.is_playing());
}

#[test]
fn play_without_audio_says_why() {
    let why = "PipeWire is not running. VizDAW's live audio on Linux needs it. \
               VIZDAW_AUDIO=offline starts VizDAW without an audio device.";
    let f = Arc::new(demo_fake());
    f.set_play_error(Some(VizError::NoDevice {
        message: why.into(),
    }));
    let (doc, mut t) = setup(&f);
    let mut s = store();
    t.play_stop(&doc, &mut s);
    let alert = s.alert().unwrap();
    assert_eq!(alert.message, format!("No audio output: {why}"));
    assert!(!t.is_playing());
}

#[test]
fn play_stop_toggles_and_poll_interval_follows() {
    let f = Arc::new(demo_fake());
    let (doc, mut t) = setup(&f);
    let mut s = store();
    assert_eq!(t.poll_interval(), Duration::from_millis(250));
    t.play_stop(&doc, &mut s);
    assert!(t.is_playing());
    assert_eq!(t.state().seq, Some(3));
    assert_eq!(t.poll_interval(), Duration::from_millis(33));
    t.play_stop(&doc, &mut s);
    assert!(!t.is_playing());
    assert!(s.alert().is_none());
}

#[test]
fn failing_polls_raise_one_alert() {
    let f = Arc::new(demo_fake());
    let (_doc, mut t) = setup(&f);
    let mut s = store();
    f.set_transport_error(Some(VizError::Internal {
        message: "boom".into(),
    }));
    assert_eq!(t.poll(&mut s), PollResult::Failed);
    let first = s.alert().unwrap().clone();
    t.poll(&mut s);
    assert_eq!(s.alert().unwrap().id, first.id);
    assert_eq!(first.message, "Internal error: boom");
    // Nothing queued behind it.
    s.take_alert();
    assert!(s.take_alert().is_none());
}

#[test]
fn a_busy_poll_keeps_the_last_transport_without_an_alert() {
    let f = Arc::new(demo_fake());
    f.set_transport(|t| {
        t.playing = true;
        t.tick = 480;
    });
    let (_doc, mut t) = setup(&f);
    let mut s = store();
    f.set_transport_error(Some(VizError::Busy {
        message: "plugin host is busy".into(),
    }));
    f.set_transport(|t| t.tick = 960);
    assert_eq!(t.poll(&mut s), PollResult::Busy);
    t.poll(&mut s);
    assert!(s.alert().is_none());
    assert_eq!(t.state().tick, 480);
    assert!(t.is_playing());
    f.set_transport_error(None);
    assert_eq!(t.poll(&mut s), PollResult::Updated);
    assert_eq!(t.state().tick, 960);
    assert!(s.alert().is_none());
}

#[test]
fn a_document_opened_while_busy_starts_stopped() {
    let f = Arc::new(demo_fake());
    f.set_transport_error(Some(VizError::Busy {
        message: "plugin host is busy".into(),
    }));
    let (_doc, mut t) = setup(&f);
    let mut s = store();
    assert!(s.alert().is_none());
    assert!(!t.is_playing());
    assert_eq!(t.state().tick, 0);
    f.set_transport_error(None);
    f.set_transport(|t| t.tick = 240);
    t.poll(&mut s);
    assert_eq!(t.state().tick, 240);
}

#[test]
fn stop_and_return_goes_back_to_where_playing_started() {
    let f = Arc::new(demo_fake());
    f.set_transport(|t| t.tick = 480);
    let (mut doc, mut t) = setup(&f);
    let mut s = store();
    // The Song is empty (length 0): the engine restarts at bar 1.
    t.play_stop(&doc, &mut s);
    assert_eq!(t.play_start(), Some(0));
    t.play_stop(&doc, &mut s);
    // Give the Song a length; playing then starts where the transport is.
    let mut next = f.snap();
    next.sequences[2].length_ticks = 1920;
    f.bump(next);
    doc.undo();
    f.set_transport(|t| t.tick = 480);
    t.poll(&mut s);
    t.play_stop(&doc, &mut s);
    assert_eq!(t.play_start(), Some(480));
    t.stop_and_return(&mut s).unwrap();
    assert!(!t.is_playing());
    assert!(f.calls().contains(&"locate(480)".to_string()));
    assert_eq!(t.state().tick, 480);
}

fn state(bbu: &str, seconds: f64, tps: f64, tick: i64) -> TransportState {
    let f = demo_fake();
    f.set_transport(|t| {
        t.position_bbu = bbu.into();
        t.seconds = seconds;
        t.ticks_per_second = tps;
        t.tick = tick;
    });
    use vizdaw_app::DocSession;
    f.transport().unwrap()
}

fn st(tick: i64) -> TransportState {
    state("12.3.480", 22.875, 30_720.0, tick)
}

fn meter(entries: &[(i64, u8, u8)]) -> Vec<MeterEntryRow> {
    entries
        .iter()
        .map(|&(tick, num, den)| MeterEntryRow {
            tick,
            num,
            den,
            sharps: 0,
            minor: false,
        })
        .collect()
}

#[test]
fn the_readouts_read_the_position_time_tempo_and_meter() {
    let m = meter(&[(0, 4, 4)]);
    assert_eq!(
        TransportReadouts::texts(&st(0), Some(&m)),
        ReadoutTexts {
            bar: "12.3.480".into(),
            time: "0:22.875".into(),
            tempo: "120.00".into(),
            signature: "4/4".into()
        }
    );
    let slower = state("12.3.480", 22.875, 23_040.0, 0);
    assert_eq!(TransportReadouts::texts(&slower, Some(&m)).tempo, "90.00");
    use vizdaw_app::transport::ReadoutBox;
    assert_eq!(
        ReadoutBox::ALL.map(|b| b.title()),
        ["Bar", "Time", "Tempo", "Sig"]
    );
    assert_eq!(
        ReadoutBox::ALL.map(|b| b.accessibility_label()),
        [
            "Bar Readout",
            "Time Readout",
            "Tempo Readout",
            "Signature Readout"
        ]
    );
}

#[test]
fn the_signature_follows_the_meter_map() {
    let m = meter(&[(0, 4, 4), (122_880, 7, 8)]);
    let sig =
        |tick: i64, m: Option<&[MeterEntryRow]>| TransportReadouts::texts(&st(tick), m).signature;
    assert_eq!(sig(122_879, Some(&m)), "4/4");
    assert_eq!(sig(122_880, Some(&m)), "7/8");
    assert_eq!(sig(-1, Some(&m)), "4/4", "the pickup");
    assert_eq!(sig(0, None), "\u{2013}");
}

#[test]
fn hostile_transport_values_read_as_dashes() {
    let tempo = TransportReadouts::tempo_text;
    let dash = "\u{2013}";
    for bad in [0.0, -5.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(tempo(bad), dash, "{bad}");
    }
    assert_eq!(tempo(256_000.0), dash, "1000 BPM");
    assert_eq!(tempo(1e12), dash);
    assert_eq!(tempo(999.99 * 256.0), "999.99");
    assert_eq!(tempo(999.996 * 256.0), dash, "rounds to 1000.00");
    assert_eq!(
        TransportReadouts::texts(&state("1.1.0", f64::NAN, 30_720.0, 0), None).time,
        "--:--.---"
    );
    assert_eq!(
        TransportReadouts::texts(&state("", 0.0, 30_720.0, 0), None).bar,
        "-.-.-"
    );
    let four = meter(&[(0, 4, 4)]);
    for tick in [i64::MIN, i64::MAX] {
        assert_eq!(
            TransportReadouts::texts(&st(tick), Some(&four)).signature,
            "4/4"
        );
    }
    assert_eq!(TransportReadouts::TICK_LIMIT, 1 << 50);
    assert_eq!(TransportReadouts::WIDEST.signature, "255/128");
}

#[test]
fn time_formats_pickups_and_huge_values() {
    use vizdaw_app::transport::format_time;
    assert_eq!(format_time(22.875), "0:22.875");
    assert_eq!(format_time(-0.5), "-0:00.500");
    assert_eq!(format_time(-0.0001), "0:00.000");
    assert_eq!(format_time(75.0), "1:15.000");
    assert!(format_time(f64::MAX).starts_with(char::is_numeric));
}

// The playhead clock (Swift: TransportClockTests).

use std::time::Instant;

const TPS: f64 = 30_720.0;

fn ms(t0: Instant, ms: u64) -> Instant {
    t0 + Duration::from_millis(ms)
}

fn ticks(base: i64, seconds: f64) -> i64 {
    (base as f64 + seconds * TPS).round() as i64
}

#[test]
fn no_sample_is_tick_zero() {
    assert_eq!(Clock::new().tick_at(Instant::now()), 0);
}

#[test]
fn the_clock_extrapolates_between_polls() {
    let t0 = Instant::now();
    let mut c = Clock::new();
    c.sample(1_000, true, Some(1), TPS, t0);
    assert_eq!(c.tick_at(ms(t0, 10)), ticks(1_000, 0.01));
}

#[test]
fn the_clock_never_runs_more_than_one_poll_past_the_sample() {
    let t0 = Instant::now();
    let mut c = Clock::new();
    c.sample(1_000, true, Some(1), TPS, t0);
    assert_eq!(c.tick_at(ms(t0, 1_000)), ticks(1_000, 0.033));
}

#[test]
fn the_clock_holds_instead_of_twitching_back() {
    let t0 = Instant::now();
    let mut c = Clock::new();
    c.sample(1_000, true, Some(1), TPS, t0);
    let ahead = c.tick_at(ms(t0, 30));
    // The next poll reads slightly less than was drawn: hold.
    c.sample(1_900, true, Some(1), TPS, ms(t0, 30));
    assert_eq!(c.tick_at(ms(t0, 30)), ahead);
    assert_eq!(c.tick_at(ms(t0, 40)), ticks(1_900, 0.01));
}

#[test]
fn the_clock_snaps_back_on_a_locate_or_a_loop_wrap() {
    let t0 = Instant::now();
    let mut c = Clock::new();
    c.sample(100_000, true, Some(1), TPS, t0);
    let _ = c.tick_at(ms(t0, 20));
    c.sample(0, true, Some(1), TPS, ms(t0, 33));
    assert_eq!(c.tick_at(ms(t0, 33)), 0);
}

#[test]
fn stop_and_sequence_changes_snap() {
    let t0 = Instant::now();
    let mut c = Clock::new();
    c.sample(9_000, true, Some(1), TPS, t0);
    let _ = c.tick_at(ms(t0, 30));
    c.sample(8_000, false, Some(1), TPS, ms(t0, 33));
    assert_eq!(c.tick_at(ms(t0, 900)), 8_000);
    c.sample(9_000, true, Some(1), TPS, t0);
    let _ = c.tick_at(ms(t0, 30));
    c.sample(8_990, true, Some(2), TPS, ms(t0, 33));
    assert_eq!(c.tick_at(ms(t0, 33)), 8_990);
}

#[test]
fn every_poll_feeds_the_clock() {
    let f = Arc::new(demo_fake());
    let (_doc, mut t) = setup(&f);
    let mut s = store();
    assert!(t.clock().last().is_none());
    f.set_transport(|t| {
        t.playing = true;
        t.tick = 5_000;
    });
    t.poll(&mut s);
    let last = t.clock().last().unwrap();
    assert_eq!((last.tick, last.playing, last.seq), (5_000, true, None));
}

#[test]
fn the_readout_reads_tempo_and_meter_from_the_sequence_info() {
    use vizdaw_app::DocSession;
    let f = Arc::new(demo_fake());
    let m = meter(&[(0, 4, 4), (122_880, 7, 8)]);
    let mut info = f.sequence_info(3).unwrap();
    info.meter = m;
    f.set_info(3, info);
    f.set_transport(|t| {
        t.tick = 122_880;
        t.ticks_per_second = 23_040.0;
    });
    let before = f.info_reads();
    let (doc, t) = setup(&f);
    let r = t.readout_of(&doc);
    assert_eq!(r.texts.tempo, "90.00");
    assert_eq!(r.texts.signature, "7/8");
    // The info is read once per snapshot version.
    t.readout_of(&doc);
    assert_eq!(f.info_reads(), before + 1);
    // No sequence, no info: a dash.
    let empty = Arc::new(FakeSession::new(vec![]));
    let (doc, t) = setup(&empty);
    assert_eq!(t.readout_of(&doc).texts.signature, "\u{2013}");
}

/// Stopped, the Tempo and Sig readouts are the shown sequence's at the
/// playhead, also before anything played (the core then knows no sequence
/// and says 120) and when another one played last: they show what a
/// double-click on them edits. Rolling, they are the played one's.
#[test]
fn the_stopped_readouts_are_the_shown_sequences() {
    use vizdaw_ffi::events::TempoPointRow;
    let f = Arc::new(demo_fake());
    let mut info = support::four_four(3);
    let point = |bars: i64, bpm, ramp| TempoPointRow {
        tick: bars * 61_440,
        bpm,
        shape: if ramp {
            vizdaw_ffi::events::SegmentShapeRow::Straight
        } else {
            vizdaw_ffi::events::SegmentShapeRow::Hold
        },
    };
    info.tempo = vec![
        point(0, 98.5, false),
        point(4, 100., true),
        point(8, 140., false),
    ];
    info.meter[0].num = 3;
    f.set_info(3, info);
    let shown = |tick: i64, seq: Option<u64>, playing: bool| {
        f.set_transport(|t| {
            t.tick = tick;
            t.seq = seq;
            t.playing = playing;
        });
        let (doc, t) = setup(&f);
        assert_eq!(doc.selected_seq(), Some(3));
        let r = t.readout_of(&doc).texts;
        (r.tempo, r.signature)
    };
    let text = |tempo: &str, sig: &str| (tempo.to_owned(), sig.to_owned());
    assert_eq!(shown(0, None, false), text("98.50", "3/4"));
    assert_eq!(shown(-5, None, false), text("98.50", "3/4"));
    assert_eq!(
        shown(6 * 61_440, Some(1), false),
        text("120.00", "3/4"),
        "up the ramp"
    );
    assert_eq!(shown(9 * 61_440, Some(1), false), text("140.00", "3/4"));
    let (tempo, sig) = shown(0, Some(1), true);
    assert_eq!(tempo, "120.00", "what plays, as the core says");
    assert_ne!(sig, "3/4");
}

/// Stopped, all four readouts are of one place in the shown sequence, by
/// the core's own rules: Bar and Time too when another sequence played
/// last, the Tempo at the playhead itself (not the mean of the beat after
/// it) and along an eased curve.
#[test]
fn the_stopped_readouts_agree_on_the_shown_sequence() {
    use vizdaw_ffi::edit::{EditCommand, SequenceEdit};
    use vizdaw_ffi::events::{SegmentShapeRow, TempoPointRow};
    const BAR: i64 = 61_440;
    let session = vizdaw_ffi::Session::new_demo().unwrap();
    let mut real = DocumentModel::new(session.clone()).unwrap();
    let seq = real.selected_seq().unwrap();
    let point = |tick, bpm, shape| TempoPointRow { tick, bpm, shape };
    let tempo = vec![
        point(0, 60., SegmentShapeRow::Hold),
        point(BAR, 100., SegmentShapeRow::EaseIn { bend: 800 }),
        point(3 * BAR, 200., SegmentShapeRow::Hold),
    ];
    let edit = SequenceEdit::SetTempo { seq, tempo };
    assert!(real.edit(EditCommand::Sequence { edit }));
    let mut meter = real.sequence_info(seq).unwrap().meter.clone();
    meter[0].num = 3;
    let edit = SequenceEdit::SetMeter { seq, meter };
    assert!(real.edit(EditCommand::Sequence { edit }));
    // Those maps on the shown sequence, 3, of a transport that says what
    // the sequence that played last (or the beat ahead) gives.
    let f = Arc::new(demo_fake());
    let mut info = real.sequence_info(seq).unwrap().clone();
    info.id = 3;
    f.set_info(3, info);
    let at = |tick: i64, last: u64| {
        f.set_transport(|t| {
            t.tick = tick;
            t.seq = Some(last);
            t.position_bbu = "9.9.9".into();
            t.seconds = 99.;
            t.ticks_per_second = 23_040.;
        });
        let (doc, t) = setup(&f);
        assert_eq!(doc.selected_seq(), Some(3));
        t.readout_of(&doc).texts
    };
    // Just before the change to 100, whichever sequence played last.
    for last in [3, 1] {
        let r = at(BAR - 960, last);
        assert_eq!(r.tempo, "60.00", "{last}");
        assert_eq!(r.signature, "3/4", "{last}");
        assert_eq!(r.bar, "2.1.900", "{last}: bars of three beats");
        assert_eq!(r.time, "0:03.938", "{last}: a beat a second");
    }
    // Halfway along the curve it is well under the straight line's 150.
    let r = at(2 * BAR, 1);
    let bpm: f64 = r.tempo.parse().unwrap();
    assert!(bpm > 100. && bpm < 140., "{bpm}");
    let secs = session.seconds_at(seq, vec![2 * BAR]).unwrap()[0];
    assert_eq!(r.time, vizdaw_app::transport::format_time(secs));
}

#[test]
fn the_key_and_channel_paths_play_the_same_sequence() {
    let f = Arc::new(demo_fake());
    let (mut doc, mut t) = setup(&f);
    doc.select(Some(1));
    let mut s = store();
    t.play_stop(&doc, &mut s);
    assert_eq!(
        t.state().seq,
        Some(1),
        "the shown sequence, not the first top-level"
    );
    let start = t.play_start();
    t.play_stop(&doc, &mut s);
    vizdaw_app::commands::run("transport.play_stop", &[], &mut doc).unwrap();
    assert_eq!(doc.play_start(), start);
    assert_eq!(t.play_start(), start);
    let plays: Vec<String> = f
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("play("))
        .collect();
    assert_eq!(plays, vec!["play(1)", "play(1)"]);
}

/// Swift `TransportReadouts.look`: a tile theme's readouts are accent
/// tiles; the others are lit boxes edged in the separator, at its alpha.
#[test]
fn the_readout_look_is_swifts() {
    use vizdaw_app::theme::{Color, theme};
    use vizdaw_app::transport::ReadoutLook;
    let flat = ReadoutLook::of(theme("flat").unwrap());
    assert_eq!(
        (flat.fill, flat.value, flat.label, flat.edge),
        (0x2F5FC4, 0xFFFFFF, 0xFFFFFF, None)
    );
    assert_eq!(flat.radius, 0.);
    let console = ReadoutLook::of(theme("console").unwrap());
    assert_eq!((console.fill, console.value), (0x07090B, 0xFFC24A));
    // `readout.text` at 0.72 over `readout.background`.
    assert_eq!(console.label, 0xBA8E38);
    let separator = Color {
        rgb: 0x000000,
        alpha: 0xB3,
    };
    assert_eq!(console.edge, Some(separator));
    assert_eq!(console.radius, 6.);
}
