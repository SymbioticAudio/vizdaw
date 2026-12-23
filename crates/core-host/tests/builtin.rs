//! Built-in effects as plug-ins (plug-in suite Task 4): references and
//! info from the registry, sample-accurate automation, state, presets,
//! restarts for latency and the key that only a routed sidechain passes.

use core_dsp::registry;
use core_engine::backend::{AudioBackend, BlockInfo, StereoBuf};
use core_engine::engine::{Engine, EngineConfig, find_sequence};
use core_engine::fixtures::{Builder, demo_document};
use core_engine::graph::EffectNode;
use core_engine::offline::{OfflineBackend, OfflineSinks};
use core_host::adapt::PluginEffect;
use core_host::builtin::{
    BUILTIN_VENDOR, BuiltinInstance, builtin_info, builtin_ref, preset_names, preset_values,
};
use core_host::queue::param_queues;
use core_host::{
    AudioProcessor, HostError, ParamChange, ParamOut, PluginHost, PluginInstance, ProcessCtx,
};
use core_model::automation::{ParamTaper, ParamUnit};
use core_model::ids::{PluginInstanceId, SeqId};
use core_model::mixer::{ParamId, PluginFormat, PluginRef, StripKind};
use std::time::{Duration, Instant};

const SR: f64 = 48_000.0;
const GAIN: ParamId = ParamId(1);
const FREQ: ParamId = ParamId(2);
const MODE: ParamId = ParamId(3);
const LATENCY: ParamId = ParamId(4);
const GR: ParamId = ParamId(5);

fn test_gain() -> BuiltinInstance {
    BuiltinInstance::new("test-gain").unwrap()
}

fn db(g: f64) -> f32 {
    10f64.powf(g / 20.0) as f32
}

/// One block through `proc`: `input` on both main channels, `key` on the
/// sidechain (both channels), `routed` as the adapter says; the left
/// output.
fn block(
    proc: &mut dyn AudioProcessor,
    input: &[f32],
    key: Option<&[f32]>,
    routed: bool,
    params: &[ParamChange],
) -> Vec<f32> {
    let n = input.len();
    let mut inputs: Vec<Box<[f32]>> = vec![input.into(), input.into()];
    let k = key.map_or_else(|| vec![0.0; n], <[f32]>::to_vec);
    let mut side: Vec<Box<[f32]>> = vec![k.clone().into(), k.into()];
    let mut outputs: Vec<Box<[f32]>> = vec![vec![0.0; n].into(), vec![0.0; n].into()];
    let mut out = ParamOut::default();
    let info = BlockInfo::default();
    let mut ctx = ProcessCtx {
        frames: n as u32,
        input: &mut inputs,
        sidechain: &mut side,
        outputs: &mut outputs,
        events: &[],
        params_in: params,
        params_out: &mut out,
        transport: &info,
        sidechain_routed: routed,
    };
    proc.process(&mut ctx);
    assert_eq!(outputs[0], outputs[1], "both sides alike");
    outputs[0].to_vec()
}

fn change(frame: u32, id: ParamId, value: f64) -> ParamChange {
    ParamChange { frame, id, value }
}

