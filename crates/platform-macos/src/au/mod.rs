//! The Audio Unit host (spec §5): AU v2 and v3 components through the
//! AudioUnit C API (Plan Ruling 6). v2 instances are created on the loader
//! thread; v3 instances asynchronously, out of process when the component
//! allows. Parameters use the AU parameter API, plugin-UI gestures the AU
//! event listener, state the `ClassInfo` property as a binary property
//! list. All `unsafe` is in `ffi.rs`.

mod ffi;

use core_engine::backend::BlockInfo;
use core_engine::graph::ProcessStatus;
use core_host::catalog::Source;
use core_host::plugin_trace;
use core_host::trace;
use core_host::{
    AudioPortInfo, AudioProcessor, HostError, InstanceEvents, LoadRequest, OfflineRender,
    ParamEvent, ParamInfo, ParentView, PluginEditor, PluginFormat, PluginInfo, PluginInstance,
    PluginKind, PortRole, PrepareJob, Prepared, Presets, ProcessCtx, Tail,
};
use core_model::mixer::{ParamId, PluginFormat as Format, PluginRef};
use ffi::{ComponentInfo, Feed, GestureListener, HostTransport, Notices, Unit, WATCHED};
use objc2_audio_toolbox::{
    AudioUnitParameterOptions, kAudioUnitScope_Input, kAudioUnitScope_Output,
    kAudioUnitType_Effect, kAudioUnitType_MusicDevice, kAudioUnitType_MusicEffect,
};
use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Component types VizDAW hosts: effects, instruments and MIDI-driven
/// effects.
const TYPES: [u32; 3] = [
    kAudioUnitType_Effect,
    kAudioUnitType_MusicDevice,
    kAudioUnitType_MusicEffect,
];
/// `kAudioUnitParameterUnit_Indexed` and `_Boolean`.
const STEPPED_UNITS: [u32; 2] = [1, 2];

/// What an AU parameter's flags mean for the host, as
/// `(automatable, read_only, hidden)`. Read-only is the absence of
/// `IsWritable`; a non-real-time parameter cannot be written from the
/// audio thread, so it is not automatable.
fn au_param_facts(flags: AudioUnitParameterOptions) -> (bool, bool, bool) {
    let writable = flags.contains(AudioUnitParameterOptions::Flag_IsWritable);
    (
        writable && !flags.contains(AudioUnitParameterOptions::Flag_NonRealTime),
        !writable,
        !flags.contains(AudioUnitParameterOptions::Flag_IsReadable),
    )
}

fn fourcc(v: u32) -> String {
    v.to_be_bytes().iter().map(|b| char::from(*b)).collect()
}

fn parse_fourcc(s: &str) -> Option<u32> {
    let b: [u8; 4] = s.as_bytes().try_into().ok()?;
    Some(u32::from_be_bytes(b))
}

/// `type/subtype/manufacturer` four-char codes (spec §4), e.g.
/// `aufx/dely/appl`.
pub fn au_id(kind: u32, subtype: u32, manufacturer: u32) -> String {
    format!(
        "{}/{}/{}",
        fourcc(kind),
        fourcc(subtype),
        fourcc(manufacturer)
    )
}

/// The codes of an AU id.
pub fn parse_au_id(id: &str) -> Option<(u32, u32, u32)> {
    let mut it = id.split('/');
    let (a, b, c) = (it.next()?, it.next()?, it.next()?);
    if it.next().is_some() {
        return None;
    }
    Some((parse_fourcc(a)?, parse_fourcc(b)?, parse_fourcc(c)?))
}

fn version_string(v: u32) -> String {
    format!("{}.{}.{}", v >> 16, (v >> 8) & 0xFF, v & 0xFF)
}

/// An installed component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuComponent {
    /// Format, id, name, vendor, version.
    pub plugin: PluginRef,
    /// Instrument or effect.
    pub kind: PluginKind,
    /// Implemented with the v3 API.
    pub v3: bool,
}

fn describe(c: &ComponentInfo) -> AuComponent {
    let (vendor, name) = match c.name.split_once(": ") {
        Some((v, n)) => (v.to_string(), n.to_string()),
        None => (String::new(), c.name.clone()),
    };
    AuComponent {
        plugin: PluginRef {
            format: Format::Au,
            id: au_id(c.kind, c.subtype, c.manufacturer),
            name,
            vendor,
            version: version_string(c.version),
        },
        kind: if c.kind == kAudioUnitType_MusicDevice {
            PluginKind::Instrument
        } else {
            PluginKind::Effect
        },
        v3: c.v3,
    }
}

/// Every installed effect and instrument component (no plugin code runs:
/// this only reads the component registry).
pub fn components() -> Vec<AuComponent> {
    ffi::components(&TYPES).iter().map(describe).collect()
}

/// The component of `id`, if installed.
pub fn component(id: &str) -> Option<AuComponent> {
    let (k, s, m) = parse_au_id(id)?;
    ffi::find(k, s, m).map(|c| describe(&c))
}

/// One catalog source per component (path `au:<id>`, its version, no
/// modification time).
pub fn sources() -> Vec<Source> {
    components()
        .into_iter()
        .map(|c| Source {
            format: Format::Au,
            path: PathBuf::from(format!("au:{}", c.plugin.id)),
            version: c.plugin.version,
            mtime: 0,
        })
        .collect()
}

fn locate(id: &str) -> Result<ComponentInfo, HostError> {
    let (k, s, m) =
        parse_au_id(id).ok_or_else(|| HostError::NotFound(format!("bad AU id {id:?}")))?;
    ffi::find(k, s, m).ok_or_else(|| HostError::NotFound(id.to_string()))
}

/// Opens a component: v2 synchronously, v3 asynchronously (out of process
/// first, then in process).
fn open(c: &ComponentInfo) -> Result<Unit, HostError> {
    if !c.v3 {
        return ffi::instantiate_v2(c.component).map_err(HostError::LoadFailed);
    }
    let wait = core_host::scan::TIMEOUT_AU_V3;
    ffi::instantiate_async(c.component, true, wait)
        .or_else(|_| ffi::instantiate_async(c.component, false, wait))
        .map_err(HostError::LoadFailed)
}

