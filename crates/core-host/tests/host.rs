//! The plugin host: loads a document's plugins (loader thread, then the
//! main thread), feeds the overlay, turns gestures into undoable commands,
//! captures state, restarts on latency changes and follows the engine's
//! block size.

mod common;

use common::plugin;
use core_engine::backend::AudioBackend;
use core_engine::engine::{Engine, EngineConfig, find_sequence};
use core_engine::fixtures::{Builder, demo_document};
use core_engine::offline::{OfflineBackend, OfflineSinks};
use core_host::{OfflineRender, PluginHost, PluginKind};
use core_model::command::{Command, MixerCmd};
use core_model::document::Document;
use core_model::history::History;
use core_model::ids::{PluginInstanceId, SeqId};
use core_model::mixer::{ParamId, PluginFormat, StripKind};
use core_model::selection::ViewFilter;
use std::time::{Duration, Instant};

const SR: f64 = 48_000.0;
const WAIT: Duration = Duration::from_secs(10);

fn host(max: u32) -> PluginHost {
    let mut h = PluginHost::new(SR, max).unwrap();
    for (p, _) in core_host::clap::list_bundle(&test_plugins::bundle()).unwrap() {
        h.register_path(PluginFormat::Clap, &p.id, test_plugins::bundle());
    }
    h
}

fn engine(h: &PluginHost, max: u32) -> (Engine, OfflineBackend) {
    let mut cfg = EngineConfig::new(SR);
    cfg.max_frames = max;
    let (mut e, r) = Engine::new(cfg, Box::new(OfflineSinks::new(1 << 16).with_tone())).unwrap();
    e.set_insert_factory(Box::new(h.factory()));
    let mut b = OfflineBackend::new(SR, 256);
    b.start(r).unwrap();
    (e, b)
}

/// The demo with a Test Gain insert on the built-in synth's strip.
fn with_gain() -> (History, SeqId, PluginInstanceId) {
    let doc = demo_document().unwrap();
    let song = find_sequence(&doc, "Song").unwrap();
    let mut b = Builder::from_doc(doc);
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let id = b.insert(synth, plugin("vizdaw.test.gain")).unwrap();
    (History::new(b.finish()), song, id)
}

/// Peak of the next `frames` frames.
fn peak(b: &mut OfflineBackend, frames: usize) -> f32 {
    let mut p = 0.0f32;
    let mut done = 0;
    while done < frames {
        b.block(256);
        p = b.output(256).0.iter().fold(p, |m, x| m.max(x.abs()));
        done += 256;
    }
    p
}

fn run(h: &mut History, cmd: MixerCmd) {
    h.execute(&Command::Mixer(cmd), &ViewFilter::default())
        .unwrap();
}

#[test]
fn loads_the_documents_plugins_and_plays_them() {
    let (hist, song, gain) = with_gain();
    let mut b = Builder::from_doc(hist.doc().clone());
    let (d, synth) = b
        .plugin_dest("Synth4", plugin("vizdaw.test.synth4"))
        .unwrap();
    let lane = b.lane(song, "Keys", Some(d)).unwrap();
    b.notes(song, lane, &[(0, 69, 0xFFFF, 15_360)]).unwrap();
    let doc = b.finish();
    let mut host = host(4096);
    assert!(!host.sync(&doc), "two loads in progress");
    assert_eq!(host.pending(), 2);
    let r = host.wait_ready(WAIT);
    assert_eq!(r.loaded.len(), 2, "{:?}", r.failed);
    assert!(r.reload);
    assert_eq!(
        host.instance(synth).unwrap().info().kind,
        PluginKind::Instrument
    );
    let (mut engine, mut be) = engine(&host, 4096);
    let report = engine.load(&doc, song).unwrap();
    assert!(report.graph.placeholders.is_empty(), "{:?}", report.graph);
    assert!(report.unroutable.is_empty(), "{:?}", report.warnings);
    engine.play().unwrap();
    assert!(peak(&mut be, 9600) > 0.0);
    assert!(host.instance(gain).is_some());
    drop(engine);
    drop(be);
}

#[test]
fn overlay_edits_and_their_undo_reach_the_running_plugin() {
    let (mut hist, song, gain) = with_gain();
    let mut host = host(4096);
    host.sync(hist.doc());
    host.wait_ready(WAIT);
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    engine.play().unwrap();
    peak(&mut be, 24_000);
    let full = peak(&mut be, 24_000);
    run(
        &mut hist,
        MixerCmd::SetPluginParams {
            slot: gain,
            params: vec![(ParamId(0), 0.0)],
        },
    );
    host.sync(hist.doc());
    assert_eq!(peak(&mut be, 24_000), 0.0, "gain 0 silences it");
    hist.undo().unwrap();
    host.sync(hist.doc());
    let back = peak(&mut be, 24_000);
    assert!(
        back > 0.5 * full,
        "undo restores the base value: {back} vs {full}"
    );
    drop(engine);
}

#[test]
fn ui_gestures_become_undoable_commands() {
    let (mut hist, song, gain) = with_gain();
    let mut host = host(4096);
    host.sync(hist.doc());
    host.wait_ready(WAIT);
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    // "Wiggle" makes the plugin perform a gesture on Gain.
    host.set_param(gain, ParamId(2), 0.4);
    peak(&mut be, 512);
    let r = host.service(&mut engine, hist.doc(), song).unwrap();
    assert_eq!(r.gestures.len(), 1);
    assert_eq!(r.gestures[0].values, vec![(ParamId(0), 0.4)]);
    PluginHost::commit_gestures(&mut hist, &r.gestures).unwrap();
    let slot = hist.doc().plugin_slot(gain).unwrap();
    assert_eq!(slot.params.get(&ParamId(0)), Some(&0.4));
    assert_eq!(hist.undo_label(), Some("Change Plugin Parameter"));
    hist.undo().unwrap();
    assert!(hist.doc().plugin_slot(gain).unwrap().params.is_empty());
    drop(engine);
}

#[test]
fn capture_stores_the_state_and_a_new_host_restores_it() {
    let (mut hist, _song, gain) = with_gain();
    run(
        &mut hist,
        MixerCmd::SetPluginParams {
            slot: gain,
            params: vec![(ParamId(0), 0.3)],
        },
    );
    let depth = hist.undo_depth();
    let doc_before: Document;
    {
        let mut host = host(4096);
        host.sync(hist.doc());
        host.wait_ready(WAIT);
        let blob = host.capture(&mut hist, gain).unwrap();
        let slot = hist.doc().plugin_slot(gain).unwrap();
        assert_eq!(slot.state, Some(blob));
        assert!(
            slot.params.is_empty(),
            "the overlay is folded into the state"
        );
        assert_eq!(hist.undo_depth(), depth, "no undo step");
        doc_before = hist.doc().clone();
    }
    let mut fresh = host(4096);
    fresh.sync(&doc_before);
    let r = fresh.wait_ready(WAIT);
    assert!(r.rejected_state.is_empty());
    assert_eq!(
        fresh.instance(gain).unwrap().param_value(ParamId(0)),
        Some(0.3)
    );
}

/// A value sent to a running plugin through its queue, captured before
/// any block delivered it (the engine stopped, no device, a quick save):
/// the plugin's state does not have it yet, so the capture keeps it in
/// the overlay.
#[test]
fn a_queued_value_survives_a_capture_before_a_block() {
    let (mut hist, _song, gain) = with_gain();
    let mut h = host(4096);
    h.sync(hist.doc());
    h.wait_ready(WAIT);
    run(
        &mut hist,
        MixerCmd::SetPluginParams {
            slot: gain,
            params: vec![(ParamId(0), 0.3)],
        },
    );
    h.sync(hist.doc());
    h.capture(&mut hist, gain).unwrap();
    assert_eq!(
        hist.doc()
            .plugin_slot(gain)
            .unwrap()
            .params
            .get(&ParamId(0)),
        Some(&0.3),
        "kept in the overlay"
    );
    let doc = hist.doc().clone();
    let mut fresh = host(4096);
    fresh.sync(&doc);
    fresh.wait_ready(WAIT);
    assert_eq!(
        fresh.instance(gain).unwrap().param_value(ParamId(0)),
        Some(0.3)
    );
}

