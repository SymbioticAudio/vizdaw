//! A scripted plugin (registered as an AU so it does not clash with the
//! CLAP test bundle): its processor emits the parameter events a test
//! queues and records every value the host sends, so tests can see exactly
//! what the plugin holds. And the hosts, engines and songs it runs in.

use super::plugin;
use core_engine::backend::AudioBackend;
use core_engine::engine::{Engine, EngineConfig, find_sequence};
use core_engine::fixtures::{Builder, demo_document};
use core_engine::graph::ProcessStatus;
use core_engine::offline::{OfflineBackend, OfflineSinks};
use core_host::{
    AudioPortInfo, AudioProcessor, HostError, InstanceEvents, LoadRequest, ParamEvent, ParamInfo,
    PluginEditor, PluginFormat as HostFormat, PluginHost, PluginInfo, PluginInstance, PluginKind,
    PortRole, PrepareJob, Prepared, ProcessCtx, Tail,
};
use core_model::command::{Command, MixerCmd};
use core_model::history::History;
use core_model::ids::{PluginInstanceId, SeqId};
use core_model::mixer::{ParamId, PluginFormat, PluginRef, StripKind};
use core_model::selection::ViewFilter;
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const SR: f64 = 48_000.0;
pub const WAIT: Duration = Duration::from_secs(10);

pub fn host(max: u32) -> PluginHost {
    let mut h = PluginHost::new(SR, max).unwrap();
    for (p, _) in core_host::clap::list_bundle(&test_plugins::bundle()).unwrap() {
        h.register_path(PluginFormat::Clap, &p.id, test_plugins::bundle());
    }
    h
}

pub fn engine(h: &PluginHost, max: u32) -> (Engine, OfflineBackend) {
    let mut cfg = EngineConfig::new(SR);
    cfg.max_frames = max;
    let (mut e, r) = Engine::new(cfg, Box::new(OfflineSinks::new(1 << 16).with_tone())).unwrap();
    e.set_insert_factory(Box::new(h.factory()));
    let mut b = OfflineBackend::new(SR, 256);
    b.start(r).unwrap();
    (e, b)
}

/// Peak of the next `frames` frames.
pub fn peak(b: &mut OfflineBackend, frames: usize) -> f32 {
    let mut p = 0.0f32;
    let mut done = 0;
    while done < frames {
        b.block(256);
        p = b.output(256).0.iter().fold(p, |m, x| m.max(x.abs()));
        done += 256;
    }
    p
}

pub fn run(h: &mut History, cmd: MixerCmd) {
    h.execute(&Command::Mixer(cmd), &ViewFilter::default())
        .unwrap();
}

pub const GAIN: ParamId = ParamId(0);
pub const OTHER: ParamId = ParamId(1);
/// A read-only meter (with the `meter` switch).
pub const METER: ParamId = ParamId(2);
/// The own-change quiet time of the scripted plug-in's hosts.
pub const QUIET: Duration = Duration::from_millis(30);

#[derive(Default)]
pub struct Script {
    /// What the plugin holds.
    pub held: Mutex<BTreeMap<ParamId, f64>>,
    /// Events its processor emits at the next block.
    pub events: Mutex<VecDeque<ParamEvent>>,
    /// Ask for a restart at the next idle.
    pub restart: AtomicBool,
    /// Events the instance reports from the main thread (as AU listeners
    /// do) at the next `gestures()`.
    pub ui: Mutex<VecDeque<ParamEvent>>,
    /// Every `set_params` call, in order.
    pub sets: Mutex<Vec<Vec<(ParamId, f64)>>>,
    /// Whether it names its parameters for a refresh, as the bundled
    /// Multi-Q does.
    pub refresh: AtomicBool,
    /// Every value its processors received, in order.
    pub received: Mutex<Vec<(ParamId, f64)>>,
    /// The plug-in posted a "values changed" notice: reported by the next
    /// `idle` as `params_changed` (B-018).
    pub own: AtomicBool,
    /// It says that something changed: reported by the next `idle` as
    /// `state_dirty`.
    pub dirty: AtomicBool,
    /// It posts that notice for the host's writes too (`set_params`,
    /// `load_state` and values its processor receives), as some plug-ins
    /// do.
    pub notice_on_write: AtomicBool,
    /// `save_state` answers empty bytes.
    pub empty_state: AtomicBool,
    /// `Other` is a stepped parameter.
    pub stepped_other: AtomicBool,
    /// It also lists a read-only meter, `METER`.
    pub meter: AtomicBool,
    /// Notices `idle` reported.
    pub notices: AtomicUsize,
    /// A setting that is no parameter: in the state as `soft=`, when set.
    pub soft: Mutex<Option<f64>>,
    /// Every state `load_state` was given, in order.
    pub loads: Mutex<Vec<String>>,
    /// `load_state` applies the first half of these states, then refuses.
    pub refused_states: Mutex<Vec<String>>,
    /// Instances made so far.
    pub made: AtomicUsize,
    /// The instances up to this one refuse every state, as above.
    pub refuse_until: AtomicUsize,
    /// A refused state changes nothing at all.
    pub refuse_whole: AtomicBool,
    /// `save_state` fails.
    pub save_fails: AtomicBool,
}

