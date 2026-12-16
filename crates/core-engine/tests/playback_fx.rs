//! MIDI effects acting on playback (MIDI effects plan, Task 4): a lane's
//! events play through its chain, generators run on the song grid, and a
//! wrap, stop, locate, schedule swap or chain change ends every note the
//! chain sounds. Offline backend and sinks only.

use core_engine::backend::AudioBackend;
use core_engine::engine::{Engine, EngineConfig};
use core_engine::fixtures::{BAR, Builder, Q};
use core_engine::offline::{EventLog, FakeInput, OfflineBackend, OfflineSinks};
use core_model::command::{Command, LaneCmd};
use core_model::document::Document;
use core_model::ids::{LaneId, SeqId};
use core_model::input_fx::{Euclid, EuclidSource, Feel, InputFx, InputFxKind, NoteValue};
use core_model::lane::FxActsOn;

const SR: f64 = 48_000.0;
/// The pitch of the note on "Pads" that gives the sequence its length.
const PAD: u8 = 30;

/// Lane "Keys" (the effects lane) and lane "Pads" with one note at bar 5,
/// both on the synth (channel 0).
fn base() -> (Builder, SeqId, LaneId) {
    let mut b = Builder::new();
    let synth = b.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, keys) = b.sequence("Bar", "Keys", Some(synth)).unwrap();
    let pads = b.lane(seq, "Pads", Some(synth)).unwrap();
    b.notes(seq, pads, &[(4 * BAR, PAD, 0x8000, Q)]).unwrap();
    (b, seq, keys)
}

fn set_chain(b: &mut Builder, seq: SeqId, lane: LaneId, chain: Vec<InputFx>, on: FxActsOn) {
    b.run(Command::Lane(LaneCmd::SetInputFx { seq, lane, chain }))
        .unwrap();
    b.run(Command::Lane(LaneCmd::SetFxActsOn {
        seq,
        lane,
        acts_on: on,
    }))
    .unwrap();
}

fn transpose(semitones: i8) -> Vec<InputFx> {
    vec![InputFx::new(InputFxKind::Transpose { semitones })]
}

/// E(3,8) on pitch 36, its own source.
fn own_euclid(rate: NoteValue, gate: u16) -> Vec<InputFx> {
    vec![InputFx::new(InputFxKind::Euclidean(Euclid {
        rate,
        gate,
        velocity: Some(100),
        source: EuclidSource::Own { pitch: 36 },
        ..Euclid::default()
    }))]
}

const EIGHTH: NoteValue = NoteValue {
    division: 8,
    feel: Feel::Straight,
};
/// 8000 frames at 120 BPM.
const EIGHTH_TRIPLET: NoteValue = NoteValue {
    division: 8,
    feel: Feel::Triplet,
};

/// An engine playing `doc` from device frame 0 (schedule frame = log
/// frame until a stop, locate or wrap).
fn start(doc: &Document, seq: SeqId) -> (Engine, OfflineBackend, EventLog) {
    let sinks = OfflineSinks::new(100_000);
    let log = sinks.log();
    let (mut engine, renderer) = Engine::new(EngineConfig::new(SR), Box::new(sinks)).unwrap();
    engine.load(doc, seq).unwrap();
    let mut b = OfflineBackend::new(SR, 256).with_input(FakeInput::Signals);
    b.start(renderer).unwrap();
    engine.play().unwrap();
    (engine, b, log)
}

/// The log's notes but the pad's, as `(frame, on, pitch)`.
fn notes(log: &EventLog) -> Vec<(u64, bool, u8)> {
    log.drain()
        .into_iter()
        .filter_map(|r| match *r.bytes() {
            [s, p, v] if s & 0xF0 == 0x90 && p != PAD => Some((r.frame, v > 0, p)),
            [s, p, _] if s & 0xF0 == 0x80 && p != PAD => Some((r.frame, false, p)),
            _ => None,
        })
        .collect()
}

fn ons(ev: &[(u64, bool, u8)]) -> Vec<(u64, u8)> {
    ev.iter().filter(|e| e.1).map(|e| (e.0, e.2)).collect()
}

/// No pitch is turned on while it sounds, and nothing sounds at the end.
fn assert_balanced(ev: &[(u64, bool, u8)]) {
    let mut sounding = std::collections::BTreeSet::new();
    for (f, on, p) in ev {
        if *on {
            assert!(sounding.insert(*p), "{p} sounded twice at {f}: {ev:?}");
        } else {
            sounding.remove(p);
        }
    }
    assert!(sounding.is_empty(), "left sounding: {sounding:?} in {ev:?}");
}

