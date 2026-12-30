//! CLAP test plugins playing in the engine's graph through the adapters
//! and the shelf: inserts, a multi-output instrument, a sidechain, faults,
//! latency, gestures and processors coming back.

mod common;

use common::{Live, load, plugin, shelve};
use core_engine::backend::AudioBackend;
use core_engine::backend::{BlockInfo, InstrumentNode, StereoBuf};
use core_engine::engine::{Engine, EngineConfig, find_sequence};
use core_engine::fixtures::{Builder, Q, demo_document};
use core_engine::graph::ProcessStatus;
use core_engine::offline::{OfflineBackend, OfflineSinks};
use core_engine::render::Faults;
use core_host::adapt::{PluginSynth, Returned};
use core_host::queue::param_queues;
use core_host::shelf::Ready;
use core_host::shelf::Shelf;
use core_host::{
    AudioPortInfo, AudioProcessor, ParamEvent, PluginInfo, PluginKind, PortRole, ProcessCtx, Tail,
};
use core_model::command::MixerCmd;
use core_model::document::Document;
use core_model::event::{EventBody, EventSpec};
use core_model::ids::{PluginInstanceId, SeqId, StripId};
use core_model::mixer::{ParamId, StripKind};
use core_model::time::Tick;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

const SR: f64 = 48_000.0;

struct Rig {
    engine: Engine,
    be: OfflineBackend,
    shelf: Shelf,
    back: std::sync::mpsc::Sender<Returned>,
    returned: Receiver<Returned>,
    live: Vec<Live>,
}

fn rig() -> Rig {
    let (mut engine, r) = Engine::new(
        EngineConfig::new(SR),
        Box::new(OfflineSinks::new(1 << 16).with_tone()),
    )
    .unwrap();
    let shelf = Shelf::new();
    engine.set_insert_factory(Box::new(shelf.factory()));
    let mut be = OfflineBackend::new(SR, 256);
    be.start(r).unwrap();
    let (back, returned) = channel();
    Rig {
        engine,
        be,
        shelf,
        back,
        returned,
        live: Vec::new(),
    }
}

impl Rig {
    fn add(&mut self, id: PluginInstanceId, plugin_id: &str, instrument: bool) {
        let live = shelve(&self.shelf, id, load(plugin_id), instrument, &self.back);
        self.live.push(live);
    }

    /// Plays `frames` from the start and returns the left channel.
    fn play(&mut self, frames: usize) -> Vec<f32> {
        self.engine.play().unwrap();
        let mut out = Vec::new();
        while out.len() < frames {
            self.be.block(256);
            out.extend_from_slice(self.be.output(256).0);
        }
        out
    }
}

fn demo() -> (Builder, SeqId) {
    let doc = demo_document().unwrap();
    let song = find_sequence(&doc, "Song").unwrap();
    (Builder::from_doc(doc), song)
}

#[test]
fn a_clap_gain_insert_scales_the_strip() {
    let (b, song) = demo();
    let mut plain = rig();
    plain.engine.load(b.doc(), song).unwrap();
    let dry = plain.play(48_000);

    let (mut b, song) = demo();
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let id = b.insert(synth, plugin("vizdaw.test.gain")).unwrap();
    let mut r = rig();
    let mut inst = load("vizdaw.test.gain");
    inst.set_params(&[(ParamId(0), 0.5)]).unwrap();
    let live = shelve(&r.shelf, id, inst, false, &r.back);
    r.live.push(live);
    let report = r.engine.load(b.doc(), song).unwrap();
    assert!(report.graph.placeholders.is_empty(), "{:?}", report.graph);
    let wet = r.play(48_000);
    assert!(dry.iter().any(|x| *x != 0.0));
    for (d, w) in dry.iter().zip(&wet) {
        assert_eq!(*w, *d * 0.5);
    }
    assert!(r.engine.faults().is_empty());
}

fn note_on(ch: u8) -> EventSpec {
    let mut e = EventSpec::new(Tick(0), EventBody::note(69, 0xFFFF, Tick(8 * Q)));
    e.group_channel = Some((0, ch));
    e
}

