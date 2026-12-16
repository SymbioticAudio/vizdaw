//! The input effect chain never allocates on the render path (plan 5g-1
//! Task 4; spec §3, §12.3 "`rt-check` covers the chain"): a lane with an
//! arpeggiator (latched, Up-Down, 2 octaves), a chord, a transpose, a
//! velocity and an Input Quantize plays thru and records while notes
//! arrive, through a chain change (the flush), another lane's arming (the
//! carry), a stop and a new play.

use core_engine::backend::AudioBackend;
use core_engine::engine::{Engine, EngineConfig};
use core_engine::fixtures::{Builder, Q};
use core_engine::input::{InputSpec, MidiIn, MidiInputSpec, port_key};
use core_engine::midi1::Midi1Msg;
use core_engine::offline::{FakeInput, OfflineBackend, OfflineSinks};
use core_engine::record::RecordRequest;
use core_engine::rt_check::{self, CountingAlloc};
use core_model::input_fx::{
    Arp, ArpMode, Euclid, EuclidOrder, EuclidSource, InputFx, InputFxKind, VelocityFx,
};
use core_model::time::Tick;

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

fn armed_block(b: &mut OfflineBackend, frames: u32) {
    rt_check::arm();
    b.block(frames);
    rt_check::disarm();
}

#[test]
fn the_input_chain_never_allocates() {
    let mut bld = Builder::new();
    let synth = bld.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, keys) = bld.sequence("Bar", "Keys", Some(synth)).unwrap();
    let pads = bld.lane(seq, "Pads", Some(synth)).unwrap();
    bld.notes(seq, pads, &[(0, 40, 0x8000, Q), (16 * Q, 41, 0x8000, Q)])
        .unwrap();
    let doc = bld.finish();
    let chain = |semis: i8| {
        let a = Arp {
            mode: ArpMode::UpDown,
            octaves: 2,
            latch: true,
            ..Arp::default()
        };
        vec![
            InputFx::new(InputFxKind::Velocity(VelocityFx {
                scale: 120,
                ..VelocityFx::default()
            })),
            InputFx::new(InputFxKind::Chord {
                intervals: vec![3, 7, 10],
            }),
            InputFx::new(InputFxKind::Arpeggiator(a)),
            InputFx::new(InputFxKind::Transpose { semitones: semis }),
            InputFx::new(InputFxKind::InputQuantize {
                grid: Tick(Q / 4),
                strength: 100,
            }),
        ]
    };
    let lane = |lane, port: &str, fx| MidiInputSpec {
        lane,
        acts_on: core_model::lane::FxActsOn::Input,
        port: Some(port_key(port)),
        channel: None,
        dest: Some(synth),
        thru: true,
        armed: true,
        fx,
        mpe: None,
    };
    let sinks = OfflineSinks::new(1 << 20).with_tone();
    let log = sinks.log();
    let (mut engine, renderer) = Engine::new(EngineConfig::new(48_000.0), Box::new(sinks)).unwrap();
    engine.set_inputs(InputSpec {
        midi: vec![lane(keys, "Keys", chain(0))],
        monitor: vec![],
    });
    engine.load(&doc, seq).unwrap();
    let midi = engine.midi_sender();
    let mut b = OfflineBackend::new(48_000.0, 512).with_input(FakeInput::Signals);
    b.start(renderer).unwrap();
    b.reserve(4096);
    let mut h = engine
        .start_recording(&RecordRequest {
            channels: vec![],
            range: None,
            ring_frames: 4800,
        })
        .unwrap();
    engine.play().unwrap();
    let before = rt_check::count();
    for i in 0..2_000u32 {
        armed_block(&mut b, 1 + (i * 37) % 1024);
        if i % 50 == 0 {
            log.drain();
            while h.midi.pop().is_ok() {}
        }
        if i % 9 == 0 {
            let on = i % 18 == 0;
            let msg = Midi1Msg::three(if on { 0x90 } else { 0x80 }, 48 + (i % 24) as u8, 100);
            midi.send(MidiIn {
                port: port_key("Keys").into(),
                host_ns: 0,
                msg,
            });
        }
        if i == 500 {
            // The chain changes: it flushes.
            engine.set_inputs(InputSpec {
                midi: vec![lane(keys, "Keys", chain(5))],
                monitor: vec![],
            });
            engine.load(&doc, seq).unwrap();
        }
        if i == 800 {
            // Another lane arms: Keys' chain is carried.
            engine.set_inputs(InputSpec {
                midi: vec![lane(keys, "Keys", chain(5)), lane(pads, "Pads", vec![])],
                monitor: vec![],
            });
            engine.load(&doc, seq).unwrap();
        }
        if i == 1200 {
            engine.stop().unwrap();
        }
        if i == 1300 {
            engine.play().unwrap();
        }
    }
    assert_eq!(
        rt_check::count() - before,
        0,
        "allocations in the input chain"
    );
    assert!(engine.counters().midi_fx_dropped < u64::MAX);
}