/// Runs the gain insert (overlay `overlay`), asks it to restart (a
/// latency change) and lets the engine retire its processor, which then
/// processes no more blocks; the host has not taken it back yet.
fn retired_gain(
    overlay: Option<f64>,
) -> (
    History,
    SeqId,
    PluginInstanceId,
    PluginHost,
    Engine,
    OfflineBackend,
) {
    let (mut hist, song, gain) = with_gain();
    if let Some(v) = overlay {
        run(
            &mut hist,
            MixerCmd::SetPluginParams {
                slot: gain,
                params: vec![(ParamId(0), v)],
            },
        );
    }
    let mut h = host(4096);
    h.sync(hist.doc());
    h.wait_ready(WAIT);
    let (mut engine, mut be) = engine(&h, 4096);
    engine.load(hist.doc(), song).unwrap();
    engine.play().unwrap();
    peak(&mut be, 1024);
    // The latency change makes the plug-in ask for a restart.
    h.set_param(gain, ParamId(1), 64.0);
    let mut restarted = false;
    for _ in 0..500 {
        peak(&mut be, 256);
        let r = h.service(&mut engine, hist.doc(), song).unwrap();
        if r.restart.contains(&gain) {
            restarted = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(restarted, "no restart");
    (hist, song, gain, h, engine, be)
}

/// Plays blocks until the host has taken the processor back: parked
/// (inactive) or activated again (it reads the new latency then).
fn until_returned(h: &mut PluginHost, be: &mut OfflineBackend, gain: PluginInstanceId) {
    for _ in 0..500 {
        be.block(256);
        h.idle();
        let inst = h.instance(gain).unwrap();
        if !inst.is_active() || inst.info().latency == 64 {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("the processor never came back");
}

/// A value queued to a processor the engine retired, then a refused load
/// parks the instance (inactive, its old queue still there): a capture
/// keeps the value the processor never got.
#[test]
fn a_queued_value_survives_a_capture_while_parked() {
    let (hist, _song, gain, mut h, mut engine, mut be) = retired_gain(None);
    // A load the engine refuses: a new insert makes a load owed, and the
    // sequence does not exist.
    let mut b = Builder::from_doc(hist.doc().clone());
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    b.insert(synth, plugin("vizdaw.test.bank")).unwrap();
    let mut hist2 = History::new(b.finish());
    h.sync(hist2.doc());
    // Refused once the new insert is in: an error, or a compiled graph
    // with an error. No block runs meanwhile.
    let mut refused = false;
    for _ in 0..2000 {
        refused = match h.service(&mut engine, hist2.doc(), SeqId(u64::MAX)) {
            Err(_) => true,
            Ok(r) => r.compiled.is_some_and(|c| c.graph.error.is_some()),
        };
        if refused {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(refused, "the load was not refused");
    // The value goes to the retired processor's queue.
    run(
        &mut hist2,
        MixerCmd::SetPluginParams {
            slot: gain,
            params: vec![(ParamId(0), 0.3)],
        },
    );
    h.sync(hist2.doc());
    until_returned(&mut h, &mut be, gain);
    assert!(!h.instance(gain).unwrap().is_active(), "parked");
    h.capture(&mut hist2, gain).unwrap();
    assert_eq!(
        hist2
            .doc()
            .plugin_slot(gain)
            .unwrap()
            .params
            .get(&ParamId(0)),
        Some(&0.3),
        "kept in the overlay"
    );
    drop(engine);
}

/// An undo queues the base value to a processor the engine retired before
/// any block took it: the reactivated processor is sent it again, so the
/// plug-in does not keep the removed value.
#[test]
fn a_base_value_the_old_processor_never_got_reaches_the_new_one() {
    let (mut hist, song, gain, mut h, mut engine, mut be) = retired_gain(Some(0.3));
    hist.undo().unwrap();
    h.sync(hist.doc());
    until_returned(&mut h, &mut be, gain);
    // Reactivated after a successful load.
    for _ in 0..500 {
        h.service(&mut engine, hist.doc(), song).unwrap();
        peak(&mut be, 256);
        if h.instance(gain).unwrap().is_active() {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(h.instance(gain).unwrap().is_active());
    peak(&mut be, 2048);
    // What the plug-in holds: its state, through a capture and a new host.
    h.capture(&mut hist, gain).unwrap();
    let doc = hist.doc().clone();
    let mut fresh = host(4096);
    fresh.sync(&doc);
    fresh.wait_ready(WAIT);
    assert_eq!(
        fresh.instance(gain).unwrap().param_value(ParamId(0)),
        Some(1.0),
        "the base value, not the removed 0.3"
    );
    drop(engine);
}

#[test]
fn a_latency_change_restarts_the_plugin_and_recompiles() {
    let (hist, song, gain) = with_gain();
    let mut host = host(4096);
    host.sync(hist.doc());
    host.wait_ready(WAIT);
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    assert_eq!(engine.latency_frames(), 0);
    host.set_param(gain, ParamId(1), 256.0);
    let mut latency = 0;
    for _ in 0..500 {
        peak(&mut be, 256);
        host.service(&mut engine, hist.doc(), song).unwrap();
        latency = engine.latency_frames();
        if latency == 256 {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(latency, 256);
    assert_eq!(host.instance(gain).unwrap().info().latency, 256);
    drop(engine);
}

#[test]
fn unknown_and_unavailable_plugins_are_placeholders_with_a_reason() {
    let doc = demo_document().unwrap();
    let song = find_sequence(&doc, "Song").unwrap();
    let mut b = Builder::from_doc(doc);
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let nope = b.insert(synth, plugin("vizdaw.test.nope")).unwrap();
    let off = b.insert(synth, plugin("vizdaw.test.gain")).unwrap();
    let doc = b.finish();
    let mut host = host(4096);
    host.set_unavailable(
        PluginFormat::Clap,
        "vizdaw.test.gain",
        Some("Disabled in Plugin Manager".into()),
    );
    host.sync(&doc);
    let r = host.wait_ready(WAIT);
    assert_eq!(r.failed.len(), 1);
    assert!(r.failed[0].1.contains("not found"), "{:?}", r.failed);
    let (mut engine, _be) = engine(&host, 4096);
    let report = engine.load(&doc, song).unwrap();
    let why: Vec<(PluginInstanceId, String)> = report.graph.placeholders.clone();
    assert!(
        why.iter()
            .any(|(id, w)| *id == nope && w.contains("not found"))
    );
    assert!(
        why.iter()
            .any(|(id, w)| *id == off && w == "Disabled in Plugin Manager")
    );
    // Enabling it loads the waiting slot.
    host.set_unavailable(PluginFormat::Clap, "vizdaw.test.gain", None);
    host.sync(&doc);
    assert_eq!(host.wait_ready(WAIT).loaded, vec![off]);
    drop(engine);
}

#[test]
fn removed_instances_are_deactivated_and_dropped() {
    let (mut hist, song, gain) = with_gain();
    let mut host = host(4096);
    host.sync(hist.doc());
    host.wait_ready(WAIT);
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    peak(&mut be, 512);
    run(&mut hist, MixerCmd::RemoveInsert { slot: gain });
    host.sync(hist.doc());
    engine.load(hist.doc(), song).unwrap();
    assert_eq!(host.live_count(), 0);
    assert_eq!(host.retiring(), 1, "its processor is still in the engine");
    for _ in 0..500 {
        peak(&mut be, 256);
        host.idle();
        if host.retiring() == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(host.retiring(), 0, "given back and deactivated");
    drop(engine);
}

#[test]
fn a_larger_block_size_reactivates_plugins() {
    let (hist, song, _gain) = with_gain();
    let mut host = host(512);
    host.sync(hist.doc());
    host.wait_ready(WAIT);
    let (mut engine, mut be) = engine(&host, 512);
    engine.load(hist.doc(), song).unwrap();
    engine.play().unwrap();
    peak(&mut be, 512);
    let mut r = be.stop().unwrap();
    r.prepare(2048);
    be.start(r).unwrap();
    let mut done = false;
    for _ in 0..500 {
        let rep = host.service(&mut engine, hist.doc(), song).unwrap();
        if let Some(c) = rep.compiled {
            done = host.config().1 == 2048 && c.graph.placeholders.is_empty();
        }
        be.block(2048);
        if done {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(done, "plugins re-activated for 2048-frame blocks");
    assert_eq!(engine.counters().xruns, 0);
    drop(engine);
}

// ---------------------------------------------------------------------------
// A scripted plugin (registered as an AU so it does not clash with the CLAP
// test bundle): its processor emits the parameter events a test queues and
// records every value the host sends, so tests can see exactly what the
// plugin holds.

use core_engine::graph::ProcessStatus;
use core_host::queue::PARAM_QUEUE;
use core_host::{
    AudioPortInfo, AudioProcessor, HostError, InstanceEvents, LoadRequest, ParamEvent, ParamInfo,
    PluginEditor, PluginFormat as HostFormat, PluginInfo, PluginInstance, PortRole, PrepareJob,
    Prepared, ProcessCtx, Tail,
};
use core_model::mixer::PluginRef;
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const GAIN: ParamId = ParamId(0);
const OTHER: ParamId = ParamId(1);
/// A read-only meter (with the `meter` switch).
const METER: ParamId = ParamId(2);
/// The own-change quiet time of the scripted plug-in's hosts.
const QUIET: Duration = Duration::from_millis(30);

#[derive(Default)]
struct Script {
    /// What the plugin holds.
    held: Mutex<BTreeMap<ParamId, f64>>,
    /// Events its processor emits at the next block.
    events: Mutex<VecDeque<ParamEvent>>,
    /// Ask for a restart at the next idle.
    restart: AtomicBool,
    /// Events the instance reports from the main thread (as AU listeners
    /// do) at the next `gestures()`.
    ui: Mutex<VecDeque<ParamEvent>>,
    /// Every `set_params` call, in order.
    sets: Mutex<Vec<Vec<(ParamId, f64)>>>,
    /// Whether it names its parameters for a refresh, as the bundled
    /// Multi-Q does.
    refresh: AtomicBool,
    /// Every value its processors received, in order.
    received: Mutex<Vec<(ParamId, f64)>>,
    /// The plug-in posted a "values changed" notice: reported by the next
    /// `idle` as `params_changed` (B-018).
    own: AtomicBool,
    /// It posts that notice for the host's writes too (`set_params`,
    /// `load_state` and values its processor receives), as some plug-ins
    /// do.
    notice_on_write: AtomicBool,
    /// `save_state` answers empty bytes.
    empty_state: AtomicBool,
    /// `load_state` refuses every state.
    refuse_state: AtomicBool,
    /// A refused `load_state` leaves `Gain` at 9 all the same, as a plug-in
    /// that reads part of a state before it gives up.
    half_apply: AtomicBool,
    /// `Other` is a stepped parameter.
    stepped_other: AtomicBool,
    /// It also lists a read-only meter, `METER`.
    meter: AtomicBool,
    /// Notices `idle` reported.
    notices: AtomicUsize,
}

impl Script {
    fn held(&self, p: ParamId) -> f64 {
        self.held.lock().unwrap()[&p]
    }
    fn emit(&self, events: &[ParamEvent]) {
        self.events.lock().unwrap().extend(events.iter().copied());
    }
    fn notice_for_write(&self) {
        if self.notice_on_write.load(Ordering::Relaxed) {
            self.own.store(true, Ordering::Relaxed);
        }
    }
}

/// The plug-in changes `p` to `v` itself (a preset it loads): no gesture,
/// only its "values changed" notice.
fn own(s: &Script, p: ParamId, v: f64) {
    s.held.lock().unwrap().insert(p, v);
    s.own.store(true, Ordering::Relaxed);
}

fn fake_ref() -> PluginRef {
    PluginRef {
        format: PluginFormat::Au,
        id: "test/fake/vizd".into(),
        name: "Fake".into(),
        vendor: "VizDAW".into(),
        version: "1.0.0".into(),
    }
}

fn fake_info() -> PluginInfo {
    let port = |name: &str| AudioPortInfo {
        name: name.into(),
        channels: 2,
        role: PortRole::Main,
    };
    let param = |id, name: &str, default| ParamInfo {
        id,
        name: name.into(),
        module: String::new(),
        min: 0.0,
        max: 10.0,
        default,
        stepped: false,
        automatable: true,
        hidden: false,
        read_only: false,
        taper: Default::default(),
        unit: Default::default(),
        choices: Vec::new(),
    };
    PluginInfo {
        plugin: fake_ref(),
        kind: PluginKind::Effect,
        inputs: vec![port("In")],
        outputs: vec![port("Out")],
        note_input: false,
        params: vec![param(GAIN, "Gain", 1.0), param(OTHER, "Other", 0.0)],
        latency: 0,
        tail: Tail::None,
    }
}

struct FakeFormat(Arc<Script>);

impl HostFormat for FakeFormat {
    fn format(&self) -> PluginFormat {
        PluginFormat::Au
    }
    fn prepare(&self, _req: &LoadRequest) -> PrepareJob {
        Box::new(|| Ok(Prepared(Box::new(()))))
    }
    fn finish(
        &mut self,
        _req: &LoadRequest,
        _prepared: Prepared,
    ) -> Result<Box<dyn PluginInstance>, HostError> {
        *self.0.held.lock().unwrap() = BTreeMap::from([(GAIN, 1.0), (OTHER, 0.0)]);
        let mut info = fake_info();
        if self.0.stepped_other.load(Ordering::Relaxed) {
            for p in info.params.iter_mut().filter(|p| p.id == OTHER) {
                p.stepped = true;
            }
        }
        if self.0.meter.load(Ordering::Relaxed) {
            let mut meter = info.params[0].clone();
            meter.id = METER;
            meter.name = "Meter".into();
            meter.default = 0.0;
            meter.read_only = true;
            info.params.push(meter);
            self.0.held.lock().unwrap().insert(METER, 0.0);
        }
        Ok(Box::new(FakeInstance {
            script: self.0.clone(),
            info,
            active: false,
        }))
    }
}

struct FakeInstance {
    script: Arc<Script>,
    info: PluginInfo,
    active: bool,
}

struct FakeProcessor {
    script: Arc<Script>,
    blocks: u64,
}

impl AudioProcessor for FakeProcessor {
    fn process(&mut self, ctx: &mut ProcessCtx<'_>) -> ProcessStatus {
        self.blocks += 1;
        {
            let mut held = self.script.held.lock().unwrap();
            for c in ctx.params_in {
                held.insert(c.id, c.value);
                self.script.received.lock().unwrap().push((c.id, c.value));
            }
            if !ctx.params_in.is_empty() {
                self.script.notice_for_write();
            }
        }
        // The user moves the plugin's own controls.
        while let Some(e) = self.script.events.lock().unwrap().pop_front() {
            if let ParamEvent::Value(p, v) = e {
                self.script.held.lock().unwrap().insert(p, v);
            }
            ctx.params_out.push(e);
        }
        for (o, i) in ctx.outputs.iter_mut().zip(ctx.input.iter()) {
            let n = ctx.frames as usize;
            o[..n].copy_from_slice(&i[..n]);
        }
        ProcessStatus::Ok
    }
    fn reset(&mut self) {}
}

impl FakeInstance {
    /// Takes the plug-in's "values changed" notice, counting it.
    fn notice(&self) -> bool {
        let n = self.script.own.swap(false, Ordering::Relaxed);
        if n {
            self.script.notices.fetch_add(1, Ordering::Relaxed);
        }
        n
    }
}

impl PluginInstance for FakeInstance {
    fn info(&self) -> &PluginInfo {
        &self.info
    }
    fn activate(&mut self, _sr: f64, _max: u32) -> Result<Box<dyn AudioProcessor>, HostError> {
        assert!(!self.active, "activated twice");
        self.active = true;
        Ok(Box::new(FakeProcessor {
            script: self.script.clone(),
            blocks: 0,
        }))
    }
    fn deactivate(&mut self, _processor: Box<dyn AudioProcessor>) {
        assert!(self.active, "deactivated while inactive");
        self.active = false;
    }
    fn is_active(&self) -> bool {
        self.active
    }
    fn save_state(&mut self) -> Result<Vec<u8>, HostError> {
        if self.script.empty_state.load(Ordering::Relaxed) {
            return Ok(Vec::new());
        }
        let held = self.script.held.lock().unwrap();
        Ok(held
            .iter()
            .map(|(k, v)| format!("{}={v};", k.0))
            .collect::<String>()
            .into_bytes())
    }
    fn load_state(&mut self, data: &[u8]) -> Result<(), HostError> {
        if self.script.refuse_state.load(Ordering::Relaxed) {
            if self.script.half_apply.load(Ordering::Relaxed) {
                self.script.held.lock().unwrap().insert(GAIN, 9.0);
            }
            return Err(HostError::StateRejected("a newer version's".into()));
        }
        let text = String::from_utf8(data.to_vec()).unwrap();
        let mut held = self.script.held.lock().unwrap();
        for kv in text.split(';').filter(|s| !s.is_empty()) {
            let (k, v) = kv.split_once('=').unwrap();
            held.insert(ParamId(k.parse().unwrap()), v.parse().unwrap());
        }
        drop(held);
        self.script.notice_for_write();
        Ok(())
    }
    fn set_params(&mut self, values: &[(ParamId, f64)]) -> Result<(), HostError> {
        self.script.sets.lock().unwrap().push(values.to_vec());
        let mut held = self.script.held.lock().unwrap();
        for (k, v) in values {
            held.insert(*k, *v);
        }
        drop(held);
        self.script.notice_for_write();
        Ok(())
    }
    fn param_value(&mut self, id: ParamId) -> Option<f64> {
        self.script.held.lock().unwrap().get(&id).copied()
    }
    fn values_to_refresh(&self) -> Vec<ParamId> {
        if self.script.refresh.load(Ordering::Relaxed) {
            vec![GAIN, OTHER]
        } else {
            Vec::new()
        }
    }
    fn editor(&mut self) -> Option<&mut dyn PluginEditor> {
        None
    }
    fn idle(&mut self) -> InstanceEvents {
        InstanceEvents {
            restart: self.script.restart.swap(false, Ordering::Relaxed),
            params_changed: self.notice(),
            ..InstanceEvents::default()
        }
    }
    fn gestures(&mut self) -> Vec<ParamEvent> {
        let events: Vec<ParamEvent> = self.script.ui.lock().unwrap().drain(..).collect();
        for e in &events {
            if let ParamEvent::Value(p, v) = e {
                self.script.held.lock().unwrap().insert(*p, *v);
            }
        }
        events
    }
}

/// The demo with the scripted plugin as an insert on the synth's strip,
/// loaded (its processor on the shelf, no engine yet).
fn with_fake() -> (History, SeqId, PluginInstanceId, PluginHost, Arc<Script>) {
    with_script(Arc::new(Script::default()))
}

/// [`with_fake`] with a script set up before the plug-in loads.
fn with_script(script: Arc<Script>) -> (History, SeqId, PluginInstanceId, PluginHost, Arc<Script>) {
    let doc = demo_document().unwrap();
    let song = find_sequence(&doc, "Song").unwrap();
    let mut b = Builder::from_doc(doc);
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let id = b.insert(synth, fake_ref()).unwrap();
    let hist = History::new(b.finish());
    let mut h = host(4096);
    h.set_own_change_quiet(QUIET);
    h.add_format(Box::new(FakeFormat(script.clone())));
    h.sync(hist.doc());
    let r = h.wait_ready(WAIT);
    assert_eq!(r.loaded, vec![id], "{:?}", r.failed);
    (hist, song, id, h, script)
}

/// One timer tick: a few blocks, then `service`.
fn tick(
    host: &mut PluginHost,
    engine: &mut Engine,
    be: &mut OfflineBackend,
    hist: &History,
    song: SeqId,
) -> core_host::IdleReport {
    peak(be, 512);
    host.service(engine, hist.doc(), song).unwrap()
}

fn gain_params(hist: &History, id: PluginInstanceId) -> Vec<(ParamId, f64)> {
    let slot = hist.doc().plugin_slot(id).unwrap();
    slot.params.iter().map(|(k, v)| (*k, *v)).collect()
}

#[test]
fn a_drag_in_the_plugin_is_never_fought_and_its_undo_restores_the_base() {
    let (mut hist, song, id, mut host, script) = with_fake();
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    tick(&mut host, &mut engine, &mut be, &hist, song);
    // The user grabs Gain and moves it; the gesture stays open over ticks.
    script.emit(&[ParamEvent::Begin(GAIN), ParamEvent::Value(GAIN, 0.5)]);
    for _ in 0..4 {
        let r = tick(&mut host, &mut engine, &mut be, &hist, song);
        assert!(r.gestures.is_empty(), "still open: {:?}", r.gestures);
    }
    peak(&mut be, 512);
    assert_eq!(
        script.held(GAIN),
        0.5,
        "the host never sends the base mid-drag"
    );
    script.emit(&[ParamEvent::Value(GAIN, 0.6), ParamEvent::End(GAIN)]);
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(r.gestures.len(), 1);
    assert_eq!(r.gestures[0].values, vec![(GAIN, 0.6)]);
    // A tick before the caller commits must not echo the base either.
    tick(&mut host, &mut engine, &mut be, &hist, song);
    PluginHost::commit_gestures(&mut hist, &r.gestures).unwrap();
    tick(&mut host, &mut engine, &mut be, &hist, song);
    peak(&mut be, 512);
    assert_eq!(script.held(GAIN), 0.6);
    assert_eq!(gain_params(&hist, id), vec![(GAIN, 0.6)]);
    // Undo of the gesture sends the base value.
    hist.undo().unwrap();
    host.sync(hist.doc());
    peak(&mut be, 512);
    assert_eq!(script.held(GAIN), 1.0);
    drop(engine);
}

#[test]
fn main_thread_gestures_from_the_instance_are_reported_by_idle() {
    let (mut hist, song, id, mut host, script) = with_fake();
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    tick(&mut host, &mut engine, &mut be, &hist, song);
    script.ui.lock().unwrap().extend([
        ParamEvent::Begin(GAIN),
        ParamEvent::Value(GAIN, 0.7),
        ParamEvent::End(GAIN),
    ]);
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(r.gestures.len(), 1);
    assert_eq!(r.gestures[0].slot, id);
    assert_eq!(r.gestures[0].values, vec![(GAIN, 0.7)]);
    PluginHost::commit_gestures(&mut hist, &r.gestures).unwrap();
    tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(gain_params(&hist, id), vec![(GAIN, 0.7)]);
    assert_eq!(script.held(GAIN), 0.7);
    drop(engine);
}

#[test]
fn a_mixer_value_is_kept_until_the_document_has_it_and_a_newer_edit_wins() {
    let (mut hist, song, id, mut host, script) = with_fake();
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    // A mixer control moving; it commits only on mouse-up.
    host.set_param(id, GAIN, 0.2);
    for _ in 0..4 {
        tick(&mut host, &mut engine, &mut be, &hist, song);
    }
    peak(&mut be, 512);
    assert_eq!(script.held(GAIN), 0.2, "not reverted before the commit");
    run(
        &mut hist,
        MixerCmd::SetPluginParams {
            slot: id,
            params: vec![(GAIN, 0.2)],
        },
    );
    host.sync(hist.doc());
    peak(&mut be, 512);
    assert_eq!(script.held(GAIN), 0.2);
    // Moving it again, then an undo before that commit: the undo is a
    // newer edit of Gain and wins.
    host.set_param(id, GAIN, 0.8);
    tick(&mut host, &mut engine, &mut be, &hist, song);
    peak(&mut be, 512);
    assert_eq!(script.held(GAIN), 0.8);
    hist.undo().unwrap();
    host.sync(hist.doc());
    peak(&mut be, 512);
    assert_eq!(script.held(GAIN), 1.0, "the undo restores the base");
    drop(engine);
}

/// Plan 5f-2 Ruling 6: a value sent and not yet in the document is the
/// live state a bounce's copies take; once the document has it, it is not
/// uncommitted any more.
#[test]
fn uncommitted_values_are_what_the_document_does_not_have_yet() {
    let (mut hist, _, id, mut host, _) = with_fake();
    assert_eq!(host.uncommitted(id), vec![]);
    host.set_param(id, GAIN, 0.2);
    assert_eq!(host.uncommitted(id), vec![(GAIN, 0.2)]);
    run(
        &mut hist,
        MixerCmd::SetPluginParams {
            slot: id,
            params: vec![(GAIN, 0.2)],
        },
    );
    host.sync(hist.doc());
    assert_eq!(host.uncommitted(id), vec![]);
    assert_eq!(host.uncommitted(PluginInstanceId(9_999)), vec![]);
}

#[test]
fn a_plugin_gesture_is_not_echoed_before_it_is_committed() {
    let (hist, song, gain) = with_gain();
    let mut host = host(4096);
    host.sync(hist.doc());
    host.wait_ready(WAIT);
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    engine.play().unwrap();
    peak(&mut be, 24_000);
    let full = peak(&mut be, 24_000);
    // "Wiggle" makes the plugin perform a gesture setting Gain to 0.4.
    host.set_param(gain, ParamId(2), 0.4);
    peak(&mut be, 512);
    let r = host.service(&mut engine, hist.doc(), song).unwrap();
    assert_eq!(r.gestures.len(), 1);
    // Not committed yet: further ticks leave the plugin alone.
    for _ in 0..4 {
        peak(&mut be, 512);
        host.service(&mut engine, hist.doc(), song).unwrap();
    }
    peak(&mut be, 24_000);
    let now = peak(&mut be, 24_000);
    assert!(
        now > 0.3 * full && now < 0.5 * full,
        "the plugin keeps its gesture value: {now} vs {full}"
    );
    drop(engine);
}

#[test]
fn a_removed_slot_restored_before_the_engine_reloads_keeps_its_instance() {
    let (mut hist, song, gain) = with_gain();
    let mut host = host(4096);
    host.sync(hist.doc());
    host.wait_ready(WAIT);
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    engine.play().unwrap();
    peak(&mut be, 24_000);
    run(&mut hist, MixerCmd::RemoveInsert { slot: gain });
    host.sync(hist.doc()); // no engine load (another load could be pending)
    assert_eq!(host.retiring(), 1);
    hist.undo().unwrap();
    assert!(
        host.sync(hist.doc()),
        "the instance is revived, not reloaded"
    );
    host.wait_ready(WAIT);
    engine.load(hist.doc(), song).unwrap();
    assert_eq!(host.retiring(), 0);
    assert_eq!(host.live_count(), 1);
    // Parameters reach the processor the engine plays.
    host.set_param(gain, ParamId(0), 0.0);
    peak(&mut be, 24_000);
    assert_eq!(peak(&mut be, 24_000), 0.0);
    drop(engine);
}

#[test]
fn an_undo_past_the_first_capture_restores_the_loaded_values() {
    let (mut hist, song, id, mut host, script) = with_fake();
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    run(
        &mut hist,
        MixerCmd::SetPluginParams {
            slot: id,
            params: vec![(GAIN, 0.3)],
        },
    );
    host.sync(hist.doc());
    peak(&mut be, 512);
    assert_eq!(script.held(GAIN), 0.3);
    host.capture(&mut hist, id).unwrap();
    assert!(hist.doc().plugin_slot(id).unwrap().state.is_some());
    hist.undo().unwrap();
    let slot = hist.doc().plugin_slot(id).unwrap();
    assert!(slot.state.is_none() && slot.params.is_empty());
    host.sync(hist.doc());
    peak(&mut be, 512);
    assert_eq!(
        script.held(GAIN),
        1.0,
        "back to the value it was loaded with"
    );
    // Redo brings the edit back.
    hist.redo().unwrap();
    host.sync(hist.doc());
    peak(&mut be, 512);
    assert_eq!(script.held(GAIN), 0.3);
    drop(engine);
}

/// Plan 6e Ruling 10: an undoable `SetPluginState` reaches the running
/// plugin on `sync`, and so does its undo.
#[test]
fn sync_loads_a_changed_state_and_the_undone_one() {
    let (mut hist, song, id, mut host, script) = with_fake();
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    hist.capture_state(id, b"0=0.25;").unwrap();
    host.sync(hist.doc());
    assert_eq!(script.held(GAIN), 0.25);
    run(
        &mut hist,
        MixerCmd::SetPluginState {
            slot: id,
            bytes: Arc::from(&b"0=0.75;"[..]),
        },
    );
    host.sync(hist.doc());
    peak(&mut be, 512);
    assert_eq!(script.held(GAIN), 0.75);
    hist.undo().unwrap();
    host.sync(hist.doc());
    peak(&mut be, 512);
    assert_eq!(script.held(GAIN), 0.25, "the undone state is loaded again");
    drop(engine);
}

/// Task 3 fix round 1: a document whose blob keeps its ID but holds other
/// bytes (a hash collision, made here by editing a saved package's blob
/// file) is loaded again; the host does not skip it on the ID alone.
#[test]
fn sync_reloads_a_state_whose_id_is_the_same_but_bytes_differ() {
    use core_model::state::{blob_file_name, blob_id};
    let (mut hist, song, id, mut host, script) = with_fake();
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    hist.capture_state(id, b"0=0.25;").unwrap();
    host.sync(hist.doc());
    assert_eq!(script.held(GAIN), 0.25);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let pkg = std::env::temp_dir().join(format!(
        "vizdaw-host-collide-{}-{nanos}.vizdaw",
        std::process::id()
    ));
    core_model::file::save(hist.doc(), &pkg).unwrap();
    let a = blob_id(b"0=0.25;");
    std::fs::write(pkg.join("PluginState").join(blob_file_name(a)), b"0=0.75;").unwrap();
    let tampered = core_model::file::load(&pkg);
    let _ = std::fs::remove_dir_all(&pkg);
    let tampered = tampered.unwrap();
    assert_eq!(tampered.plugin_slot(id).unwrap().state, Some(a));
    host.sync(&tampered);
    peak(&mut be, 512);
    assert_eq!(script.held(GAIN), 0.75, "same ID, other bytes: reloaded");
    // Back to the first document: reloaded again.
    host.sync(hist.doc());
    assert_eq!(script.held(GAIN), 0.25);
    drop(engine);
}

/// Task 3 re-review: a document with the same state under another copy
/// (here a save and load of it) is not loaded again, and the host keeps
/// the new copy, so the next sync is a pointer test, not a byte compare.
#[test]
fn equal_state_bytes_in_another_copy_are_not_reloaded_and_the_copy_is_kept() {
    use core_model::state::blob_id;
    let (mut hist, song, id, mut host, script) = with_fake();
    let (mut engine, _be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    hist.capture_state(id, b"0=0.25;").unwrap();
    host.sync(hist.doc());
    assert_eq!(script.held(GAIN), 0.25);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let pkg = std::env::temp_dir().join(format!(
        "vizdaw-host-copy-{}-{nanos}.vizdaw",
        std::process::id()
    ));
    core_model::file::save(hist.doc(), &pkg).unwrap();
    let copy = core_model::file::load(&pkg);
    let _ = std::fs::remove_dir_all(&pkg);
    let copy = copy.unwrap();
    let a = blob_id(b"0=0.25;");
    let theirs = copy.state_arc(a).unwrap();
    let ours = hist.doc().state_arc(a).unwrap();
    assert!(
        !Arc::ptr_eq(&theirs, &ours),
        "another copy of the same bytes"
    );
    // The plugin's own value moves; a reload would put 0.25 back.
    script.held.lock().unwrap().insert(GAIN, 0.5);
    host.sync(&copy);
    assert_eq!(script.held(GAIN), 0.5, "equal bytes: not reloaded");
    let applied = host.applied_state_bytes(id).unwrap();
    assert!(Arc::ptr_eq(&applied, &theirs), "the copy is kept");
    drop(engine);
}

#[test]
fn unpaired_gesture_events_still_become_gestures() {
    let (hist, song, id, mut host, script) = with_fake();
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    let values = |r: &core_host::IdleReport| -> Vec<Vec<(ParamId, f64)>> {
        r.gestures
            .iter()
            .inspect(|g| assert_eq!(g.slot, id))
            .map(|g| g.values.clone())
            .collect()
    };
    // A duplicate Begin (real plugins send them).
    script.emit(&[
        ParamEvent::Begin(GAIN),
        ParamEvent::Begin(GAIN),
        ParamEvent::Value(GAIN, 0.5),
        ParamEvent::End(GAIN),
    ]);
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(values(&r), vec![vec![(GAIN, 0.5)]]);
    // Values outside a gesture are one-value gestures.
    script.emit(&[ParamEvent::Value(OTHER, 3.0)]);
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(values(&r), vec![vec![(OTHER, 3.0)]]);
    // An End without a Begin closes nothing that is open elsewhere.
    script.emit(&[ParamEvent::Value(GAIN, 0.7), ParamEvent::End(GAIN)]);
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(values(&r), vec![vec![(GAIN, 0.7)]]);
    // Two parameters moved together are one gesture.
    script.emit(&[
        ParamEvent::Begin(GAIN),
        ParamEvent::Begin(OTHER),
        ParamEvent::Value(GAIN, 0.1),
        ParamEvent::Value(OTHER, 0.2),
        ParamEvent::End(GAIN),
        ParamEvent::End(OTHER),
    ]);
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(values(&r), vec![vec![(GAIN, 0.1), (OTHER, 0.2)]]);
    // A Begin lost its End (say the queue was full): the next Begin of the
    // same parameter closes it.
    script.emit(&[ParamEvent::Begin(GAIN), ParamEvent::Value(GAIN, 0.3)]);
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert!(r.gestures.is_empty());
    script.emit(&[
        ParamEvent::Begin(GAIN),
        ParamEvent::Value(GAIN, 0.4),
        ParamEvent::End(GAIN),
    ]);
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(values(&r), vec![vec![(GAIN, 0.3)], vec![(GAIN, 0.4)]]);
    drop(engine);
}

/// Plan 5e-1 Ruling 15: beside the grouped gestures, the host reports
/// every parameter event in the order the plugin sent it, from the main
/// thread (the path an AU's listener takes) and from the audio side (a
/// CLAP plugin's output events).
#[test]
fn idle_reports_every_param_event_in_order() {
    let (hist, song, id, mut host, script) = with_fake();
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    script.emit(&[
        ParamEvent::Begin(GAIN),
        ParamEvent::Value(GAIN, 0.5),
        ParamEvent::End(GAIN),
        ParamEvent::Value(OTHER, 3.0),
    ]);
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(
        r.param_events,
        vec![
            (id, ParamEvent::Begin(GAIN)),
            (id, ParamEvent::Value(GAIN, 0.5)),
            (id, ParamEvent::End(GAIN)),
            (id, ParamEvent::Value(OTHER, 3.0)),
        ]
    );
    assert_eq!(r.gestures.len(), 2, "the gestures are grouped as before");
    drop(engine);
    // The CLAP test plugin's "Wiggle": a gesture from its process call.
    let (hist, song, gain) = with_gain();
    let mut host = crate::host(4096);
    host.sync(hist.doc());
    host.wait_ready(WAIT);
    let (mut engine, mut be) = crate::engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    host.set_param(gain, ParamId(2), 0.4);
    peak(&mut be, 512);
    let r = host.service(&mut engine, hist.doc(), song).unwrap();
    assert_eq!(
        r.param_events,
        vec![
            (gain, ParamEvent::Begin(ParamId(0))),
            (gain, ParamEvent::Value(ParamId(0), 0.4)),
            (gain, ParamEvent::End(ParamId(0))),
        ]
    );
    drop(engine);
}

/// Pre-flight I7, plan 5e-1 Ruling 15: a gesture the host closes by
/// itself (its End lost and the timeout passed, or its editor closed)
/// reports an End for its open parameter, so the session's touch is
/// released.
#[test]
fn a_gesture_the_host_closes_reports_its_end() {
    let (mut hist, song, id, mut host, script) = with_fake();
    host.set_gesture_timeout(Duration::from_millis(50));
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    script.emit(&[ParamEvent::Begin(GAIN), ParamEvent::Value(GAIN, 0.5)]);
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(
        r.param_events,
        vec![
            (id, ParamEvent::Begin(GAIN)),
            (id, ParamEvent::Value(GAIN, 0.5))
        ]
    );
    std::thread::sleep(Duration::from_millis(60));
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(
        r.param_events.last(),
        Some(&(id, ParamEvent::End(GAIN))),
        "{:?}",
        r.param_events
    );
    script.emit(&[ParamEvent::Begin(GAIN), ParamEvent::Value(GAIN, 0.25)]);
    let _ = tick(&mut host, &mut engine, &mut be, &hist, song);
    host.end_gestures(id);
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(
        r.param_events.last(),
        Some(&(id, ParamEvent::End(GAIN))),
        "{:?}",
        r.param_events
    );
    // A slot removed while its gesture is open (check m9).
    script.emit(&[ParamEvent::Begin(GAIN), ParamEvent::Value(GAIN, 0.75)]);
    let _ = tick(&mut host, &mut engine, &mut be, &hist, song);
    run(&mut hist, MixerCmd::RemoveInsert { slot: id });
    host.sync(hist.doc());
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(
        r.param_events.last(),
        Some(&(id, ParamEvent::End(GAIN))),
        "{:?}",
        r.param_events
    );
    drop(engine);
}

/// Task 9 review m6 (pre-flight I7): a plugin that restarts while its
/// gesture is open reports an End for it, from the restart path.
#[test]
fn a_restart_reports_the_end_of_its_open_gesture() {
    let (hist, song, id, mut host, script) = with_fake();
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    script.emit(&[ParamEvent::Begin(GAIN), ParamEvent::Value(GAIN, 0.5)]);
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(r.param_events.len(), 2);
    script.restart.store(true, Ordering::Relaxed);
    let mut seen = Vec::new();
    for _ in 0..500 {
        seen.extend(tick(&mut host, &mut engine, &mut be, &hist, song).param_events);
        if !seen.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(seen, vec![(id, ParamEvent::End(GAIN))]);
    drop(engine);
}

#[test]
fn a_restart_in_the_middle_of_a_gesture_does_not_lose_it() {
    let (hist, song, _id, mut host, script) = with_fake();
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    script.emit(&[ParamEvent::Begin(GAIN), ParamEvent::Value(GAIN, 0.4)]);
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert!(r.gestures.is_empty());
    script.restart.store(true, Ordering::Relaxed);
    let mut gestures = Vec::new();
    let mut reloaded = false;
    for _ in 0..500 {
        let r = tick(&mut host, &mut engine, &mut be, &hist, song);
        gestures.extend(r.gestures);
        if r.compiled.is_some_and(|c| c.graph.placeholders.is_empty()) && r.restart.is_empty() {
            reloaded = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(reloaded, "restarted and loaded again");
    let values: Vec<_> = gestures.iter().map(|g| g.values.clone()).collect();
    assert_eq!(
        values,
        vec![vec![(GAIN, 0.4)]],
        "the cut-off gesture is reported"
    );
    peak(&mut be, 512);
    assert_eq!(script.held(GAIN), 0.4, "the new processor keeps the value");
    // Gestures after the restart are grouped normally.
    script.emit(&[
        ParamEvent::End(GAIN),
        ParamEvent::Begin(GAIN),
        ParamEvent::Value(GAIN, 0.9),
        ParamEvent::End(GAIN),
    ]);
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    let values: Vec<_> = r.gestures.iter().map(|g| g.values.clone()).collect();
    assert_eq!(values, vec![vec![(GAIN, 0.9)]]);
    drop(engine);
}

/// Plan 6g Task 5 fix I2: before an instance is activated a second time
/// (a restart or a new configuration), each continuous parameter is set a
/// step away and back to its value in one call, so a plug-in that rebuilds
/// its filters only on a change (the bundled EQ's pass filters) does not
/// play flat; the values it holds are kept.
#[test]
fn a_reactivated_instance_gets_its_values_set_again() {
    let (mut hist, song, id, mut host, script) = with_fake();
    script.refresh.store(true, Ordering::Relaxed);
    run(
        &mut hist,
        MixerCmd::SetPluginParams {
            slot: id,
            params: vec![(GAIN, 0.3)],
        },
    );
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    tick(&mut host, &mut engine, &mut be, &hist, song);
    peak(&mut be, 512);
    assert_eq!(script.held(GAIN), 0.3);
    let before = script.sets.lock().unwrap().len();
    script.restart.store(true, Ordering::Relaxed);
    let mut reloaded = false;
    for _ in 0..500 {
        let r = tick(&mut host, &mut engine, &mut be, &hist, song);
        if r.compiled.is_some_and(|c| c.graph.placeholders.is_empty()) && r.restart.is_empty() {
            reloaded = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(reloaded, "restarted and loaded again");
    let sets = script.sets.lock().unwrap().clone();
    assert_eq!(sets.len(), before + 1, "{sets:?}");
    let last = sets.last().unwrap();
    assert_eq!(last.len(), 4, "{last:?}");
    assert!(
        (last[0].1 - 0.31).abs() < 1e-9 && last[0].0 == GAIN,
        "{last:?}"
    );
    assert!(
        (last[1].1 - 0.01).abs() < 1e-9 && last[1].0 == OTHER,
        "{last:?}"
    );
    assert_eq!(&last[2..], &[(GAIN, 0.3), (OTHER, 0.0)]);
    peak(&mut be, 512);
    assert_eq!(script.held(GAIN), 0.3, "the overlay value is kept");
    drop(engine);
}

/// Plan 6g Task 5, fix round 2: a plug-in that names no parameters to
/// refresh (every one but the bundled Multi-Q) gets no nudge, and its
/// overlay is sent to the new processor as before.
#[test]
fn other_plugins_get_no_refresh_and_their_overlay_again() {
    let (mut hist, song, id, mut host, script) = with_fake();
    run(
        &mut hist,
        MixerCmd::SetPluginParams {
            slot: id,
            params: vec![(GAIN, 0.3)],
        },
    );
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    tick(&mut host, &mut engine, &mut be, &hist, song);
    peak(&mut be, 512);
    assert_eq!(script.held(GAIN), 0.3);
    let sets_before = script.sets.lock().unwrap().len();
    script.received.lock().unwrap().clear();
    script.restart.store(true, Ordering::Relaxed);
    let mut reloaded = false;
    for _ in 0..500 {
        let r = tick(&mut host, &mut engine, &mut be, &hist, song);
        if r.compiled.is_some_and(|c| c.graph.placeholders.is_empty()) && r.restart.is_empty() {
            reloaded = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(reloaded, "restarted and loaded again");
    peak(&mut be, 512);
    assert_eq!(
        script.sets.lock().unwrap().len(),
        sets_before,
        "no nudge: nothing set while inactive"
    );
    assert!(
        script.received.lock().unwrap().contains(&(GAIN, 0.3)),
        "the overlay reaches the new processor: {:?}",
        script.received.lock().unwrap()
    );
    assert_eq!(script.held(GAIN), 0.3);
    drop(engine);
}

#[test]
fn a_failed_engine_load_keeps_the_report_for_the_next_service() {
    let (hist, song, _id, mut host, script) = with_fake();
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    // A gesture and a restart in the same tick; the load fails.
    script.emit(&[ParamEvent::Value(GAIN, 0.5)]);
    script.restart.store(true, Ordering::Relaxed);
    peak(&mut be, 512);
    let bad = SeqId(u64::MAX);
    assert!(host.service(&mut engine, hist.doc(), bad).is_err());
    let r = host.service(&mut engine, hist.doc(), song).unwrap();
    assert_eq!(r.gestures.len(), 1, "the gesture survives the failed load");
    assert_eq!(r.gestures[0].values, vec![(GAIN, 0.5)]);
    assert!(r.compiled.is_some(), "the owed load runs");
    drop(engine);
}

#[test]
fn a_base_value_that_did_not_fit_the_queue_is_sent_again() {
    let (mut hist, song, id, mut host, script) = with_fake();
    // No engine yet: the processor waits on the shelf and its queue does
    // not drain.
    run(
        &mut hist,
        MixerCmd::SetPluginParams {
            slot: id,
            params: vec![(GAIN, 0.5)],
        },
    );
    host.sync(hist.doc());
    for i in 0..PARAM_QUEUE {
        host.set_param(id, OTHER, i as f64 / 1000.0);
    }
    hist.undo().unwrap();
    host.sync(hist.doc()); // the base does not fit
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    peak(&mut be, 8192); // drains the queue
    assert_eq!(script.held(GAIN), 0.5);
    host.sync(hist.doc());
    peak(&mut be, 512);
    assert_eq!(script.held(GAIN), 1.0, "the base was sent again");
    drop(engine);
}

// ---------------------------------------------------------------------------
// What the app needs (plan 3c): held slots (safe mode), the plugins loading
// now (crash marker), gestures whose End was lost, closing an editor.

#[test]
fn held_slots_are_placeholders_until_released() {
    let (hist, song, gain) = with_gain();
    let mut host = host(4096);
    host.hold(gain, Some("Plugins off".into()));
    assert!(host.sync(hist.doc()), "a held slot does not load");
    assert_eq!(
        host.state(gain),
        Some(core_host::SlotState::Failed("Plugins off".into()))
    );
    assert_eq!(host.held(), vec![gain]);
    let (mut engine, _be) = engine(&host, 4096);
    let report = engine.load(hist.doc(), song).unwrap();
    assert_eq!(
        report.graph.placeholders,
        vec![(gain, "Plugins off".to_string())]
    );
    host.hold(gain, None);
    assert!(host.held().is_empty());
    assert!(!host.sync(hist.doc()), "released: it loads");
    assert_eq!(host.state(gain), Some(core_host::SlotState::Loading));
    let r = host.wait_ready(WAIT);
    assert_eq!(r.loaded, vec![gain], "{:?}", r.failed);
    assert_eq!(host.state(gain), Some(core_host::SlotState::Live));
    drop(engine);
}

#[test]
fn loading_names_the_plugins_in_flight() {
    let (hist, _song, gain) = with_gain();
    let mut host = host(4096);
    assert!(host.loading().is_empty());
    host.sync(hist.doc());
    let names: Vec<(PluginInstanceId, String)> = host
        .loading()
        .into_iter()
        .map(|(id, p)| (id, p.id))
        .collect();
    assert_eq!(names, vec![(gain, "vizdaw.test.gain".to_string())]);
    host.wait_ready(WAIT);
    assert!(host.loading().is_empty());
    assert_eq!(host.state(PluginInstanceId(999)), None);
}

#[test]
fn a_gesture_whose_end_was_lost_closes_after_the_timeout() {
    let (hist, song, id, mut host, script) = with_fake();
    host.set_gesture_timeout(Duration::from_millis(50));
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    script.emit(&[ParamEvent::Begin(GAIN), ParamEvent::Value(GAIN, 0.5)]);
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert!(r.gestures.is_empty(), "still open");
    std::thread::sleep(Duration::from_millis(80));
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(r.gestures.len(), 1, "closed by the timeout");
    assert_eq!(r.gestures[0].slot, id);
    assert_eq!(r.gestures[0].values, vec![(GAIN, 0.5)]);
    drop(engine);
}

#[test]
fn closing_the_editor_ends_its_gesture() {
    let (hist, song, id, mut host, script) = with_fake();
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    script.emit(&[ParamEvent::Begin(GAIN), ParamEvent::Value(GAIN, 0.25)]);
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert!(r.gestures.is_empty());
    host.end_gestures(id);
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(r.gestures.len(), 1);
    assert_eq!(r.gestures[0].values, vec![(GAIN, 0.25)]);
    // A later End of the closed gesture opens nothing.
    script.emit(&[ParamEvent::End(GAIN)]);
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert!(r.gestures.is_empty());
    drop(engine);
}

// ---------------------------------------------------------------------------
// Turning a plugin off in the Plugin Manager unloads it at once (Task 15).

#[test]
fn disabling_a_running_plugin_captures_and_unloads_it_and_enabling_restores_it() {
    use core_host::catalog::{Catalog, CatalogEntry, ScanStatus, Source};
    const DISABLED: &str = "Disabled in Plugin Manager";
    let (hist, song, gain) = with_gain();
    let mut b = Builder::from_doc(hist.doc().clone());
    let (_, synth) = b.plugin_dest("S", plugin("vizdaw.test.synth4")).unwrap();
    let mut hist = History::new(b.finish());
    let src = Source::clap_bundle(&test_plugins::bundle());
    let mut cat = Catalog::new();
    let entry = |id: &str, kind| CatalogEntry {
        source: src.clone(),
        plugin: plugin(id),
        kind: Some(kind),
        info: None,
        status: ScanStatus::Ok,
    };
    cat.record(
        &src,
        vec![
            entry("vizdaw.test.gain", PluginKind::Effect),
            entry("vizdaw.test.synth4", PluginKind::Instrument),
        ],
    );
    let mut host = host(4096);
    cat.apply(&mut host);
    host.sync(hist.doc());
    let r = host.wait_ready(WAIT);
    assert_eq!(r.loaded.len(), 2, "{:?}", r.failed);
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    // A value the document never got (a mixer control not committed).
    host.set_param(gain, ParamId(0), 0.3);
    for _ in 0..500 {
        peak(&mut be, 256);
        host.idle();
        if host.instance(gain).unwrap().param_value(ParamId(0)) == Some(0.3) {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        host.instance(gain).unwrap().param_value(ParamId(0)),
        Some(0.3)
    );
    let depth = hist.undo_depth();
    let before = hist.doc().clone();

    assert!(!host.unloads_due());
    cat.set_enabled(PluginFormat::Clap, "vizdaw.test.gain", false);
    cat.set_enabled(PluginFormat::Clap, "vizdaw.test.synth4", false);
    cat.apply(&mut host);
    assert!(host.unloads_due(), "running instances of disabled plugins");
    let unloaded = host.unload_unavailable(&mut hist, &Default::default());
    let ids: Vec<PluginInstanceId> = unloaded.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&gain) && ids.contains(&synth));
    let captured = |id| unloaded.iter().find(|(i, _)| *i == id).unwrap().1.as_ref();
    let blob = *captured(gain).unwrap();
    assert_eq!(hist.doc().plugin_slot(gain).unwrap().state, Some(blob));
    // The test synth keeps no state: unloaded all the same.
    assert!(captured(synth).is_err());
    assert!(!host.unloads_due());
    assert_eq!(hist.undo_depth(), depth, "no undo step");
    // Only the captured state changed.
    let bytes = hist.doc().state_blob(blob).unwrap();
    let expect = core_model::state::capture(&before, gain, bytes).unwrap().0;
    assert_eq!(*hist.doc(), expect);
    for id in [gain, synth] {
        assert!(host.instance(id).is_none());
        assert_eq!(
            host.state(id),
            Some(core_host::SlotState::Failed(DISABLED.into()))
        );
    }
    assert_eq!(host.live_count(), 0);
    // The insert's processor is in the engine (the synth, which no lane
    // plays, may still be on the shelf: then it is deactivated already).
    assert!(host.retiring() >= 1);
    // The engine plays placeholders (an insert's shows why); the processors it gave back are
    // deactivated with their instances.
    let report = host
        .service(&mut engine, hist.doc(), song)
        .unwrap()
        .compiled
        .expect("the engine reloaded");
    assert!(host.take_evicted().is_empty(), "service told the engine");
    assert_eq!(
        report.graph.placeholders,
        vec![(gain, DISABLED.to_string())]
    );
    for _ in 0..500 {
        peak(&mut be, 256);
        host.idle();
        if host.retiring() == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(host.retiring(), 0, "the engine dropped them");

    // Enabled again: both load with the captured state.
    cat.set_enabled(PluginFormat::Clap, "vizdaw.test.gain", true);
    cat.set_enabled(PluginFormat::Clap, "vizdaw.test.synth4", true);
    cat.apply(&mut host);
    host.sync(hist.doc());
    let r = host.wait_ready(WAIT);
    assert_eq!(r.loaded.len(), 2, "{:?}", r.failed);
    assert!(r.rejected_state.is_empty());
    assert_eq!(
        host.instance(gain).unwrap().param_value(ParamId(0)),
        Some(0.3),
        "the setting survived"
    );
    let report = engine.load(hist.doc(), song).unwrap();
    assert!(report.graph.placeholders.is_empty());
    drop(engine);
}

#[test]
fn a_held_slot_stays_held_when_its_plugin_is_enabled_again() {
    let (hist, _song, gain) = with_gain();
    let mut host = host(4096);
    host.hold(gain, Some("Plugins off".into()));
    host.set_unavailable(
        PluginFormat::Clap,
        "vizdaw.test.gain",
        Some("Disabled in Plugin Manager".into()),
    );
    host.sync(hist.doc());
    assert!(!host.unloads_due());
    host.set_unavailable(PluginFormat::Clap, "vizdaw.test.gain", None);
    assert!(host.sync(hist.doc()), "nothing loads");
    assert_eq!(
        host.state(gain),
        Some(core_host::SlotState::Failed("Plugins off".into()))
    );
}

#[test]
fn a_load_in_progress_of_a_disabled_plugin_is_abandoned() {
    let (mut hist, _song, gain) = with_gain();
    let mut host = host(4096);
    host.sync(hist.doc());
    assert_eq!(host.state(gain), Some(core_host::SlotState::Loading));
    host.set_unavailable(
        PluginFormat::Clap,
        "vizdaw.test.gain",
        Some("Disabled in Plugin Manager".into()),
    );
    assert!(!host.unloads_due(), "unavailable, not turned off");
    host.set_disabled(PluginFormat::Clap, "vizdaw.test.gain", true);
    assert!(host.unloads_due());
    assert!(
        host.unload_unavailable(&mut hist, &Default::default())
            .is_empty(),
        "nothing ran"
    );
    host.wait_ready(WAIT);
    assert!(host.instance(gain).is_none());
    assert_eq!(
        host.state(gain),
        Some(core_host::SlotState::Failed(
            "Disabled in Plugin Manager".into()
        ))
    );
}

#[test]
fn only_turning_a_plugin_off_unloads_it_blocklisted_and_missing_ones_keep_running() {
    use core_host::catalog::{Catalog, CatalogEntry, ScanStatus, Source};
    let (mut hist, song, gain) = with_gain();
    let src = Source::clap_bundle(&test_plugins::bundle());
    let entry = |status| CatalogEntry {
        source: src.clone(),
        plugin: plugin("vizdaw.test.gain"),
        kind: Some(PluginKind::Effect),
        info: None,
        status,
    };
    let mut cat = Catalog::new();
    cat.record(&src, vec![entry(ScanStatus::Ok)]);
    let mut host = host(4096);
    cat.apply(&mut host);
    host.sync(hist.doc());
    host.wait_ready(WAIT);
    let (mut engine, _be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    let live = |h: &PluginHost| h.state(gain) == Some(core_host::SlotState::Live);
    assert!(live(&host));

    // A rescan blocklists it (it timed out): it keeps running.
    cat.record(
        &src,
        vec![entry(ScanStatus::Blocklisted {
            reason: "timed out".into(),
        })],
    );
    cat.apply(&mut host);
    assert!(!host.unloads_due());
    host.sync(hist.doc());
    host.service(&mut engine, hist.doc(), song).unwrap();
    assert!(live(&host), "{:?}", host.state(gain));

    // Its bundle went missing: it keeps running too.
    cat.record(&src, vec![entry(ScanStatus::Ok)]);
    cat.mark_found(&[]);
    cat.apply(&mut host);
    assert!(!host.unloads_due());
    host.service(&mut engine, hist.doc(), song).unwrap();
    assert!(live(&host));

    // Turned off by the user: unloaded (also while missing).
    cat.set_enabled(PluginFormat::Clap, "vizdaw.test.gain", false);
    cat.apply(&mut host);
    assert!(host.unloads_due());
    assert_eq!(
        host.unload_unavailable(&mut hist, &Default::default())
            .len(),
        1
    );
    assert!(host.instance(gain).is_none());
    // On again but still missing: it waits as a placeholder.
    cat.set_enabled(PluginFormat::Clap, "vizdaw.test.gain", true);
    cat.apply(&mut host);
    assert!(!host.unloads_due());
    assert_eq!(
        host.state(gain),
        Some(core_host::SlotState::Failed("Missing".into()))
    );
    drop(engine);
}

// ---------------------------------------------------------------------------
// Task 9b: an automated parameter keeps its static value across a capture.

/// The scripted plugin as an insert on the synth's strip, with a lane of
/// `Song` automating `params` of it (plus hostile automation: a parameter
/// it does not list, and a second slot's parameter whose slot is then
/// removed), loaded, with the static values `statics` committed first.
fn with_fake_automated(
    params: &[ParamId],
    statics: &[(ParamId, f64)],
) -> (History, SeqId, PluginInstanceId, PluginHost, Arc<Script>) {
    use core_model::automation::AutomationTarget;
    use core_model::event::{EventBody, EventSpec};
    use core_model::time::Tick;
    let doc = demo_document().unwrap();
    let song = find_sequence(&doc, "Song").unwrap();
    let mut b = Builder::from_doc(doc);
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let id = b.insert(synth, fake_ref()).unwrap();
    let gone = b.insert(synth, plugin("vizdaw.test.gain")).unwrap();
    let lane = b.lane(song, "Auto", None).unwrap();
    let mut targets: Vec<AutomationTarget> = params
        .iter()
        .map(|p| AutomationTarget::PluginParam(id, *p))
        .collect();
    targets.push(AutomationTarget::PluginParam(id, ParamId(999)));
    targets.push(AutomationTarget::PluginParam(gone, OTHER));
    let events = targets
        .into_iter()
        .map(|target| EventSpec::new(Tick(0), EventBody::automation(target, 0.5)))
        .collect();
    b.events(song, lane, events).unwrap();
    b.mixer(MixerCmd::RemoveInsert { slot: gone }).unwrap();
    let mut hist = History::new(b.finish());
    if !statics.is_empty() {
        run(
            &mut hist,
            MixerCmd::SetPluginParams {
                slot: id,
                params: statics.to_vec(),
            },
        );
    }
    let script = Arc::new(Script::default());
    let mut h = host(4096);
    h.set_own_change_quiet(QUIET);
    h.add_format(Box::new(FakeFormat(script.clone())));
    h.sync(hist.doc());
    let r = h.wait_ready(WAIT);
    assert_eq!(r.loaded, vec![id], "{:?}", r.failed);
    (hist, song, id, h, script)
}

/// The plugin's saved state as `(param, value)` pairs.
fn blob_values(hist: &History, id: PluginInstanceId) -> BTreeMap<u64, f64> {
    let slot = hist.doc().plugin_slot(id).unwrap();
    let bytes = hist.doc().state_blob(slot.state.unwrap()).unwrap();
    String::from_utf8(bytes.to_vec())
        .unwrap()
        .split(';')
        .filter(|s| !s.is_empty())
        .map(|kv| {
            let (k, v) = kv.split_once('=').unwrap();
            (k.parse().unwrap(), v.parse().unwrap())
        })
        .collect()
}

/// Spec §7, plan 5e-1 Ruling 15, Task 9b: a capture while an automated
/// parameter is ridden keeps the parameter's static value in the overlay
/// (its overlay value, else its value before the ride), does not snap the
/// playing plugin back, and a new host plays the static value; a
/// parameter that is not automated is captured as before (the plugin's
/// own value, no overlay entry). Hostile automation adds nothing.
#[test]
fn a_capture_keeps_an_automated_parameters_static_value() {
    for statics in [vec![], vec![(GAIN, 0.8)]] {
        let static_gain = statics.first().map_or(1.0, |(_, v)| *v);
        let (mut hist, song, id, mut host, script) = with_fake_automated(&[GAIN], &statics);
        let (mut engine, mut be) = engine(&host, 4096);
        engine.load(hist.doc(), song).unwrap();
        tick(&mut host, &mut engine, &mut be, &hist, song);
        // The ride (a written gesture: never committed) and a move of a
        // parameter nobody automates.
        script.emit(&[
            ParamEvent::Begin(GAIN),
            ParamEvent::Value(GAIN, 0.4),
            ParamEvent::End(GAIN),
            ParamEvent::Value(OTHER, 0.6),
        ]);
        tick(&mut host, &mut engine, &mut be, &hist, song);
        assert_eq!(script.held(GAIN), 0.4);
        host.capture(&mut hist, id).unwrap();
        assert_eq!(gain_params(&hist, id), vec![(GAIN, static_gain)]);
        let blob = blob_values(&hist, id);
        assert_eq!(blob.get(&0), Some(&0.4), "the plugin's own state");
        assert_eq!(blob.get(&1), Some(&0.6), "not automated: as before");
        for _ in 0..3 {
            tick(&mut host, &mut engine, &mut be, &hist, song);
        }
        peak(&mut be, 512);
        assert_eq!(script.held(GAIN), 0.4, "not snapped back while it plays");
        assert_eq!(script.held(OTHER), 0.6);
        // A second capture keeps it too (the overlay entry is now there).
        host.capture(&mut hist, id).unwrap();
        assert_eq!(gain_params(&hist, id), vec![(GAIN, static_gain)]);
        // The undo-free reset puts the plugin at the static value.
        host.reset_param(id, GAIN);
        tick(&mut host, &mut engine, &mut be, &hist, song);
        peak(&mut be, 512);
        assert_eq!(script.held(GAIN), static_gain);
        drop(engine);
        // A new host (a reopen): state, then the kept overlay.
        let doc = hist.doc().clone();
        let fresh_script = Arc::new(Script::default());
        let mut fresh = self::host(4096);
        fresh.add_format(Box::new(FakeFormat(fresh_script.clone())));
        fresh.sync(&doc);
        fresh.wait_ready(WAIT);
        assert_eq!(fresh_script.held(GAIN), static_gain);
        assert_eq!(fresh_script.held(OTHER), 0.6);
    }
}

/// Task 9b: a parameter touched or written in an open pass (no lane yet,
/// a mid-pass autosave) is kept like an automated one, through
/// `capture_with` and `capture_all`; a parameter the plugin does not list
/// is never kept.
#[test]
fn a_capture_keeps_the_parameters_a_pass_writes() {
    let (mut hist, song, id, mut host, script) = with_fake_automated(&[], &[]);
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    tick(&mut host, &mut engine, &mut be, &hist, song);
    script.emit(&[ParamEvent::Value(GAIN, 0.3), ParamEvent::Value(OTHER, 0.7)]);
    tick(&mut host, &mut engine, &mut be, &hist, song);
    let riding = std::collections::BTreeSet::from([OTHER, ParamId(999)]);
    host.capture_with(&mut hist, id, &riding).unwrap();
    assert_eq!(gain_params(&hist, id), vec![(OTHER, 0.0)]);
    for _ in 0..3 {
        tick(&mut host, &mut engine, &mut be, &hist, song);
    }
    peak(&mut be, 512);
    assert_eq!(script.held(OTHER), 0.7, "not snapped back");
    let all = std::collections::BTreeSet::from([(id, OTHER), (PluginInstanceId(4242), GAIN)]);
    assert!(host.capture_all(&mut hist, &all).is_empty());
    assert_eq!(gain_params(&hist, id), vec![(OTHER, 0.0)]);
    // No longer written: captured as before.
    assert!(host.capture_all(&mut hist, &Default::default()).is_empty());
    assert!(gain_params(&hist, id).is_empty());
    assert_eq!(blob_values(&hist, id).get(&1), Some(&0.7));
    drop(engine);
}

/// Task 9b: a plugin whose state capture fails changes nothing: the
/// document keeps its overlay and the host its values.
#[test]
fn a_failed_capture_of_an_automated_plugin_changes_nothing() {
    use core_model::automation::AutomationTarget;
    use core_model::event::{EventBody, EventSpec};
    use core_model::time::Tick;
    let doc = demo_document().unwrap();
    let song = find_sequence(&doc, "Song").unwrap();
    let mut b = Builder::from_doc(doc);
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let id = b.insert(synth, plugin("vizdaw.test.nan")).unwrap();
    let lane = b.lane(song, "Auto", None).unwrap();
    b.events(
        song,
        lane,
        vec![EventSpec::new(
            Tick(0),
            EventBody::automation(AutomationTarget::PluginParam(id, ParamId(0)), 0.5),
        )],
    )
    .unwrap();
    let mut hist = History::new(b.finish());
    let mut host = host(4096);
    host.sync(hist.doc());
    host.wait_ready(WAIT);
    let before = hist.doc().clone();
    assert!(host.capture(&mut hist, id).is_err());
    let all = std::collections::BTreeSet::from([(id, ParamId(0))]);
    assert_eq!(host.capture_all(&mut hist, &all).len(), 1);
    assert_eq!(hist.doc(), &before);
}

/// Task 9b review m2: a plugin turned off in the Plugin Manager while a
/// pass rides one of its parameters (no lane yet) keeps that parameter's
/// static value, not the ride, in the captured overlay.
#[test]
fn disabling_a_plugin_mid_ride_keeps_the_ridden_parameters_static_value() {
    use core_host::catalog::{Catalog, CatalogEntry, ScanStatus, Source};
    let (mut hist, song, gain) = with_gain();
    let src = Source::clap_bundle(&test_plugins::bundle());
    let mut cat = Catalog::new();
    cat.record(
        &src,
        vec![CatalogEntry {
            source: src.clone(),
            plugin: plugin("vizdaw.test.gain"),
            kind: Some(PluginKind::Effect),
            info: None,
            status: ScanStatus::Ok,
        }],
    );
    let mut host = host(4096);
    cat.apply(&mut host);
    host.sync(hist.doc());
    host.wait_ready(WAIT);
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    host.set_param(gain, ParamId(0), 0.3);
    for _ in 0..500 {
        peak(&mut be, 256);
        host.idle();
        if host.instance(gain).unwrap().param_value(ParamId(0)) == Some(0.3) {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    cat.set_enabled(PluginFormat::Clap, "vizdaw.test.gain", false);
    cat.apply(&mut host);
    let riding = std::collections::BTreeSet::from([(gain, ParamId(0))]);
    let unloaded = host.unload_unavailable(&mut hist, &riding);
    assert_eq!(unloaded.len(), 1);
    assert!(unloaded[0].1.is_ok());
    assert_eq!(gain_params(&hist, gain), vec![(ParamId(0), 1.0)]);
    drop(engine);
}

/// Plan 5f-2 Ruling 7: a bounce host asks every copy to render offline
/// before it activates it and keeps the answers; a live host never asks.
#[test]
fn a_bounce_host_renders_its_copies_offline() {
    let (hist, _, gain) = with_gain();
    let mut b = Builder::from_doc(hist.doc().clone());
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let bank = b.insert(synth, plugin("vizdaw.test.bank")).unwrap();
    let doc = b.finish();
    let mut copies = host(1024);
    copies.set_offline_render(true);
    copies.sync(&doc);
    let r = copies.wait_ready(WAIT);
    assert_eq!(r.loaded.len(), 2, "{:?}", r.failed);
    assert_eq!(copies.offline_state(gain), Some(OfflineRender::Taken));
    assert_eq!(
        copies.offline_state(bank),
        Some(OfflineRender::NoOfflineMode),
        "no render extension: renders the same either way"
    );
    let mut live = host(1024);
    live.sync(&doc);
    live.wait_ready(WAIT);
    assert_eq!(live.offline_state(gain), None, "a live host never asks");
}

// B-018: the plug-in's own value changes (a preset it loads itself) are
// never written back by the host, and are reported for one undo step.

/// Ticks for `span` of real time, 2 ms apart: every own change reported.
fn own_reports_for(
    host: &mut PluginHost,
    engine: &mut Engine,
    be: &mut OfflineBackend,
    hist: &History,
    song: SeqId,
    span: Duration,
) -> Vec<PluginInstanceId> {
    let start = Instant::now();
    let mut out = Vec::new();
    while start.elapsed() < span {
        out.extend(tick(host, engine, be, hist, song).own_changes);
        std::thread::sleep(Duration::from_millis(2));
    }
    out
}

/// Ticks until an own change is reported, 2 s at most: what was reported.
fn until_own_report(
    host: &mut PluginHost,
    engine: &mut Engine,
    be: &mut OfflineBackend,
    hist: &History,
    song: SeqId,
) -> Vec<PluginInstanceId> {
    let start = Instant::now();
    let mut out = Vec::new();
    while out.is_empty() && start.elapsed() < Duration::from_secs(2) {
        out.extend(tick(host, engine, be, hist, song).own_changes);
        if out.is_empty() {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    out
}

/// Ticks until a restarted plug-in is active again and in the engine's
/// graph, 2 s at most. The tick that finds it ends with the new processor
/// on the engine's side and no block run since.
fn until_reloaded(
    host: &mut PluginHost,
    engine: &mut Engine,
    be: &mut OfflineBackend,
    hist: &History,
    song: SeqId,
) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        let r = tick(host, engine, be, hist, song);
        if r.compiled.is_some_and(|c| c.graph.placeholders.is_empty()) && r.restart.is_empty() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    false
}

/// The scripted plug-in with an overlay Gain of 0.5 it holds, playing.
fn overlaid() -> (
    History,
    SeqId,
    PluginInstanceId,
    PluginHost,
    Arc<Script>,
    Engine,
    OfflineBackend,
) {
    let (mut hist, song, id, mut host, script) = with_fake();
    let (mut engine, mut be) = engine(&host, 4096);
    run(
        &mut hist,
        MixerCmd::SetPluginParams {
            slot: id,
            params: vec![(GAIN, 0.5)],
        },
    );
    host.sync(hist.doc());
    engine.load(hist.doc(), song).unwrap();
    for _ in 0..3 {
        tick(&mut host, &mut engine, &mut be, &hist, song);
    }
    assert_eq!(script.held(GAIN), 0.5);
    (hist, song, id, host, script, engine, be)
}

#[test]
fn a_preset_the_plugin_loads_itself_is_never_written_back_on_restart() {
    let (hist, song, _id, mut host, script, mut engine, mut be) = overlaid();
    own(&script, GAIN, 0.8);
    script.received.lock().unwrap().clear();
    tick(&mut host, &mut engine, &mut be, &hist, song);
    script.restart.store(true, Ordering::Relaxed);
    assert!(
        until_reloaded(&mut host, &mut engine, &mut be, &hist, song),
        "restarted and loaded again"
    );
    for _ in 0..3 {
        tick(&mut host, &mut engine, &mut be, &hist, song);
    }
    let received = script.received.lock().unwrap().clone();
    assert!(
        !received.contains(&(GAIN, 0.5)),
        "stale value re-sent: {received:?}"
    );
    assert_eq!(script.held(GAIN), 0.8);
    drop(engine);
}

#[test]
fn a_restart_before_the_notice_still_ends_at_the_plugins_value() {
    let (hist, song, _id, mut host, script, mut engine, mut be) = overlaid();
    script.received.lock().unwrap().clear();
    script.restart.store(true, Ordering::Relaxed);
    assert!(
        until_reloaded(&mut host, &mut engine, &mut be, &hist, song),
        "restarted and loaded again"
    );
    // The new processor has the host's 0.5 queued and has run no block:
    // now the plug-in loads its preset and posts its notice.
    own(&script, GAIN, 0.8);
    host.service(&mut engine, hist.doc(), song).unwrap();
    for _ in 0..8 {
        tick(&mut host, &mut engine, &mut be, &hist, song);
    }
    assert_eq!(script.held(GAIN), 0.8);
    let received = script.received.lock().unwrap().clone();
    assert_eq!(
        received.iter().rev().find(|(p, _)| *p == GAIN),
        Some(&(GAIN, 0.8)),
        "the plug-in's value follows the stale one: {received:?}"
    );
    drop(engine);
}

/// [`overlaid`], then the plug-in loads a preset holding Gain 0.8 itself:
/// reported once after the quiet time and adopted as one undo step.
fn adopted() -> (
    History,
    SeqId,
    PluginInstanceId,
    PluginHost,
    Arc<Script>,
    Engine,
    OfflineBackend,
) {
    let (mut hist, song, id, mut host, script, mut engine, mut be) = overlaid();
    script.received.lock().unwrap().clear();
    own(&script, GAIN, 0.8);
    let r = tick(&mut host, &mut engine, &mut be, &hist, song);
    assert!(r.own_changes.is_empty(), "not before the quiet time");
    assert_eq!(
        until_own_report(&mut host, &mut engine, &mut be, &hist, song),
        vec![id]
    );
    let received = script.received.lock().unwrap().clone();
    assert!(
        received.is_empty(),
        "nothing queued: its own value is not sent back to it: {received:?}"
    );
    assert!(
        own_reports_for(
            &mut host,
            &mut engine,
            &mut be,
            &hist,
            song,
            Duration::from_millis(100)
        )
        .is_empty(),
        "reported once"
    );
    let depth = hist.undo_depth();
    let none = std::collections::BTreeSet::new();
    assert!(matches!(
        host.adopt_own_change(&mut hist, id, &none, true),
        Ok(true)
    ));
    assert_eq!(hist.undo_depth(), depth + 1);
    assert_eq!(hist.undo_label(), Some(core_host::OWN_CHANGE_LABEL));
    assert!(gain_params(&hist, id).is_empty());
    let slot = hist.doc().plugin_slot(id).unwrap();
    let text =
        String::from_utf8(hist.doc().state_blob(slot.state.unwrap()).unwrap().to_vec()).unwrap();
    assert!(text.contains("0=0.8"), "{text}");
    // Nothing more to adopt: no second step.
    assert!(matches!(
        host.adopt_own_change(&mut hist, id, &none, true),
        Ok(false)
    ));
    assert_eq!(hist.undo_depth(), depth + 1);
    script.sets.lock().unwrap().clear();
    script.received.lock().unwrap().clear();
    host.sync(hist.doc());
    for _ in 0..3 {
        tick(&mut host, &mut engine, &mut be, &hist, song);
    }
    assert_eq!(script.held(GAIN), 0.8);
    let sets = script.sets.lock().unwrap().clone();
    assert!(
        !sets.iter().flatten().any(|(p, _)| *p == GAIN),
        "no set_params of Gain: {sets:?}"
    );
    let received = script.received.lock().unwrap().clone();
    assert!(
        !received.iter().any(|(p, _)| *p == GAIN),
        "nothing sent to Gain: {received:?}"
    );
    (hist, song, id, host, script, engine, be)
}

#[test]
fn an_own_change_is_reported_once_after_the_quiet_and_adopted_as_one_undo_step() {
    let (_hist, _song, _id, _host, _script, engine, _be) = adopted();
    drop(engine);
}

#[test]
fn undo_brings_the_old_values_back_and_makes_no_new_step() {
    let (mut hist, song, _id, mut host, script, mut engine, mut be) = adopted();
    script.notice_on_write.store(true, Ordering::Relaxed);
    let depth = hist.undo_depth();
    let notices = script.notices.load(Ordering::Relaxed);
    hist.undo().unwrap();
    host.sync(hist.doc());
    let span = QUIET * 4;
    let reports = own_reports_for(&mut host, &mut engine, &mut be, &hist, song, span);
    assert_eq!(script.held(GAIN), 0.5, "the old value is back");
    assert!(
        reports.is_empty(),
        "no own change after an undo: {reports:?}"
    );
    let after_undo = script.notices.load(Ordering::Relaxed);
    assert!(after_undo > notices, "the plug-in posted notices");
    hist.redo().unwrap();
    host.sync(hist.doc());
    let reports = own_reports_for(&mut host, &mut engine, &mut be, &hist, song, span);
    assert_eq!(script.held(GAIN), 0.8, "the preset's value is back");
    assert!(
        reports.is_empty(),
        "no own change after a redo: {reports:?}"
    );
    assert!(
        script.notices.load(Ordering::Relaxed) > after_undo,
        "the plug-in posted notices"
    );
    assert_eq!(hist.undo_depth(), depth);
    drop(engine);
}

#[test]
fn adopting_without_undo_captures_as_a_save_does() {
    let (mut hist, song, id, mut host, script, mut engine, mut be) = overlaid();
    own(&script, GAIN, 0.8);
    tick(&mut host, &mut engine, &mut be, &hist, song);
    let depth = hist.undo_depth();
    let none = std::collections::BTreeSet::new();
    assert!(matches!(
        host.adopt_own_change(&mut hist, id, &none, false),
        Ok(true)
    ));
    assert_eq!(hist.undo_depth(), depth, "no undo step");
    assert!(gain_params(&hist, id).is_empty());
    assert_eq!(blob_values(&hist, id).get(&0), Some(&0.8));
    // Adopted: never reported afterwards.
    let reports = own_reports_for(&mut host, &mut engine, &mut be, &hist, song, QUIET * 4);
    assert!(reports.is_empty(), "{reports:?}");
    assert_eq!(script.held(GAIN), 0.8);
    drop(engine);
}

/// An own change read and still in its quiet time is pending (a save
/// adopts it first); once reported, or once adopted, it is not.
#[test]
fn an_own_change_in_its_quiet_time_is_pending_until_reported_or_adopted() {
    let (mut hist, song, id, mut host, script, mut engine, mut be) = overlaid();
    host.set_own_change_quiet(Duration::from_secs(60));
    assert!(host.pending_own_changes().is_empty(), "nothing yet");
    own(&script, GAIN, 0.8);
    tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(host.pending_own_changes(), vec![id], "read, still quiet");
    let none = std::collections::BTreeSet::new();
    assert!(matches!(
        host.adopt_own_change(&mut hist, id, &none, true),
        Ok(true)
    ));
    assert!(host.pending_own_changes().is_empty(), "adopted");
    host.set_own_change_quiet(QUIET);
    own(&script, GAIN, 0.6);
    tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(host.pending_own_changes(), vec![id]);
    assert_eq!(
        until_own_report(&mut host, &mut engine, &mut be, &hist, song),
        vec![id]
    );
    assert!(host.pending_own_changes().is_empty(), "reported");
    drop(engine);
}

#[test]
fn a_spurious_notice_reports_nothing() {
    let (hist, song, _id, mut host, script) = with_fake();
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    tick(&mut host, &mut engine, &mut be, &hist, song);
    let depth = hist.undo_depth();
    let notices = script.notices.load(Ordering::Relaxed);
    script.own.store(true, Ordering::Relaxed);
    let reports = own_reports_for(&mut host, &mut engine, &mut be, &hist, song, QUIET * 4);
    assert!(reports.is_empty(), "{reports:?}");
    assert_eq!(script.notices.load(Ordering::Relaxed), notices + 1);
    assert_eq!(hist.undo_depth(), depth);
    drop(engine);
}

#[test]
fn a_burst_of_own_changes_is_one_report_after_the_quiet() {
    let (hist, song, id, mut host, script) = with_fake();
    host.set_own_change_quiet(Duration::from_millis(250));
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    tick(&mut host, &mut engine, &mut be, &hist, song);
    let notices = script.notices.load(Ordering::Relaxed);
    let mut reports = Vec::new();
    for k in 1..=10 {
        own(&script, GAIN, 0.1 * f64::from(k));
        reports.extend(tick(&mut host, &mut engine, &mut be, &hist, song).own_changes);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(script.notices.load(Ordering::Relaxed), notices + 10);
    let start = Instant::now();
    let mut first: Option<Instant> = None;
    while start.elapsed() < Duration::from_secs(2) {
        reports.extend(tick(&mut host, &mut engine, &mut be, &hist, song).own_changes);
        if first.is_none() && !reports.is_empty() {
            first = Some(Instant::now());
        }
        if first.is_some_and(|t| t.elapsed() > Duration::from_millis(300)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(reports, vec![id], "one report for the whole burst");
    drop(engine);
}

#[test]
fn an_automated_parameter_is_never_the_plugins_own_change() {
    let (hist, song, id, mut host, script) = with_fake_automated(&[GAIN], &[]);
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    tick(&mut host, &mut engine, &mut be, &hist, song);
    // Automation playback moves Gain: no notice of its own, then one.
    script.held.lock().unwrap().insert(GAIN, 0.4);
    script.own.store(true, Ordering::Relaxed);
    let reports = own_reports_for(&mut host, &mut engine, &mut be, &hist, song, QUIET * 4);
    assert!(reports.is_empty(), "{reports:?}");
    own(&script, OTHER, 7.0);
    assert_eq!(
        until_own_report(&mut host, &mut engine, &mut be, &hist, song),
        vec![id]
    );
    assert_eq!(script.held(GAIN), 0.4, "automation's value is left alone");
    drop(engine);
}

#[test]
fn a_notice_during_an_open_gesture_waits_for_its_end() {
    let (hist, song, id, mut host, script) = with_fake();
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    tick(&mut host, &mut engine, &mut be, &hist, song);
    script
        .ui
        .lock()
        .unwrap()
        .extend([ParamEvent::Begin(GAIN), ParamEvent::Value(GAIN, 0.3)]);
    own(&script, OTHER, 4.0);
    let start = Instant::now();
    while start.elapsed() < QUIET * 4 {
        let r = tick(&mut host, &mut engine, &mut be, &hist, song);
        assert!(r.gestures.is_empty(), "still open: {:?}", r.gestures);
        assert!(r.own_changes.is_empty(), "waits for the gesture's end");
        std::thread::sleep(Duration::from_millis(2));
    }
    script.ui.lock().unwrap().push_back(ParamEvent::End(GAIN));
    let mut gestures = Vec::new();
    let mut owns = Vec::new();
    let start = Instant::now();
    let mut n = 0usize;
    while start.elapsed() < Duration::from_secs(2) {
        let r = tick(&mut host, &mut engine, &mut be, &hist, song);
        gestures.extend(r.gestures.into_iter().map(|g| (n, g.values)));
        owns.extend(r.own_changes.into_iter().map(|o| (n, o)));
        if owns.first().is_some_and(|(i, _)| n > *i + 20) {
            break;
        }
        n += 1;
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(gestures.len(), 1, "{gestures:?}");
    assert_eq!(gestures[0].1, vec![(GAIN, 0.3)]);
    assert_eq!(owns.len(), 1, "once: {owns:?}");
    assert_eq!(owns[0].1, id);
    assert!(owns[0].0 > gestures[0].0, "{owns:?} {gestures:?}");
    drop(engine);
}

#[test]
fn a_quantised_value_is_not_an_own_change() {
    let script = Arc::new(Script::default());
    script.stepped_other.store(true, Ordering::Relaxed);
    let (mut hist, song, id, mut host, script) = with_script(script);
    let (mut engine, mut be) = engine(&host, 4096);
    run(
        &mut hist,
        MixerCmd::SetPluginParams {
            slot: id,
            params: vec![(OTHER, 2.3)],
        },
    );
    host.sync(hist.doc());
    engine.load(hist.doc(), song).unwrap();
    for _ in 0..3 {
        tick(&mut host, &mut engine, &mut be, &hist, song);
    }
    assert_eq!(script.held(OTHER), 2.3);
    // It rounds the stepped value, and keeps Gain to a few decimals.
    script.held.lock().unwrap().insert(OTHER, 2.0);
    script.held.lock().unwrap().insert(GAIN, 1.0005);
    script.own.store(true, Ordering::Relaxed);
    let reports = own_reports_for(&mut host, &mut engine, &mut be, &hist, song, QUIET * 4);
    assert!(reports.is_empty(), "{reports:?}");
    // A real step is one.
    own(&script, OTHER, 3.0);
    assert_eq!(
        until_own_report(&mut host, &mut engine, &mut be, &hist, song),
        vec![id]
    );
    drop(engine);
}

#[test]
fn a_refused_state_makes_no_step_and_changes_nothing() {
    let (mut hist, song, id, mut host, script, mut engine, mut be) = overlaid();
    own(&script, GAIN, 0.8);
    assert_eq!(
        until_own_report(&mut host, &mut engine, &mut be, &hist, song),
        vec![id]
    );
    script.empty_state.store(true, Ordering::Relaxed);
    let depth = hist.undo_depth();
    let before = hist.doc().clone();
    let r = host.adopt_own_change(&mut hist, id, &std::collections::BTreeSet::new(), true);
    assert!(matches!(r, Err(HostError::StateRejected(_))), "{r:?}");
    assert_eq!(hist.undo_depth(), depth);
    assert!(!hist.in_transaction());
    assert_eq!(hist.doc(), &before);
    // Not recorded, and still not written back.
    host.sync(hist.doc());
    for _ in 0..3 {
        tick(&mut host, &mut engine, &mut be, &hist, song);
    }
    assert_eq!(script.held(GAIN), 0.8);
    drop(engine);
}

/// A knob moved in the plug-in's own window after it refused the song's
/// state: a save keeps that state and the edit, and a version that reads
/// the state gets both.
#[test]
fn a_window_edit_after_a_refused_state_keeps_the_state_and_the_edit() {
    let (mut hist, _song, id, mut host, script) = with_fake();
    let saved = b"0=3;1=7;";
    let blob = hist.capture_state(id, saved).unwrap();
    script.refuse_state.store(true, Ordering::Relaxed);
    host.sync(hist.doc());
    script.ui.lock().unwrap().extend([
        ParamEvent::Begin(GAIN),
        ParamEvent::Value(GAIN, 0.7),
        ParamEvent::End(GAIN),
    ]);
    let r = host.idle();
    PluginHost::commit_gestures(&mut hist, &r.gestures).unwrap();
    host.sync(hist.doc());
    assert_eq!(host.capture(&mut hist, id).unwrap(), blob);
    assert_eq!(hist.doc().state_blob(blob), Some(&saved[..]));
    assert_eq!(gain_params(&hist, id), vec![(GAIN, 0.7)]);
    // The song opened with a version that reads the state.
    let later = Arc::new(Script::default());
    let mut again = self::host(4096);
    again.add_format(Box::new(FakeFormat(later.clone())));
    again.sync(hist.doc());
    let r = again.wait_ready(WAIT);
    assert_eq!(r.loaded, vec![id], "{r:?}");
    assert!(r.rejected_state.is_empty(), "{r:?}");
    assert_eq!(later.held(OTHER), 7.0, "from the original state");
    assert_eq!(later.held(GAIN), 0.7, "the edit, over it");
    // A save there folds both into a state it wrote.
    assert_ne!(again.capture(&mut hist, id).unwrap(), blob);
    assert_eq!(blob_values(&hist, id), BTreeMap::from([(0, 0.7), (1, 7.0)]));
}

/// A plug-in that applies part of a state before it refuses it: the state
/// is tried once, so later syncs leave the user's edit in what plays. The
/// same state wanted again after another one is tried again.
#[test]
fn a_refused_state_is_not_tried_again_over_an_edit() {
    let (mut hist, _song, id, mut host, script) = with_fake();
    hist.capture_state(id, b"0=3;1=7;").unwrap();
    script.refuse_state.store(true, Ordering::Relaxed);
    script.half_apply.store(true, Ordering::Relaxed);
    host.sync(hist.doc());
    assert_eq!(script.held(GAIN), 9.0, "tried");
    script.ui.lock().unwrap().extend([
        ParamEvent::Begin(GAIN),
        ParamEvent::Value(GAIN, 0.7),
        ParamEvent::End(GAIN),
    ]);
    let r = host.idle();
    PluginHost::commit_gestures(&mut hist, &r.gestures).unwrap();
    for _ in 0..3 {
        host.sync(hist.doc());
        assert_eq!(script.held(GAIN), 0.7, "the edit still plays");
    }
    // Another state loads; an undo back to the refused one tries it again.
    script.refuse_state.store(false, Ordering::Relaxed);
    hist.execute(
        &Command::Mixer(MixerCmd::SetPluginState {
            slot: id,
            bytes: Arc::from(&b"0=2;1=2;"[..]),
        }),
        &ViewFilter::default(),
    )
    .unwrap();
    host.sync(hist.doc());
    assert_eq!(script.held(OTHER), 2.0);
    hist.undo().unwrap();
    host.sync(hist.doc());
    assert_eq!(script.held(OTHER), 7.0, "read this time");
}

/// Fix round 1 (review Minor 3): an own change still in its quiet time
/// when an undo or a redo restores the slot's state is replaced by that
/// state. It is never reported, so no phantom step throws the redo away.
#[test]
fn a_restored_state_drops_an_own_change_still_in_its_quiet_time() {
    let (mut hist, song, id, mut host, script, mut engine, mut be) = adopted();
    let none = std::collections::BTreeSet::new();
    // As the session does: every report is adopted as a step.
    let window = |host: &mut PluginHost,
                  hist: &mut History,
                  engine: &mut Engine,
                  be: &mut OfflineBackend| {
        let start = Instant::now();
        while start.elapsed() < QUIET * 4 {
            for o in tick(host, engine, be, hist, song).own_changes {
                let _ = host.adopt_own_change(hist, o, &none, true);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let depth = hist.undo_depth();
    // Another preset, then an undo (the defaults restore) inside its
    // quiet time.
    own(&script, GAIN, 0.3);
    tick(&mut host, &mut engine, &mut be, &hist, song);
    hist.undo().unwrap();
    host.sync(hist.doc());
    window(&mut host, &mut hist, &mut engine, &mut be);
    assert_eq!(
        hist.undo_depth(),
        depth - 1,
        "no phantom step after the undo"
    );
    assert_eq!(script.held(GAIN), 0.5, "the undone values");
    // Another preset, then a redo (a state load) inside its quiet time.
    own(&script, GAIN, 0.6);
    tick(&mut host, &mut engine, &mut be, &hist, song);
    hist.redo().unwrap();
    host.sync(hist.doc());
    window(&mut host, &mut hist, &mut engine, &mut be);
    assert_eq!(hist.undo_depth(), depth, "no phantom step after the redo");
    assert_eq!(hist.undo_label(), Some(core_host::OWN_CHANGE_LABEL));
    assert_eq!(script.held(GAIN), 0.8, "the redone preset");
    // The redo stack survived the undo's window: undo and redo again.
    hist.undo().unwrap();
    hist.redo().unwrap();
    assert_eq!(gain_params(&hist, id), vec![]);
    drop(engine);
}

/// Fix round 1 (review Minor 5): a read-only meter moving on every notice
/// is never the plug-in's own change, and does not hold back the report
/// of a real one.
#[test]
fn a_moving_meter_is_not_an_own_change() {
    let script = Arc::new(Script::default());
    script.meter.store(true, Ordering::Relaxed);
    let (hist, song, id, mut host, script) = with_script(script);
    let (mut engine, mut be) = engine(&host, 4096);
    engine.load(hist.doc(), song).unwrap();
    tick(&mut host, &mut engine, &mut be, &hist, song);
    let mut level = 0.0;
    let mut meter_ticks = |host: &mut PluginHost,
                           engine: &mut Engine,
                           be: &mut OfflineBackend,
                           until_report: bool| {
        let start = Instant::now();
        let mut out = Vec::new();
        while start.elapsed()
            < if until_report {
                Duration::from_secs(2)
            } else {
                QUIET * 4
            }
        {
            level += 0.5;
            own(&script, METER, level);
            out.extend(tick(host, engine, be, &hist, song).own_changes);
            if until_report && !out.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        out
    };
    let reports = meter_ticks(&mut host, &mut engine, &mut be, false);
    assert!(
        reports.is_empty(),
        "a meter is not an own change: {reports:?}"
    );
    // A real change while the meter keeps moving is reported.
    own(&script, OTHER, 4.0);
    let reports = meter_ticks(&mut host, &mut engine, &mut be, true);
    assert_eq!(reports, vec![id], "the meter does not hold the report back");
    drop(engine);
}