#[test]
fn a_four_output_synth_feeds_its_output_strips() {
    let mut b = Builder::new();
    let (d, id) = b
        .plugin_dest("Synth", plugin("vizdaw.test.synth4"))
        .unwrap();
    let (seq, lane) = b.sequence("S", "L", Some(d)).unwrap();
    b.events(seq, lane, vec![note_on(0), note_on(2)]).unwrap();
    for (index, name) in [(1u16, "Two"), (2, "Three")] {
        b.mixer(MixerCmd::AddInstrumentOutput {
            dest: d,
            index,
            name: name.into(),
        })
        .unwrap();
    }
    let main = b.strip_of(StripKind::Instrument(d)).unwrap();
    let two = b.strip_of(StripKind::InstrumentOutput(d, 1)).unwrap();
    let three = b.strip_of(StripKind::InstrumentOutput(d, 2)).unwrap();
    let mut r = rig();
    r.add(id, "vizdaw.test.synth4", true);
    let report = r.engine.load(b.doc(), seq).unwrap();
    assert!(report.unroutable.is_empty(), "{:?}", report.warnings);
    assert!(
        report.graph.warnings.is_empty(),
        "{:?}",
        report.graph.warnings
    );
    r.play(4096);
    let m = r.engine.meters();
    let peak = |s: StripId| m.iter().find(|x| x.strip == s).unwrap().peak_l;
    assert!(peak(main) > 0.1, "channel 0 sounds on output 0: {m:?}");
    assert!(peak(three) > 0.1, "channel 2 sounds on output 2: {m:?}");
    assert_eq!(peak(two), 0.0, "nothing on channel 1");
}

/// The built-in synth's strip with a ducker sidechained from a test synth
/// that plays (or not) a long note.
fn ducked(note: bool) -> (Document, SeqId, PluginInstanceId, PluginInstanceId) {
    let (mut b, song) = demo();
    let (d, synth) = b.plugin_dest("Key", plugin("vizdaw.test.synth4")).unwrap();
    let lane = b.lane(song, "Key", Some(d)).unwrap();
    if note {
        b.events(song, lane, vec![note_on(0)]).unwrap();
    }
    let key = b.strip_of(StripKind::Instrument(d)).unwrap();
    let target = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let duck = b.insert(target, plugin("vizdaw.test.ducker")).unwrap();
    b.mixer(MixerCmd::SetSidechain {
        slot: duck,
        source: Some(key),
    })
    .unwrap();
    // The key drives the sidechain post-fader but is not heard: it plays
    // into a bus whose fader is at −∞.
    let sink = b.bus("Sink").unwrap();
    b.mixer(MixerCmd::SetOutput {
        strip: key,
        output: core_model::mixer::Output::Bus(sink),
    })
    .unwrap();
    b.mixer(MixerCmd::SetGain {
        strip: sink,
        gain_db: core_model::mixer::GAIN_FLOOR_DB,
    })
    .unwrap();
    (b.finish(), song, synth, duck)
}

#[test]
fn the_ducker_follows_its_sidechain_source() {
    let level = |note: bool| {
        let (doc, song, synth, duck) = ducked(note);
        let mut r = rig();
        r.add(synth, "vizdaw.test.synth4", true);
        r.add(duck, "vizdaw.test.ducker", false);
        let report = r.engine.load(&doc, song).unwrap();
        assert!(report.graph.placeholders.is_empty(), "{:?}", report.graph);
        r.play(24_000).iter().map(|x| x.abs()).sum::<f32>()
    };
    let open = level(false);
    let ducked = level(true);
    assert!(open > 0.0);
    assert!(ducked < open * 0.9, "ducked {ducked} vs open {open}");
}

#[test]
fn a_nan_plugin_is_bypassed_and_reported_by_instance() {
    let (mut b, song) = demo();
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let id = b.insert(synth, plugin("vizdaw.test.nan")).unwrap();
    let mut r = rig();
    r.add(id, "vizdaw.test.nan", false);
    r.engine.load(b.doc(), song).unwrap();
    let out = r.play(20 * 256);
    assert!(out.iter().all(|x| x.is_finite()));
    assert_eq!(r.engine.plugin_faults(), vec![id]);
    assert!(r.engine.faults().contains(Faults::PLUGIN_FAULT));
}

