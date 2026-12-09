//! Drives `Renderer::process` directly with test sinks (the offline backend
//! comes later); each sink records `(block, offset or ns, bytes)`.

use core_engine::BackendError;
use core_engine::EngineError;
use core_engine::backend::{BlockTime, InstrumentNode, MidiOut, MidiPortInfo, StereoBuf};
use core_engine::engine::{Engine, EngineConfig, SinkFactory, find_sequence};
use core_engine::fixtures::{Builder, Q};
use core_engine::render::{Faults, Renderer, Sink};
use core_engine::schedule::{BuiltinRoute, MAX_TARGETS, TargetIdx, TargetKind};
use core_engine::transport::PlayState;
use core_model::document::Document;
use core_model::ids::SeqId;
use std::sync::{Arc, Mutex};

type Seen = Arc<Mutex<Vec<(u64, Vec<u8>)>>>;

/// Records `(block_start + offset, bytes)` and renders a constant level.
struct Node {
    seen: Seen,
    rendered: u64,
    level: f32,
}

impl InstrumentNode for Node {
    fn midi(&mut self, offset: u32, msg: &[u8]) {
        self.seen
            .lock()
            .unwrap()
            .push((self.rendered + u64::from(offset), msg.to_vec()));
    }
    fn render(&mut self, frames: u32, out: &mut StereoBuf) {
        out.left[..frames as usize].fill(self.level);
        out.right[..frames as usize].fill(-self.level);
        self.rendered += u64::from(frames);
    }
    fn reset(&mut self) {}
}

/// Records `(host_time_ns, bytes)`.
struct Out {
    seen: Seen,
}

impl MidiOut for Out {
    fn send(&mut self, host_time_ns: u64, msg: &[u8]) -> bool {
        self.seen.lock().unwrap().push((host_time_ns, msg.to_vec()));
        true
    }
}

#[derive(Default, Clone)]
struct Factory {
    synth: Seen,
    midi: Seen,
    level: f32,
}

impl SinkFactory for Factory {
    fn ports(&self) -> Vec<MidiPortInfo> {
        vec![]
    }
    fn make(
        &mut self,
        _target: TargetIdx,
        kind: &TargetKind,
        _sr: f64,
        _max: u32,
    ) -> Result<Sink, BackendError> {
        Ok(match kind {
            TargetKind::BuiltinSynth => Sink::Instrument(Box::new(Node {
                seen: self.synth.clone(),
                rendered: 0,
                level: self.level,
            })),
            _ => Sink::Midi(Box::new(Out {
                seen: self.midi.clone(),
            })),
        })
    }
}

fn doc() -> (Document, SeqId) {
    let mut b = Builder::new();
    let d = b.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, lane) = b.sequence("S", "L", Some(d)).unwrap();
    b.notes(seq, lane, &[(0, 60, 0x8000, Q), (Q, 62, 0x8000, 2 * Q)])
        .unwrap();
    (b.finish(), seq)
}

/// Renders `n` blocks of `frames`; returns the last block's left channel.
fn blocks(r: &mut Renderer, n: usize, frames: u32, start_ns: &mut u64) -> Vec<f32> {
    let mut l = vec![0.0f32; frames as usize];
    let mut rr = vec![0.0f32; frames as usize];
    for _ in 0..n {
        let mut chans: [&mut [f32]; 2] = [&mut l, &mut rr];
        r.process(
            &mut chans,
            frames,
            BlockTime {
                host_time_ns: *start_ns,
                sample_rate: 48_000.0,
            },
        );
        *start_ns += u64::from(frames) * 1_000_000_000 / 48_000;
    }
    l
}