/// An open, configured, initialized unit whose input callbacks already
/// read `feed` (so the first activation at the same configuration does not
/// initialize it again, Plan Ruling 2): made on the main thread for a v2
/// unit (B-020), on the loader thread for a v3 one.
struct Opened {
    unit: Unit,
    desc: AuComponent,
    kind: u32,
    config: (f64, u32),
    feed: Feed,
    /// What its host callbacks read (installed when the unit took them).
    transport: Arc<HostTransport>,
    callbacks: bool,
}

/// The AU [`PluginFormat`].
#[derive(Debug, Default)]
pub struct AuFormat;

impl AuFormat {
    /// The format.
    pub fn new() -> AuFormat {
        AuFormat
    }
}

impl PluginFormat for AuFormat {
    fn format(&self) -> Format {
        Format::Au
    }

    fn prepare(&self, req: &LoadRequest) -> PrepareJob {
        let id = req.plugin.id.clone();
        let (sr, max) = (req.sample_rate, req.max_frames);
        Box::new(move || {
            let c = locate(&id)?;
            // A v2 unit is made and initialised in `finish`, on the main
            // thread (B-020): plug-in frameworks take the thread that makes
            // them as their message thread, and the loader thread never
            // runs their deferred work (a preset's modules, a redraw).
            if !c.v3 {
                return Ok(Prepared(Box::new(OnMain { id, sr, max })));
            }
            open_and_init(&c, sr, max).map(|o| Prepared(Box::new(o)))
        })
    }

    fn finish(
        &mut self,
        _req: &LoadRequest,
        prepared: Prepared,
    ) -> Result<Box<dyn PluginInstance>, HostError> {
        let o = match prepared.0.downcast::<OnMain>() {
            Ok(m) => {
                let c = locate(&m.id)?;
                Box::new(open_and_init(&c, m.sr, m.max)?)
            }
            Err(other) => other
                .downcast::<Opened>()
                .map_err(|_| HostError::LoadFailed("not an AU load".into()))?,
        };
        Ok(Box::new(AuInstance::new(*o)?))
    }
}

/// A v2 load left for [`PluginFormat::finish`] on the main thread (B-020).
struct OnMain {
    id: String,
    sr: f64,
    max: u32,
}

/// Opens, configures, connects and initialises `c`: on the main thread for
/// a v2 unit, on the loader thread for a v3 one (its instantiation is
/// asynchronous).
fn open_and_init(c: &ComponentInfo, sr: f64, max: u32) -> Result<Opened, HostError> {
    {
        let unit = open(c)?;
        configure(&unit, c.kind, sr, max)?;
        // The input callbacks are set while uninitialized: some units
        // take their connections only at initialization.
        let feed = Feed::new(max);
        // On a failure below, the unit is disposed explicitly before
        // `feed` and `transport` drop: it must never hold their
        // addresses (input-callback and host-callback contexts) after
        // they are freed. Locals would drop the other way round.
        if let Err(e) = connect(&unit, &feed) {
            drop(unit);
            return Err(e);
        }
        // Tempo and position for tempo-synced units (spec §5); a unit
        // that refuses the callbacks still plays.
        let transport = Arc::new(HostTransport::new(sr));
        let callbacks = unit.set_host_callbacks(&transport).is_ok();
        if let Err(e) = unit.initialize() {
            drop(unit);
            return Err(HostError::ActivateFailed(e));
        }
        Ok(Opened {
            desc: describe(c),
            kind: c.kind,
            unit,
            config: (sr, max),
            feed,
            transport,
            callbacks,
        })
    }
}

/// Sets every bus to non-interleaved f32 (1 or 2 channels) and the block
/// size.
fn configure(unit: &Unit, kind: u32, sr: f64, max: u32) -> Result<(), HostError> {
    let err = HostError::ActivateFailed;
    unit.set_max_frames(max).map_err(err)?;
    for bus in 0..unit.element_count(kAudioUnitScope_Output) {
        let ch = unit.channels(kAudioUnitScope_Output, bus).clamp(1, 2);
        unit.set_format(kAudioUnitScope_Output, bus, sr, ch)
            .map_err(HostError::ActivateFailed)?;
    }
    // Effects that can take a second input bus have a sidechain (AU bus 1,
    // spec §5); most Apple effects refuse.
    if kind != kAudioUnitType_MusicDevice && unit.element_count(kAudioUnitScope_Input) == 1 {
        let _ = unit.set_element_count(kAudioUnitScope_Input, 2);
    }
    let inputs = unit.element_count(kAudioUnitScope_Input);
    for bus in 0..inputs.min(2) {
        let ch = unit.channels(kAudioUnitScope_Input, bus).clamp(1, 2);
        // A sidechain bus that refuses our format is simply not offered.
        let r = unit.set_format(kAudioUnitScope_Input, bus, sr, ch);
        if bus == 0 && kind != kAudioUnitType_MusicDevice {
            r.map_err(HostError::ActivateFailed)?;
        }
    }
    Ok(())
}

/// Points every input bus (main and sidechain) of `unit` at `feed`.
fn connect(unit: &Unit, feed: &Feed) -> Result<(), HostError> {
    let refcon = feed.refcon();
    for bus in 0..unit.element_count(kAudioUnitScope_Input).min(2) {
        unit.set_input(bus, refcon)
            .map_err(HostError::ActivateFailed)?;
    }
    Ok(())
}

/// How many recent host writes per parameter the echo filter remembers.
const WRITE_RING: usize = 16;

/// The recent values the host itself wrote to each watched parameter, so
/// the gesture listener can tell the plugin's UI from an echo of the host's
/// own `AudioUnitSetParameter` (AU v3 units bridged to the C API may notify
/// listeners of those, asynchronously and possibly late or out of order, so
/// a ramp's echoes can trail the audio thread's newer writes). Fixed at
/// creation: writing is lock- and allocation-free (RT).
#[derive(Debug)]
struct HostWrites {
    /// Watched parameter ids, sorted.
    ids: Box<[u32]>,
    /// `WRITE_RING` slots of `f32` bits per id (NaN: empty), oldest
    /// overwritten first.
    values: Box<[AtomicU32]>,
    /// The next slot to overwrite, per id.
    next: Box<[AtomicU32]>,
}