#[test]
fn plugin_latency_is_compensated() {
    let (mut b, song) = demo();
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let id = b.insert(synth, plugin("vizdaw.test.gain")).unwrap();
    let mut r = rig();
    let mut inst = load("vizdaw.test.gain");
    inst.set_params(&[(ParamId(1), 300.0)]).unwrap();
    let live = shelve(&r.shelf, id, inst, false, &r.back);
    r.live.push(live);
    let report = r.engine.load(b.doc(), song).unwrap();
    assert_eq!(report.graph.latency_frames, 300);
    assert_eq!(r.engine.latency_frames(), 300);
}

#[test]
fn ui_gestures_reach_the_main_thread_and_values_reach_the_plugin() {
    let (mut b, song) = demo();
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let id = b.insert(synth, plugin("vizdaw.test.gain")).unwrap();
    let mut r = rig();
    r.add(id, "vizdaw.test.gain", false);
    r.engine.load(b.doc(), song).unwrap();
    r.play(256);
    assert!(r.live[0].params.send(ParamId(2), 0.25));
    r.play(512);
    assert_eq!(
        r.live[0].gestures.drain(),
        vec![
            ParamEvent::Begin(ParamId(0)),
            ParamEvent::Value(ParamId(0), 0.25),
            ParamEvent::End(ParamId(0)),
        ]
    );
}

#[test]
fn removed_instances_come_back_off_the_audio_thread() {
    let (mut b, song) = demo();
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let id = b.insert(synth, plugin("vizdaw.test.gain")).unwrap();
    let mut r = rig();
    r.add(id, "vizdaw.test.gain", false);
    r.engine.load(b.doc(), song).unwrap();
    r.play(512);
    b.mixer(MixerCmd::RemoveInsert { slot: id }).unwrap();
    r.engine.load(b.doc(), song).unwrap();
    let start = Instant::now();
    let back = loop {
        r.be.block(256);
        if let Ok(x) = r.returned.recv_timeout(Duration::from_millis(5)) {
            break x;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "never returned");
    };
    assert_eq!(back.id, id);
    // The main thread deactivates it.
    let live = r.live.pop().unwrap();
    let mut inst = live.inst;
    inst.deactivate(back.processor);
    assert!(!inst.is_active());
}

/// A test instrument: 0.5 on both channels while a note is held, or `bad`
/// (NaN) / `Error` status on every block.
struct Held {
    held: i32,
    mode: Mode,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Notes,
    Nan,
    Error,
}

impl AudioProcessor for Held {
    fn process(&mut self, ctx: &mut ProcessCtx<'_>) -> ProcessStatus {
        let mut at = 0usize;
        let n = ctx.frames as usize;
        for ch in ctx.outputs.iter_mut() {
            ch.fill(0.0);
        }
        for e in ctx.events {
            let end = (e.frame as usize).min(n);
            let v = if self.held > 0 { 0.5 } else { 0.0 };
            for ch in ctx.outputs.iter_mut() {
                ch[at..end].fill(v);
            }
            at = at.max(end);
            match e.bytes[0] & 0xF0 {
                0x90 if e.bytes[2] > 0 => self.held += 1,
                0x80 | 0x90 => self.held = (self.held - 1).max(0),
                _ => {}
            }
        }
        let v = if self.held > 0 { 0.5 } else { 0.0 };
        for ch in ctx.outputs.iter_mut() {
            ch[at..n].fill(v);
            if self.mode == Mode::Nan {
                ch[0] = f32::NAN;
            }
        }
        if self.mode == Mode::Error {
            ProcessStatus::Error
        } else {
            ProcessStatus::Ok
        }
    }

    fn reset(&mut self) {
        self.held = 0;
    }
}

fn held_info(id: &str) -> PluginInfo {
    PluginInfo {
        plugin: plugin(id),
        kind: PluginKind::Instrument,
        inputs: vec![],
        outputs: vec![AudioPortInfo {
            name: "Out".into(),
            channels: 2,
            role: PortRole::Main,
        }],
        note_input: true,
        params: vec![],
        latency: 0,
        tail: Tail::None,
    }
}

fn held_synth(
    id: PluginInstanceId,
    mode: Mode,
    back: &std::sync::mpsc::Sender<Returned>,
) -> PluginSynth {
    let (_, audio) = param_queues();
    let proc = Box::new(Held { held: 0, mode });
    PluginSynth::new(
        id,
        proc,
        &held_info("vizdaw.test.synth4"),
        4096,
        audio,
        back.clone(),
    )
}