#[test]
fn every_registered_unit_has_a_ref_and_info() {
    for d in registry() {
        let r = builtin_ref(d.id).unwrap_or_else(|| panic!("{}", d.id));
        assert_eq!(r.format, PluginFormat::Builtin, "{}", d.id);
        assert_eq!(r.id, d.id);
        assert_eq!(r.name, d.name);
        assert_eq!(r.vendor, BUILTIN_VENDOR);
        assert_eq!(r.version, d.state_version.to_string());
        let info = builtin_info(d.id).unwrap();
        assert_eq!(info.plugin, r, "{}", d.id);
        assert_eq!(info.kind, core_host::PluginKind::Effect);
        assert!(!info.note_input);
        assert_eq!(info.main_input(), Some(0), "{}", d.id);
        assert_eq!(info.inputs.len(), 1 + usize::from(d.key_input), "{}", d.id);
        assert_eq!(info.sidechain_input().is_some(), d.key_input, "{}", d.id);
        assert!(info.inputs.iter().all(|p| p.channels == 2));
        assert_eq!(info.outputs.len(), 1);
        assert_eq!(info.outputs[0].channels, 2);
        assert_eq!(info.params.len(), d.params.len(), "{}", d.id);
        for (p, s) in info.params.iter().zip(d.params) {
            let what = format!("{} {}", d.id, s.name);
            assert_eq!(p.id, ParamId(u64::from(s.id)), "{what}");
            assert_eq!(p.name, s.name, "{what}");
            assert_eq!(
                (p.min, p.max, p.default),
                (s.min, s.max, s.default),
                "{what}"
            );
            assert_eq!(p.stepped, !s.choices.is_empty(), "{what}");
            assert_eq!(p.automatable, s.automatable, "{what}");
            assert_eq!(p.read_only, s.read_only, "{what}");
            assert_eq!(p.choices, s.choices.to_vec(), "{what}");
            let taper = match s.taper {
                core_dsp::Taper::Linear => ParamTaper::Linear,
                core_dsp::Taper::Log => ParamTaper::Log,
            };
            assert_eq!(p.taper, taper, "{what}");
        }
        assert_eq!(preset_names(d.id).len(), d.presets.len());
    }
    assert_eq!(builtin_ref("nope"), None);
    assert!(builtin_info("nope").is_none());
    // The test unit's table, as the host shows it.
    let info = builtin_info("test-gain").unwrap();
    let freq = info.param(FREQ).unwrap();
    assert_eq!((freq.taper, freq.unit), (ParamTaper::Log, ParamUnit::Hz));
    assert_eq!(info.param(MODE).unwrap().choices, ["A", "B", "C"]);
    assert!(info.param(GR).unwrap().read_only);
}

/// The demo song with one insert on the built-in synth's strip, and that
/// slot.
fn with_insert(plugin: PluginRef) -> (core_model::document::Document, SeqId, PluginInstanceId) {
    let doc = demo_document().unwrap();
    let song = find_sequence(&doc, "Song").unwrap();
    let mut b = Builder::from_doc(doc);
    let strip = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let slot = b.insert(strip, plugin).unwrap();
    (b.finish(), song, slot)
}

/// Plays `doc` for `frames` with `host`'s instances (none: no host) and
/// returns the left channel.
fn play(
    doc: &core_model::document::Document,
    song: SeqId,
    host: Option<&PluginHost>,
    frames: usize,
) -> Vec<f32> {
    let (mut engine, r) = Engine::new(
        EngineConfig::new(SR),
        Box::new(OfflineSinks::new(1 << 16).with_tone()),
    )
    .unwrap();
    if let Some(h) = host {
        engine.set_insert_factory(Box::new(h.factory()));
    }
    let mut be = OfflineBackend::new(SR, 256);
    be.start(r).unwrap();
    engine.load(doc, song).unwrap();
    engine.play().unwrap();
    let mut out = Vec::new();
    while out.len() < frames {
        be.block(256);
        out.extend_from_slice(be.output(256).0);
    }
    out
}

#[test]
fn an_unknown_unit_is_a_placeholder_with_its_reason() {
    let nope = PluginRef {
        format: PluginFormat::Builtin,
        id: "nope".into(),
        name: "Tape Echo".into(),
        vendor: BUILTIN_VENDOR.into(),
        version: "1".into(),
    };
    let (doc, song, slot) = with_insert(nope);
    let mut host = PluginHost::new(SR, 4096).unwrap();
    host.sync(&doc);
    let r = host.wait_ready(Duration::from_secs(30));
    assert!(r.loaded.is_empty(), "{r:?}");
    let why = host.failure(slot).unwrap_or_default().to_string();
    assert!(
        why.contains("Tape Echo is not in this version of VizDAW"),
        "{why}"
    );
    // Audio passes: the song sounds as it does without the insert.
    let dry_doc = demo_document().unwrap();
    let dry = play(&dry_doc, song, None, 24_000);
    let wet = play(&doc, song, Some(&host), 24_000);
    assert!(dry.iter().any(|x| *x != 0.0));
    assert_eq!(dry, wet);
}