impl HostWrites {
    fn new(mut ids: Vec<u32>) -> HostWrites {
        ids.sort_unstable();
        ids.dedup();
        let values = (0..ids.len() * WRITE_RING)
            .map(|_| AtomicU32::new(f32::NAN.to_bits()))
            .collect();
        let next = ids.iter().map(|_| AtomicU32::new(0)).collect();
        HostWrites {
            ids: ids.into_boxed_slice(),
            values,
            next,
        }
    }

    fn index(&self, id: u32) -> Option<usize> {
        self.ids.binary_search(&id).ok()
    }

    fn ring(&self, i: usize) -> &[AtomicU32] {
        self.values
            .get(i * WRITE_RING..(i + 1) * WRITE_RING)
            .unwrap_or(&[])
    }

    /// Whether the listener watches `id` (a writable parameter).
    fn watches(&self, id: u32) -> bool {
        self.index(id).is_some()
    }

    /// Notes a value the host wrote. // RT
    fn note(&self, id: u32, value: f32) {
        let Some(i) = self.index(id) else {
            return;
        };
        let at = self
            .next
            .get(i)
            .map_or(0, |n| n.fetch_add(1, Ordering::Relaxed)) as usize
            % WRITE_RING;
        if let Some(s) = self.ring(i).get(at) {
            s.store(value.to_bits(), Ordering::Relaxed);
        }
    }

    /// Classifies a value notification for `id`: it is the echo of a host
    /// write (true) when it matches any remembered write within a small
    /// tolerance (a unit may quantise or round-trip the value); that write
    /// is then consumed, so one write excuses one notification and a user
    /// moving to the same value later is not mistaken for an echo. A late
    /// or out-of-order echo still matches its own write. Anything else is
    /// the user (false) and forgets the writes made before it.
    fn take_echo(&self, id: u32, value: f32) -> bool {
        let Some(i) = self.index(id) else {
            return false;
        };
        let tol = 1e-4 * value.abs().max(1.0);
        for s in self.ring(i) {
            let v = f32::from_bits(s.load(Ordering::Relaxed));
            if (v - value).abs() <= tol
                && s.compare_exchange(
                    v.to_bits(),
                    f32::NAN.to_bits(),
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                )
                .is_ok()
            {
                return true;
            }
        }
        // The user: whatever the host wrote before is now superseded, so
        // the user moving back to such a value is a gesture again.
        for s in self.ring(i) {
            s.store(f32::NAN.to_bits(), Ordering::Relaxed);
        }
        false
    }
}

/// The values of `after` that differ from `before` by more than
/// [`HostWrites::take_echo`]'s tolerance, or that `before` lacks (final
/// review T5 m1): a preset load notes only these, so no stale echo is left
/// for a parameter it did not move.
fn changed(before: &[(u32, f32)], after: &[(u32, f32)]) -> Vec<(u32, f32)> {
    after
        .iter()
        .filter(|&&(id, v)| {
            let tol = 1e-4 * v.abs().max(1.0);
            !before
                .iter()
                .any(|&(b, old)| b == id && (old - v).abs() <= tol)
        })
        .copied()
        .collect()
}

#[cfg(test)]
mod echo_tests {
    use super::{HostWrites, changed};

    /// Final review T5 m1: a preset load notes only the values it changed,
    /// beyond `take_echo`'s tolerance.
    #[test]
    fn a_load_notes_only_the_values_it_changed() {
        let before = [(1, 0.5), (2, 100.0), (3, 0.25), (4, 0.0)];
        let after = [(1, 0.5), (2, 100.005), (3, 0.75), (5, 0.1)];
        assert_eq!(
            changed(&before, &after),
            vec![(3, 0.75), (5, 0.1)],
            "within tolerance is unchanged; a value read only after is new"
        );
        assert_eq!(changed(&before, &before), vec![]);
    }

    #[test]
    fn late_and_out_of_order_echoes_are_recognised() {
        let w = HostWrites::new(vec![7]);
        // A ramp the audio thread wrote ahead of the listener.
        for k in 0..10 {
            w.note(7, k as f32 * 0.1);
        }
        // Echoes arrive late and shuffled.
        for k in [3, 0, 9, 1, 8, 2, 7, 4, 6, 5] {
            assert!(w.take_echo(7, k as f32 * 0.1), "echo {k}");
        }
        // Each write excuses one notification only.
        assert!(!w.take_echo(7, 0.3));
    }

    #[test]
    fn a_user_move_is_not_an_echo() {
        let w = HostWrites::new(vec![7, 9]);
        w.note(7, 0.25);
        w.note(7, 0.5);
        assert!(!w.take_echo(7, 0.9));
        assert!(!w.take_echo(9, 0.25), "another parameter's writes");
        assert!(!w.take_echo(3, 0.25), "unwatched");
        // Writes before a user move are superseded: moving back is a gesture.
        assert!(!w.take_echo(7, 0.5));
        // A write after it is an echo again, within tolerance, once.
        w.note(7, 0.5);
        assert!(w.take_echo(7, 0.5 + 1e-6));
        assert!(!w.take_echo(7, 0.5));
    }

    #[test]
    fn the_ring_forgets_the_oldest_writes() {
        let w = HostWrites::new(vec![1]);
        for k in 0..40 {
            w.note(1, k as f32);
        }
        assert!(w.take_echo(1, 39.0));
        assert!(!w.take_echo(1, 0.0));
    }
}

