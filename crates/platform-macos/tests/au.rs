#![cfg(target_os = "macos")]
//! The AU host against Apple's built-in units (never played on a device):
//! enumeration, ports, parameters, processing, sidechain, instruments,
//! state and UI gestures.

use core_engine::backend::BlockInfo;
use core_engine::fixtures::{Builder, demo_document};
use core_engine::graph::ProcessStatus;
use core_host::{
    AudioProcessor, MidiEvent, ParamChange, ParamEvent, ParamOut, PluginHost, PluginInstance,
    PluginKind, PortRole, ProcessCtx, Sound, SoundError,
};
use core_model::history::History;
use core_model::mixer::{ParamId, StripKind};
use platform_macos::au::{self, AuInstance};
use std::time::{Duration, Instant};

const DELAY: &str = "aufx/dely/appl";
const DYNAMICS: &str = "aufx/dcmp/appl";
const REVERB: &str = "aufx/mrev/appl";
const DLS: &str = "aumu/dls /appl";
const N: usize = 512;

fn load(id: &str) -> AuInstance {
    au::load(id, 48_000.0, N as u32).unwrap()
}

fn bufs(n: usize, v: f32) -> Vec<Box<[f32]>> {
    (0..n).map(|_| vec![v; N].into_boxed_slice()).collect()
}

struct Block {
    input: Vec<Box<[f32]>>,
    sidechain: Vec<Box<[f32]>>,
    outputs: Vec<Box<[f32]>>,
    events: Vec<MidiEvent>,
    params: Vec<ParamChange>,
}

impl Block {
    fn new(inputs: usize, outputs: usize, level: f32) -> Block {
        Block {
            input: bufs(inputs, level),
            sidechain: Vec::new(),
            outputs: bufs(outputs, 9.0),
            events: Vec::new(),
            params: Vec::new(),
        }
    }

    fn run(&mut self, p: &mut dyn AudioProcessor) -> ProcessStatus {
        let info = BlockInfo::default();
        let mut out = ParamOut::default();
        let mut ctx = ProcessCtx {
            frames: N as u32,
            input: &mut self.input,
            sidechain: &mut self.sidechain,
            outputs: &mut self.outputs,
            events: &self.events,
            params_in: &self.params,
            params_out: &mut out,
            transport: &info,
            sidechain_routed: false,
        };
        p.process(&mut ctx)
    }
}

#[test]
fn enumeration_finds_apples_units() {
    let all = au::components();
    let delay = all.iter().find(|c| c.plugin.id == DELAY).unwrap();
    assert_eq!(delay.kind, PluginKind::Effect);
    assert_eq!(delay.plugin.vendor, "Apple");
    assert_eq!(delay.plugin.name, "AUDelay");
    let dls = all.iter().find(|c| c.plugin.id == DLS).unwrap();
    assert_eq!(dls.kind, PluginKind::Instrument);
    assert_eq!(
        au::component(DYNAMICS).unwrap().plugin.name,
        "AUDynamicsProcessor"
    );
    assert!(au::component("aufx/none/appl").is_none());
    assert_eq!(
        au::parse_au_id(DELAY),
        Some((0x61756678, 0x64656c79, 0x6170706c))
    );
    assert!(
        au::sources()
            .iter()
            .any(|s| s.path.to_string_lossy() == format!("au:{DELAY}"))
    );
}