#[test]
fn automation_splits_the_block_at_each_change() {
    let mut inst = test_gain();
    let mut p = inst.activate(SR, 512).unwrap();
    let out = block(
        p.as_mut(),
        &[1.0; 512],
        None,
        false,
        &[change(100, GAIN, -60.0), change(300, GAIN, 0.0)],
    );
    // Unity up to the first change, exactly.
    assert!(out[..100].iter().all(|x| *x == 1.0), "{:?}", &out[..100]);
    assert_eq!(out[99], 1.0);
    // Ramping down from frame 100 …
    assert!(out[100] < 1.0);
    for w in out[100..300].windows(2) {
        assert!(w[1] < w[0], "monotone down: {w:?}");
    }
    // … and back up from frame 300.
    for w in out[300..].windows(2) {
        assert!(w[1] > w[0], "monotone up: {w:?}");
    }
    // The mirror holds the last applied value.
    assert_eq!(inst.param_value(GAIN), Some(0.0));
}

#[test]
fn state_round_trip_restores_every_value_and_latency() {
    let mut a = test_gain();
    a.set_params(&[(GAIN, -6.0), (MODE, 2.0), (LATENCY, 1.0), (FREQ, 440.0)])
        .unwrap();
    let blob = a.save_state().unwrap();
    let text = String::from_utf8(blob.clone()).unwrap();
    assert!(text.contains("\"unit\":\"test-gain\""), "{text}");
    // Every non-read-only parameter, in id order: not the read-only one.
    assert!(
        text.contains("\"params\":[[1,-6.0],[2,440.0],[3,2.0],[4,1.0]]"),
        "{text}"
    );
    let mut b = test_gain();
    b.load_state(&blob).unwrap();
    for id in [GAIN, FREQ, MODE, LATENCY] {
        assert_eq!(b.param_value(id), a.param_value(id), "{id:?}");
    }
    assert_eq!(b.param_value(GAIN), Some(-6.0));
    assert_eq!(b.info().latency, 0, "before activation");
    let _p = b.activate(SR, 512).unwrap();
    assert_eq!(b.info().latency, 64, "on the first activation");

    // Review Focus 1: a Saturator saved at 4× is at 23 frames on its first
    // activation, not after a restart.
    let mut s = BuiltinInstance::new("saturator").unwrap();
    let os = s
        .info()
        .params
        .iter()
        .find(|p| p.name == "Oversampling")
        .unwrap()
        .clone();
    let four = os.choices.iter().position(|c| c.contains('4')).unwrap() as f64;
    s.set_params(&[(os.id, four)]).unwrap();
    let blob = s.save_state().unwrap();
    let mut back = BuiltinInstance::new("saturator").unwrap();
    back.load_state(&blob).unwrap();
    let _p = back.activate(SR, 512).unwrap();
    assert_eq!(back.info().latency, 23);
    assert_eq!(back.param_value(os.id), Some(four));
}

#[test]
fn state_of_another_unit_is_rejected() {
    let mut verb = BuiltinInstance::new("reverb").unwrap();
    let blob = verb.save_state().unwrap();
    let mut g = test_gain();
    g.set_params(&[(GAIN, -3.0)]).unwrap();
    assert!(matches!(
        g.load_state(&blob),
        Err(HostError::StateRejected(_))
    ));
    assert!(matches!(
        g.load_state(b"not json"),
        Err(HostError::StateRejected(_))
    ));
    // Nothing changed.
    assert_eq!(g.param_value(GAIN), Some(-3.0));
}

#[test]
fn state_with_hostile_values_loads_clamped() {
    let mut g = test_gain();
    g.set_params(&[(GAIN, -3.0), (MODE, 1.0)]).unwrap();
    let blob = br#"{"unit":"test-gain","version":1,"params":[[1,null],[2,1e9],[3,-7],[99,5],[5,-20],"x",[4]]}"#;
    g.load_state(blob).unwrap();
    assert_eq!(g.param_value(GAIN), Some(0.0), "NaN takes the default");
    assert_eq!(g.param_value(FREQ), Some(20_000.0), "clamped to the max");
    assert_eq!(g.param_value(MODE), Some(0.0), "clamped to the min");
    assert_eq!(g.param_value(LATENCY), Some(0.0), "missing value: default");
    assert_eq!(g.param_value(GR), Some(0.0), "read-only: not loaded");
    assert_eq!(g.param_value(ParamId(99)), None);
}