#[test]
fn euclid_blocks_do_not_allocate() {
    let mut bld = Builder::new();
    let synth = bld.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, keys) = bld.sequence("Bar", "Keys", Some(synth)).unwrap();
    let pads = bld.lane(seq, "Pads", Some(synth)).unwrap();
    bld.notes(seq, pads, &[(0, 40, 0x8000, Q)]).unwrap();
    let doc = bld.finish();
    let chain = |own: bool, hits: u8| {
        let e = Euclid {
            hits,
            gate: 150,
            source: if own {
                EuclidSource::Own { pitch: 36 }
            } else {
                EuclidSource::Held {
                    order: EuclidOrder::Up,
                    latch: true,
                }
            },
            ..Euclid::default()
        };
        vec![
            InputFx::new(InputFxKind::Euclidean(e)),
            InputFx::new(InputFxKind::Euclidean(Euclid {
                source: EuclidSource::Own { pitch: 40 },
                ..Euclid::default()
            })),
        ]
    };
    let lane = |lane, port: &str, fx| MidiInputSpec {
        lane,
        acts_on: core_model::lane::FxActsOn::Input,
        port: Some(port_key(port)),
        channel: None,
        dest: Some(synth),
        thru: true,
        armed: true,
        fx,
        mpe: None,
    };
    let sinks = OfflineSinks::new(1 << 20).with_tone();
    let log = sinks.log();
    let (mut engine, renderer) = Engine::new(EngineConfig::new(48_000.0), Box::new(sinks)).unwrap();
    engine.set_inputs(InputSpec {
        midi: vec![lane(keys, "Keys", chain(false, 3))],
        monitor: vec![],
    });
    engine.load(&doc, seq).unwrap();
    let midi = engine.midi_sender();
    let mut b = OfflineBackend::new(48_000.0, 512).with_input(FakeInput::Signals);
    b.start(renderer).unwrap();
    b.reserve(4096);
    engine.play().unwrap();
    let before = rt_check::count();
    for i in 0..2_000u32 {
        armed_block(&mut b, 1 + (i * 37) % 1024);
        if i % 50 == 0 {
            log.drain();
        }
        if i % 9 == 0 {
            let on = i % 18 == 0;
            let msg = Midi1Msg::three(if on { 0x90 } else { 0x80 }, 48 + (i % 24) as u8, 100);
            midi.send(MidiIn {
                port: port_key("Keys").into(),
                host_ns: 0,
                msg,
            });
        }
        if i == 500 {
            engine.set_inputs(InputSpec {
                midi: vec![lane(keys, "Keys", chain(true, 5))],
                monitor: vec![],
            });
            engine.load(&doc, seq).unwrap();
        }
        if i == 800 {
            engine.set_inputs(InputSpec {
                midi: vec![
                    lane(keys, "Keys", chain(true, 5)),
                    lane(pads, "Pads", vec![]),
                ],
                monitor: vec![],
            });
            engine.load(&doc, seq).unwrap();
        }
        if i == 1200 {
            engine.stop().unwrap();
        }
        if i == 1300 {
            engine.play().unwrap();
        }
    }
    assert_eq!(
        rt_check::count() - before,
        0,
        "allocations in the Euclidean stage"
    );
}