/// A loaded AU (main-thread half).
pub struct AuInstance {
    // Declared first so it is dropped first: its view leaves the window
    // before anything else of the unit goes.
    editor: AuEditor,
    // Dropped next: the listener's registrations go before the unit is
    // disposed.
    listener: Option<GestureListener>,
    unit: Arc<Unit>,
    kind: u32,
    info: PluginInfo,
    config: Option<(f64, u32)>,
    active: bool,
    /// What the unit's notices leave (the latency flag, off-main counts)
    /// and the trace slot.
    notices: Arc<Notices>,
    writes: Arc<HostWrites>,
    /// While inactive: the feed the unit's input callbacks read, the unit
    /// being initialized for `config` (set by the loader). The next
    /// activation at that configuration hands it to the processor without
    /// initializing the unit again.
    ready: Option<Feed>,
    /// What the unit's host callbacks read.
    transport: Arc<HostTransport>,
    callbacks: bool,
    /// The parameters the host refreshes before a second activation
    /// ([`PluginInstance::values_to_refresh`]): only the bundled Multi-Q's.
    refresh: Vec<ParamId>,
    /// Parameter reads (`param_value`) since `reads_since`, counted only
    /// while the trace is on.
    param_reads: Cell<u32>,
    /// Preset list reads (`presets`) since `reads_since`, likewise.
    preset_reads: Cell<u32>,
    /// When the read counts were last traced.
    reads_since: Instant,
    /// Initializations done by `activate` (on the main thread).
    #[cfg(test)]
    main_inits: u32,
}

impl std::fmt::Debug for AuInstance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuInstance")
            .field("plugin", &self.info.plugin.id)
            .finish_non_exhaustive()
    }
}

impl AuInstance {
    fn new(mut o: Opened) -> Result<AuInstance, HostError> {
        let notices = Arc::new(Notices::default());
        // A unit that cannot report latency changes still works.
        let _ = o.unit.watch_properties(Arc::clone(&notices));
        let unit = Arc::new(o.unit);
        let mut me = AuInstance {
            editor: AuEditor {
                unit: Arc::clone(&unit),
                view: None,
                pending: None,
                notices: Arc::clone(&notices),
                last_view: ffi::LastView::default(),
            },
            unit,
            kind: o.kind,
            info: PluginInfo {
                plugin: o.desc.plugin,
                kind: o.desc.kind,
                inputs: Vec::new(),
                outputs: Vec::new(),
                note_input: false,
                params: Vec::new(),
                latency: 0,
                tail: Tail::None,
            },
            config: Some(o.config),
            active: false,
            notices,
            listener: None,
            writes: Arc::new(HostWrites::new(Vec::new())),
            ready: Some(o.feed),
            transport: o.transport,
            callbacks: o.callbacks,
            refresh: Vec::new(),
            param_reads: Cell::new(0),
            preset_reads: Cell::new(0),
            reads_since: Instant::now(),
            #[cfg(test)]
            main_inits: 0,
        };
        me.read_info();
        // Only parameters a user can change (writable, not meters): a
        // read-only value moving is not a gesture.
        let ids: Vec<u32> = me
            .unit
            .parameter_ids()
            .into_iter()
            .filter(|id| {
                me.unit.parameter_info(*id).is_some_and(|i| {
                    i.4.contains(AudioUnitParameterOptions::Flag_IsWritable)
                        && !i.4.contains(AudioUnitParameterOptions::Flag_MeterReadOnly)
                })
            })
            .collect();
        me.listener = GestureListener::new(&me.unit, &ids, Arc::clone(&me.notices)).ok();
        me.writes = Arc::new(HostWrites::new(ids));
        me.refresh = me.refresh_ids();
        Ok(me)
    }

    /// The bundled Multi-Q AU's continuous, writable parameters (plan 6g
    /// final fixes): JUCE's high-pass and low-pass filters come back flat
    /// when the same instance is initialized again, and only a changed
    /// value rebuilds them. Every other AU names none, as before: a nudge
    /// could change another unit's latency and restart it again and again.
    /// Stepped (indexed or boolean), read-only and meter parameters and
    /// empty ranges are left out.
    fn refresh_ids(&self) -> Vec<ParamId> {
        if self.info.plugin.id != core_host::bundled::MULTIQ_AU_ID {
            return Vec::new();
        }
        self.unit
            .parameter_ids()
            .into_iter()
            .filter(|id| {
                self.unit
                    .parameter_info(*id)
                    .is_some_and(|(_, min, max, _, flags, unit)| {
                        flags.contains(AudioUnitParameterOptions::Flag_IsWritable)
                            && flags.contains(AudioUnitParameterOptions::Flag_IsReadable)
                            && !flags.contains(AudioUnitParameterOptions::Flag_MeterReadOnly)
                            && !STEPPED_UNITS.contains(&unit)
                            && max > min
                    })
            })
            .map(|id| ParamId(u64::from(id)))
            .collect()
    }

    fn read_info(&mut self) {
        let u = &self.unit;
        let instrument = self.kind == kAudioUnitType_MusicDevice;
        let port = |name: String, ch: u32, role| AudioPortInfo {
            name,
            channels: u16::try_from(ch.clamp(1, 2)).unwrap_or(2),
            role,
        };
        self.info.inputs = if instrument {
            Vec::new()
        } else {
            (0..u.element_count(kAudioUnitScope_Input).min(2))
                .map(|b| {
                    let role = if b == 0 {
                        PortRole::Main
                    } else {
                        PortRole::Sidechain
                    };
                    port(
                        if b == 0 {
                            "In".into()
                        } else {
                            "Sidechain".into()
                        },
                        u.channels(kAudioUnitScope_Input, b),
                        role,
                    )
                })
                .collect()
        };
        self.info.outputs = (0..u.element_count(kAudioUnitScope_Output))
            .map(|b| {
                port(
                    format!("Out {}", b + 1),
                    u.channels(kAudioUnitScope_Output, b),
                    if b == 0 {
                        PortRole::Main
                    } else {
                        PortRole::Aux
                    },
                )
            })
            .collect();
        self.info.note_input = instrument || self.kind == kAudioUnitType_MusicEffect;
        self.info.params = u
            .parameter_ids()
            .into_iter()
            .filter_map(|id| {
                let (name, min, max, def, flags, unit) = u.parameter_info(id)?;
                let (automatable, read_only, hidden) = au_param_facts(flags);
                Some(ParamInfo {
                    id: ParamId(u64::from(id)),
                    name,
                    module: String::new(),
                    min: f64::from(min),
                    max: f64::from(max),
                    default: f64::from(def),
                    stepped: STEPPED_UNITS.contains(&unit),
                    automatable,
                    hidden,
                    read_only,
                    taper: Default::default(),
                    unit: Default::default(),
                    choices: Vec::new(),
                })
            })
            .collect();
        let sr = self.config.map_or(48_000.0, |c| c.0);
        self.info.latency = (u.latency() * sr).round().max(0.0) as u32;
        let tail = u.tail();
        self.info.tail = if tail > 1000.0 {
            Tail::Infinite
        } else if tail > 0.0 {
            Tail::Frames((tail * sr).round() as u32)
        } else {
            Tail::None
        };
    }