#[test]
fn changing_a_latency_param_restarts_with_new_latency() {
    let (doc, song, slot) = with_insert(builtin_ref("test-gain").unwrap());
    let mut host = PluginHost::new(SR, 4096).unwrap();
    host.sync(&doc);
    let r = host.wait_ready(Duration::from_secs(30));
    assert_eq!(r.loaded, vec![slot], "{r:?}");
    let (mut engine, renderer) = Engine::new(
        EngineConfig::new(SR),
        Box::new(OfflineSinks::new(1 << 16).with_tone()),
    )
    .unwrap();
    engine.set_insert_factory(Box::new(host.factory()));
    engine.load(&doc, song).unwrap();
    let mut be = OfflineBackend::new(SR, 256);
    be.start(renderer).unwrap();
    engine.play().unwrap();
    be.block(256);
    assert_eq!(engine.latency_frames(), 0);
    host.set_param(slot, LATENCY, 1.0);
    be.block(256);
    // The instance asks for a restart; the host's service restarts it
    // through the engine, and it comes back at 64.
    let r = host.service(&mut engine, &doc, song).unwrap();
    assert_eq!(r.restart, vec![slot], "{r:?}");
    let start = Instant::now();
    while host.instance(slot).is_none_or(|i| i.info().latency != 64) {
        host.service(&mut engine, &doc, song).unwrap();
        be.block(256);
        assert!(start.elapsed() < Duration::from_secs(10), "never restarted");
    }
    assert_eq!(host.instance(slot).unwrap().param_value(LATENCY), Some(1.0));
    // Asked once: no further restart.
    be.block(256);
    let r = host.service(&mut engine, &doc, song).unwrap();
    assert!(r.restart.is_empty(), "{r:?}");
    be.block(256);
    assert_eq!(engine.latency_frames(), 64);
}

#[test]
fn unrouted_key_never_reaches_the_effect() {
    let input: Vec<f32> = (0..256).map(|i| (i as f32 * 0.01).sin() * 0.5).collect();
    let key = vec![0.9f32; 256];
    // The processor: a loud port that is not routed is never the key.
    let mut inst = test_gain();
    let mut p = inst.activate(SR, 256).unwrap();
    assert_eq!(block(p.as_mut(), &input, Some(&key), false, &[]), input);
    assert_eq!(block(p.as_mut(), &input, Some(&key), true, &[]), key);
    // A routed key of zeros is a key (silence), not the input.
    assert_eq!(
        block(p.as_mut(), &input, Some(&[0.0; 256]), true, &[]),
        vec![0.0; 256]
    );
    // Through the adapter: no sidechain → the input; a sidechain → it.
    let info = inst.info().clone();
    let (back, _returned) = std::sync::mpsc::channel();
    let (_, audio) = param_queues();
    let mut fx = PluginEffect::new(PluginInstanceId(1), p, &info, 256, audio, back);
    let mut io = StereoBuf::new(256);
    io.left.copy_from_slice(&input);
    io.right.copy_from_slice(&input);
    fx.process_block(256, &mut io, None, &BlockInfo::default());
    assert_eq!(&io.left[..256], &input[..]);
    let mut sc = StereoBuf::new(256);
    sc.left.copy_from_slice(&key);
    sc.right.copy_from_slice(&key);
    io.left.copy_from_slice(&input);
    io.right.copy_from_slice(&input);
    fx.process_block(256, &mut io, Some(&sc), &BlockInfo::default());
    assert_eq!(&io.left[..256], &key[..]);
    // And removed again: back to the input on the very next block.
    io.left.copy_from_slice(&input);
    io.right.copy_from_slice(&input);
    fx.process_block(256, &mut io, None, &BlockInfo::default());
    assert_eq!(&io.left[..256], &input[..]);
    drop(fx.into_processor());
}