#[test]
fn a_playback_lane_plays_through_its_chain() {
    let (mut b, seq, keys) = base();
    b.notes(seq, keys, &[(Q, 60, 0x8000, Q / 2)]).unwrap();
    set_chain(&mut b, seq, keys, transpose(12), FxActsOn::Playback);
    let doc = b.finish();
    let (_engine, mut be, log) = start(&doc, seq);
    be.run_frames(48_000);
    assert_eq!(notes(&log), vec![(24_000, true, 72), (36_000, false, 72)]);
}

#[test]
fn own_euclid_plays_on_an_unarmed_lane() {
    let (mut b, seq, keys) = base();
    set_chain(
        &mut b,
        seq,
        keys,
        own_euclid(EIGHTH, 50),
        FxActsOn::Playback,
    );
    let doc = b.finish();
    let (_engine, mut be, log) = start(&doc, seq);
    be.run_frames(96_000);
    assert_eq!(ons(&notes(&log)), vec![(0, 36), (36_000, 36), (72_000, 36)]);
}

#[test]
fn a_loop_wrap_ends_chain_notes_and_restarts_the_grid() {
    let (mut b, seq, keys) = base();
    // Hits at steps 0, 3, 6, 8, 11 of the eighth-triplet grid; the last,
    // at 88000, would sound to 104000, past the wrap at 96000.
    set_chain(
        &mut b,
        seq,
        keys,
        own_euclid(EIGHTH_TRIPLET, 200),
        FxActsOn::Playback,
    );
    let doc = b.finish();
    let (mut engine, mut be, log) = start(&doc, seq);
    engine.set_loop_range(Some((0, 96_000))).unwrap();
    be.run_frames(2 * 96_000);
    engine.stop().unwrap();
    be.run_frames(256);
    let ev = notes(&log);
    let first: Vec<(u64, u8)> = ons(&ev).into_iter().filter(|e| e.0 < 96_000).collect();
    assert_eq!(
        first,
        vec![
            (0, 36),
            (24_000, 36),
            (48_000, 36),
            (64_000, 36),
            (88_000, 36)
        ]
    );
    let at_wrap: Vec<(u64, bool, u8)> = ev.iter().copied().filter(|e| e.0 == 96_000).collect();
    assert_eq!(
        at_wrap,
        vec![(96_000, false, 36), (96_000, true, 36)],
        "the wrap ends the sounding note, then the grid restarts: {ev:?}"
    );
    assert!(
        !ev.iter().any(|e| e.0 > 96_000 && e.0 < 104_000 && !e.1),
        "no late gate end of the cut note: {ev:?}"
    );
    assert_balanced(&ev);
}

#[test]
fn stop_and_locate_flush_the_playback_chain() {
    let (mut b, seq, keys) = base();
    set_chain(
        &mut b,
        seq,
        keys,
        own_euclid(EIGHTH_TRIPLET, 200),
        FxActsOn::Playback,
    );
    let doc = b.finish();
    let (mut engine, mut be, log) = start(&doc, seq);
    // Mid-gate of the hit at 88000.
    be.run_frames(90_112);
    engine.stop().unwrap();
    be.run_frames(48_128);
    let stopped = notes(&log);
    assert!(
        stopped.contains(&(90_112, false, 36)),
        "the stop ends the note: {stopped:?}"
    );
    assert!(
        !stopped.iter().any(|e| e.0 >= 90_112 && e.1),
        "nothing plays while stopped: {stopped:?}"
    );
    engine.play().unwrap();
    be.run_frames(30_208);
    // Locate while a note sounds.
    engine.locate_frame(0).unwrap();
    be.run_frames(30_208);
    engine.stop().unwrap();
    be.run_frames(512);
    let mut ev = stopped;
    ev.extend(notes(&log));
    assert!(
        ons(&ev).iter().any(|e| e.0 > 138_240),
        "play resumed: {ev:?}"
    );
    assert_balanced(&ev);
}