const ON: [u8; 3] = [0x90, 60, 100];
const OFF: [u8; 3] = [0x80, 60, 0];

#[test]
fn skipped_blocks_flush_midi_but_keep_releases() {
    let (back, _returned) = channel();
    let mut s = held_synth(PluginInstanceId(1), Mode::Notes, &back);
    let mut out = [StereoBuf::new(256)];
    let info = BlockInfo::default();
    s.midi(0, &ON);
    s.render_outputs(256, &mut out, &info);
    assert_eq!(out[0].left[255], 0.5);
    // A note-off at frame 200 and a stale note-on in an unrendered block:
    // the release applies at the start of the next block, the note-on and
    // its offset are gone, and empty messages make no events.
    s.midi(200, &OFF);
    s.midi(210, &ON);
    s.midi(0, &[]);
    s.skip(256);
    s.render_outputs(256, &mut out, &info);
    assert!(
        out[0].left.iter().all(|x| *x == 0.0),
        "{:?}",
        &out[0].left[..8]
    );
    // Nothing from the skipped block replays afterwards.
    s.render_outputs(256, &mut out, &info);
    assert!(out[0].left.iter().all(|x| *x == 0.0));
}

#[test]
fn a_full_midi_queue_keeps_its_note_offs() {
    let (back, _returned) = channel();
    let mut s = held_synth(PluginInstanceId(1), Mode::Notes, &back);
    let mut out = [StereoBuf::new(256)];
    s.midi(0, &ON);
    s.render_outputs(256, &mut out, &BlockInfo::default());
    for _ in 0..core_host::MAX_EVENTS {
        s.midi(10, &[0xB0, 1, 2]);
    }
    s.midi(20, &OFF);
    s.render_outputs(256, &mut out, &BlockInfo::default());
    assert_eq!(out[0].left[19], 0.5);
    assert_eq!(out[0].left[20], 0.0);
}

fn faulty_instrument(
    mode: Mode,
) -> (
    Vec<f32>,
    Vec<PluginInstanceId>,
    PluginInstanceId,
    PluginInstanceId,
) {
    let mut b = Builder::new();
    let (d, id) = b
        .plugin_dest("Synth", plugin("vizdaw.test.synth4"))
        .unwrap();
    let (seq, lane) = b.sequence("S", "L", Some(d)).unwrap();
    b.events(seq, lane, vec![note_on(0)]).unwrap();
    let main = b.strip_of(StripKind::Instrument(d)).unwrap();
    let ins = b.insert(main, plugin("vizdaw.test.gain")).unwrap();
    let mut r = rig();
    let synth = held_synth(id, mode, &r.back);
    r.shelf.put(
        id,
        &plugin("vizdaw.test.synth4"),
        4096,
        Ready::Instrument(synth),
    );
    r.add(ins, "vizdaw.test.gain", false);
    r.engine.load(b.doc(), seq).unwrap();
    let out = r.play(40 * 256);
    (out, r.engine.plugin_faults(), id, ins)
}

#[test]
fn a_faulty_plugin_instrument_is_zeroed_and_bypassed_under_its_own_instance() {
    for mode in [Mode::Nan, Mode::Error] {
        let (out, faults, id, ins) = faulty_instrument(mode);
        assert!(out.iter().all(|x| *x == 0.0), "zeroed");
        assert_eq!(
            faults,
            vec![id],
            "reported under the instrument, not {ins:?}"
        );
    }
}

use core_engine::graph::InsertFactory;
use core_model::automation::AutomationTarget;

/// The built-in synth holding C4 for 4 bars through a CLAP gain insert,
/// with automation `points` (tick, normalised value) of its gain (0-2).
fn gain_song(points: &[(i64, f64)]) -> (Document, SeqId, PluginInstanceId) {
    let mut b = Builder::new();
    let d = b.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, notes) = b.sequence("S", "Notes", Some(d)).unwrap();
    b.notes(
        seq,
        notes,
        &(0..16).map(|k| (k * Q, 60, 0xFFFF, Q)).collect::<Vec<_>>(),
    )
    .unwrap();
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let id = b.insert(synth, plugin("vizdaw.test.gain")).unwrap();
    let lane = b.lane(seq, "Auto", None).unwrap();
    let events: Vec<EventSpec> = points
        .iter()
        .map(|(t, v)| {
            EventSpec::new(
                Tick(*t),
                EventBody::automation(AutomationTarget::PluginParam(id, ParamId(0)), *v),
            )
        })
        .collect();
    if !events.is_empty() {
        b.events(seq, lane, events).unwrap();
    }
    (b.finish(), seq, id)
}