#[test]
fn surface_preset_load_applies_in_the_processor() {
    let mut inst = test_gain();
    let mut p = inst.activate(SR, 2048).unwrap();
    assert_eq!(inst.presets().names, ["Unity", "Minus Six"]);
    assert_eq!(inst.presets().current, Some(0), "the defaults are Unity");
    inst.load_preset(1).unwrap();
    let out = block(p.as_mut(), &[1.0; 2048], None, false, &[]);
    // The gain starts moving at the block's first frame …
    assert!(out[0] < 1.0, "{}", out[0]);
    // … and is −6 dB from 20 ms on.
    let ramp = (0.02 * SR).round() as usize;
    for x in &out[ramp..] {
        assert!((x - db(-6.0)).abs() <= 1e-6, "{x}");
    }
    assert_eq!(inst.presets().current, Some(1));
    assert_eq!(inst.param_value(GAIN), Some(-6.0));
    // The host hears of the plug-in's own change.
    assert!(inst.idle().params_changed);
    assert!(!inst.idle().params_changed, "once");
    assert!(inst.load_preset(9).is_err());
    // Names as the commands take them.
    assert_eq!(
        preset_values("test-gain", "minus six"),
        Some(vec![
            (GAIN, -6.0),
            (FREQ, 1000.0),
            (MODE, 0.0),
            (LATENCY, 0.0)
        ])
    );
    assert_eq!(preset_values("test-gain", "Nope"), None);
    assert_eq!(preset_values("nope", "Unity"), None);
}