#[test]
fn the_delay_reports_parameters_and_processes() {
    let mut inst = load(DELAY);
    let info = inst.info().clone();
    assert_eq!(info.inputs[0].role, PortRole::Main);
    assert_eq!(info.outputs[0].channels, 2);
    let names: Vec<&str> = info.params.iter().map(|p| p.name.as_str()).collect();
    assert!(names.contains(&"Dry/Wet Mix"), "{names:?}");
    // All dry: the input passes unchanged.
    inst.set_params(&[(ParamId(0), 0.0)]).unwrap();
    let mut p = inst.activate(48_000.0, N as u32).unwrap();
    let mut b = Block::new(2, 2, 0.5);
    assert_eq!(b.run(p.as_mut()), ProcessStatus::Ok);
    assert!(
        b.outputs[0].iter().all(|x| (*x - 0.5).abs() < 1e-4),
        "{:?}",
        &b.outputs[0][..4]
    );
    // All wet with a 5 ms delay: silence, then the input 240 frames later.
    b.params = vec![
        ParamChange {
            frame: 0,
            id: ParamId(0),
            value: 100.0,
        },
        ParamChange {
            frame: 0,
            id: ParamId(1),
            value: 0.005,
        },
    ];
    p.reset();
    b.run(p.as_mut());
    b.params.clear();
    b.run(p.as_mut());
    assert!(b.outputs[1].iter().any(|x| x.abs() > 0.1));
    inst.deactivate(p);
}

#[test]
fn the_dynamics_processor_processes_and_apples_units_offer_no_sidechain() {
    // None of Apple's built-in effects takes a second input bus on current
    // macOS (Plan Ruling 8), so the AU sidechain path is checked by hand
    // with a third-party unit; here the main path and the port report are.
    let mut inst = load(DYNAMICS);
    assert_eq!(inst.info().sidechain_input(), None);
    let mut p = inst.activate(48_000.0, N as u32).unwrap();
    let mut b = Block::new(2, 2, 0.25);
    for _ in 0..20 {
        assert_eq!(b.run(p.as_mut()), ProcessStatus::Ok);
    }
    assert!(b.outputs[0].iter().all(|x| x.is_finite() && x.abs() > 0.0));
    inst.deactivate(p);
}

#[test]
fn the_matrix_reverb_rings() {
    let mut inst = load(REVERB);
    let mut p = inst.activate(48_000.0, N as u32).unwrap();
    let mut b = Block::new(2, 2, 0.3);
    for _ in 0..10 {
        assert_eq!(b.run(p.as_mut()), ProcessStatus::Ok);
    }
    b.input = bufs(2, 0.0);
    let mut tail = false;
    for _ in 0..10 {
        b.run(p.as_mut());
        tail |= b.outputs[0].iter().any(|x| x.abs() > 1e-6);
    }
    assert!(tail, "it rings after the input stops");
    inst.deactivate(p);
}

#[test]
fn the_dls_synth_plays_a_note() {
    let mut inst = load(DLS);
    let info = inst.info().clone();
    assert_eq!(info.kind, PluginKind::Instrument);
    assert!(info.note_input && info.inputs.is_empty());
    let mut p = inst.activate(48_000.0, N as u32).unwrap();
    let mut b = Block::new(0, info.output_channels(), 0.0);
    b.events.push(MidiEvent::new(0, &[0x90, 60, 110]));
    let mut loud = false;
    for _ in 0..20 {
        b.run(p.as_mut());
        b.events.clear();
        loud |= b.outputs[0].iter().any(|x| x.abs() > 1e-4);
    }
    assert!(loud);
    inst.deactivate(p);
}

#[test]
fn state_round_trips() {
    let mut a = load(DELAY);
    a.set_params(&[(ParamId(1), 0.123)]).unwrap();
    let state = a.save_state().unwrap();
    assert!(state.starts_with(b"bplist00"), "a binary property list");
    let mut b = load(DELAY);
    assert!(
        (b.param_value(ParamId(1)).unwrap() - 1.0).abs() < 1e-6,
        "the default"
    );
    b.load_state(&state).unwrap();
    assert!((b.param_value(ParamId(1)).unwrap() - 0.123).abs() < 1e-6);
    assert!(b.load_state(b"junk").is_err());
}