impl Script {
    pub fn held(&self, p: ParamId) -> f64 {
        self.held.lock().unwrap()[&p]
    }
    pub fn emit(&self, events: &[ParamEvent]) {
        self.events.lock().unwrap().extend(events.iter().copied());
    }
    pub fn notice_for_write(&self) {
        if self.notice_on_write.load(Ordering::Relaxed) {
            self.own.store(true, Ordering::Relaxed);
        }
    }
}

/// The plug-in changes `p` to `v` itself (a preset it loads): no gesture,
/// only its "values changed" notice.
pub fn own(s: &Script, p: ParamId, v: f64) {
    s.held.lock().unwrap().insert(p, v);
    s.own.store(true, Ordering::Relaxed);
}

pub fn fake_ref() -> PluginRef {
    PluginRef {
        format: PluginFormat::Au,
        id: "test/fake/vizd".into(),
        name: "Fake".into(),
        vendor: "VizDAW".into(),
        version: "1.0.0".into(),
    }
}

pub fn fake_info() -> PluginInfo {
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

pub struct FakeFormat(pub Arc<Script>);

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
        *self.0.soft.lock().unwrap() = None;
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
            number: self.0.made.fetch_add(1, Ordering::Relaxed) + 1,
        }))
    }
}

pub struct FakeInstance {
    script: Arc<Script>,
    info: PluginInfo,
    active: bool,
    /// Which instance of its format it is, from 1.
    number: usize,
}

pub struct FakeProcessor {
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
        if self.script.save_fails.load(Ordering::Relaxed) {
            return Err(HostError::StateRejected("no settings now".into()));
        }
        if self.script.empty_state.load(Ordering::Relaxed) {
            return Ok(Vec::new());
        }
        let held = self.script.held.lock().unwrap();
        Ok(held
            .iter()
            .map(|(k, v)| format!("{}={v};", k.0))
            .chain(
                self.script
                    .soft
                    .lock()
                    .unwrap()
                    .map(|v| format!("soft={v};")),
            )
            .collect::<String>()
            .into_bytes())
    }
    fn load_state(&mut self, data: &[u8]) -> Result<(), HostError> {
        let text = String::from_utf8(data.to_vec()).unwrap();
        self.script.loads.lock().unwrap().push(text.clone());
        let refused = self.number <= self.script.refuse_until.load(Ordering::Relaxed)
            || self.script.refused_states.lock().unwrap().contains(&text);
        let entries: Vec<&str> = text.split(';').filter(|s| !s.is_empty()).collect();
        let n = if refused && self.script.refuse_whole.load(Ordering::Relaxed) {
            0
        } else if refused {
            entries.len().div_ceil(2)
        } else {
            *self.script.soft.lock().unwrap() = None;
            entries.len()
        };
        for kv in &entries[..n] {
            let (k, v) = kv.split_once('=').unwrap();
            let v = v.parse().unwrap();
            if k == "soft" {
                *self.script.soft.lock().unwrap() = Some(v);
            } else {
                let mut held = self.script.held.lock().unwrap();
                held.insert(ParamId(k.parse().unwrap()), v);
            }
        }
        if refused {
            return Err(HostError::StateRejected("not these settings".into()));
        }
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
            state_dirty: self.script.dirty.swap(false, Ordering::Relaxed),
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
pub fn with_fake() -> (History, SeqId, PluginInstanceId, PluginHost, Arc<Script>) {
    with_script(Arc::new(Script::default()))
}

/// [`with_fake`] with a script set up before the plug-in loads.
pub fn with_script(
    script: Arc<Script>,
) -> (History, SeqId, PluginInstanceId, PluginHost, Arc<Script>) {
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
pub fn tick(
    host: &mut PluginHost,
    engine: &mut Engine,
    be: &mut OfflineBackend,
    hist: &History,
    song: SeqId,
) -> core_host::IdleReport {
    peak(be, 512);
    host.service(engine, hist.doc(), song).unwrap()
}

pub fn gain_params(hist: &History, id: PluginInstanceId) -> Vec<(ParamId, f64)> {
    let slot = hist.doc().plugin_slot(id).unwrap();
    slot.params.iter().map(|(k, v)| (*k, *v)).collect()
}

/// The scripted plugin as an insert on the synth's strip, with a lane of
/// `Song` automating `params` of it (plus hostile automation: a parameter
/// it does not list, and a second slot's parameter whose slot is then
/// removed), loaded, with the static values `statics` committed first.
pub fn with_fake_automated(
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