/// A preset loaded while active, before the next audio block: what comes
/// after it wins, and it is read and saved at once.
#[test]
fn a_change_right_after_a_preset_wins() {
    let mut inst = test_gain();
    let mut p = inst.activate(SR, 2048).unwrap();
    inst.load_preset(1).unwrap();
    assert_eq!(inst.param_value(GAIN), Some(-6.0), "read at once");
    assert_eq!(inst.presets().current, Some(1));
    let saved = String::from_utf8(inst.save_state().unwrap()).unwrap();
    assert!(saved.contains("[1,-6.0]"), "{saved}");
    inst.set_params(&[(FREQ, 500.0)]).unwrap();
    block(p.as_mut(), &[1.0; 64], None, false, &[]);
    assert_eq!(inst.param_value(GAIN), Some(-6.0), "the preset");
    assert_eq!(inst.param_value(FREQ), Some(500.0), "the edit after it");
    // A state loaded after a preset replaces it.
    inst.load_preset(1).unwrap();
    inst.load_state(br#"{"unit":"test-gain","version":1,"params":[[1,-9.0]]}"#)
        .unwrap();
    block(p.as_mut(), &[1.0; 64], None, false, &[]);
    assert_eq!(inst.param_value(GAIN), Some(-9.0));
}

/// A restart before the processor ran keeps the preset.
#[test]
fn a_preset_outlives_a_restart_before_the_next_block() {
    let mut inst = test_gain();
    let p = inst.activate(SR, 2048).unwrap();
    inst.load_preset(1).unwrap();
    inst.deactivate(p);
    assert_eq!(inst.param_value(GAIN), Some(-6.0));
    let mut p = inst.activate(SR, 2048).unwrap();
    let out = block(p.as_mut(), &[1.0; 2048], None, false, &[]);
    assert!((out[2047] - db(-6.0)).abs() <= 1e-6, "{}", out[2047]);
}

#[test]
fn gain_reduction_reads_back_through_param_value() {
    let mut inst = test_gain();
    assert_eq!(inst.param_value(GR), Some(0.0), "inactive: the default");
    let mut p = inst.activate(SR, 2048).unwrap();
    block(
        p.as_mut(),
        &[0.5; 2048],
        None,
        false,
        &[change(0, GAIN, -6.0)],
    );
    let gr = inst.param_value(GR).unwrap();
    assert!((gr + 6.0).abs() < 1e-4, "{gr}");
    // A host value for a read-only parameter is ignored.
    block(p.as_mut(), &[0.5; 64], None, false, &[change(0, GR, -30.0)]);
    let gr = inst.param_value(GR).unwrap();
    assert!((gr + 6.0).abs() < 1e-4, "{gr}");
    assert!(inst.set_params(&[(GR, -30.0)]).is_ok());
}

#[test]
fn state_from_a_newer_build_is_refused() {
    let mut g = test_gain();
    g.set_params(&[(GAIN, -3.0)]).unwrap();
    // A later build's state: its values must not be read down (and then
    // saved without what this build does not know).
    let newer = br#"{"unit":"test-gain","version":2,"params":[[1,-6.0],[77,0.5]]}"#;
    match g.load_state(newer) {
        Err(HostError::StateRejected(why)) => assert!(why.contains("newer"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(g.param_value(GAIN), Some(-3.0), "nothing changed");
    // The current version, and a state without one, still load.
    g.load_state(br#"{"unit":"test-gain","version":1,"params":[[1,-6.0]]}"#)
        .unwrap();
    assert_eq!(g.param_value(GAIN), Some(-6.0));
    g.load_state(br#"{"unit":"test-gain","params":[[1,-9.0]]}"#)
        .unwrap();
    assert_eq!(g.param_value(GAIN), Some(-9.0));
}

/// A Test Gain insert whose stored state is `bytes`, loaded by a host
/// that refused it.
fn with_refused_state(
    bytes: &[u8],
) -> (
    core_model::history::History,
    PluginInstanceId,
    PluginHost,
    core_model::ids::StateBlobId,
) {
    let (doc, _song, slot) = with_insert(builtin_ref("test-gain").unwrap());
    let mut hist = core_model::history::History::new(doc);
    let blob = hist.capture_state(slot, bytes).unwrap();
    let mut host = PluginHost::new(SR, 4096).unwrap();
    host.sync(hist.doc());
    let r = host.wait_ready(Duration::from_secs(30));
    assert_eq!(r.loaded, vec![slot], "{r:?}");
    assert_eq!(r.rejected_state.len(), 1, "{r:?}");
    assert_eq!(r.rejected_state[0].0, slot);
    (hist, slot, host, blob)
}

fn stored(hist: &core_model::history::History, slot: PluginInstanceId) -> Vec<u8> {
    let id = hist.doc().plugin_slot(slot).unwrap().state.unwrap();
    hist.doc().state_arc(id).unwrap().to_vec()
}

#[test]
fn a_refused_state_survives_a_save() {
    let newer = br#"{"unit":"test-gain","version":2,"params":[[1,-6.0],[77,0.5]]}"#;
    for bytes in [&newer[..], b"not a state at all"] {
        let (mut hist, slot, mut host, blob) = with_refused_state(bytes);
        assert_eq!(host.capture(&mut hist, slot).unwrap(), blob);
        assert!(host.capture_all(&mut hist, &Default::default()).is_empty());
        host.idle();
        assert_eq!(host.capture(&mut hist, slot).unwrap(), blob);
        assert_eq!(stored(&hist, slot), bytes, "the song keeps the original");
    }
}

fn set_gain(hist: &mut core_model::history::History, slot: PluginInstanceId, v: f64) {
    hist.execute(
        &core_model::command::Command::Mixer(core_model::command::MixerCmd::SetPluginParams {
            slot,
            params: vec![(GAIN, v)],
        }),
        &core_model::selection::ViewFilter::default(),
    )
    .unwrap();
}

/// An edit after a refused state keeps both: the song's original state (a
/// later plug-in version may read it) and the edit, over it.
#[test]
fn a_user_edit_after_a_refused_state_keeps_the_state_and_the_edit() {
    let newer = br#"{"unit":"test-gain","version":2,"params":[[1,-18.0]]}"#;
    let (mut hist, slot, mut host, blob) = with_refused_state(newer);
    host.set_param(slot, GAIN, -12.0);
    // The app records it; the sync that follows leaves it.
    set_gain(&mut hist, slot, -12.0);
    host.sync(hist.doc());
    for _ in 0..2 {
        assert_eq!(host.capture(&mut hist, slot).unwrap(), blob);
        assert_eq!(stored(&hist, slot), newer, "the original stays");
        let params = &hist.doc().plugin_slot(slot).unwrap().params;
        assert_eq!(params.get(&GAIN), Some(&-12.0), "and so does the edit");
        host.sync(hist.doc());
    }
    // The song opened again: still refused, with the edit applied.
    let mut again = PluginHost::new(SR, 4096).unwrap();
    again.sync(hist.doc());
    let r = again.wait_ready(Duration::from_secs(30));
    assert_eq!(r.rejected_state.len(), 1, "{r:?}");
    let held = again.instance(slot).unwrap().param_value(GAIN);
    assert_eq!(held, Some(-12.0));
    assert_eq!(again.capture(&mut hist, slot).unwrap(), blob);
    assert_eq!(stored(&hist, slot), newer);
    // An undo of the edit leaves the original state alone.
    hist.undo().unwrap();
    host.sync(hist.doc());
    assert_eq!(host.capture(&mut hist, slot).unwrap(), blob);
    assert_eq!(stored(&hist, slot), newer);
    let params = &hist.doc().plugin_slot(slot).unwrap().params;
    assert_eq!(params.get(&GAIN), None);
}

/// A value the running plug-in was sent that the song does not have yet
/// (a move still under the mouse) goes into the overlay on a save.
#[test]
fn a_save_after_a_refused_state_keeps_a_value_not_recorded_yet() {
    let newer = br#"{"unit":"test-gain","version":2,"params":[[1,-18.0]]}"#;
    let (mut hist, slot, mut host, blob) = with_refused_state(newer);
    host.set_param(slot, GAIN, -12.0);
    assert_eq!(host.capture(&mut hist, slot).unwrap(), blob);
    assert_eq!(stored(&hist, slot), newer);
    let params = &hist.doc().plugin_slot(slot).unwrap().params;
    assert_eq!(params.get(&GAIN), Some(&-12.0));
    assert!(host.uncommitted(slot).is_empty());
    // One an open pass writes as automation is not a static value.
    let (mut hist, slot, mut host, blob) = with_refused_state(newer);
    host.set_param(slot, GAIN, -12.0);
    let riding = std::collections::BTreeSet::from([GAIN]);
    assert_eq!(host.capture_with(&mut hist, slot, &riding).unwrap(), blob);
    assert_eq!(stored(&hist, slot), newer);
    assert!(hist.doc().plugin_slot(slot).unwrap().params.is_empty());
}

#[test]
fn a_new_state_after_a_refused_one_replaces_it() {
    let newer = br#"{"unit":"test-gain","version":2,"params":[[1,-18.0]]}"#;
    // A preset the plug-in loads itself, also after an edit.
    let (mut hist, slot, mut host, blob) = with_refused_state(newer);
    host.set_param(slot, GAIN, -12.0);
    set_gain(&mut hist, slot, -12.0);
    host.sync(hist.doc());
    let (mut engine, renderer) = Engine::new(
        EngineConfig::new(SR),
        Box::new(OfflineSinks::new(1 << 16).with_tone()),
    )
    .unwrap();
    engine.set_insert_factory(Box::new(host.factory()));
    let song = find_sequence(hist.doc(), "Song").unwrap();
    engine.load(hist.doc(), song).unwrap();
    let mut be = OfflineBackend::new(SR, 256);
    be.start(renderer).unwrap();
    engine.play().unwrap();
    be.block(256);
    host.instance(slot).unwrap().load_preset(1).unwrap();
    be.block(256);
    let r = host.service(&mut engine, hist.doc(), song).unwrap();
    assert_eq!(r.params_changed, vec![slot], "{r:?}");
    assert_ne!(host.capture(&mut hist, slot).unwrap(), blob);
    let text = String::from_utf8(stored(&hist, slot)).unwrap();
    assert!(text.contains("[1,-6.0]"), "{text}");
    assert!(text.contains("\"version\":1"), "{text}");
    // A state that loads (an undoable state change).
    let (mut hist, slot, mut host, _) = with_refused_state(newer);
    hist.execute(
        &core_model::command::Command::Mixer(core_model::command::MixerCmd::SetPluginState {
            slot,
            bytes: std::sync::Arc::from(
                &br#"{"unit":"test-gain","version":1,"params":[[1,-3.0]]}"#[..],
            ),
        }),
        &core_model::selection::ViewFilter::default(),
    )
    .unwrap();
    host.sync(hist.doc());
    host.capture(&mut hist, slot).unwrap();
    let text = String::from_utf8(stored(&hist, slot)).unwrap();
    assert!(text.contains("[1,-3.0]"), "{text}");
}