#[test]
fn a_parameter_ramp_reaches_a_clap_gain_insert() {
    // Without automation the gain stays at its default, 1.0.
    let (flat_doc, seq, id) = gain_song(&[]);
    let mut flat_rig = rig();
    flat_rig.add(id, "vizdaw.test.gain", false);
    flat_rig.engine.load(&flat_doc, seq).unwrap();
    let flat = flat_rig.play(98_304);
    let (doc, seq, id) = gain_song(&[(0, 0.0), (4 * Q, 0.5)]);
    let mut r = rig();
    r.add(id, "vizdaw.test.gain", false);
    let report = r.engine.load(&doc, seq).unwrap();
    assert!(report.graph.placeholders.is_empty(), "{:?}", report.graph);
    assert_eq!(report.automation_lanes, 1);
    let wet = r.play(98_304);
    assert!(flat.iter().any(|x| x.abs() > 1e-3));
    // The test gain applies the last value of a block to the whole block:
    // the one sent at frame 224 of each 256-frame block (a value every 32
    // frames on a ramp, Plan 4d Ruling 12). Four quarters are 96 000 frames.
    for (k, (w, f)) in wet.chunks(256).zip(flat.chunks(256)).enumerate() {
        let at = (k * 256 + 224) as f64;
        let gain = (2.0 * 0.5 * (at / 96_000.0).min(1.0)) as f32;
        for (x, y) in w.iter().zip(f) {
            assert!(
                (x - y * gain).abs() <= 1e-6,
                "block {k}: {x} vs {}",
                y * gain
            );
        }
    }
    // Automated values are not gestures: nothing comes back.
    assert!(r.live[0].gestures.drain().is_empty());
}

#[test]
fn the_shelf_knows_which_parameters_are_stepped() {
    let mut r = rig();
    let id = PluginInstanceId(5);
    r.add(id, "vizdaw.test.gain", false);
    let f = r.shelf.factory();
    assert!(
        f.param_stepped(id, ParamId(1)),
        "the latency parameter is stepped"
    );
    assert!(!f.param_stepped(id, ParamId(0)));
    assert!(!f.param_stepped(PluginInstanceId(6), ParamId(1)));
}

/// Runs one 64-frame block of constant 1.0 through `fx`; returns the left.
fn one_block(fx: &mut core_host::adapt::PluginEffect) -> f32 {
    use core_engine::graph::EffectNode;
    let mut io = StereoBuf::new(64);
    io.left.fill(1.0);
    io.right.fill(1.0);
    fx.process_block(64, &mut io, None, &BlockInfo::default());
    io.left[63]
}

#[test]
fn a_skipped_insert_keeps_only_the_latest_automation() {
    use core_engine::graph::EffectNode;
    let mut inst = load("vizdaw.test.gain");
    let proc = inst.activate(SR, 4096).unwrap();
    let ((_p, _g), audio) = param_queues();
    let info = inst.info().clone();
    let (back, _returned) = channel();
    let mut fx =
        core_host::adapt::PluginEffect::new(PluginInstanceId(1), proc, &info, 4096, audio, back);
    // Control: a queued value (normalised 0 = gain 0) is applied on a run.
    fx.automate(0, ParamId(0), 0.0);
    assert!(one_block(&mut fx).abs() < 1e-6);
    // Bypassed blocks: values pile up (well past the queue), the engine
    // reports each skip; the latest, 0.25 (gain 0.5), is where it got to.
    for k in 0..300 {
        let v = if k == 299 { 0.25 } else { 0.9 };
        fx.automate(200, ParamId(0), v);
        fx.skipped();
    }
    // Back in the chain with nothing new queued: the latest value applies,
    // not a stale intermediate one (0.9 would be gain 1.8).
    assert!((one_block(&mut fx) - 0.5).abs() < 1e-6);
    // Values queued after the return win over the collapsed one.
    fx.automate(0, ParamId(0), 0.5);
    assert!((one_block(&mut fx) - 1.0).abs() < 1e-6);
    // The queue emptied: nothing replays.
    fx.automate(0, ParamId(0), 0.0);
    fx.skipped();
    fx.automate(0, ParamId(0), 0.5);
    assert!((one_block(&mut fx) - 1.0).abs() < 1e-6);
}

