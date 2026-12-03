//! MIDI ports that share a short name, at Record (an older build saved
//! short names). Fake sources only: no CoreMIDI client is created.

mod common;

use core_engine::fixtures::{Builder, Q};
use core_engine::offline::FakeInput;
use core_model::command::{Command, LaneCmd};
use core_model::ids::{LaneId, SeqId};
use core_model::lane::{InputChannels, LaneInput};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vizdaw_ffi::host::{
    debug_connect_midi_sources, debug_midi_from_source, debug_pretend_live_midi, drain_offline_log,
    force_offline, reset_host, set_fake_input, set_fake_midi_sources,
};
use vizdaw_ffi::surfaces::{
    SurfaceKindRow, debug_advance, debug_reset, surface_add, surface_remove,
};
use vizdaw_ffi::{EventKindRow, RecordSpecRow, Session, VizError};

static SERIAL: Mutex<()> = Mutex::new(());

/// One test at a time; nothing faked outlives it.
struct Serial {
    _g: MutexGuard<'static, ()>,
    dir: tempfile::TempDir,
}

impl Drop for Serial {
    fn drop(&mut self) {
        debug_pretend_live_midi(false);
        set_fake_midi_sources(None);
        debug_reset();
    }
}

fn serial(sources: &[(&str, &str)]) -> Serial {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    force_offline();
    set_fake_input(Some(FakeInput::Signals));
    reset_host();
    debug_reset();
    set_fake_midi_sources(Some(sources));
    debug_connect_midi_sources();
    debug_pretend_live_midi(true);
    Serial {
        _g: g,
        dir: tempfile::tempdir().unwrap(),
    }
}

/// Two keyboards whose ports are both named "MIDI".
const TWO: [(&str, &str); 2] = [("Big Keys MIDI", "MIDI"), ("Small Keys MIDI", "MIDI")];

/// A song with an armed track for each of `inputs`, named and heard on
/// that port (`None`: every one) through the synth, and an armed audio
/// track when `mic`.
fn song(
    g: &Serial,
    inputs: &[(&str, Option<&str>)],
    mic: bool,
) -> (Arc<Session>, SeqId, Vec<LaneId>) {
    let mut b = Builder::new();
    let synth = b.dest("Synth", "builtin:synth", 0).unwrap();
    let mut seq = None;
    let mut lanes = Vec::new();
    for (name, _) in inputs {
        match seq {
            None => {
                let (s, l) = b.sequence("S", name, Some(synth)).unwrap();
                seq = Some(s);
                lanes.push(l);
            }
            Some(s) => lanes.push(b.lane(s, name, Some(synth)).unwrap()),
        }
    }
    let seq = seq.unwrap();
    let midi = |port: &Option<&str>| LaneInput::Midi {
        port: port.map(Into::into),
        channel: None,
    };
    let mut armed: Vec<(LaneId, LaneInput)> = lanes
        .iter()
        .zip(inputs)
        .map(|(l, (_, port))| (*l, midi(port)))
        .collect();
    if mic {
        let input = LaneInput::Audio {
            channels: InputChannels::Mono(0),
            return_of: None,
        };
        armed.push((b.lane(seq, "Mic", None).unwrap(), input));
    }
    for (lane, input) in armed {
        b.run(Command::Lane(LaneCmd::SetInput {
            seq,
            lane,
            input: Some(input),
        }))
        .unwrap();
        b.run(Command::Lane(LaneCmd::SetFlags {
            seq,
            lane,
            mute: None,
            solo: None,
            arm: Some(true),
        }))
        .unwrap();
    }
    let s = Session::from_document(b.finish()).unwrap();
    s.debug_set_trash_dir(Some(g.dir.path().join("Trash").display().to_string()));
    (s, seq, lanes)
}

fn spec() -> RecordSpecRow {
    RecordSpecRow {
        replace: true,
        punch: None,
        looped: false,
        count_in_bars: 0,
        pre_roll_bars: 0,
        passes_as_takes: true,
    }
}

fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let until = Instant::now() + common::wait_limit();
    while !ok() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Waits until the pass rolled another beat.
fn a_beat(s: &Session) {
    let at = s.transport().unwrap().tick;
    wait_until("a beat", || s.transport().unwrap().tick >= at + Q);
}

/// A note of `pitch` from source `port`, held for a beat.
fn note(s: &Session, port: &str, pitch: u8) {
    debug_midi_from_source(port, 0, &[0x90, pitch, 100]);
    a_beat(s);
    debug_midi_from_source(port, 0, &[0x80, pitch, 0]);
    a_beat(s);
}

/// The pitches recorded on `lane`.
fn pitches(s: &Session, seq: SeqId, lane: LaneId) -> Vec<u8> {
    let rows = s.lane_events(seq.0, lane.0).unwrap().events;
    rows.iter()
        .filter(|e| e.kind == EventKindRow::Note)
        .map(|e| e.pitch)
        .collect()
}

/// The refusal of a Record that starts nothing and adds no problem.
fn refused(s: &Session, seq: SeqId) -> String {
    let before = s.snapshot().unwrap().version;
    let why = match s.record(seq.0, spec()) {
        Err(VizError::Model { message }) => message,
        r => panic!("{r:?}"),
    };
    assert!(!s.record_state().unwrap().recording);
    assert!(!s.transport().unwrap().playing);
    assert_eq!(s.snapshot().unwrap().version, before);
    assert!(problems(s).is_empty());
    why
}

/// The problem lines since the last look.
fn problems(s: &Session) -> Vec<String> {
    s.idle().unwrap().problems
}

/// The line for track `name`, whose saved port several ports could be.
fn line(name: &str, port: &str) -> String {
    format!(
        "{name}: more than one connected port is called “{port}”. \
         Choose the port again in the track's input."
    )
}

const SURFACE: &str = "Recording: more than one connected port is called “MIDI”, the name surface 0 \
                       has for its input, so nothing they send is recorded. \
                       Remove the surface and add it again.";

#[test]
fn a_track_whose_port_name_is_shared_says_so_at_record() {
    let g = serial(&TWO);
    let (s, seq, lanes) = song(
        &g,
        &[("Keys", Some("MIDI")), ("Pads", Some("Small Keys MIDI"))],
        false,
    );
    s.record(seq.0, spec()).unwrap();
    assert_eq!(problems(&s), [line("Keys", "MIDI")]);
    wait_until("the roll", || s.transport().unwrap().playing);
    note(&s, "Big Keys MIDI", 60);
    note(&s, "Small Keys MIDI", 64);
    s.stop().unwrap();
    assert!(pitches(&s, seq, lanes[0]).is_empty());
    assert_eq!(pitches(&s, seq, lanes[1]), [64]);
    s.close().unwrap();
}

/// An armed audio track records, so Record goes on, with the line.
#[test]
fn an_armed_audio_track_still_records_beside_it() {
    let g = serial(&TWO);
    let (s, seq, _) = song(&g, &[("Keys", Some("MIDI"))], true);
    s.record(seq.0, spec()).unwrap();
    assert_eq!(problems(&s), [line("Keys", "MIDI")]);
    wait_until("audio", || s.record_state().unwrap().frames > 4800);
    s.stop().unwrap();
    assert_eq!(s.media().unwrap().len(), 1);
    s.close().unwrap();
}

/// With nothing left that could record, Record is refused with every
/// track's reason; a port that is not there does not help.
#[test]
fn record_is_refused_when_no_armed_track_could_record() {
    let g = serial(&TWO);
    let (s, seq, _) = song(&g, &[("Keys", Some("MIDI"))], false);
    assert_eq!(refused(&s, seq), line("Keys", "MIDI"));
    s.close().unwrap();
    let inputs = [
        ("Keys", Some("MIDI")),
        ("Gone", Some("Organ")),
        ("Lead", Some("MIDI")),
    ];
    let (s, seq, _) = song(&g, &inputs, false);
    let both = format!("{} {}", line("Keys", "MIDI"), line("Lead", "MIDI"));
    assert_eq!(refused(&s, seq), both);
    s.close().unwrap();
}

