//! Print MIDI Effects (MIDI effects plan, Task 6): a playback-mode lane's
//! chain rendered offline over a range into events, matching what
//! playback sends.

use core_engine::backend::AudioBackend;
use core_engine::engine::{Engine, EngineConfig};
use core_engine::fixtures::{BAR, Builder, Q, cc32};
use core_engine::input_fx::up7;
use core_engine::midi1::note_on_velocity;
use core_engine::offline::{EventLog, OfflineBackend, OfflineSinks};
use core_engine::print::{PrintError, print_midi_fx};
use core_engine::schedule::{CompileOptions, Schedule, TargetKind, TargetTable, compile};
use core_model::command::{Command, LaneCmd};
use core_model::document::Document;
use core_model::event::{EventBody, EventSpec};
use core_model::ids::{LaneId, SeqId};
use core_model::input_fx::{
    Arp, ArpMode, Euclid, EuclidOrder, EuclidSource, Feel, InputFx, InputFxKind, NoteValue,
    VelocityFx,
};
use core_model::lane::FxActsOn;
use core_model::time::Tick;

const SR: f64 = 48_000.0;
/// The pitch of the note on "Pads" that gives the sequence its length.
const PAD: u8 = 30;

const EIGHTH: NoteValue = NoteValue {
    division: 8,
    feel: Feel::Straight,
};

/// Lane "Keys" (the effects lane) and lane "Pads" with one note at bar 5,
/// both on the synth.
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

/// A held E(5,8) at sixteenths, then a Velocity at half.
fn euclid_and_velocity() -> Vec<InputFx> {
    vec![
        InputFx::new(InputFxKind::Euclidean(Euclid {
            steps: 8,
            hits: 5,
            gate: 80,
            source: EuclidSource::Held {
                order: EuclidOrder::AllAtOnce,
                latch: false,
            },
            ..Euclid::default()
        })),
        InputFx::new(InputFxKind::Velocity(VelocityFx {
            scale: 50,
            ..VelocityFx::default()
        })),
    ]
}

fn schedule(doc: &Document, seq: SeqId) -> Schedule {
    let mut table = TargetTable::new();
    compile(doc, seq, &CompileOptions::new(SR), &mut |k: &TargetKind| {
        table.intern(k.clone()).map(Ok)
    })
    .unwrap()
    .0
}

/// A note as `(tick, length, pitch, 7-bit velocity)`.
type Note = (i64, i64, u8, u8);

fn printed(specs: &[EventSpec]) -> Vec<Note> {
    specs
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::Note {
                pitch,
                velocity,
                duration,
                ..
            } => Some((e.tick.0, duration.0, *pitch, note_on_velocity(*velocity))),
            _ => None,
        })
        .collect()
}

/// Plays `range` of `doc` offline (locate, then play until the end) and
/// returns the notes the engine sent, but the pad's, in ticks.
fn played(doc: &Document, seq: SeqId, range: (i64, i64)) -> Vec<Note> {
    let s = schedule(doc, seq);
    let from = s.tempo.tick_to_frame(Tick(range.0));
    let to = s.tempo.tick_to_frame(Tick(range.1));
    let sinks = OfflineSinks::new(100_000);
    let log: EventLog = sinks.log();
    let (mut engine, renderer) = Engine::new(EngineConfig::new(SR), Box::new(sinks)).unwrap();
    engine.load(doc, seq).unwrap();
    let mut be = OfflineBackend::new(SR, 256);
    be.start(renderer).unwrap();
    engine.locate_tick(Tick(range.0)).unwrap();
    engine.play_until(Tick(range.1)).unwrap();
    be.run_frames(to - from + 4096);
    let mut open: Vec<(u64, u8, u8)> = Vec::new();
    let mut out = Vec::new();
    // The device started at frame 0 on the located schedule frame.
    for r in log.drain() {
        let f = from + r.frame;
        let (on, p, v) = match *r.bytes() {
            [s, p, v] if s & 0xF0 == 0x90 && v > 0 => (true, p, v),
            [s, p, _] if s & 0xF0 == 0x80 || s & 0xF0 == 0x90 => (false, p, 0),
            _ => continue,
        };
        if p == PAD {
            continue;
        }
        if on {
            open.push((f, p, v));
        } else if let Some(i) = open.iter().position(|o| o.1 == p) {
            let (start, p, v) = open.remove(i);
            let t0 = s.tempo.frame_to_tick(start).0;
            let t1 = s.tempo.frame_to_tick(f.min(to)).0;
            out.push((t0, t1 - t0, p, v));
        }
    }
    assert!(open.is_empty(), "playback left notes sounding: {open:?}");
    out.sort();
    out
}