#[test]
fn events_land_at_their_offsets_and_stop_releases() {
    let (doc, seq) = doc();
    let f = Factory {
        level: 0.25,
        ..Factory::default()
    };
    let (mut engine, mut r) =
        Engine::new(EngineConfig::new(48_000.0), Box::new(f.clone())).unwrap();
    let report = engine.load(&doc, seq).unwrap();
    assert_eq!(report.events, 2);
    engine.play().unwrap();
    let mut ns = 0;
    let out = blocks(&mut r, 50, 1000, &mut ns); // 50 000 frames
    assert_eq!(
        out[0],
        0.25 * std::f32::consts::FRAC_1_SQRT_2,
        "instrument output reaches channel 0 through the built-in strip (−3 dB pan law)"
    );
    assert_eq!(engine.state(), PlayState::Playing);
    assert_eq!(engine.position_frames(), 50_000);
    engine.stop().unwrap();
    blocks(&mut r, 1, 1000, &mut ns);
    assert_eq!(engine.state(), PlayState::Stopped);
    let seen = f.synth.lock().unwrap().clone();
    assert_eq!(
        seen,
        vec![
            (0, vec![0x90, 60, 64]),
            (24_000, vec![0x80, 60, 0]),
            (24_000, vec![0x90, 62, 64]),
            (50_000, vec![0x80, 62, 0]),   // cut by stop
            (50_000, vec![0xE0, 0, 0x40]), // bend centre
            (50_000, vec![0xB0, 121, 0]),  // reset all controllers
        ]
    );
}

#[test]
fn midi_outs_get_host_times() {
    let (doc, seq) = doc();
    let f = Factory::default();
    let mut cfg = EngineConfig::new(48_000.0);
    cfg.route = BuiltinRoute::Virtual;
    cfg.midi_offset_ns = 1_000;
    let (mut engine, mut r) = Engine::new(cfg, Box::new(f.clone())).unwrap();
    engine.load(&doc, seq).unwrap();
    engine.play().unwrap();
    let mut ns = 5_000_000_000;
    blocks(&mut r, 30, 1000, &mut ns);
    let seen = f.midi.lock().unwrap().clone();
    // Frame 24000 is block 24 offset 0: 5 s + 24 × 1000 frames × 20833 ns.
    assert_eq!(seen[0], (5_000_000_000 + 1_000, vec![0x90, 60, 64]));
    assert_eq!(
        seen[1],
        (5_000_000_000 + 24 * 20_833_333 + 1_000, vec![0x80, 60, 0])
    );
}

#[test]
fn clipping_and_xruns_are_faults_that_clear_on_read() {
    let (doc, seq) = doc();
    let f = Factory {
        level: 2.0,
        ..Factory::default()
    };
    let (mut engine, mut r) = Engine::new(EngineConfig::new(48_000.0), Box::new(f)).unwrap();
    engine.load(&doc, seq).unwrap();
    let mut ns = 0;
    let out = blocks(&mut r, 1, 64, &mut ns);
    assert_eq!(out[0], 1.0, "hard clamp at +1.0");
    assert!(engine.faults().contains(Faults::CLIPPED));
    assert!(engine.faults().is_empty());
    blocks(&mut r, 1, 5000, &mut ns);
    let f = engine.faults();
    assert!(f.contains(Faults::XRUN));
    assert_eq!(f.names(), vec!["xrun"]);
    assert_eq!(engine.counters().xruns, 1);
}

#[test]
fn non_finite_samples_are_silenced_and_flagged() {
    for level in [f32::NAN, f32::INFINITY] {
        let (doc, seq) = doc();
        let f = Factory {
            level,
            ..Factory::default()
        };
        let (mut engine, mut r) = Engine::new(EngineConfig::new(48_000.0), Box::new(f)).unwrap();
        engine.load(&doc, seq).unwrap();
        let mut l = vec![0.5f32; 64];
        let mut rr = vec![0.5f32; 64];
        let mut chans: [&mut [f32]; 2] = [&mut l, &mut rr];
        r.process(
            &mut chans,
            64,
            core_engine::backend::BlockTime {
                host_time_ns: 0,
                sample_rate: 48_000.0,
            },
        );
        // Left gets `level`, right gets `-level`.
        assert!(l.iter().all(|x| *x == 0.0), "left {level}: {:?}", &l[..4]);
        assert!(
            rr.iter().all(|x| *x == 0.0),
            "right {level}: {:?}",
            &rr[..4]
        );
        assert!(engine.faults().contains(Faults::CLIPPED), "{level}");
    }
}