/// A unit through the host (nothing plays): a sound loads as one undo step,
/// the class info of another unit is refused and changes nothing, and Undo
/// brings the old settings back.
#[test]
fn a_sound_loads_is_refused_and_undone() {
    let none = std::collections::BTreeSet::new();
    let time = ParamId(1);
    let mut b = Builder::from_doc(demo_document().unwrap());
    let strip = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let id = b
        .insert(strip, au::component(DELAY).unwrap().plugin)
        .unwrap();
    let mut hist = History::new(b.finish());
    let mut host = PluginHost::new(48_000.0, N as u32).unwrap();
    host.add_format(Box::new(au::AuFormat::new()));
    host.sync(hist.doc());
    let r = host.wait_ready(Duration::from_secs(10));
    assert_eq!(r.loaded, vec![id], "{:?}", r.failed);
    let value = |host: &mut PluginHost| {
        let v = host.instance(id).unwrap().param_value(time).unwrap();
        (v * 1000.0).round() / 1000.0
    };
    // Set in the unit only: the song does not have it.
    let set = [(time, 0.25)];
    host.instance(id).unwrap().set_params(&set).unwrap();
    let sound_of = |unit: &str, values: &[(ParamId, f64)]| {
        let mut u = load(unit);
        u.set_params(values).unwrap();
        Sound {
            state: u.save_state().unwrap().into(),
            params: Default::default(),
        }
    };

    let before = hist.doc().clone();
    let foreign = sound_of(DYNAMICS, &[]);
    let r = host.load_sound(&mut hist, id, &foreign, &none, "Load Preset");
    assert!(matches!(r, Err(SoundError::Refused(_))), "{r:?}");
    assert_eq!(value(&mut host), 0.25);
    assert_eq!(hist.doc(), &before);
    assert_eq!(hist.undo_depth(), 0);

    let preset = sound_of(DELAY, &[(time, 0.75)]);
    let r = host.load_sound(&mut hist, id, &preset, &none, "Load Preset");
    assert_eq!(r, Ok(true));
    host.sync(hist.doc());
    assert_eq!(value(&mut host), 0.75);
    assert_eq!(hist.undo_depth(), 1);
    hist.undo().unwrap();
    host.sync(hist.doc());
    assert_eq!(value(&mut host), 0.25);
    hist.redo().unwrap();
    host.sync(hist.doc());
    assert_eq!(value(&mut host), 0.75);
}

#[test]
fn ui_gestures_are_captured() {
    let mut inst = load(DELAY);
    inst.simulate_ui_gesture(ParamId(0), 25.0);
    let start = Instant::now();
    let mut got = Vec::new();
    while got.len() < 3 && start.elapsed() < Duration::from_secs(2) {
        got.extend(inst.gestures());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        got,
        vec![
            ParamEvent::Begin(ParamId(0)),
            ParamEvent::Value(ParamId(0), 25.0),
            ParamEvent::End(ParamId(0)),
        ]
    );
    assert_eq!(inst.param_value(ParamId(0)), Some(25.0));
}

#[test]
fn it_activates_again_after_a_deactivation() {
    let mut inst = load(DELAY);
    inst.set_params(&[(ParamId(0), 0.0)]).unwrap();
    for round in 0..3 {
        let mut p = inst.activate(48_000.0, N as u32).unwrap();
        assert!(inst.is_active());
        let mut b = Block::new(2, 2, 0.5);
        assert_eq!(b.run(p.as_mut()), ProcessStatus::Ok, "round {round}");
        assert!(
            b.outputs[0].iter().all(|x| (*x - 0.5).abs() < 1e-4),
            "round {round}: {:?}",
            &b.outputs[0][..4]
        );
        inst.deactivate(p);
        assert!(!inst.is_active());
    }
    // Re-initializing is not a latency change.
    assert!(!inst.idle().latency_changed);
}

/// Gestures until an `End` arrives (or two seconds pass).
fn gestures_until_end(inst: &mut AuInstance) -> Vec<ParamEvent> {
    let start = Instant::now();
    let mut got = Vec::new();
    while !got.iter().any(|e| matches!(e, ParamEvent::End(_)))
        && start.elapsed() < Duration::from_secs(2)
    {
        got.extend(inst.gestures());
        std::thread::sleep(Duration::from_millis(5));
    }
    got
}