/// Records every parameter change it is given, as (frame, id, value).
type Seen = std::sync::Arc<std::sync::Mutex<Vec<(u32, u64, f64)>>>;

struct Probe(Seen);

impl AudioProcessor for Probe {
    fn process(&mut self, ctx: &mut ProcessCtx<'_>) -> ProcessStatus {
        let mut g = self.0.lock().unwrap();
        for c in ctx.params_in {
            g.push((c.frame, c.id.0, c.value));
        }
        for ch in ctx.outputs.iter_mut() {
            ch.fill(0.0);
        }
        ProcessStatus::Ok
    }

    fn reset(&mut self) {}
}

fn probe_effect() -> (core_host::adapt::PluginEffect, Seen) {
    use core_host::ParamInfo;
    let par = |id, min, max, stepped| ParamInfo {
        id: ParamId(id),
        name: String::new(),
        module: String::new(),
        min,
        max,
        default: min,
        stepped,
        automatable: true,
        hidden: false,
        read_only: false,
        taper: Default::default(),
        unit: Default::default(),
        choices: Vec::new(),
    };
    let port = |name: &str, role| AudioPortInfo {
        name: name.into(),
        channels: 2,
        role,
    };
    let info = PluginInfo {
        plugin: plugin("vizdaw.test.probe"),
        kind: PluginKind::Effect,
        inputs: vec![port("In", PortRole::Main)],
        outputs: vec![port("Out", PortRole::Main)],
        note_input: false,
        params: vec![par(3, -12.0, 12.0, false), par(5, 0.0, 4.0, true)],
        latency: 0,
        tail: Tail::None,
    };
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let (_, audio) = param_queues();
    let (back, _r) = channel();
    let fx = core_host::adapt::PluginEffect::new(
        PluginInstanceId(1),
        Box::new(Probe(seen.clone())),
        &info,
        4096,
        audio,
        back,
    );
    std::mem::forget(_r);
    (fx, seen)
}