type PortSeen = Arc<Mutex<Vec<(usize, Vec<u8>)>>>;

/// Lists 17 MIDI ports; each port's sink records `(port index, bytes)`.
#[derive(Default, Clone)]
struct PortFactory {
    seen: PortSeen,
}

struct PortOut {
    port: usize,
    seen: PortSeen,
}

impl MidiOut for PortOut {
    fn send(&mut self, _host_time_ns: u64, msg: &[u8]) -> bool {
        self.seen.lock().unwrap().push((self.port, msg.to_vec()));
        true
    }
}

impl SinkFactory for PortFactory {
    fn ports(&self) -> Vec<MidiPortInfo> {
        (0..=MAX_TARGETS)
            .map(|i| MidiPortInfo {
                name: format!("Port {i}"),
                short: String::new(),
                unique_id: None,
            })
            .collect()
    }
    fn make(
        &mut self,
        _target: TargetIdx,
        kind: &TargetKind,
        _sr: f64,
        _max: u32,
    ) -> Result<Sink, BackendError> {
        let TargetKind::MidiDestination(p) = kind else {
            panic!("unexpected {kind:?}");
        };
        let port = p.name.trim_start_matches("Port ").parse().unwrap();
        Ok(Sink::Midi(Box::new(PortOut {
            port,
            seen: self.seen.clone(),
        })))
    }
}

/// One note on each of ports `0..n`.
fn ports_doc(n: usize) -> (Document, SeqId) {
    let mut b = Builder::new();
    let (seq, _) = b.sequence("S", "L", None).unwrap();
    for i in 0..n {
        let name = format!("Port {i}");
        let d = b.dest(&name, &name, 0).unwrap();
        let l = b.lane(seq, &name, Some(d)).unwrap();
        b.notes(seq, l, &[(0, 60, 0x8000, Q)]).unwrap();
    }
    (b.finish(), seq)
}

#[test]
fn failed_load_leaves_the_target_table_unchanged() {
    let f = PortFactory::default();
    let (mut engine, mut r) =
        Engine::new(EngineConfig::new(48_000.0), Box::new(f.clone())).unwrap();
    let (doc, seq) = ports_doc(MAX_TARGETS + 1);
    assert_eq!(engine.load(&doc, seq), Err(EngineError::TooManyTargets));
    assert!(engine.targets().is_empty(), "{:?}", engine.targets());

    let (doc, seq) = ports_doc(MAX_TARGETS);
    engine.load(&doc, seq).unwrap();
    assert_eq!(engine.targets().len(), MAX_TARGETS);
    engine.play().unwrap();
    let mut ns = 0;
    blocks(&mut r, 1, 64, &mut ns);
    let mut sounded: Vec<usize> = f
        .seen
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, b)| b[0] == 0x90)
        .map(|(p, _)| *p)
        .collect();
    sounded.sort();
    assert_eq!(sounded, (0..MAX_TARGETS).collect::<Vec<_>>());
}

#[test]
fn loop_and_locate_by_tick() {
    let (doc, seq) = doc();
    let f = Factory::default();
    let (mut engine, mut r) =
        Engine::new(EngineConfig::new(48_000.0), Box::new(f.clone())).unwrap();
    engine.load(&doc, seq).unwrap();
    assert_eq!(engine.length_frames(), 96_000);
    engine.set_loop(true).unwrap();
    engine.locate_tick(core_model::time::Tick(3 * Q)).unwrap();
    engine.play().unwrap();
    let mut ns = 0;
    blocks(&mut r, 30, 1000, &mut ns); // 72000 → 96000 wraps to 0 → 6000
    assert_eq!(engine.position_frames(), 6_000);
    assert_eq!(engine.position_tick(), core_model::time::Tick(3_840));
    let ons = f
        .synth
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, b)| b[0] == 0x90)
        .count();
    assert_eq!(ons, 1, "note 60 replayed after the wrap");
}