fn print(doc: &Document, seq: SeqId, lane: LaneId, range: (i64, i64)) -> Vec<EventSpec> {
    print_midi_fx(doc, seq, lane, (Tick(range.0), Tick(range.1)), SR).unwrap()
}

/// Keys holds notes inside bars 2-3, the last one past the end of bar 3.
fn euclid_doc() -> (Document, SeqId, LaneId) {
    let (mut b, seq, keys) = base();
    b.notes(
        seq,
        keys,
        &[
            (BAR, 60, 0x8000, 2 * Q),
            (BAR + 2 * Q + Q / 3, 64, 0x6000, 3 * Q),
            (2 * BAR + 3 * Q, 67, 0xC000, 2 * Q),
        ],
    )
    .unwrap();
    set_chain(&mut b, seq, keys, euclid_and_velocity(), FxActsOn::Playback);
    (b.finish(), seq, keys)
}

#[test]
fn print_matches_playback() {
    let (doc, seq, keys) = euclid_doc();
    let range = (BAR, 3 * BAR);
    let mut p = printed(&print(&doc, seq, keys, range));
    p.sort();
    assert!(p.len() > 4, "the Euclid played: {p:?}");
    assert_eq!(p, played(&doc, seq, range));
}

#[test]
fn print_matches_playback_across_a_tempo_change() {
    let (doc, seq, keys) = euclid_doc();
    let mut b = Builder::from_doc(doc);
    b.tempo(seq, &[(0, 120, false), (2 * BAR, 90, false)])
        .unwrap();
    let doc = b.finish();
    let range = (BAR, 3 * BAR);
    let mut p = printed(&print(&doc, seq, keys, range));
    p.sort();
    assert!(
        p.iter().any(|n| n.0 >= 2 * BAR),
        "notes after the change: {p:?}"
    );
    assert_eq!(p, played(&doc, seq, range));
}

#[test]
fn own_euclid_prints_with_no_source_notes() {
    let (mut b, seq, keys) = base();
    let chain = vec![InputFx::new(InputFxKind::Euclidean(Euclid {
        rate: EIGHTH,
        gate: 50,
        velocity: Some(100),
        source: EuclidSource::Own { pitch: 36 },
        ..Euclid::default()
    }))];
    set_chain(&mut b, seq, keys, chain, FxActsOn::Playback);
    let doc = b.finish();
    let out = print(&doc, seq, keys, (0, BAR));
    let notes: Vec<(i64, i64, u8, u16)> = out
        .iter()
        .map(|e| match &e.body {
            EventBody::Note {
                pitch,
                velocity,
                duration,
                ..
            } => (e.tick.0, duration.0, *pitch, *velocity),
            b => panic!("not a note: {b:?}"),
        })
        .collect();
    let v = up7(100);
    assert_eq!(
        notes,
        vec![
            (0, Q / 4, 36, v),
            (3 * Q / 2, Q / 4, 36, v),
            (3 * Q, Q / 4, 36, v)
        ]
    );
}

#[test]
fn notes_past_the_range_end_are_cut() {
    let (mut b, seq, keys) = base();
    b.notes(seq, keys, &[(Q, 60, 0x8000, 2 * Q)]).unwrap();
    set_chain(&mut b, seq, keys, transpose(12), FxActsOn::Playback);
    let doc = b.finish();
    let out = print(&doc, seq, keys, (0, 2 * Q));
    assert_eq!(printed(&out), vec![(Q, Q, 72, 64)]);
}

#[test]
fn notes_starting_before_the_range_are_ignored() {
    let (mut b, seq, keys) = base();
    b.notes(
        seq,
        keys,
        &[(0, 60, 0x8000, 2 * Q), (2 * Q, 62, 0x8000, Q / 2)],
    )
    .unwrap();
    set_chain(&mut b, seq, keys, transpose(12), FxActsOn::Playback);
    let doc = b.finish();
    let out = print(&doc, seq, keys, (Q, BAR));
    assert_eq!(printed(&out), vec![(2 * Q, Q / 2, 74, 64)]);
}