    /// Whether the unit took VizDAW's host callbacks (tempo, beat
    /// position, transport state).
    pub fn host_callbacks_installed(&self) -> bool {
        self.callbacks
    }

    /// Acts like the plugin's own UI changing parameter `id` (begin
    /// gesture, value, end gesture). For tests: the system's built-in units
    /// have no scriptable UI.
    pub fn simulate_ui_gesture(&self, id: ParamId, value: f64) {
        if let Ok(id) = u32::try_from(id.0) {
            ffi::ui_gesture(&self.unit, id, value as f32);
        }
    }

    /// Acts like the unit's own view loading factory preset `index`: the
    /// preset is set through `PresentPreset`, as a unit's view or its own
    /// preset code does, and none of the host's bookkeeping for its own
    /// loads runs, so the unit's notice stands (plan b018). For tests:
    /// the system's built-in units have no scriptable UI. An index past
    /// the list does nothing.
    pub fn simulate_own_preset(&self, index: usize) {
        if let Some((number, name)) = self.unit.factory_presets().get(index) {
            let _ = self.unit.set_present_preset(*number, name);
        }
    }

    /// The trace's part of `idle` (main thread, trace on): the property
    /// notices that arrived off the main thread, by count, and once a
    /// second the parameter and preset reads, when there were any.
    fn trace_idle(&mut self) {
        let slot = self.notices.slot();
        for ((_, name), count) in WATCHED.iter().zip(&self.notices.counts) {
            let n = count.swap(0, Ordering::Relaxed);
            if n > 0 {
                plugin_trace!(
                    "au",
                    "slot={slot} notice property={name} count={n} off-main"
                );
            }
        }
        let now = Instant::now();
        if now.duration_since(self.reads_since) >= Duration::from_secs(1) {
            let params = self.param_reads.replace(0);
            let presets = self.preset_reads.replace(0);
            if params > 0 || presets > 0 {
                plugin_trace!(
                    "au",
                    "slot={slot} reads params={params} presets={presets} last-1s"
                );
            }
            self.reads_since = now;
        }
    }
}

impl PluginInstance for AuInstance {
    fn info(&self) -> &PluginInfo {
        &self.info
    }

    fn activate(
        &mut self,
        sample_rate: f64,
        max_frames: u32,
    ) -> Result<Box<dyn AudioProcessor>, HostError> {
        if self.active {
            return Err(HostError::ActivateFailed("already active".into()));
        }
        let feed = match self.ready.take() {
            // Initialized by the loader for this configuration, its input
            // callbacks on `feed` (formats follow the rate and block size).
            Some(feed) if self.config == Some((sample_rate, max_frames)) => feed,
            old => {
                let feed = Feed::new(max_frames);
                // The input callbacks are set while uninitialized: some
                // units take their connections only at initialization.
                self.unit.uninitialize();
                configure(&self.unit, self.kind, sample_rate, max_frames)?;
                connect(&self.unit, &feed)?;
                // The callbacks no longer read the old feed.
                drop(old);
                self.unit.initialize().map_err(HostError::ActivateFailed)?;
                #[cfg(test)]
                {
                    self.main_inits += 1;
                }
                feed
            }
        };
        // Initializing may itself post a latency notification: what matters
        // is a change after this point (`read_info` reads the latency next).
        self.notices.latency.store(false, Ordering::Release);
        // As for latency: a preset notice the initialization posted is the
        // host's own, not a preset the unit loaded (it would mark a song
        // just opened as edited).
        self.notices.preset.store(false, Ordering::Release);
        self.config = Some((sample_rate, max_frames));
        self.transport.set_rate(sample_rate);
        self.read_info();
        self.active = true;
        Ok(Box::new(AuProcessor {
            unit: Arc::clone(&self.unit),
            writes: Arc::clone(&self.writes),
            transport: Arc::clone(&self.transport),
            last: None,
            feed,
            sample_time: 0.0,
            out_counts: self
                .info
                .outputs
                .iter()
                .map(|p| usize::from(p.channels))
                .collect(),
            max_frames,
        }))
    }

    fn deactivate(&mut self, processor: Box<dyn AudioProcessor>) {
        drop(processor);
        // Uninitialized (on the main thread) it cannot be rendered with the
        // input callbacks that pointed at the processor's feed; `activate`
        // sets them again.
        self.unit.uninitialize();
        self.active = false;
    }

    fn is_active(&self) -> bool {
        self.active
    }

    fn save_state(&mut self) -> Result<Vec<u8>, HostError> {
        let bytes = self.unit.save_state().map_err(HostError::StateRejected)?;
        plugin_trace!(
            "au",
            "slot={} read ClassInfo bytes={}",
            self.notices.slot(),
            bytes.len()
        );
        Ok(bytes)
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), HostError> {
        let r = self.unit.load_state(data);
        // The notices the restore caused are the host's own, not the
        // unit's own change (plan b018 Ruling 7). Late ones (a bridged
        // unit) find the values the host just read and make no step.
        self.notices.state.store(false, Ordering::Release);
        self.notices.preset.store(false, Ordering::Release);
        plugin_trace!(
            "au",
            "slot={} write ClassInfo bytes={} result={}",
            self.notices.slot(),
            data.len(),
            match &r {
                Ok(()) => "ok".to_string(),
                Err(e) => format!("err: {e}"),
            }
        );
        r.map_err(HostError::StateRejected)
    }