/// A loop shortened behind the playhead jumps to the loop start and the
/// note held across the jump is ended (no stuck note).
#[test]
fn a_loop_shortened_behind_the_playhead_jumps_back_and_releases_notes() {
    let (doc, seq) = doc();
    let f = Factory::default();
    let (mut engine, mut r) =
        Engine::new(EngineConfig::new(48_000.0), Box::new(f.clone())).unwrap();
    engine.load(&doc, seq).unwrap();
    engine.set_loop_range(Some((0, 80_000))).unwrap();
    engine.play().unwrap();
    let mut ns = 0;
    blocks(&mut r, 36, 1000, &mut ns); // 36 000: note 62 (24 000..72 000) is held
    assert_eq!(engine.position_frames(), 36_000);
    let off = |f: &Factory| {
        f.synth
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, b)| b[0] & 0xF0 == 0x80 && b[1] == 62)
            .count()
    };
    assert_eq!(off(&f), 0, "still held before the edit");
    engine.set_loop_range(Some((0, 10_000))).unwrap();
    blocks(&mut r, 1, 1000, &mut ns);
    assert_eq!(engine.position_frames(), 1_000, "jumped to the loop start");
    assert_eq!(engine.state(), PlayState::Playing);
    assert_eq!(off(&f), 1, "the held note was ended");
}

/// Review I1: a reload re-sends the unchanged loop. A Play started past
/// the loop's end plays on through it.
#[test]
fn the_same_loop_re_sent_past_its_end_plays_on() {
    let (doc, seq) = doc();
    let f = Factory::default();
    let (mut engine, mut r) =
        Engine::new(EngineConfig::new(48_000.0), Box::new(f.clone())).unwrap();
    engine.load(&doc, seq).unwrap();
    engine.set_loop_range(Some((0, 10_000))).unwrap();
    engine.locate_frame(36_000).unwrap();
    engine.play().unwrap();
    let mut ns = 0;
    blocks(&mut r, 2, 1000, &mut ns);
    assert_eq!(engine.position_frames(), 38_000);
    engine.set_loop_range(Some((0, 10_000))).unwrap();
    engine.load(&doc, seq).unwrap();
    blocks(&mut r, 1, 1000, &mut ns);
    assert_eq!(engine.position_frames(), 39_000, "played on");
}

#[test]
fn engine_errors() {
    let (doc, _) = doc();
    assert_eq!(
        find_sequence(&doc, "Nope").unwrap_err(),
        EngineError::UnknownSequence("Nope".into())
    );
    let (mut engine, _r) =
        Engine::new(EngineConfig::new(48_000.0), Box::new(Factory::default())).unwrap();
    assert!(matches!(
        engine.load(&doc, SeqId(99)),
        Err(EngineError::Model(_))
    ));
    // The command ring holds 256 commands; nothing drains it here.
    let mut busy = false;
    for _ in 0..300 {
        if engine.play() == Err(EngineError::Busy) {
            busy = true;
            break;
        }
    }
    assert!(busy);
}

/// Destination "Synth" on `port`, played by one note 8 beats long at
/// `at` (so every load interns its target).
fn port_doc(port: &str, at: i64) -> (Document, SeqId) {
    let mut b = Builder::new();
    let d = b.dest("Synth", port, 0).unwrap();
    let (seq, lane) = b.sequence("S", "L", Some(d)).unwrap();
    b.notes(seq, lane, &[(at, 60, 0x8000, 8 * Q)]).unwrap();
    (b.finish(), seq)
}

/// What port `port` was sent.
fn sent_to(f: &PortFactory, port: usize) -> Vec<Vec<u8>> {
    f.seen
        .lock()
        .unwrap()
        .iter()
        .filter(|(p, _)| *p == port)
        .map(|(_, m)| m.clone())
        .collect()
}