/// MIDI effects plan, Task 4: playback chains (a held Euclidean with a
/// transpose fed by the lane's notes, and an own Euclidean) never allocate
/// while they play, wrap, stop, locate, swap schedules and change chains.
#[test]
fn playback_chains_do_not_allocate() {
    use core_engine::fixtures::BAR;
    use core_model::command::{Command, LaneCmd};
    use core_model::lane::FxActsOn;
    let mut bld = Builder::new();
    let synth = bld.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, keys) = bld.sequence("Bar", "Keys", Some(synth)).unwrap();
    let pads = bld.lane(seq, "Pads", Some(synth)).unwrap();
    let many: Vec<(i64, u8, u16, i64)> = (0..32)
        .map(|i| (i * Q / 4, 48 + (i % 12) as u8, 0x8000, Q / 3))
        .collect();
    bld.notes(seq, keys, &many).unwrap();
    bld.notes(seq, pads, &[(4 * BAR, 40, 0x8000, Q)]).unwrap();
    let held = |semis: i8| {
        vec![
            InputFx::new(InputFxKind::Euclidean(Euclid {
                hits: 5,
                gate: 150,
                source: EuclidSource::Held {
                    order: EuclidOrder::Up,
                    latch: false,
                },
                ..Euclid::default()
            })),
            InputFx::new(InputFxKind::Transpose { semitones: semis }),
        ]
    };
    let own = vec![InputFx::new(InputFxKind::Euclidean(Euclid {
        gate: 200,
        velocity: Some(100),
        source: EuclidSource::Own { pitch: 36 },
        ..Euclid::default()
    }))];
    let set = |b: &mut Builder, lane, chain| {
        b.run(Command::Lane(LaneCmd::SetInputFx { seq, lane, chain }))
            .unwrap();
        b.run(Command::Lane(LaneCmd::SetFxActsOn {
            seq,
            lane,
            acts_on: FxActsOn::Playback,
        }))
        .unwrap();
    };
    set(&mut bld, keys, held(0));
    set(&mut bld, pads, own);
    let doc = bld.finish();
    let mut changed = Builder::from_doc(doc.clone());
    set(&mut changed, keys, held(7));
    let changed = changed.finish();
    let sinks = OfflineSinks::new(1 << 20).with_tone();
    let log = sinks.log();
    let (mut engine, renderer) = Engine::new(EngineConfig::new(48_000.0), Box::new(sinks)).unwrap();
    engine.load(&doc, seq).unwrap();
    let mut b = OfflineBackend::new(48_000.0, 512).with_input(FakeInput::Signals);
    b.start(renderer).unwrap();
    b.reserve(4096);
    engine
        .set_loop_range(Some((0, 2 * 96_000 + 7_000)))
        .unwrap();
    engine.play().unwrap();
    let before = rt_check::count();
    let mut heard = false;
    for i in 0..2_000u32 {
        armed_block(&mut b, 1 + (i * 37) % 1024);
        if i % 50 == 0 {
            heard |= log.drain().iter().any(|r| r.bytes().get(1) == Some(&36));
        }
        match i {
            // The chain changes: a new schedule and routes, flushed.
            500 => engine.load(&changed, seq).map(|_| ()).unwrap(),
            // The same document again: the schedule swaps, chains carry.
            800 => engine.load(&changed, seq).map(|_| ()).unwrap(),
            1000 => engine.locate_frame(30_000).unwrap(),
            1200 => engine.stop().unwrap(),
            1300 => engine.play().unwrap(),
            _ => {}
        }
    }
    assert_eq!(
        rt_check::count() - before,
        0,
        "allocations in the playback chains"
    );
    assert!(heard, "the own Euclidean played");
}