    fn set_params(&mut self, values: &[(ParamId, f64)]) -> Result<(), HostError> {
        plugin_trace!(
            "au",
            "slot={} write params={}",
            self.notices.slot(),
            trace::values(values)
        );
        for (id, v) in values {
            if let Ok(id) = u32::try_from(id.0) {
                self.writes.note(id, *v as f32);
                self.unit.set_param(id, *v as f32, 0);
            }
        }
        Ok(())
    }

    fn values_to_refresh(&self) -> Vec<ParamId> {
        self.refresh.clone()
    }

    fn param_value(&mut self, id: ParamId) -> Option<f64> {
        if trace::enabled() {
            self.param_reads
                .set(self.param_reads.get().saturating_add(1));
        }
        self.unit
            .get_param(u32::try_from(id.0).ok()?)
            .map(f64::from)
    }

    fn editor(&mut self) -> Option<&mut dyn PluginEditor> {
        // Every unit has one: its own view, or the generic view.
        Some(&mut self.editor)
    }

    fn idle(&mut self) -> InstanceEvents {
        if trace::enabled() {
            self.trace_idle();
        }
        // Units post the notification freely (on initialization, on any
        // reconfiguration): only a different latency is a change.
        let notified = self.notices.latency.swap(false, Ordering::AcqRel);
        let latency_changed = notified && {
            let sr = self.config.map_or(48_000.0, |c| c.0);
            let now = (self.unit.latency() * sr).round().max(0.0) as u32;
            now != self.info.latency
        };
        InstanceEvents {
            latency_changed,
            // A state notice (a preset the unit loaded itself): the host
            // reads its values and adopts what differs (plan b018).
            params_changed: self.notices.state.swap(false, Ordering::AcqRel),
            // A preset it loaded itself is to be saved even when it
            // changed no value the host can read (a name, or state outside
            // its parameters), so Close asks (final review Important 1).
            state_dirty: self.notices.preset.swap(false, Ordering::AcqRel),
            ..InstanceEvents::default()
        }
    }

    fn presets(&mut self) -> Presets {
        if trace::enabled() {
            self.preset_reads
                .set(self.preset_reads.get().saturating_add(1));
        }
        let list = self.unit.factory_presets();
        let current = self
            .unit
            .present_preset()
            .and_then(|n| list.iter().position(|(number, _)| *number == n));
        Presets {
            names: list.into_iter().map(|(_, name)| name).collect(),
            current,
        }
    }

    fn load_preset(&mut self, index: usize) -> Result<(), HostError> {
        let list = self.unit.factory_presets();
        let Some((number, name)) = list.get(index) else {
            return Err(HostError::StateRejected(format!(
                "no preset {index} (the plug-in has {})",
                list.len()
            )));
        };
        let read = || -> Vec<(u32, f32)> {
            self.writes
                .ids
                .iter()
                .filter_map(|&id| self.unit.get_param(id).map(|v| (id, v)))
                .collect()
        };
        let before = read();
        plugin_trace!(
            "au",
            "slot={} write PresentPreset number={number} name={name}",
            self.notices.slot()
        );
        let set = self.unit.set_present_preset(*number, name);
        // As for `load_state`: the host's own load (plan b018 Ruling 7).
        self.notices.state.store(false, Ordering::Release);
        self.notices.preset.store(false, Ordering::Release);
        set.map_err(HostError::StateRejected)?;
        // The notices the load causes are the host's own (pre-flight I2):
        // note each watched value the load changed as written, so they are
        // echoes; an unchanged value posts no notice, so it is not noted.
        for (id, v) in changed(&before, &read()) {
            self.writes.note(id, v);
        }
        Ok(())
    }

    fn set_offline(&mut self, on: bool) -> OfflineRender {
        // Set on the unit the loader already initialized: the AU SDK's
        // AUBase takes the property in either state, and Apple's units
        // answer the same initialized or not (probed for plan 5f-2 Task 3:
        // the DLS synth takes it, the effects answer InvalidProperty both
        // ways). A unit that wants it set uninitialized answers
        // kAudioUnitErr_Initialized, which counts as `Refused` and is
        // reported, never taken silently for "no offline mode".
        self.unit.set_offline_render(on)
    }

    fn set_trace_slot(&mut self, slot: u64) {
        self.notices.slot.store(slot, Ordering::Relaxed);
    }

    fn gestures(&mut self) -> Vec<ParamEvent> {
        let Some(l) = &self.listener else {
            return Vec::new();
        };
        let writes = &self.writes;
        let slot = || self.notices.slot();
        l.take()
            .into_iter()
            .filter(|(_, id, _)| writes.watches(*id))
            .filter_map(|(kind, raw, value)| {
                let id = ParamId(u64::from(raw));
                match kind {
                    // An echo of the host's own write is not the user.
                    0 if writes.take_echo(raw, value) => {
                        plugin_trace!(
                            "au",
                            "slot={} param id={raw} value={value} taken-as=echo",
                            slot()
                        );
                        None
                    }
                    0 => {
                        plugin_trace!(
                            "au",
                            "slot={} param id={raw} value={value} taken-as=user",
                            slot()
                        );
                        Some(ParamEvent::Value(id, f64::from(value)))
                    }
                    1 => Some(ParamEvent::Begin(id)),
                    2 => Some(ParamEvent::End(id)),
                    _ => None,
                }
            })
            .collect()
    }
}

/// How long an AU v3 editor's open keeps answering "opening" while its
/// view controller is on its way; after that it falls back to the generic
/// view.
pub const V3_VIEW_WAIT: Duration = Duration::from_secs(3);