#[test]
fn controllers_print_as_their_kinds() {
    let (mut b, seq, keys) = base();
    b.event(
        seq,
        keys,
        Q,
        EventBody::Cc {
            index: 7,
            value: cc32(100),
        },
    )
    .unwrap();
    b.event(seq, keys, Q, EventBody::PitchBend { value: 0x9000_0000 })
        .unwrap();
    b.event(
        seq,
        keys,
        2 * Q,
        EventBody::Program {
            program: 5,
            bank: None,
        },
    )
    .unwrap();
    set_chain(&mut b, seq, keys, transpose(12), FxActsOn::Playback);
    let doc = b.finish();
    let out = print(&doc, seq, keys, (0, BAR));
    let bodies: Vec<(i64, EventBody)> = out.iter().map(|e| (e.tick.0, e.body.clone())).collect();
    assert_eq!(
        bodies,
        vec![
            (
                Q,
                EventBody::Cc {
                    index: 7,
                    value: core_engine::input_fx::up32(100, 7)
                }
            ),
            // 14 bits on the way through, scaled back up.
            (
                Q,
                EventBody::PitchBend {
                    value: core_engine::input_fx::up32(0x9000_0000 >> 18, 14)
                }
            ),
            (
                2 * Q,
                EventBody::Program {
                    program: 5,
                    bank: None
                }
            ),
        ]
    );
}

#[test]
fn print_twice_is_identical() {
    let (mut b, seq, keys) = base();
    b.notes(
        seq,
        keys,
        &[
            (0, 60, 0x8000, 2 * BAR),
            (0, 64, 0x8000, 2 * BAR),
            (0, 67, 0x8000, 2 * BAR),
        ],
    )
    .unwrap();
    let chain = vec![InputFx::new(InputFxKind::Arpeggiator(Arp {
        mode: ArpMode::Random,
        octaves: 2,
        ..Arp::default()
    }))];
    set_chain(&mut b, seq, keys, chain, FxActsOn::Playback);
    let doc = b.finish();
    let a = print(&doc, seq, keys, (0, 2 * BAR));
    let b = print(&doc, seq, keys, (0, 2 * BAR));
    assert!(a.len() > 8, "the arp played: {a:?}");
    let pitches: std::collections::BTreeSet<u8> = printed(&a).iter().map(|n| n.2).collect();
    assert!(pitches.len() > 2, "random picks vary: {pitches:?}");
    assert_eq!(a, b);
}

#[test]
fn an_input_mode_lane_is_refused() {
    let (mut b, seq, keys) = base();
    b.notes(seq, keys, &[(0, 60, 0x8000, Q)]).unwrap();
    set_chain(&mut b, seq, keys, transpose(12), FxActsOn::Input);
    let doc = b.finish();
    assert_eq!(
        print_midi_fx(&doc, seq, keys, (Tick(0), Tick(BAR)), SR),
        Err(PrintError::NotPlayback)
    );
}

#[test]
fn an_unknown_lane_is_refused() {
    let (b, seq, _) = base();
    let doc = b.finish();
    let other = LaneId(9_999);
    assert_eq!(
        print_midi_fx(&doc, seq, other, (Tick(0), Tick(BAR)), SR),
        Err(PrintError::NoLane)
    );
}

#[test]
fn an_empty_range_prints_nothing() {
    let (mut b, seq, keys) = base();
    b.notes(seq, keys, &[(0, 60, 0x8000, Q)]).unwrap();
    set_chain(&mut b, seq, keys, transpose(12), FxActsOn::Playback);
    let doc = b.finish();
    assert_eq!(print(&doc, seq, keys, (BAR, 2 * BAR)), vec![]);
}

fn set_flags(b: &mut Builder, seq: SeqId, lane: LaneId, mute: Option<bool>, solo: Option<bool>) {
    b.run(Command::Lane(LaneCmd::SetFlags {
        seq,
        lane,
        mute,
        solo,
        arm: None,
    }))
    .unwrap();
}

#[test]
fn a_muted_or_soloed_out_source_still_prints() {
    let (doc, seq, keys) = euclid_doc();
    let range = (BAR, 3 * BAR);
    let audible = print(&doc, seq, keys, range);
    assert!(!audible.is_empty());

    let mut b = Builder::from_doc(doc.clone());
    set_flags(&mut b, seq, keys, Some(true), None);
    let muted = b.finish();
    assert_eq!(print(&muted, seq, keys, range), audible, "muted source");

    let mut b = Builder::from_doc(doc);
    let other = b.lane(seq, "Other", None).unwrap();
    set_flags(&mut b, seq, other, None, Some(true));
    let soloed_out = b.finish();
    assert_eq!(
        print(&soloed_out, seq, keys, range),
        audible,
        "source soloed out by another lane"
    );
    // Playback is unchanged: the soloed-out source stays silent there.
    assert!(played(&soloed_out, seq, range).is_empty());
}