#[test]
fn read_only_parameters_and_host_echoes_are_not_gestures() {
    let mut inst = load(DYNAMICS);
    let meter = inst
        .info()
        .params
        .iter()
        .find(|p| !p.automatable)
        .map(|p| p.id)
        .expect("the dynamics processor has read-only meters");
    inst.simulate_ui_gesture(meter, 1.0);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(inst.gestures(), Vec::new(), "a meter is not the user");
    // A value equal to what the host just wrote is its own echo.
    let mut delay = load(DELAY);
    delay.set_params(&[(ParamId(0), 30.0)]).unwrap();
    delay.simulate_ui_gesture(ParamId(0), 30.0);
    assert_eq!(
        gestures_until_end(&mut delay),
        vec![ParamEvent::Begin(ParamId(0)), ParamEvent::End(ParamId(0))]
    );
}

#[test]
fn a_user_toggling_away_and_back_to_the_hosts_value_is_two_gestures() {
    let mut inst = load(DELAY);
    inst.set_params(&[(ParamId(0), 0.0)]).unwrap();
    inst.simulate_ui_gesture(ParamId(0), 100.0);
    assert_eq!(
        gestures_until_end(&mut inst),
        vec![
            ParamEvent::Begin(ParamId(0)),
            ParamEvent::Value(ParamId(0), 100.0),
            ParamEvent::End(ParamId(0)),
        ]
    );
    // Back to what the host last wrote: still the user, not an echo.
    inst.simulate_ui_gesture(ParamId(0), 0.0);
    assert_eq!(
        gestures_until_end(&mut inst),
        vec![
            ParamEvent::Begin(ParamId(0)),
            ParamEvent::Value(ParamId(0), 0.0),
            ParamEvent::End(ParamId(0)),
        ]
    );
    assert_eq!(inst.param_value(ParamId(0)), Some(0.0));
}

#[test]
fn an_automation_ramp_through_process_is_not_taken_for_the_user() {
    // Plan 4d final review I2: the audio thread writes a ramp (16 values a
    // block, a ramp's density) while the main thread drains gestures only
    // every 33 ms, far more writes apart than the echo filter remembers
    // per parameter. Whatever the unit notifies of those writes must not
    // come back as the user.
    let mut inst = load(DELAY);
    let mut p = inst.activate(48_000.0, N as u32).unwrap();
    let mut b = Block::new(2, 2, 0.5);
    let mut got = Vec::new();
    let mut drained = Instant::now();
    for k in 0..400u32 {
        b.params = (0..16u32)
            .map(|i| ParamChange {
                frame: i * 32,
                id: ParamId(0),
                value: f64::from((k * 16 + i) % 1000) / 10.0,
            })
            .collect();
        assert_eq!(b.run(p.as_mut()), ProcessStatus::Ok);
        // Roughly real time: a 512-frame block is 10.7 ms; run faster
        // than that, but slow enough for asynchronous notifications.
        std::thread::sleep(Duration::from_millis(2));
        if drained.elapsed() >= Duration::from_millis(33) {
            got.extend(inst.gestures());
            drained = Instant::now();
        }
    }
    // Late notifications too.
    let end = Instant::now();
    while end.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(33));
        got.extend(inst.gestures());
    }
    assert_eq!(got, Vec::new(), "the host's own ramp is not the user");
    // The user moving the knob still comes through.
    inst.simulate_ui_gesture(ParamId(0), 12.5);
    assert_eq!(
        gestures_until_end(&mut inst),
        vec![
            ParamEvent::Begin(ParamId(0)),
            ParamEvent::Value(ParamId(0), 12.5),
            ParamEvent::End(ParamId(0)),
        ]
    );
    inst.deactivate(p);
}

const DISTORTION: &str = "aufx/dist/appl";