/// A short name one port has, a port that is not there and "All MIDI
/// Inputs" are no reason to say anything.
#[test]
fn a_name_that_is_not_shared_says_nothing() {
    let g = serial(&[("Big Keys MIDI", "MIDI"), ("Small Keys DIN", "DIN")]);
    let inputs = [
        ("Keys", Some("MIDI")),
        ("Gone", Some("Organ")),
        ("All", None),
    ];
    let (s, seq, lanes) = song(&g, &inputs, false);
    s.record(seq.0, spec()).unwrap();
    assert!(problems(&s).is_empty());
    wait_until("the roll", || s.transport().unwrap().playing);
    note(&s, "Big Keys MIDI", 60);
    s.stop().unwrap();
    assert_eq!(pitches(&s, seq, lanes[0]), [60]);
    assert_eq!(pitches(&s, seq, lanes[2]), [60]);
    s.close().unwrap();
}

/// A surface whose saved input several ports could be drives nothing, and
/// what those ports send stays out of the tracks as it did when both were
/// called "MIDI"; Record says so.
#[test]
fn a_surface_refused_for_a_shared_name_stays_out_of_the_tracks() {
    let mut three = TWO.to_vec();
    three.push(("Piano", "Piano"));
    let g = serial(&three);
    surface_add(SurfaceKindRow::Mcu, "MIDI".into(), "MIDI".into(), None).unwrap();
    let (s, seq, lanes) = song(
        &g,
        &[("All", None), ("Pads", Some("Small Keys MIDI"))],
        false,
    );
    s.record(seq.0, spec()).unwrap();
    assert_eq!(problems(&s), [SURFACE]);
    wait_until("the roll", || s.transport().unwrap().playing);
    note(&s, "Big Keys MIDI", 60);
    note(&s, "Small Keys MIDI", 62);
    note(&s, "Piano", 64);
    s.stop().unwrap();
    assert_eq!(pitches(&s, seq, lanes[0]), [64]);
    assert!(pitches(&s, seq, lanes[1]).is_empty());
    // Only those ports: nothing could be recorded.
    set_fake_midi_sources(Some(&TWO));
    assert_eq!(refused(&s, seq), SURFACE);
    surface_remove(0).unwrap();
    s.record(seq.0, spec()).unwrap();
    assert!(problems(&s).is_empty());
    s.stop().unwrap();
    s.close().unwrap();
}

/// The same for a learned control: its messages reach no track from either
/// port, the rest of what the ports send does.
#[test]
fn a_control_learned_on_a_shared_name_stays_out_of_the_tracks() {
    let g = serial(&TWO);
    let (s, seq, _) = song(&g, &[("All", None)], false);
    s.focus_surfaces().unwrap();
    let strip = s.mixer().unwrap().strips[0].id;
    s.learn_target(vizdaw_ffi::AutomationTargetRow::StripFader { strip })
        .unwrap();
    assert!(s.inject_midi("MIDI".into(), vec![0xB0, 7, 100]).unwrap());
    debug_advance(301);
    s.idle().unwrap();
    assert_eq!(s.learn_maps().unwrap().len(), 1);
    s.record(seq.0, spec()).unwrap();
    assert!(problems(&s).is_empty(), "the notes are recorded");
    wait_until("the roll", || s.transport().unwrap().playing);
    drain_offline_log();
    for (port, _) in TWO {
        debug_midi_from_source(port, 0, &[0xB0, 7, 33]);
        debug_midi_from_source(port, 0, &[0xB0, 8, 44]);
    }
    let mut log = Vec::new();
    wait_until("both ports' other control", || {
        log.extend(drain_offline_log().into_iter().map(|(_, b)| b));
        log.iter().filter(|b| **b == [0xB0, 8, 44]).count() == 2
    });
    assert!(!log.contains(&vec![0xB0, 7, 33]), "{log:?}");
    s.stop().unwrap();
    s.close().unwrap();
}