#[test]
fn changing_the_chain_while_playing_hangs_nothing() {
    let (mut b, seq, keys) = base();
    b.notes(seq, keys, &[(0, 60, 0x8000, 2 * Q), (3 * Q, 62, 0x8000, Q)])
        .unwrap();
    set_chain(&mut b, seq, keys, transpose(12), FxActsOn::Playback);
    let doc = b.finish();
    let (mut engine, mut be, log) = start(&doc, seq);
    be.run_frames(12_032);
    // Transpose +12 becomes +7 while 72 sounds.
    let mut b2 = Builder::from_doc(doc.clone());
    set_chain(&mut b2, seq, keys, transpose(7), FxActsOn::Playback);
    let doc2 = b2.finish();
    engine.load(&doc2, seq).unwrap();
    be.run_frames(66_048);
    // Flipping to input while 69 sounds: the rest plays dry.
    let mut b3 = Builder::from_doc(doc2.clone());
    set_chain(&mut b3, seq, keys, transpose(7), FxActsOn::Input);
    engine.load(&b3.finish(), seq).unwrap();
    be.run_frames(48_128);
    engine.stop().unwrap();
    be.run_frames(256);
    let ev = notes(&log);
    assert!(ev.contains(&(0, true, 72)), "{ev:?}");
    assert!(
        ev.contains(&(12_032, false, 72)),
        "the swap ends it: {ev:?}"
    );
    // A reload maps the playhead through ticks: a frame off at most.
    assert!(
        ev.iter()
            .any(|e| e.1 && e.2 == 69 && e.0.abs_diff(72_000) <= 1),
        "{ev:?}"
    );
    assert!(
        ev.contains(&(78_080, false, 69)),
        "the flip ends it: {ev:?}"
    );
    assert_balanced(&ev);
}

#[test]
fn an_input_lane_is_untouched() {
    let play = |bypass: bool| {
        let (mut b, seq, keys) = base();
        b.notes(seq, keys, &[(0, 60, 0x8000, Q), (Q, 64, 0x8000, Q)])
            .unwrap();
        let mut fx = transpose(12);
        fx[0].bypass = bypass;
        set_chain(&mut b, seq, keys, fx, FxActsOn::Input);
        let doc = b.finish();
        let (_engine, mut be, log) = start(&doc, seq);
        be.run_frames(5 * 96_000);
        log.drain()
            .into_iter()
            .map(|r| (r.frame, r.bytes().to_vec()))
            .collect::<Vec<_>>()
    };
    let active = play(false);
    assert!(active.iter().any(|(_, m)| m.get(1) == Some(&60)));
    assert_eq!(active, play(true));
}

#[test]
fn a_silent_lane_outputs_nothing() {
    let (mut b, seq, keys) = base();
    b.notes(seq, keys, &[(0, 60, 0x8000, Q)]).unwrap();
    let mut fx = own_euclid(EIGHTH, 50);
    fx.extend(transpose(12));
    set_chain(&mut b, seq, keys, fx, FxActsOn::Playback);
    b.run(Command::Lane(LaneCmd::SetFlags {
        seq,
        lane: keys,
        mute: Some(true),
        solo: None,
        arm: None,
    }))
    .unwrap();
    let doc = b.finish();
    let (_engine, mut be, log) = start(&doc, seq);
    be.run_frames(2 * 96_000);
    assert_eq!(notes(&log), vec![]);
}

/// A held Euclidean plays the lane's own notes on the song grid: a note
/// that starts between steps waits for the next hit, its end stops the
/// pattern, and a stop ends what sounds.
#[test]
fn held_euclid_plays_the_lanes_notes_on_the_grid() {
    let (mut b, seq, keys) = base();
    // Sounds from 30000 to 84000: hits at 36000 and 72000.
    b.notes(seq, keys, &[(Q + Q / 4, 60, 0x8000, 2 * Q + Q / 4)])
        .unwrap();
    let fx = vec![InputFx::new(InputFxKind::Euclidean(Euclid {
        rate: EIGHTH,
        gate: 200,
        ..Euclid::default()
    }))];
    set_chain(&mut b, seq, keys, fx, FxActsOn::Playback);
    let doc = b.finish();
    let (mut engine, mut be, log) = start(&doc, seq);
    be.run_frames(80_128);
    engine.stop().unwrap();
    be.run_frames(96_000);
    let ev = notes(&log);
    assert_eq!(
        ev,
        vec![
            (36_000, true, 60),
            (60_000, false, 60),
            (72_000, true, 60),
            (80_128, false, 60)
        ]
    );
}
