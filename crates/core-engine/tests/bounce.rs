//! The bounce renderer (plan 5f-2 Task 2; spec §9.1, §12.3; Rulings 4, 5,
//! 8, 13; pre-flight C1, I3, I6, I8).

use core_engine::backend::{AudioBackend, MidiPortInfo, StereoBuf};
use core_engine::bounce::{
    BounceSpec, BounceStats, HeardStem, SilentMidi, StemPoint, TAIL_QUIET_SECONDS, Window, bounce,
    window,
};
use core_engine::engine::{Engine, EngineConfig, SinkFactory};
use core_engine::fixtures::{Builder, Q};
use core_engine::graph::{EffectNode, InsertFactory, ProcessStatus, TestInserts, TestInstrument};
use core_engine::offline::{OfflineBackend, OfflineSinks};
use core_engine::schedule::TempoTable;
use core_media::caf::{CafWriter, WriteMode};
use core_media::stream::{DiskMode, MediaFile};
use core_model::automation::AutomationTarget;
use core_model::command::{Command, GroupCmd, MixerCmd};
use core_model::document::Document;
use core_model::event::{EventBody, EventSpec, Fade};
use core_model::format::BitDepth;
use core_model::ids::{AnyId, MediaId, PluginInstanceId, SeqId, StripId};
use core_model::mixer::{
    AuxSend, Output, ParamId, PluginSlot, StripKind, Swatch, db_to_gain, pan_gains,
};
use core_model::tempo::TempoMap;
use core_model::time::Tick;
use std::path::Path;
use std::sync::atomic::AtomicBool;

const QF: u64 = 24_000;
const FRAMES: u64 = 480_000;
const BLOCK: u32 = 512;

fn value(f: u64) -> f32 {
    ((f % 997) as f32 + 1.0) / 2000.0
}

/// The edge fade (plan release-fixes Task 7) at frame `i` of a region of
/// `n` frames without fades: a linear ramp over its first and last 72
/// frames (1.5 ms at 48 kHz).
fn edge(i: u64, n: u64) -> f32 {
    const E: u64 = 72;
    let mut g = 1.0;
    if i < E {
        g *= i as f32 / E as f32;
    }
    let left = n.saturating_sub(i);
    if left < E {
        g *= left as f32 / E as f32;
    }
    g
}

fn caf(path: &Path) {
    let mut w = CafWriter::create(path, 48_000, 2, BitDepth::Float32, WriteMode::Normal).unwrap();
    let data: Vec<f32> = (0..FRAMES).flat_map(|f| [value(f), -value(f)]).collect();
    w.write(&data).unwrap();
    w.finish().unwrap();
}

#[derive(Default)]
struct Opts {
    /// A bus "Latent" with a `latency=` insert (PDC leads on the region's path).
    latency: u32,
    /// An insert on master.
    master: Option<&'static str>,
    /// A post-fader send from the region's path to "Latent".
    send: bool,
    /// A fader ramp on the region's path from beat 1 to beat 5 (a point every
    /// eighth beat: runs split inside blocks), held after.
    ramp: bool,
    /// A written mute of the region's path at this tick.
    mute_at: Option<i64>,
    /// Notes on the built-in synth (its test tone).
    synth: bool,
}

/// One region at beat 1 (frames 100.. of the file) for 6 beats, plus `o`.
fn doc_with(o: Opts) -> (Document, SeqId) {
    let mut b = Builder::new();
    let (seq, lane) = b.sequence("Song", "Audio", None).unwrap();
    let m = b.media("Media/a.caf", FRAMES, 2).unwrap();
    b.region(
        seq,
        lane,
        Q,
        m,
        100,
        6 * QF,
        0.0,
        Fade::default(),
        Fade::default(),
    )
    .unwrap();
    let path = path_and_bus(b.doc()).0;
    if o.latency > 0 {
        let bus = b.bus("Latent").unwrap();
        b.insert(bus, TestInserts::plugin(&format!("latency={}", o.latency)))
            .unwrap();
        if o.send {
            b.mixer(MixerCmd::AddSend {
                strip: path,
                send: AuxSend::new(bus),
            })
            .unwrap();
        }
    }
    if let Some(p) = o.master {
        let ms = b.strip_of(StripKind::Master).unwrap();
        b.insert(ms, TestInserts::plugin(p)).unwrap();
    }
    let mut auto = Vec::new();
    if o.ramp {
        for k in 8..=40i64 {
            auto.push(EventSpec::new(
                Tick(k * Q / 8),
                EventBody::automation(
                    AutomationTarget::StripFader(path),
                    0.5 + (k % 8) as f64 / 16.0,
                ),
            ));
        }
    }
    if let Some(t) = o.mute_at {
        for (tick, v) in [(0, 0.0), (t, 1.0)] {
            auto.push(EventSpec::new(
                Tick(tick),
                EventBody::automation(AutomationTarget::StripMute(path), v),
            ));
        }
    }
    if !auto.is_empty() {
        let l = b.lane(seq, "Auto", None).unwrap();
        b.events(seq, l, auto).unwrap();
    }
    if o.synth {
        let d = b.dest("Synth", "builtin:synth", 0).unwrap();
        let l = b.lane(seq, "Keys", Some(d)).unwrap();
        b.notes(
            seq,
            l,
            &[(Q, 60, 0x8000, 4 * Q), (2 * Q, 67, 0x8000, 2 * Q)],
        )
        .unwrap();
    }
    (b.finish(), seq)
}

fn doc(latency: u32, master: Option<&'static str>) -> (Document, SeqId) {
    doc_with(Opts {
        latency,
        master,
        ..Opts::default()
    })
}

struct Rig {
    engine: Engine,
    out: OfflineBackend,
    _dir: tempfile::TempDir,
}

fn rig_with(doc: &Document, seq: SeqId, sinks: Box<dyn SinkFactory>) -> Rig {
    rig_of(doc, seq, sinks, Box::new(TestInserts::new()))
}