/// MIDI effects plan, Task 5: an armed playback-mode lane hears live input
/// through its one playback chain and records dry, playing and stopped,
/// through a flip to input mode and back, without allocating.
#[test]
fn shared_playback_chains_do_not_allocate() {
    use core_model::command::{Command, LaneCmd};
    use core_model::lane::FxActsOn;
    let mut bld = Builder::new();
    let synth = bld.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, keys) = bld.sequence("Bar", "Keys", Some(synth)).unwrap();
    let many: Vec<(i64, u8, u16, i64)> = (0..32)
        .map(|i| (i * Q / 4, 48 + (i % 12) as u8, 0x8000, Q / 3))
        .collect();
    bld.notes(seq, keys, &many).unwrap();
    let fx = vec![
        InputFx::new(InputFxKind::Euclidean(Euclid {
            hits: 5,
            gate: 150,
            source: EuclidSource::Held {
                order: EuclidOrder::AllAtOnce,
                latch: false,
            },
            ..Euclid::default()
        })),
        InputFx::new(InputFxKind::Transpose { semitones: 7 }),
        InputFx::new(InputFxKind::InputQuantize {
            grid: Tick(Q / 4),
            strength: 100,
        }),
    ];
    bld.run(Command::Lane(LaneCmd::SetInputFx {
        seq,
        lane: keys,
        chain: fx.clone(),
    }))
    .unwrap();
    let on = |b: &Builder, acts_on| {
        let mut b = b.clone();
        b.run(Command::Lane(LaneCmd::SetFxActsOn {
            seq,
            lane: keys,
            acts_on,
        }))
        .unwrap();
        b.finish()
    };
    let docs = [on(&bld, FxActsOn::Playback), on(&bld, FxActsOn::Input)];
    let spec = |acts_on| InputSpec {
        midi: vec![MidiInputSpec {
            lane: keys,
            acts_on,
            port: Some(port_key("Keys")),
            channel: None,
            dest: Some(synth),
            thru: true,
            armed: true,
            fx: fx.clone(),
            mpe: None,
        }],
        monitor: vec![],
    };
    let sinks = OfflineSinks::new(1 << 20).with_tone();
    let log = sinks.log();
    let (mut engine, renderer) = Engine::new(EngineConfig::new(48_000.0), Box::new(sinks)).unwrap();
    engine.set_inputs(spec(FxActsOn::Playback));
    engine.load(&docs[0], seq).unwrap();
    let midi = engine.midi_sender();
    let mut b = OfflineBackend::new(48_000.0, 512).with_input(FakeInput::Signals);
    b.start(renderer).unwrap();
    b.reserve(4096);
    let mut h = engine
        .start_recording(&RecordRequest {
            channels: vec![],
            range: None,
            ring_frames: 4800,
        })
        .unwrap();
    engine
        .set_loop_range(Some((0, 2 * 96_000 + 7_000)))
        .unwrap();
    engine.play().unwrap();
    let before = rt_check::count();
    let mut recorded = 0;
    for i in 0..2_000u32 {
        armed_block(&mut b, 1 + (i * 37) % 1024);
        if i % 50 == 0 {
            log.drain();
            while h.midi.pop().is_ok() {
                recorded += 1;
            }
        }
        if i % 7 == 0 {
            let down = i % 14 == 0;
            let msg = Midi1Msg::three(if down { 0x90 } else { 0x80 }, 60 + (i % 5) as u8, 100);
            midi.send(MidiIn {
                port: port_key("Keys").into(),
                host_ns: 0,
                msg,
            });
        }
        match i {
            // Flipped to input mode with keys held, and back.
            400 => {
                engine.set_inputs(spec(FxActsOn::Input));
                engine.load(&docs[1], seq).unwrap();
            }
            600 => {
                engine.set_inputs(spec(FxActsOn::Playback));
                engine.load(&docs[0], seq).unwrap();
            }
            // Stopped: the shared chain runs free on what is held.
            1000 => engine.stop().unwrap(),
            1400 => engine.play().unwrap(),
            _ => {}
        }
    }
    assert_eq!(
        rt_check::count() - before,
        0,
        "allocations in the shared playback chain"
    );
    assert!(recorded > 0, "live input was recorded");
}