/// Plan 5f-4 Ruling 7: an AU's factory presets are listed and loaded.
/// Listed and loaded twice (pre-flight C2: the entries' names belong to the
/// array and must not be released; AUDistortion's are constants, so this is
/// a weak guard and the Task 5 review is the real one).
#[test]
fn factory_presets_are_listed_and_loaded() {
    let mut inst = load(DISTORTION);
    let p = inst.presets();
    assert!(p.names.len() > 1, "{p:?}");
    assert!(p.names.iter().all(|n| !n.is_empty()));
    assert_eq!(inst.presets().names, p.names, "listed twice, the same");
    inst.load_preset(1).unwrap();
    assert_eq!(inst.presets().current, Some(1));
    inst.load_preset(0).unwrap();
    inst.load_preset(1).unwrap();
    assert_eq!(inst.presets().current, Some(1), "loaded twice");
    assert!(inst.load_preset(p.names.len()).is_err(), "past the last");
    assert_eq!(
        inst.presets().current,
        Some(1),
        "a refused load changes nothing"
    );
    assert_eq!(inst.presets().names, p.names);
}

/// Pre-flight I2 (Ruling 7): the parameter notices a preset load causes are
/// the host's own writes, never gestures, so a load makes no "Set …" undo
/// step and writes no automation.
#[test]
fn a_preset_load_is_not_a_gesture() {
    let mut inst = load(DISTORTION);
    let n = inst.presets().names.len();
    assert!(n > 1);
    for i in [1, 0, n - 1] {
        inst.load_preset(i).unwrap();
    }
    let until = Instant::now() + Duration::from_millis(300);
    let mut got = Vec::new();
    while Instant::now() < until {
        got.extend(inst.gestures());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(got, Vec::new(), "a preset load is the host's write");
}

/// B-018: a preset the unit loads itself (as its own view does) is reported, so the
/// host can read its values; probe (1) showed no parameter notice for it.
#[test]
fn a_preset_the_unit_loads_itself_is_reported() {
    let mut inst = load(DISTORTION);
    let _ = inst.idle();
    inst.simulate_own_preset(1);
    let until = Instant::now() + Duration::from_millis(300);
    let mut seen = false;
    while Instant::now() < until && !seen {
        seen = inst.idle().params_changed;
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(seen, "no state notice from the unit");
}

/// Ruling 7: the host's own preset load and state restore are not the unit's own change.
#[test]
fn a_preset_the_host_loads_is_not_the_units_own() {
    let mut inst = load(DISTORTION);
    let bytes = inst.save_state().unwrap();
    let _ = inst.idle();
    inst.load_preset(1).unwrap();
    inst.load_state(&bytes).unwrap();
    let until = Instant::now() + Duration::from_millis(300);
    while Instant::now() < until {
        assert!(!inst.idle().params_changed);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Final review Important 1: a preset the unit loads itself marks its
/// state for saving even when it changes no parameter value (a name, or
/// state outside its parameters), so Close asks; the host's own preset
/// load and state restore mark nothing.
#[test]
fn a_preset_the_unit_loads_itself_marks_its_state_even_with_no_value_change() {
    let mut inst = load(DISTORTION);
    let bytes = inst.save_state().unwrap();
    let _ = inst.idle();
    // The host's own loads: nothing to mark.
    inst.load_preset(1).unwrap();
    inst.load_state(&bytes).unwrap();
    inst.load_preset(1).unwrap();
    let until = Instant::now() + Duration::from_millis(300);
    while Instant::now() < until {
        assert!(!inst.idle().state_dirty, "the host's own load");
        std::thread::sleep(Duration::from_millis(5));
    }
    let ids: Vec<ParamId> = inst.info().params.iter().map(|p| p.id).collect();
    let values = |inst: &mut AuInstance| -> Vec<Option<f64>> {
        ids.iter().map(|id| inst.param_value(*id)).collect()
    };
    let before = values(&mut inst);
    // The same preset again, from outside the host's load path: no value
    // changes.
    inst.simulate_own_preset(1);
    let until = Instant::now() + Duration::from_millis(300);
    let mut dirty = false;
    while Instant::now() < until && !dirty {
        dirty = inst.idle().state_dirty;
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(values(&mut inst), before, "no value changed");
    assert!(dirty, "the unit's own preset marks its state");
    assert!(!inst.idle().state_dirty, "reported once");
}