fn has_port(engine: &Engine, name: &str) -> bool {
    engine
        .targets()
        .iter()
        .any(|(_, k)| matches!(k, TargetKind::MidiDestination(p) if p.name == name))
}

/// Plan 5d-1 Ruling 23, Task 11 review I1: a MIDI-destination target
/// released while a played note sounds on it gets that note's off; an
/// external synth would hold it forever.
#[test]
fn a_released_midi_destination_target_ends_its_sounding_notes() {
    let f = PortFactory::default();
    let (mut engine, mut r) =
        Engine::new(EngineConfig::new(48_000.0), Box::new(f.clone())).unwrap();
    let (doc, seq) = port_doc("Port 0", 0);
    engine.load(&doc, seq).unwrap();
    engine.play().unwrap();
    let mut ns = 0;
    blocks(&mut r, 5, 1000, &mut ns);
    assert_eq!(sent_to(&f, 0), vec![vec![0x90, 60, 64]]);
    // The destination moves to port 1: nothing names port 0 now.
    let (moved, seq) = port_doc("Port 1", 0);
    engine.load(&moved, seq).unwrap();
    blocks(&mut r, 5, 1000, &mut ns);
    assert!(!has_port(&engine, "Port 0"), "{:?}", engine.targets());
    assert_eq!(
        sent_to(&f, 0),
        vec![vec![0x90, 60, 64], vec![0x80, 60, 0]],
        "port 0's note ends when its target goes"
    );
}

/// Task 11 review I1: an editor audition held on a released target ends
/// too.
#[test]
fn a_released_midi_destination_target_ends_its_auditions() {
    let f = PortFactory::default();
    let (mut engine, mut r) =
        Engine::new(EngineConfig::new(48_000.0), Box::new(f.clone())).unwrap();
    let (doc, seq) = port_doc("Port 0", 64 * Q);
    engine.load(&doc, seq).unwrap();
    let dest = *doc.instruments().keys().next().unwrap();
    assert!(engine.audition(&doc, dest, 61, 0x8000, true).unwrap());
    let mut ns = 0;
    blocks(&mut r, 1, 64, &mut ns);
    assert_eq!(sent_to(&f, 0), vec![vec![0x90, 61, 64]]);
    let (moved, seq) = port_doc("Port 1", 64 * Q);
    engine.load(&moved, seq).unwrap();
    blocks(&mut r, 1, 64, &mut ns);
    assert_eq!(sent_to(&f, 0), vec![vec![0x90, 61, 64], vec![0x80, 61, 0]]);
}

/// Plan 5d-1 Ruling 23, Task 11 review m1: the target the installed
/// measurement plays stays through a load whose document no longer names
/// its port, and goes at the first load after the measurement ends.
#[test]
fn a_measured_midi_destination_target_stays_until_the_measurement_ends() {
    let f = PortFactory::default();
    let (mut engine, mut r) =
        Engine::new(EngineConfig::new(48_000.0), Box::new(f.clone())).unwrap();
    let (doc, seq) = port_doc("Port 0", 64 * Q);
    engine.load(&doc, seq).unwrap();
    let dest = *doc.instruments().keys().next().unwrap();
    engine
        .start_measure(&doc, dest, vec![0], 0)
        .unwrap()
        .unwrap();
    let mut ns = 0;
    blocks(&mut r, 1, 64, &mut ns);
    let (moved, seq) = port_doc("Port 1", 64 * Q);
    engine.load(&moved, seq).unwrap();
    assert!(has_port(&engine, "Port 0"), "{:?}", engine.targets());
    engine.stop_measure().unwrap();
    blocks(&mut r, 1, 64, &mut ns);
    engine.load(&moved, seq).unwrap();
    assert!(!has_port(&engine, "Port 0"), "{:?}", engine.targets());
    assert!(has_port(&engine, "Port 1"));
}