#[test]
fn automation_maps_ranges_steps_and_frames() {
    use core_engine::graph::EffectNode;
    let (mut fx, seen) = probe_effect();
    let mut io = StereoBuf::new(64);
    // Out of order, a clamped frame, an unknown parameter, and a stepped
    // one that rounds (0.37 of 0..4 is 1.48, so 1).
    fx.automate(40, ParamId(3), 0.75); // -12 + 0.75 * 24 = 6
    fx.automate(10, ParamId(5), 0.37);
    fx.automate(9_999, ParamId(3), 0.5); // 0, at the last frame
    fx.automate(20, ParamId(99), 0.5);
    fx.automate(25, ParamId(5), 0.63); // 2.52 -> 3
    fx.process_block(64, &mut io, None, &BlockInfo::default());
    assert_eq!(
        *seen.lock().unwrap(),
        vec![(10, 5, 1.0), (25, 5, 3.0), (40, 3, 6.0), (63, 3, 0.0),]
    );
    // Consumed: the next block carries nothing.
    seen.lock().unwrap().clear();
    fx.process_block(64, &mut io, None, &BlockInfo::default());
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn a_skipped_probe_applies_the_latest_value_at_frame_zero() {
    use core_engine::graph::EffectNode;
    let (mut fx, seen) = probe_effect();
    for k in 0..100 {
        fx.automate(30, ParamId(3), k as f64 / 100.0);
        fx.automate(31, ParamId(5), 1.0);
        fx.skipped();
    }
    fx.process_block(64, &mut StereoBuf::new(64), None, &BlockInfo::default());
    let want = -12.0 + 0.99 * 24.0;
    let got = seen.lock().unwrap().clone();
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!((got[0].0, got[0].1), (0, 3));
    assert!((got[0].2 - want).abs() < 1e-9);
    assert_eq!(got[1], (0, 5, 4.0));
}

fn gain_song_bypassed(points: &[(i64, f64)], bypass: bool) -> (Document, SeqId, PluginInstanceId) {
    let (doc, seq, id) = gain_song(points);
    // Same ids as the unbypassed song: the bypass flag is the only change.
    let mut b = Builder::from_doc(doc);
    b.mixer(MixerCmd::SetBypass { slot: id, bypass }).unwrap();
    (b.finish(), seq, id)
}

#[test]
fn a_bypassed_insert_applies_only_current_automation_on_return() {
    // The ramp runs for 70 blocks (560 queued values, well past the queue)
    // while the insert is bypassed; un-bypassing must apply where the ramp
    // is now, not the stale values piled up (or nothing, if they filled
    // the queue). Fails when `run_insert` does not tell the node it was
    // skipped.
    let points = [(0, 0.0), (4 * Q, 0.5)];
    let (doc, seq, id) = gain_song_bypassed(&points, true);
    let (live_doc, _, _) = gain_song_bypassed(&points, false);
    let (flat_doc, _, _) = gain_song(&[]);
    // Reference: the same blocks from the same locate, without automation.
    let mut flat_rig = rig();
    flat_rig.add(id, "vizdaw.test.gain", false);
    flat_rig.engine.load(&flat_doc, seq).unwrap();
    flat_rig.engine.locate_frame(24_000).unwrap();
    flat_rig.engine.play().unwrap();
    let mut flat = Vec::new();
    for _ in 0..3 {
        flat_rig.be.block(256);
        flat.extend_from_slice(flat_rig.be.output(256).0);
    }
    let mut r = rig();
    r.add(id, "vizdaw.test.gain", false);
    r.engine.load(&doc, seq).unwrap();
    r.engine.play().unwrap();
    for _ in 0..70 {
        r.be.block(256);
    }
    r.engine.load(&live_doc, seq).unwrap();
    r.engine.locate_frame(24_000).unwrap();
    r.engine.play().unwrap();
    // The first blocks after the return, from the second note's start.
    let mut wet = Vec::new();
    for _ in 0..3 {
        r.be.block(256);
        wet.extend_from_slice(r.be.output(256).0);
    }
    assert!(wet.iter().any(|x| x.abs() > 1e-4), "silent");
    for (k, w) in wet.chunks(256).enumerate() {
        let f = &flat[k * 256..(k + 1) * 256];
        let at = (24_000 + k * 256 + 224) as f64;
        let gain = (2.0 * 0.5 * (at / 96_000.0).min(1.0)) as f32;
        for (x, y) in w.iter().zip(f) {
            assert!(
                (x - y * gain).abs() <= 1e-5,
                "block {k}: {x} vs {}",
                y * gain
            );
        }
    }
}

/// Hands out one probe effect with parameters `0..n` (range 0-1) that
/// records the latest value it was given per parameter.
struct ProbeFactory {
    n: u64,
    last: std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<u64, f64>>>,
}

struct LastProbe(std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<u64, f64>>>);

impl AudioProcessor for LastProbe {
    fn process(&mut self, ctx: &mut ProcessCtx<'_>) -> ProcessStatus {
        let mut g = self.0.lock().unwrap();
        for c in ctx.params_in {
            g.insert(c.id.0, c.value);
        }
        for ch in ctx.outputs.iter_mut() {
            ch.fill(0.0);
        }
        ProcessStatus::Ok
    }

    fn reset(&mut self) {}
}

impl InsertFactory for ProbeFactory {
    fn make(
        &mut self,
        _: &core_model::mixer::PluginSlot,
        _: f64,
        max_frames: u32,
    ) -> Result<Box<dyn core_engine::graph::EffectNode>, String> {
        use core_host::ParamInfo;
        let port = |name: &str| AudioPortInfo {
            name: name.into(),
            channels: 2,
            role: PortRole::Main,
        };
        let info = PluginInfo {
            plugin: plugin("vizdaw.test.probe"),
            kind: PluginKind::Effect,
            inputs: vec![port("In")],
            outputs: vec![port("Out")],
            note_input: false,
            params: (0..self.n)
                .map(|id| ParamInfo {
                    id: ParamId(id),
                    name: String::new(),
                    module: String::new(),
                    min: 0.0,
                    max: 1.0,
                    default: 0.0,
                    stepped: false,
                    automatable: true,
                    hidden: false,
                    read_only: false,
                    taper: Default::default(),
                    unit: Default::default(),
                    choices: Vec::new(),
                })
                .collect(),
            latency: 0,
            tail: Tail::None,
        };
        let (_, audio) = param_queues();
        let (back, r) = channel();
        std::mem::forget(r);
        Ok(Box::new(core_host::adapt::PluginEffect::new(
            PluginInstanceId(1),
            Box::new(LastProbe(self.last.clone())),
            &info,
            max_frames,
            audio,
            back,
        )))
    }
}

#[test]
fn many_ramping_parameters_of_one_plugin_all_reach_their_final_values() {
    // 24 lanes ramping at once queue 24 x 16 = 384 values per 512-frame
    // block, past the adapter's 256: every parameter must still end where
    // its ramp ends (Plan 4d final review I1). Lanes 16 and up end
    // at 8 quarters (192 000 frames, a block boundary) and the others at
    // 16, so their final value lands in a full run whose queue the
    // still-ramping lower lanes have filled.
    const N: u64 = 24;
    let mut b = Builder::new();
    let d = b.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, notes) = b.sequence("S", "Notes", Some(d)).unwrap();
    b.notes(seq, notes, &[(0, 60, 0xFFFF, 17 * Q)]).unwrap();
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let id = b.insert(synth, plugin("vizdaw.test.probe")).unwrap();
    let lane = b.lane(seq, "Auto", None).unwrap();
    let final_of = |p: u64| (p + 1) as f64 / (N + 1) as f64;
    let mut events = Vec::new();
    for p in 0..N {
        let target = AutomationTarget::PluginParam(id, ParamId(p));
        events.push(EventSpec::new(Tick(0), EventBody::automation(target, 0.0)));
        let end = if p < 16 { 16 * Q } else { 8 * Q };
        events.push(EventSpec::new(
            Tick(end),
            EventBody::automation(target, final_of(p)),
        ));
    }
    b.events(seq, lane, events).unwrap();
    let doc = b.finish();
    let last = std::sync::Arc::new(std::sync::Mutex::new(std::collections::BTreeMap::new()));
    let (mut engine, r) = Engine::new(
        EngineConfig::new(SR),
        Box::new(OfflineSinks::new(1 << 16).with_tone()),
    )
    .unwrap();
    engine.set_insert_factory(Box::new(ProbeFactory {
        n: N,
        last: last.clone(),
    }));
    let report = engine.load(&doc, seq).unwrap();
    assert!(report.graph.placeholders.is_empty(), "{:?}", report.graph);
    let mut be = OfflineBackend::new(SR, 512);
    be.start(r).unwrap();
    be.reserve(512);
    engine.play().unwrap();
    // A quarter is 24 000 frames; play past the ramps' end (16 quarters).
    for _ in 0..800 {
        be.block(512);
    }
    let got = last.lock().unwrap().clone();
    for p in 0..N {
        let v = got.get(&p).copied();
        assert!(
            v.is_some_and(|v| (v - final_of(p)).abs() < 1e-9),
            "parameter {p} ended at {v:?}, not {}",
            final_of(p)
        );
    }
}

/// A processor that keeps time by the song.
struct Timed;

impl AudioProcessor for Timed {
    fn process(&mut self, _: &mut ProcessCtx<'_>) -> ProcessStatus {
        ProcessStatus::Ok
    }

    fn reset(&mut self) {}

    fn needs_exact_wraps(&self) -> bool {
        true
    }
}

#[test]
fn an_insert_needs_exact_wraps_when_its_processor_does() {
    use core_engine::graph::EffectNode;
    let (fx, _) = probe_effect();
    assert!(!fx.needs_exact_wraps());
    let info = PluginInfo {
        plugin: plugin("vizdaw.test.timed"),
        kind: PluginKind::Effect,
        inputs: Vec::new(),
        outputs: Vec::new(),
        note_input: false,
        params: Vec::new(),
        latency: 0,
        tail: Tail::None,
    };
    let (_, audio) = param_queues();
    let (back, _returned) = channel();
    let fx = core_host::adapt::PluginEffect::new(
        PluginInstanceId(1),
        Box::new(Timed),
        &info,
        64,
        audio,
        back,
    );
    assert!(fx.needs_exact_wraps());
}