/// An AU's editor (spec §9): the unit's own view (AU v2 Cocoa UI, AU v3
/// view controller) or CoreAudioKit's generic view, added to the window's
/// parent view. Fixed size: AU views size themselves.
///
/// The Cocoa and generic views open at once. An AU v3 view controller is
/// requested asynchronously (ruling D3: no nested run loop under the app):
/// `open` answers [`HostError::Opening`] until the unit's completion has
/// delivered it on the main queue, and a later `open` attaches it to the
/// parent given to that call. `close` abandons the request.
pub struct AuEditor {
    unit: Arc<Unit>,
    view: Option<ffi::View>,
    pending: Option<ffi::ViewRequest>,
    /// The unit's notices, for the trace slot.
    notices: Arc<Notices>,
    /// The last view attached, held weakly, so the trace can say whether
    /// the unit handed back the same view.
    last_view: ffi::LastView,
}

impl std::fmt::Debug for AuEditor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuEditor")
            .field("open", &self.view.is_some())
            .field("opening", &self.pending.is_some())
            .finish_non_exhaustive()
    }
}

impl AuEditor {
    /// Where the open view came from: `"cocoa"`, `"controller"` or
    /// `"generic"` (`None` while closed).
    pub fn view_kind(&self) -> Option<&'static str> {
        self.view.as_ref().map(|v| view_kind_name(v.kind))
    }

    fn attach(&mut self, view: ffi::View, parent: ParentView) -> Result<(u32, u32), HostError> {
        let size = view
            .attach(parent.as_ptr())
            .map_err(HostError::EditorUnavailable)?;
        self.opened(&view, size);
        self.view = Some(view);
        Ok(size)
    }

    /// The trace's part of an open. With the trace off it does nothing: no
    /// view is remembered and no weak reference is formed.
    fn opened(&mut self, view: &ffi::View, size: (u32, u32)) {
        if !trace::enabled() {
            return;
        }
        plugin_trace!(
            "au",
            "slot={} editor open kind={} view=0x{:x} class={} frame={}x{} same-view-as-last={}",
            self.notices.slot(),
            view_kind_name(view.kind),
            view.addr(),
            view.class_name(),
            size.0,
            size.1,
            match self.last_view.same(view) {
                Some(true) => "yes",
                Some(false) => "no",
                None => "unknown",
            }
        );
        self.last_view.remember(view);
    }
}

/// The trace's and [`AuEditor::view_kind`]'s name for a view's source.
fn view_kind_name(kind: ffi::ViewKind) -> &'static str {
    match kind {
        ffi::ViewKind::Cocoa => "cocoa",
        ffi::ViewKind::Controller => "controller",
        ffi::ViewKind::Generic => "generic",
    }
}

impl PluginEditor for AuEditor {
    fn open(&mut self, parent: ParentView) -> Result<(u32, u32), HostError> {
        let request = match self.pending.take() {
            Some(r) => r,
            None => {
                self.close();
                match self
                    .unit
                    .start_editor_view(V3_VIEW_WAIT)
                    .map_err(HostError::EditorUnavailable)?
                {
                    ffi::ViewStart::Now(v) => return self.attach(v, parent),
                    // Polled at once too: a unit may answer inside the
                    // request.
                    ffi::ViewStart::Requested(r) => r,
                }
            }
        };
        match self.unit.finish_editor_view(&request) {
            None => {
                self.pending = Some(request);
                Err(HostError::Opening)
            }
            Some(v) => self.attach(v.map_err(HostError::EditorUnavailable)?, parent),
        }
    }

    fn resize(&mut self, _width: u32, _height: u32) -> Result<(u32, u32), HostError> {
        self.view
            .as_ref()
            .map(ffi::View::size)
            .ok_or_else(|| HostError::EditorUnavailable("not open".into()))
    }

    fn can_resize(&mut self) -> bool {
        false
    }

    fn close(&mut self) {
        if let Some(v) = &self.view {
            plugin_trace!(
                "au",
                "slot={} editor close view=0x{:x}",
                self.notices.slot(),
                v.addr()
            );
        }
        self.view = None;
        self.pending = None;
    }
}

impl AuInstance {
    /// The editor, typed (tests read [`AuEditor::view_kind`]).
    pub fn au_editor(&mut self) -> &mut AuEditor {
        &mut self.editor
    }
}

/// The real-time half of an [`AuInstance`].
pub struct AuProcessor {
    unit: Arc<Unit>,
    writes: Arc<HostWrites>,
    /// What the unit's host callbacks read; set before each render.
    transport: Arc<HostTransport>,
    /// The previous block's playing frame and length.
    last: Option<(u64, u32)>,
    feed: Feed,
    sample_time: f64,
    out_counts: Vec<usize>,
    max_frames: u32,
}

impl std::fmt::Debug for AuProcessor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuProcessor").finish_non_exhaustive()
    }
}

impl AudioProcessor for AuProcessor {
    fn process(&mut self, ctx: &mut ProcessCtx<'_>) -> ProcessStatus {
        let n = ctx.frames.min(self.max_frames);
        store_block(&self.transport, &mut self.last, ctx.transport, n);
        for p in ctx.params_in {
            if let Ok(id) = u32::try_from(p.id.0) {
                self.writes.note(id, p.value as f32);
                self.unit
                    .set_param(id, p.value as f32, p.frame.min(n.saturating_sub(1)));
            }
        }
        for e in ctx.events {
            let [s, d1, d2] = e.bytes;
            self.unit.midi(s, d1, d2, e.frame.min(n.saturating_sub(1)));
        }
        self.feed.set(
            [
                (ctx.input.as_mut_ptr(), ctx.input.len()),
                (ctx.sidechain.as_mut_ptr(), ctx.sidechain.len()),
            ],
            n as usize,
        );
        let mut ok = true;
        let mut rest: &mut [Box<[f32]>] = ctx.outputs;
        for (bus, count) in self.out_counts.iter().enumerate() {
            let take = (*count).min(rest.len());
            let (port, tail) = std::mem::take(&mut rest).split_at_mut(take);
            rest = tail;
            ok &= self.unit.render(bus as u32, self.sample_time, n, port);
        }
        self.feed.set([(std::ptr::null_mut(), 0); 2], 0);
        self.sample_time += f64::from(n);
        if ok {
            ProcessStatus::Ok
        } else {
            ProcessStatus::Error
        }
    }