fn rig_of(
    doc: &Document,
    seq: SeqId,
    sinks: Box<dyn SinkFactory>,
    inserts: Box<dyn InsertFactory>,
) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    caf(&dir.path().join("a.caf"));
    let mut cfg = EngineConfig::new(48_000.0);
    cfg.disk = DiskMode::Manual;
    let (mut engine, renderer) = Engine::new(cfg, sinks).unwrap();
    engine.set_insert_factory(inserts);
    engine.set_media(vec![MediaFile {
        id: MediaId(0),
        path: dir.path().join("a.caf"),
    }]);
    engine.load(doc, seq).unwrap();
    let mut out = OfflineBackend::new(48_000.0, BLOCK);
    out.start(renderer).unwrap();
    out.reserve(4096);
    Rig {
        engine,
        out,
        _dir: dir,
    }
}

fn rig(doc: &Document, seq: SeqId) -> Rig {
    rig_with(doc, seq, Box::new(OfflineSinks::new(64)))
}

/// Every source's left and right channels; the sink must receive exactly
/// `stats.frames` frames per source (Ruling 4, pre-flight I8).
#[allow(clippy::type_complexity)]
fn run_lr(r: &mut Rig, spec: &BounceSpec) -> (Vec<(Vec<f32>, Vec<f32>)>, BounceStats) {
    let sources = usize::from(spec.mix) + spec.stems.len() + spec.heard_stems.len();
    let mut got = vec![(Vec::new(), Vec::new()); sources];
    let stats = bounce(
        &mut r.engine,
        &mut r.out,
        spec,
        BLOCK,
        &mut |k, l, rt| {
            got[k].0.extend_from_slice(l);
            got[k].1.extend_from_slice(rt);
            Ok(())
        },
        &mut |_| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    for (k, g) in got.iter().enumerate() {
        assert_eq!(
            g.0.len() as u64,
            stats.frames,
            "source {k}: exactly the bounce's frames"
        );
        assert_eq!(g.1.len() as u64, stats.frames);
    }
    (got, stats)
}

/// The left channels.
fn run(r: &mut Rig, spec: &BounceSpec) -> (Vec<Vec<f32>>, BounceStats) {
    let (got, stats) = run_lr(r, spec);
    (got.into_iter().map(|g| g.0).collect(), stats)
}

fn spec(end_beats: i64) -> BounceSpec {
    BounceSpec {
        mix: true,
        stems: vec![],
        heard_stems: vec![],
        stem_point: StemPoint::Post,
        start: Tick::ZERO,
        end: Tick(end_beats * Q),
        tail_cap: 480_000,
        to_cap: false,
    }
}

/// The region's AudioPath strip and (once added) the "Latent" bus.
fn path_and_bus(d: &Document) -> (StripId, StripId) {
    let find = |want: fn(&StripKind) -> bool| {
        d.mixer()
            .order()
            .iter()
            .copied()
            .find(|s| d.mixer().strip(*s).is_ok_and(|x| want(&x.kind)))
    };
    (
        find(|k| matches!(k, StripKind::AudioPath(_))).unwrap(),
        find(|k| matches!(k, StripKind::Bus)).unwrap_or(StripId(u64::MAX)),
    )
}

#[test]
fn the_mix_is_the_region_as_heard_with_and_without_latency() {
    for l in [0, 1000] {
        let (d, seq) = doc(l, None);
        let mut r = rig(&d, seq);
        let (got, stats) = run(&mut r, &spec(8));
        let mix = &got[0];
        assert_eq!(stats.range, 8 * QF);
        assert_eq!(
            stats.frames,
            8 * QF,
            "silence after the range: no tail (L = {l})"
        );
        assert!(
            mix[..QF as usize].iter().all(|x| *x == 0.0),
            "nothing before beat 1 (L = {l})"
        );
        // Past the edge fade (frame 100 of the region).
        let k = mix[(QF + 100) as usize] / value(200);
        assert!(k > 0.1, "the strip's pan law is a constant");
        for i in 0..(6 * QF) {
            let want = k * value(100 + i) * edge(i, 6 * QF);
            assert!(
                (mix[(QF + i) as usize] - want).abs() < 1e-6,
                "L = {l}, frame {i}"
            );
        }
    }
}

/// Pre-flight C1: the range ends mid-block (7.5 beats), a fader ramp splits
/// runs inside blocks, and a send feeds the latent bus; every frame of the
/// whole file lines up.
#[test]
fn stems_line_up_and_add_up_to_the_mix() {
    let (d, seq) = doc_with(Opts {
        latency: 1000,
        send: true,
        ramp: true,
        ..Opts::default()
    });
    let (path, bus) = path_and_bus(&d);
    let mut r = rig(&d, seq);
    let end = BounceSpec {
        stems: vec![path, bus],
        end: Tick(15 * Q / 2),
        ..spec(0)
    };
    let (got, stats) = run(&mut r, &end);
    assert_eq!(stats.range, 15 * QF / 2);
    assert_ne!(
        stats.range % u64::from(BLOCK),
        0,
        "the range ends inside a block"
    );
    for (k, stem) in got[1..].iter().enumerate() {
        assert!(
            stem[..QF as usize].iter().all(|x| *x == 0.0),
            "stem {k} starts at beat 1 too"
        );
        // Past the edge fade's first frame, which is 0.
        assert!(stem[QF as usize + 1] != 0.0, "stem {k} sounds at beat 1");
    }
    for f in 0..got[0].len() {
        let sum: f32 = got[1..].iter().map(|s| s[f]).sum();
        assert!(
            (sum - got[0][f]).abs() < 1e-5,
            "frame {f}: stems sum to the mix at 0 dB master"
        );
    }
    // The ramp really moved the fader: the path's stem is not a constant times the media.
    let k0 = got[1][(QF + 100) as usize] / value(200);
    // Beat 3.5 is the point k = 28 (0.75); beat 1 is k = 8 (0.5).
    let k1 = got[1][(7 * QF / 2) as usize] / value(100 + 5 * QF / 2);
    assert!((k0 - k1).abs() > 1e-3, "{k0} vs {k1}");
}

/// Spec §12.3 "a bounce equals an offline render", at engine level and
/// deterministic (workers 0, deadline None): the mix equals a plain
/// play-and-render of the same document with its first L frames dropped.
/// Master's `gain=0.5` insert keeps the plain render below its clamp (the
/// ramp's fader values reach above unity: unhalved it peaks at 1.15).
#[test]
fn a_bounce_equals_a_plain_offline_render() {
    let (d, seq) = doc_with(Opts {
        latency: 700,
        master: Some("gain=0.5"),
        ramp: true,
        synth: true,
        ..Opts::default()
    });
    let end = Tick(15 * Q / 2);
    let mut a = rig_with(&d, seq, Box::new(OfflineSinks::new(1 << 12).with_tone()));
    let (got, stats) = run(&mut a, &BounceSpec { end, ..spec(0) });
    let mut b = rig_with(&d, seq, Box::new(OfflineSinks::new(1 << 12).with_tone()));
    b.engine.play().unwrap();
    let l = b.engine.latency_frames();
    assert_eq!(l, 700);
    let mut plain = Vec::new();
    while (plain.len() as u64) < l + stats.range {
        b.engine.streamer().service();
        b.out.block(BLOCK);
        plain.extend_from_slice(b.out.output(BLOCK).0);
    }
    let plain = &plain[l as usize..(l + stats.range) as usize];
    assert!(plain.iter().any(|x| *x != 0.0));
    assert!(
        plain.iter().all(|x| x.abs() < 1.0),
        "below the clamp, so the two compare"
    );
    for (f, (x, y)) in got[0].iter().zip(plain).enumerate() {
        assert_eq!(x, y, "frame {f}");
    }
}

/// Owner answers 2026-11-02 and 2026-11-03 (Ruling 5): a heard stem (Add to
/// project) respects mute and solo along its way to master, also through a
/// muted bus; a file stem does not; unmuted they are equal.
#[test]
fn heard_stems_respect_mute_and_solo_and_file_stems_do_not() {
    for how in ["mute", "solo another strip", "mute the bus it plays into"] {
        let (d, seq) = doc(1000, None);
        let (path, bus) = path_and_bus(&d);
        let mut b = Builder::from_doc(d);
        match how {
            "mute" => b.mixer(MixerCmd::SetMute {
                strip: path,
                mute: true,
            }),
            "solo another strip" => b.mixer(MixerCmd::SetSolo {
                strip: bus,
                solo: true,
            }),
            _ => {
                b.mixer(MixerCmd::SetOutput {
                    strip: path,
                    output: Output::Bus(bus),
                })
                .unwrap();
                b.mixer(MixerCmd::SetMute {
                    strip: bus,
                    mute: true,
                })
            }
        }
        .unwrap();
        let d = b.finish();
        let heard = HeardStem::of(d.mixer(), path);
        if how == "mute the bus it plays into" {
            assert!(heard.chain.contains(&bus), "{heard:?}");
        }
        let mut r = rig(&d, seq);
        let (got, stats) = run(
            &mut r,
            &BounceSpec {
                stems: vec![path],
                heard_stems: vec![heard],
                ..spec(8)
            },
        );
        assert_eq!(stats.frames, 8 * QF, "{how}");
        assert!(
            got[0].iter().all(|x| *x == 0.0),
            "{how}: the mix is as heard"
        );
        assert!(
            got[1][QF as usize + 1] != 0.0,
            "{how}: the file stem ignores it"
        );
        assert!(
            got[2].iter().all(|x| *x == 0.0),
            "{how}: the heard stem is silent"
        );
    }
    let (d, seq) = doc(1000, None);
    let (path, _) = path_and_bus(&d);
    let mut r = rig(&d, seq);
    let heard = HeardStem::of(d.mixer(), path);
    let (got, _) = run(
        &mut r,
        &BounceSpec {
            stems: vec![path],
            heard_stems: vec![heard],
            ..spec(8)
        },
    );
    assert!(got[2][QF as usize + 1] != 0.0);
    assert_eq!(
        got[1], got[2],
        "unmuted, the heard stem is the file stem, sample for sample"
    );
}

/// Pre-flight C1: a mute written inside a block cuts the heard stem where
/// it cuts the mix; the file stem plays on.
#[test]
fn a_written_mute_cuts_the_heard_stem_where_it_cuts_the_mix() {
    // 3 beats + 320 ticks = frame 72 500, inside block 141.
    let at = 3 * Q + 320;
    let (d, seq) = doc_with(Opts {
        latency: 1000,
        mute_at: Some(at),
        ..Opts::default()
    });
    let (path, _) = path_and_bus(&d);
    let mut r = rig(&d, seq);
    let heard = HeardStem::of(d.mixer(), path);
    let (got, _) = run(
        &mut r,
        &BounceSpec {
            stems: vec![path],
            heard_stems: vec![heard],
            ..spec(8)
        },
    );
    let (mix, file, inplace) = (&got[0], &got[1], &got[2]);
    let cut = (QF as usize..mix.len())
        .find(|f| mix[*f..].iter().all(|x| *x == 0.0))
        .unwrap();
    assert!(
        cut.abs_diff(72_500) <= 32,
        "the mix cuts at the written mute: {cut}"
    );
    assert_ne!(cut % BLOCK as usize, 0, "inside a block");
    assert!(
        inplace[cut - 1] != 0.0 && inplace[cut..].iter().all(|x| *x == 0.0),
        "the heard stem cuts at {cut} too"
    );
    assert_eq!(
        &inplace[..cut],
        &file[..cut],
        "and is the file stem before it"
    );
    assert!(
        file[cut] != 0.0 && file[(6 * QF) as usize] != 0.0,
        "the file stem plays on"
    );
}

/// Owner answer 3 (Ruling 5): a mute written on the latent bus a track
/// plays into cuts the track's heard stem on the mix's own frame: each
/// chain strip's gate is read at its own feed arrival (here 1000 frames
/// after the track's). The file stem plays on.
#[test]
fn a_written_bus_mute_cuts_the_heard_stem_where_it_cuts_the_mix() {
    let (d, seq) = doc(1000, None);
    let (path, bus) = path_and_bus(&d);
    let mut b = Builder::from_doc(d);
    b.mixer(MixerCmd::SetOutput {
        strip: path,
        output: Output::Bus(bus),
    })
    .unwrap();
    let l = b.lane(seq, "Auto", None).unwrap();
    let at = 3 * Q + 320;
    let points = [(0, 0.0), (at, 1.0)]
        .into_iter()
        .map(|(t, v)| {
            EventSpec::new(
                Tick(t),
                EventBody::automation(AutomationTarget::StripMute(bus), v),
            )
        })
        .collect();
    b.events(seq, l, points).unwrap();
    let d = b.finish();
    let heard = HeardStem::of(d.mixer(), path);
    assert!(heard.chain.contains(&bus), "{heard:?}");
    let mut r = rig(&d, seq);
    let (got, _) = run(
        &mut r,
        &BounceSpec {
            stems: vec![path],
            heard_stems: vec![heard],
            ..spec(8)
        },
    );
    let (mix, file, inplace) = (&got[0], &got[1], &got[2]);
    let cut = (QF as usize..mix.len())
        .find(|f| mix[*f..].iter().all(|x| *x == 0.0))
        .unwrap();
    assert!(
        cut.abs_diff(72_500) <= 32,
        "the mix cuts at the bus's written mute: {cut}"
    );
    assert!(
        inplace[cut - 1] != 0.0 && inplace[cut..].iter().all(|x| *x == 0.0),
        "the heard stem cuts at {cut} too"
    );
    assert_eq!(
        &inplace[..cut],
        &file[..cut],
        "and is the file stem before it"
    );
    assert!(file[cut] != 0.0, "the file stem plays on");
}

#[test]
fn a_silent_end_adds_no_tail() {
    let (d, seq) = doc(0, None);
    let mut r = rig(&d, seq);
    let (_, stats) = run(&mut r, &spec(7));
    assert_eq!(stats.tail, 0, "the range ends where the region does");
    assert_eq!(stats.frames, 7 * QF);
}

#[test]
fn a_ring_is_kept_to_its_last_loud_frame() {
    let (d, seq) = doc(0, Some("ring=12000"));
    let mut r = rig(&d, seq);
    let (got, stats) = run(&mut r, &spec(7));
    assert_eq!(
        stats.tail, 12_000,
        "the ring after the region's end at the range end"
    );
    assert!(got[0][(stats.frames - 1) as usize].abs() > 0.1);
    assert!(stats.frames < 7 * QF + 12_000 + (TAIL_QUIET_SECONDS * 48_000.0) as u64);
}

/// To the limit, the silence and all: a repeat may follow it.
#[test]
fn a_render_to_the_cap_does_not_stop_at_silence() {
    for ring in [None, Some("ring=12000")] {
        let (d, seq) = doc(0, ring);
        let mut r = rig(&d, seq);
        let (got, stats) = run(
            &mut r,
            &BounceSpec {
                tail_cap: 100_001,
                to_cap: true,
                ..spec(7)
            },
        );
        assert_eq!((stats.tail, stats.frames), (100_001, 7 * QF + 100_001));
        let (d, seq) = doc(0, ring);
        let (short, _) = run(&mut rig(&d, seq), &spec(7));
        let (same, rest) = got[0].split_at(short[0].len());
        assert!(same == short[0].as_slice());
        assert!(rest.iter().all(|x| *x == 0.0));
    }
}

#[test]
fn endless_noise_stops_at_the_cap() {
    let (d, seq) = doc(0, Some("noise=3"));
    let mut r = rig(&d, seq);
    let (_, stats) = run(
        &mut r,
        &BounceSpec {
            tail_cap: 30_000,
            ..spec(7)
        },
    );
    assert_eq!(stats.tail, 30_000);
    assert_eq!(stats.frames, 7 * QF + 30_000);
}

#[test]
fn a_zero_cap_is_the_range() {
    let (d, seq) = doc(0, Some("noise=3"));
    let mut r = rig(&d, seq);
    let (_, stats) = run(
        &mut r,
        &BounceSpec {
            tail_cap: 0,
            ..spec(7)
        },
    );
    assert_eq!(stats.frames, 7 * QF);
}

#[test]
fn a_selection_starts_mid_song() {
    let (d, seq) = doc(1000, None);
    let mut r = rig(&d, seq);
    // A stem too: it sounds across the end-of-playing split (120 000 frames
    // is not a block multiple), so every run of the last block is in it.
    let stem = path_and_bus(&d).0;
    let (got, stats) = run(
        &mut r,
        &BounceSpec {
            stems: vec![stem],
            start: Tick(3 * Q),
            end: Tick(5 * Q),
            ..spec(0)
        },
    );
    assert_eq!(stats.range, 2 * QF);
    assert_ne!(stats.range % u64::from(BLOCK), 0);
    let k = got[0][0] / value(100 + 2 * QF);
    let ks = got[1][0] / value(100 + 2 * QF);
    for i in 0..(2 * QF) {
        assert!(
            (got[0][i as usize] - k * value(100 + 2 * QF + i)).abs() < 1e-6,
            "frame {i}"
        );
        assert!(
            (got[1][i as usize] - ks * value(100 + 2 * QF + i)).abs() < 1e-6,
            "stem frame {i}"
        );
    }
}

/// Owner answer 1, Ruling 13: the mix is read before the master's hard
/// clamp, both signs.
#[test]
fn a_hot_mix_keeps_its_overs_before_the_clamp() {
    let (d, seq) = doc(0, Some("gain=8"));
    let mut r = rig(&d, seq);
    let (got, stats) = run_lr(&mut r, &spec(7));
    let (l, rt) = &got[0];
    assert!(l.iter().any(|x| *x > 1.0), "positive overs kept");
    assert!(rt.iter().any(|x| *x < -1.0), "negative overs kept");
    assert_eq!(stats.nonfinite, 0);
}

/// Ruling 8 (pre-flight I3): wrapped in `SilentMidi`, a lane on an external
/// MIDI destination sends nothing; the same document unwrapped does.
#[test]
fn external_midi_is_silent_in_a_bounce() {
    let mut b = Builder::new();
    let ext = b.dest("Hardware", "Ext Port", 0).unwrap();
    let (seq, lane) = b.sequence("Song", "Keys", Some(ext)).unwrap();
    b.notes(seq, lane, &[(0, 60, 0x8000, Q), (2 * Q, 64, 0x8000, Q)])
        .unwrap();
    let d = b.finish();
    let port = || {
        OfflineSinks::new(256).with_ports(vec![MidiPortInfo {
            name: "Ext Port".into(),
            short: String::new(),
            unique_id: None,
        }])
    };
    let plain = port();
    let log = plain.log();
    let mut r = rig_with(&d, seq, Box::new(plain));
    run(&mut r, &spec(4));
    assert!(
        log.drain().iter().any(|x| x.bytes().first() == Some(&0x90)),
        "unwrapped, the note-ons go out"
    );
    let silent = port();
    let log = silent.log();
    let mut r = rig_with(&d, seq, Box::new(SilentMidi(silent)));
    let (_, stats) = run(&mut r, &spec(4));
    assert_eq!(stats.range, 4 * QF);
    assert!(log.drain().is_empty(), "nothing reaches the destination");
}

#[test]
fn cancel_and_an_empty_range_stop_cleanly() {
    let (d, seq) = doc(0, None);
    let mut r = rig(&d, seq);
    let e = bounce(
        &mut r.engine,
        &mut r.out,
        &spec(8),
        BLOCK,
        &mut |_, _, _| Ok(()),
        &mut |_| {},
        &AtomicBool::new(true),
    );
    assert!(matches!(
        e,
        Err(core_engine::bounce::BounceError::Cancelled)
    ));
    let e = bounce(
        &mut r.engine,
        &mut r.out,
        &BounceSpec {
            start: Tick(Q),
            end: Tick(Q),
            ..spec(8)
        },
        BLOCK,
        &mut |_, _, _| Ok(()),
        &mut |_| {},
        &AtomicBool::new(false),
    );
    assert!(matches!(e, Err(core_engine::bounce::BounceError::Empty)));
    let e = bounce(
        &mut r.engine,
        &mut r.out,
        &spec(8),
        BLOCK,
        &mut |_, _, _| Err("disk full".into()),
        &mut |_| {},
        &AtomicBool::new(false),
    );
    assert!(matches!(e, Err(core_engine::bounce::BounceError::Sink(m)) if m == "disk full"));
    // A Play that never reaches the renderer has its own words (final
    // review T2-M2), not the engine's Busy.
    assert_eq!(
        core_engine::bounce::BounceError::NotRolling.to_string(),
        "the transport did not start"
    );
}

/// Final review T2-M1 (guards Task 2's deviation 3): a range shorter than
/// a block (100 ticks, under 1024 frames) is exact, the sink gets exactly
/// its frames, and a second bounce on the same engine equals the first.
#[test]
fn a_range_shorter_than_a_block_bounces() {
    let (d, seq) = doc(0, None);
    let mut r = rig(&d, seq);
    let short = BounceSpec {
        start: Tick(2 * Q),
        end: Tick(2 * Q + 100),
        tail_cap: 0,
        ..spec(0)
    };
    let want = r.engine.tick_frame(Tick(2 * Q + 100)) - r.engine.tick_frame(Tick(2 * Q));
    assert!(want > 0 && want < u64::from(BLOCK), "{want} frames");
    let (first, stats) = run_lr(&mut r, &short);
    assert_eq!((stats.range, stats.frames), (want, want));
    assert!(
        first[0].0.iter().any(|x| x.abs() > 1e-3),
        "the region sounds"
    );
    let (second, again) = run_lr(&mut r, &short);
    assert_eq!(again, stats);
    assert_eq!(second, first, "the same engine bounces it again alike");
}

/// `d` with its region's path the only member of a VCA at `gain_db`.
fn with_vca(d: &Document, gain_db: f64) -> Document {
    let path = path_and_bus(d).0;
    let mut b = Builder::from_doc(d.clone());
    let r = b
        .run(Command::Groups(GroupCmd::NewVca {
            name: "V".into(),
            colour: Swatch::Green,
            members: vec![path],
        }))
        .unwrap();
    let Some(AnyId::Vca(v)) = r.created.first().copied() else {
        panic!("no VCA: {:?}", r.created);
    };
    b.run(Command::Groups(GroupCmd::SetVcaLevel { vca: v, gain_db }))
        .unwrap();
    b.finish()
}

/// The mix of `d` bounced, then rendered by plain live blocks (after the
/// graph's latency), over the same range.
fn bounced_and_live(d: &Document, seq: SeqId) -> (Vec<f32>, Vec<f32>) {
    let end = Tick(15 * Q / 2);
    let mut a = rig(d, seq);
    let (got, stats) = run(&mut a, &BounceSpec { end, ..spec(0) });
    let mut b = rig(d, seq);
    b.engine.play().unwrap();
    let l = b.engine.latency_frames();
    let mut live = Vec::new();
    while (live.len() as u64) < l + stats.range {
        b.engine.streamer().service();
        b.out.block(BLOCK);
        live.extend_from_slice(b.out.output(BLOCK).0);
    }
    let live = live[l as usize..(l + stats.range) as usize].to_vec();
    let mix = got.into_iter().next().unwrap();
    (mix[..live.len()].to_vec(), live)
}

/// Asserts `a` and `b` hold the same samples, naming the first that differs.
fn same(a: &[f32], b: &[f32], what: &str) {
    assert_eq!(a.len(), b.len(), "{what}: lengths");
    if let Some(f) = a
        .iter()
        .zip(b)
        .position(|(x, y)| x.to_bits() != y.to_bits())
    {
        panic!("{what}: frame {f}: {} vs {}", a[f], b[f]);
    }
}

/// Spec §2a: the live engine, the offline bounce and the render use the
/// same sum. A −6 dB VCA on the region's path gives the same samples in a
/// bounce and in live blocks, and the same as the path's own fader at −6;
/// under fader automation (each commit sums the VCA) bounce and live
/// agree, at −6 dB from the same song without the VCA.
#[test]
fn live_bounce_and_render_agree_with_a_vca() {
    let (plain, seq) = doc(0, None);
    let (mix, live) = bounced_and_live(&with_vca(&plain, -6.0), seq);
    assert!(mix.iter().any(|x| *x != 0.0));
    same(&mix, &live, "bounce and live blocks");
    let mut b = Builder::from_doc(plain.clone());
    let path = path_and_bus(b.doc()).0;
    b.mixer(MixerCmd::SetGain {
        strip: path,
        gain_db: -6.0,
    })
    .unwrap();
    let (by_fader, _) = bounced_and_live(&b.finish(), seq);
    same(&mix, &by_fader, "the same as the own fader at −6");

    let (ramped, seq) = doc_with(Opts {
        master: Some("gain=0.5"),
        ramp: true,
        ..Opts::default()
    });
    let (mix, live) = bounced_and_live(&with_vca(&ramped, -6.0), seq);
    same(&mix, &live, "bounce and live blocks, automated");
    let (unscaled, _) = bounced_and_live(&ramped, seq);
    let g = db_to_gain(-6.0) as f32;
    assert!(unscaled.iter().any(|x| *x != 0.0));
    for (f, (x, y)) in mix.iter().zip(&unscaled).enumerate() {
        assert!(
            (x - y * g).abs() <= 1e-5 * (1.0 + y.abs()),
            "frame {f}: {x} vs {}",
            y * g
        );
    }
}

/// Ruling 19: the metronome never reaches a bounce. With the live
/// engine's click on, a bounce of the same song is the same, sample for
/// sample, as one with it off; live blocks over the same span click.
#[test]
fn clicks_never_reach_a_bounce() {
    use core_engine::metronome::ClickSpec;
    let (d, seq) = doc(0, None);
    let end = Tick(15 * Q / 2);
    let bounced = |click: bool| {
        let mut r = rig(&d, seq);
        r.engine.set_click(ClickSpec {
            on: click,
            gain: 1.0,
            record_only: false,
        });
        let (got, stats) = run(&mut r, &BounceSpec { end, ..spec(0) });
        (got.into_iter().next().unwrap(), stats)
    };
    let (with, stats) = bounced(true);
    let (without, _) = bounced(false);
    assert!(without.iter().any(|x| *x != 0.0));
    same(&with, &without, "a bounce with the click on and off");
    let mut b = rig(&d, seq);
    b.engine.set_click(ClickSpec {
        on: true,
        gain: 1.0,
        record_only: false,
    });
    b.engine.play().unwrap();
    let mut live = Vec::new();
    while (live.len() as u64) < stats.range {
        b.engine.streamer().service();
        b.out.block(BLOCK);
        live.extend_from_slice(b.out.output(BLOCK).0);
    }
    live.truncate(stats.range as usize);
    let n = live.len();
    assert!(
        live.iter().zip(&with[..n]).any(|(x, y)| x != y),
        "live blocks click"
    );
}

/// The first frame of `x` that is not silent.
fn first_sound(x: &[f32]) -> Option<usize> {
    x.iter().position(|v| *v != 0.0)
}

/// The centred gain of a strip at 0 dB, per channel: the pan law's −3 dB.
fn centre() -> (f32, f32) {
    let (l, r) = pan_gains(0.0);
    (l as f32, r as f32)
}

/// The stem of `strip` at `point`, both channels.
fn stem_at(
    d: &Document,
    seq: SeqId,
    strip: StripId,
    point: StemPoint,
    beats: i64,
) -> (Vec<f32>, Vec<f32>) {
    let mut r = rig(d, seq);
    let (got, _) = run_lr(
        &mut r,
        &BounceSpec {
            mix: false,
            stems: vec![strip],
            stem_point: point,
            ..spec(beats)
        },
    );
    got.into_iter().next().unwrap()
}

/// Bounce in place, decision 1: the tap is before the fader, the pan and
/// the mute. A centred strip at 0 dB still applies the pan law (−3 dB), so
/// its post stem is the pre stem times exactly that, bit for bit.
#[test]
fn a_pre_stem_ignores_fader_pan_and_mute() {
    let (plain, seq) = doc(0, None);
    let path = path_and_bus(&plain).0;
    let mut b = Builder::from_doc(plain.clone());
    for cmd in [
        MixerCmd::SetGain {
            strip: path,
            gain_db: -12.0,
        },
        MixerCmd::SetPan {
            strip: path,
            pan: 0.5,
        },
        MixerCmd::SetMute {
            strip: path,
            mute: true,
        },
    ] {
        b.mixer(cmd).unwrap();
    }
    let moved = b.finish();
    let pre = stem_at(&moved, seq, path, StemPoint::Pre, 8);
    let untouched = stem_at(&plain, seq, path, StemPoint::Pre, 8);
    same(&pre.0, &untouched.0, "the pre stem, left");
    same(&pre.1, &untouched.1, "the pre stem, right");
    // The media itself, at full level.
    assert_eq!(pre.0[(QF + 100) as usize], value(200));
    assert_eq!(pre.1[(QF + 100) as usize], -value(200));
    let post = stem_at(&plain, seq, path, StemPoint::Post, 8);
    let (gl, gr) = centre();
    let scaled = |x: &[f32], g: f32| x.iter().map(|v| v * g).collect::<Vec<f32>>();
    same(&scaled(&pre.0, gl), &post.0, "the post stem, left");
    same(&scaled(&pre.1, gr), &post.1, "the post stem, right");
}

/// A gain whose only parameter is its level, applied on the frame it is
/// sent for.
struct Level {
    gain: f32,
    next: Vec<(u32, f32)>,
}

impl EffectNode for Level {
    fn latency(&self) -> u32 {
        0
    }
    fn process(&mut self, frames: u32, io: &mut StereoBuf, _: Option<&StereoBuf>) -> ProcessStatus {
        for i in 0..frames {
            if let Some(x) = self.next.iter().rfind(|x| x.0 == i) {
                self.gain = x.1;
            }
            io.left[i as usize] *= self.gain;
            io.right[i as usize] *= self.gain;
        }
        self.next.clear();
        ProcessStatus::Ok
    }
    fn reset(&mut self) {}
    fn automate(&mut self, frame: u32, _: ParamId, normalized: f64) -> bool {
        self.next.push((frame, normalized as f32));
        true
    }
}

/// Makes every insert a [`Level`], its automation held between points.
struct Levels;

impl InsertFactory for Levels {
    fn make(&mut self, _: &PluginSlot, _: f64, _: u32) -> Result<Box<dyn EffectNode>, String> {
        Ok(Box::new(Level {
            gain: 1.0,
            next: Vec::new(),
        }))
    }
    fn param_stepped(&self, _: PluginInstanceId, _: ParamId) -> bool {
        true
    }
}

#[test]
fn a_pre_stem_has_the_inserts_and_their_automation() {
    let (d, seq) = doc(0, None);
    let path = path_and_bus(&d).0;
    let mut b = Builder::from_doc(d);
    let id = b.insert(path, TestInserts::plugin("level")).unwrap();
    let auto = b.lane(seq, "Level", None).unwrap();
    let target = AutomationTarget::PluginParam(id, ParamId(0));
    b.events(
        seq,
        auto,
        vec![
            EventSpec::new(Tick(0), EventBody::automation(target, 1.0)),
            EventSpec::new(Tick(2 * Q), EventBody::automation(target, 0.5)),
        ],
    )
    .unwrap();
    let d = b.finish();
    let mut r = rig_of(&d, seq, Box::new(OfflineSinks::new(64)), Box::new(Levels));
    let (got, _) = run(
        &mut r,
        &BounceSpec {
            mix: false,
            stems: vec![path],
            stem_point: StemPoint::Pre,
            tail_cap: 0,
            ..spec(4)
        },
    );
    // The region starts at beat 1, on frame 100 of its file.
    let full = |f: u64| value(100 + f - QF);
    assert_eq!(got[0][47_999], full(47_999), "full level before beat 2");
    assert_eq!(got[0][48_000], full(48_000) * 0.5, "half from beat 2");
    assert_eq!(got[0].len(), 96_000);
    assert_eq!(got[0][95_999], full(95_999) * 0.5, "and at beat 4's end");
}

/// With latency on the strip itself both taps line up; a strip tapped at
/// both points in one bounce gives each source its own.
#[test]
fn a_pre_stem_starts_where_the_post_stem_does() {
    let (d, seq) = doc(0, None);
    let path = path_and_bus(&d).0;
    let mut b = Builder::from_doc(d);
    b.insert(path, TestInserts::plugin("latency=512")).unwrap();
    let d = b.finish();
    let pre = stem_at(&d, seq, path, StemPoint::Pre, 8).0;
    let post = stem_at(&d, seq, path, StemPoint::Post, 8).0;
    // The edge fade's first frame is 0.
    assert_eq!(first_sound(&post), Some(QF as usize + 1));
    assert_eq!(first_sound(&pre), first_sound(&post));

    let mut r = rig(&d, seq);
    let (got, _) = run(
        &mut r,
        &BounceSpec {
            mix: false,
            stems: vec![path],
            heard_stems: vec![HeardStem::of(d.mixer(), path)],
            stem_point: StemPoint::Pre,
            ..spec(8)
        },
    );
    same(&got[0], &pre, "the pre stem beside a heard stem");
    same(&got[1], &post, "the heard stem stays after the fader");
}

/// A sidechain's key that arrives late holds the strip back though its own
/// inserts add nothing: both taps allow for that too.
#[test]
fn a_pre_stem_behind_a_late_key_starts_where_the_post_stem_does() {
    let (d, seq) = doc(0, None);
    let path = path_and_bus(&d).0;
    let mut b = Builder::from_doc(d);
    let (key, _) = b
        .plugin_dest("Key", TestInstrument::plugin("synth"))
        .unwrap();
    let keys = b.lane(seq, "Key", Some(key)).unwrap();
    b.notes(seq, keys, &[(4 * Q, 60, 0xFFFF, Q)]).unwrap();
    let source = b.strip_of(StripKind::Instrument(key)).unwrap();
    b.insert(source, TestInserts::plugin("latency=512"))
        .unwrap();
    let duck = b.insert(path, TestInserts::plugin("duck")).unwrap();
    b.mixer(MixerCmd::SetSidechain {
        slot: duck,
        source: Some(source),
    })
    .unwrap();
    let d = b.finish();
    let pre = stem_at(&d, seq, path, StemPoint::Pre, 8).0;
    let post = stem_at(&d, seq, path, StemPoint::Post, 8).0;
    // The edge fade's first frame is 0.
    assert_eq!(first_sound(&pre), Some(QF as usize + 1));
    assert_eq!(first_sound(&post), first_sound(&pre));
    // The key ducks the strip on its beat, in the block that holds it (the
    // test ducker takes a peak a block), not 512 frames later.
    let plain = {
        let mut b = Builder::from_doc(d);
        b.mixer(MixerCmd::SetSidechain {
            slot: duck,
            source: None,
        })
        .unwrap();
        stem_at(&b.finish(), seq, path, StemPoint::Pre, 8).0
    };
    let beat = 4 * QF as usize;
    let ducked = pre.iter().zip(&plain).position(|(a, b)| a != b).unwrap();
    assert!(
        (beat - BLOCK as usize + 1..beat + 2).contains(&ducked),
        "{ducked}"
    );
}

#[test]
fn the_mix_is_the_same_with_a_pre_stem_beside_it() {
    let (d, seq) = doc_with(Opts {
        latency: 1000,
        send: true,
        ramp: true,
        ..Opts::default()
    });
    let path = path_and_bus(&d).0;
    let mut a = rig(&d, seq);
    let (alone, _) = run_lr(&mut a, &spec(8));
    let mut b = rig(&d, seq);
    let (beside, _) = run_lr(
        &mut b,
        &BounceSpec {
            stems: vec![path],
            stem_point: StemPoint::Pre,
            ..spec(8)
        },
    );
    assert!(first_sound(&alone[0].0).is_some());
    same(&beside[0].0, &alone[0].0, "the mix, left");
    same(&beside[0].1, &alone[0].1, "the mix, right");
}

/// Master's own signal can be read before its fader too.
#[test]
fn a_pre_stem_of_master_is_before_its_fader() {
    let (d, seq) = doc(1000, None);
    let master = d.mixer().master();
    let mut b = Builder::from_doc(d.clone());
    b.mixer(MixerCmd::SetGain {
        strip: master,
        gain_db: -12.0,
    })
    .unwrap();
    let quiet = b.finish();
    let pre = stem_at(&quiet, seq, master, StemPoint::Pre, 8);
    let full = stem_at(&d, seq, master, StemPoint::Post, 8);
    assert!(first_sound(&full.0).is_some());
    same(&pre.0, &full.0, "master before its fader");
}

/// 120 BPM at 48 kHz: 24 000 frames a beat.
fn table() -> TempoTable {
    TempoTable::build(&TempoMap::default(), Tick::ZERO, 48_000.0)
}

#[test]
fn the_window_runs_to_the_tail_limit() {
    assert_eq!(
        window(&table(), Tick(4 * Q), Tick(64 * Q), 48_000),
        Window {
            play_end: Tick(6 * Q),
            tail_cap: 0
        }
    );
}

#[test]
fn the_window_stops_at_the_song_end() {
    assert_eq!(
        window(&table(), Tick(4 * Q), Tick(5 * Q), 48_000),
        Window {
            play_end: Tick(5 * Q),
            tail_cap: 24_000
        }
    );
}

/// The window never ends before the part, and the song's rest plus the
/// tail is exactly the limit however the tick is rounded.
#[test]
fn the_window_holds_the_part_and_the_whole_limit() {
    let t = table();
    assert_eq!(
        window(&t, Tick(4 * Q), Tick(2 * Q), 48_000),
        Window {
            play_end: Tick(4 * Q),
            tail_cap: 48_000
        },
        "a part that ends after the song"
    );
    assert_eq!(
        window(&t, Tick(4 * Q), Tick(64 * Q), 0),
        Window {
            play_end: Tick(4 * Q),
            tail_cap: 0
        },
        "no tail"
    );
    for cap in 1..50u64 {
        for last in [4 * Q, 4 * Q + 1, 4 * Q + 7] {
            let w = window(&t, Tick(last), Tick(64 * Q), cap);
            assert!(w.play_end >= Tick(last), "cap {cap}");
            let end = t.tick_to_frame(w.play_end) + w.tail_cap;
            let want = t.tick_to_frame(Tick(last)) + cap;
            assert_eq!(end, want, "cap {cap}, last {last}");
        }
    }
}

/// The limit is in frames, whatever the tempo does on the way to it: 120
/// BPM, 60 from beat 5, then a ramp from beat 6 to 180 at beat 8.
#[test]
fn the_window_follows_the_tempo() {
    let mut b = Builder::new();
    let (seq, _) = b.sequence("Song", "One", None).unwrap();
    b.tempo(
        seq,
        &[
            (0, 120, false),
            (5 * Q, 60, false),
            (6 * Q, 60, true),
            (8 * Q, 180, false),
        ],
    )
    .unwrap();
    let tempo = &b.doc().sequence(seq).unwrap().tempo;
    let t = TempoTable::build(tempo, Tick::ZERO, 48_000.0);
    let (last, song) = (Tick(4 * Q), Tick(64 * Q));
    // Half a beat at the new tempo; then the whole beat, to the ramp.
    for (cap, end) in [(2 * QF, 11 * Q / 2), (3 * QF, 6 * Q)] {
        let want = Window {
            play_end: Tick(end),
            tail_cap: 0,
        };
        assert_eq!(window(&t, last, song, cap), want, "cap {cap}");
    }
    let ramp = t.tick_to_frame(Tick(6 * Q))..t.tick_to_frame(Tick(8 * Q));
    let limits = ramp.start + 1..ramp.end + 2 * QF;
    for limit in limits.step_by(997) {
        let w = window(&t, last, song, limit - t.tick_to_frame(last));
        let end = t.tick_to_frame(w.play_end);
        assert_eq!(end + w.tail_cap, limit);
        // The last tick that is not past the limit.
        assert!(t.tick_to_frame(w.play_end + Tick(1)) >= limit, "{limit}");
        assert_eq!(ramp.contains(&limit), w.play_end < Tick(8 * Q), "{limit}");
    }
}

/// A pad's echo rings on after its last region, under a key that sounds on
/// beat 6 and ducks it: with the song running to the end of the window the
/// tail is ducked there; when the range ends with the part it is not.
#[test]
fn a_tail_is_ducked_while_the_song_runs() {
    let mut b = Builder::new();
    let (key, _) = b
        .plugin_dest("Key", TestInstrument::plugin("synth"))
        .unwrap();
    let (seq, keys) = b.sequence("Song", "Key", Some(key)).unwrap();
    b.notes(seq, keys, &[(6 * Q, 60, 0xFFFF, Q)]).unwrap();
    let pad = b.lane(seq, "Pad", None).unwrap();
    let m = b.media("Media/a.caf", FRAMES, 2).unwrap();
    let none = Fade::default();
    b.region(seq, pad, 0, m, 100, 4 * QF, 0.0, none, none)
        .unwrap();
    let path = path_and_bus(b.doc()).0;
    b.insert(path, TestInserts::plugin("ring=200000")).unwrap();
    let duck = b.insert(path, TestInserts::plugin("duck")).unwrap();
    let source = b.strip_of(StripKind::Instrument(key)).unwrap();
    b.mixer(MixerCmd::SetSidechain {
        slot: duck,
        source: Some(source),
    })
    .unwrap();
    let d = b.finish();
    let cap = 4 * QF;
    let w = window(&table(), Tick(4 * Q), Tick(8 * Q), cap);
    let bounced = |end: Tick, tail_cap: u64| {
        let mut r = rig(&d, seq);
        let (got, _) = run(
            &mut r,
            &BounceSpec {
                mix: false,
                stems: vec![path],
                stem_point: StemPoint::Pre,
                end,
                tail_cap,
                ..spec(0)
            },
        );
        got.into_iter().next().unwrap()
    };
    let running = bounced(w.play_end, w.tail_cap);
    let stopped = bounced(Tick(4 * Q), cap);
    let (before, under) = ((11 * QF / 2) as usize, (13 * QF / 2) as usize);
    assert_eq!((running[before], stopped[before]), (0.25, 0.25));
    // The key is 0.1, read after its own fader and pan.
    let ducked = 0.25 * (1.0 - 0.1 * centre().0);
    assert!(
        (running[under] - ducked).abs() < 1e-6,
        "{} is not {ducked}",
        running[under]
    );
    assert_eq!(stopped[under], 0.25, "a stopped song sounds no key");
}