    fn reset(&mut self) {
        self.unit.reset();
    }
}

/// Stores one block's transport facts for the host callbacks; a playing
/// block that does not follow the previous one is a jump. // RT
fn store_block(t: &HostTransport, last: &mut Option<(u64, u32)>, info: &BlockInfo, n: u32) {
    let expected = match last {
        Some((frame, len)) if info.playing => *frame + u64::from(*len),
        _ => info.frame,
    };
    t.set(
        info.playing,
        info.frame,
        info.beats,
        info.tempo_bpm,
        expected,
    );
    *last = info.playing.then_some((info.frame, n));
}

/// What an AU's host callbacks report (`kAudioUnitProperty_HostCallbacks`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HostCallbacksSeen {
    /// Quarter-note position.
    pub beat: f64,
    /// Tempo in BPM.
    pub tempo: f64,
    /// Frames from the block start to the next whole beat.
    pub to_next_beat: u32,
    /// Time signature numerator.
    pub numerator: f32,
    /// Time signature denominator.
    pub denominator: u32,
    /// Beat of the current bar's downbeat.
    pub downbeat: f64,
    /// The transport plays.
    pub playing: bool,
    /// Playing toggled or the position jumped since the last read.
    pub changed: bool,
    /// Schedule frame of the block start.
    pub sample: f64,
}

/// Calls the host callbacks the way a unit does after a processor stored
/// `blocks` (each with its frame count), at `rate`. For tests: Apple's
/// built-in units do not ask for the transport.
pub fn host_callbacks_after(rate: f64, blocks: &[(BlockInfo, u32)]) -> Vec<HostCallbacksSeen> {
    let t = HostTransport::new(rate);
    let mut last = None;
    blocks
        .iter()
        .map(|(info, n)| {
            store_block(&t, &mut last, info, *n);
            let (
                (beat, tempo),
                (to_next_beat, numerator, denominator, downbeat),
                (playing, changed, sample),
            ) = ffi::call_host_callbacks(&t);
            HostCallbacksSeen {
                beat,
                tempo,
                to_next_beat,
                numerator,
                denominator,
                downbeat,
                playing,
                changed,
                sample,
            }
        })
        .collect()
}

/// Loads a component for the scanner and the tests: instantiate, configure
/// and initialize at `sample_rate` / `max_frames`.
pub fn load(id: &str, sample_rate: f64, max_frames: u32) -> Result<AuInstance, HostError> {
    let f = AuFormat::new();
    let req = LoadRequest {
        plugin: PluginRef {
            format: Format::Au,
            id: id.to_string(),
            name: id.to_string(),
            vendor: String::new(),
            version: String::new(),
        },
        path: None,
        sample_rate,
        max_frames,
    };
    let prepared = (f.prepare(&req))()?;
    let o = match prepared.0.downcast::<OnMain>() {
        Ok(m) => Box::new(open_and_init(&locate(&m.id)?, m.sr, m.max)?),
        Err(other) => other
            .downcast::<Opened>()
            .map_err(|_| HostError::LoadFailed("not an AU load".into()))?,
    };
    AuInstance::new(*o)
}

/// How long the scanner waits for an AU.
pub fn scan_timeout(v3: bool) -> Duration {
    if v3 {
        core_host::scan::TIMEOUT_AU_V3
    } else {
        core_host::scan::TIMEOUT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// B-020: the loader step of a v2 unit makes nothing; `finish` (the
    /// main thread) makes and initialises it.
    #[test]
    fn a_v2_unit_is_made_in_finish_not_on_the_loader_thread() {
        let mut f = AuFormat::new();
        let req = LoadRequest {
            plugin: component("aufx/dely/appl").unwrap().plugin,
            path: None,
            sample_rate: 48_000.0,
            max_frames: 512,
        };
        let prepared = (f.prepare(&req))().unwrap();
        assert!(prepared.0.is::<OnMain>());
        let inst = f.finish(&req, prepared).unwrap();
        assert!(!inst.info().params.is_empty());
    }

    /// Task 1 fix round 2: with the trace off (as in this test binary), an
    /// editor open remembers no view, so no weak reference is ever formed.
    #[test]
    fn with_the_trace_off_an_open_remembers_no_view() {
        assert!(!trace::enabled());
        let mut d = load("aufx/dist/appl", 48_000.0, 512).unwrap();
        let view = ffi::View::stand_in();
        d.editor.opened(&view, (1, 1));
        assert_eq!(d.editor.last_view.same(&view), Some(false));
    }

    #[test]
    fn au_flags_give_automatable_read_only_and_hidden() {
        use AudioUnitParameterOptions as F;
        let rw = F::Flag_IsWritable | F::Flag_IsReadable;
        assert_eq!(au_param_facts(rw), (true, false, false));
        assert_eq!(au_param_facts(F::Flag_IsReadable), (false, true, false));
        assert_eq!(
            au_param_facts(rw | F::Flag_NonRealTime),
            (false, false, false)
        );
        assert_eq!(au_param_facts(F::Flag_IsWritable), (true, false, true));
    }

    #[test]
    fn the_first_activation_does_not_initialize_again() {
        let mut inst = load("aufx/dely/appl", 48_000.0, 512).unwrap();
        let p = inst.activate(48_000.0, 512).unwrap();
        assert_eq!(inst.main_inits, 0, "the load already initialized it");
        inst.deactivate(p);
        let p = inst.activate(48_000.0, 512).unwrap();
        assert_eq!(inst.main_inits, 1, "deactivation uninitialized it");
        inst.deactivate(p);
        // Another configuration than the loader's initializes it again.
        let mut inst = load("aufx/dely/appl", 48_000.0, 512).unwrap();
        let p = inst.activate(44_100.0, 1024).unwrap();
        assert_eq!(inst.main_inits, 1);
        inst.deactivate(p);
    }
}
