//! The plugin host (spec §5, §6): keeps one instance per plugin slot of the
//! document, loads new ones (format work off the main thread on the loader
//! thread, the rest on the main thread, Plan Ruling 2), activates them and
//! shelves their processors for the engine, feeds the parameter overlay to
//! them, turns UI gestures into undoable commands, captures state, and
//! restarts plugins that ask for it. Main thread only (it is not `Send`).

use crate::adapt::{PluginEffect, PluginSynth, Returned};
use crate::builtin::looper::{LoopStore, LooperInstance};
use crate::clap::ClapFormat;
use crate::error::HostError;
use crate::instance::{
    AudioProcessor, LoadRequest, OfflineRender, PluginFormat, PluginInstance, Prepared,
};
use crate::process::ParamEvent;
use crate::queue::{GestureReceiver, ParamSender, param_queues};
use crate::shelf::{Ready, Shelf, ShelfFactory};
use crate::sound::reason;
use crate::trace;
use crate::vst3::Vst3Format;
use core_engine::EngineError;
use core_engine::engine::Engine;
use core_engine::schedule::CompileReport;
use core_model::arc_map::ArcMap;
use core_model::command::{Command, MixerCmd};
use core_model::document::{DestKind, Document};
use core_model::history::History;
use core_model::ids::{PluginInstanceId, SeqId, StateBlobId};
use core_model::looper::is_looper;
use core_model::mixer::{ParamId, PluginFormat as Format, PluginRef, PluginSlot};
use core_model::selection::ViewFilter;
use core_model::sequence::Sequence;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// One parameter gesture from a plugin's own UI: an undoable
/// `SetPluginParams` (spec §4).
#[derive(Debug, Clone, PartialEq)]
pub struct Gesture {
    /// The instance.
    pub slot: PluginInstanceId,
    /// Final value per parameter, in first-touched order.
    pub values: Vec<(ParamId, f64)>,
}

/// What [`PluginHost::idle`] did.
#[derive(Debug, Default)]
pub struct IdleReport {
    /// Instances that finished loading and are shelved.
    pub loaded: Vec<PluginInstanceId>,
    /// Instances that could not load, and why (they play as placeholders).
    pub failed: Vec<(PluginInstanceId, String)>,
    /// Instances that asked to be restarted (the engine must drop them).
    pub restart: Vec<PluginInstanceId>,
    /// Finished UI gestures.
    pub gestures: Vec<Gesture>,
    /// Every parameter event the plugins reported, in order, beside the
    /// grouped gestures, with an `End` for each parameter of a gesture the
    /// host closed itself (plan 5e-1 Ruling 15): automation writes from
    /// them.
    pub param_events: Vec<(PluginInstanceId, ParamEvent)>,
    /// States of the song a plugin refused, and why: on load (it plays with
    /// its defaults), or on an undo or a redo (it plays on as it was, if
    /// need be in a fresh instance).
    pub rejected_state: Vec<(PluginInstanceId, String)>,
    /// Instances whose parameter list or values changed outside a gesture
    /// (refresh their parameter lists).
    pub params_changed: Vec<PluginInstanceId>,
    /// Instances whose state changed in a way worth saving (autosave).
    pub state_dirty: Vec<PluginInstanceId>,
    /// Open editors that resized themselves, with their new size in
    /// logical points ([`crate::InstanceEvents::editor_resize`]): their
    /// windows should follow.
    pub editor_resize: Vec<(PluginInstanceId, (u32, u32))>,
    /// The engine owes a load (processors were shelved, an edit waited
    /// for a load, a load failed, a restart is due). From
    /// [`PluginHost::idle`]: the caller loads the engine once `sync`
    /// reports no load in progress. From [`PluginHost::service`]: a load is
    /// still owed after this call (one is in progress, or the engine
    /// refused the last one).
    pub reload: bool,
    /// The engine load `PluginHost::service` ran, if any.
    pub compiled: Option<CompileReport>,
    /// Instances that changed their own values outside a gesture (a preset
    /// the plug-in loaded) and have been quiet for the quiet time: adopt
    /// them with `PluginHost::adopt_own_change`.
    pub own_changes: Vec<PluginInstanceId>,
}

impl IdleReport {
    fn merge(&mut self, o: IdleReport) {
        self.loaded.extend(o.loaded);
        self.failed.extend(o.failed);
        self.restart.extend(o.restart);
        self.gestures.extend(o.gestures);
        self.param_events.extend(o.param_events);
        self.rejected_state.extend(o.rejected_state);
        self.params_changed.extend(o.params_changed);
        self.state_dirty.extend(o.state_dirty);
        self.editor_resize.extend(o.editor_resize);
        self.own_changes.extend(o.own_changes);
        self.reload |= o.reload;
        if o.compiled.is_some() {
            self.compiled = o.compiled;
        }
    }
}

/// Where a slot stands (for the mixer and the Plugin Manager).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotState {
    /// Loading (or waiting for the next `sync` to load it).
    Loading,
    /// Running.
    Live,
    /// A placeholder, and why: it failed to load, is unavailable, or is
    /// held ([`PluginHost::hold`]).
    Failed(String),
}

/// How long one call goes on finishing prepared loads: once it is used up,
/// the rest wait for the next call (half a 60 Hz frame).
const FINISH_BUDGET: Duration = Duration::from_millis(8);

/// How long an open gesture may go without an event from the plugin before
/// the host closes it (its `End` was lost).
pub const GESTURE_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a plug-in must be quiet after changing its own values before
/// the change is reported ([`IdleReport::own_changes`]): a burst of changes
/// is one report (plan b018 Ruling 5).
pub const OWN_CHANGE_QUIET: Duration = Duration::from_millis(500);

/// The undo step a plug-in's own change becomes
/// ([`PluginHost::adopt_own_change`]).
pub const OWN_CHANGE_LABEL: &str = "Change Plugin Settings";

/// What the document wants of a slot.
#[derive(Clone)]
pub(crate) struct Want {
    plugin: PluginRef,
    instrument: bool,
    state: Option<(StateBlobId, Arc<[u8]>)>,
    pub(crate) params: BTreeMap<ParamId, f64>,
    /// Its parameters some lane of the document automates: never the
    /// plug-in's own change (plan b018 Ruling 4).
    automated: BTreeSet<ParamId>,
}

impl Want {
    /// `automated` is the document's automated parameters of every slot
    /// (one scan per `sync`).
    fn of(
        doc: &Document,
        slot: &PluginSlot,
        instrument: bool,
        automated: &BTreeSet<(PluginInstanceId, ParamId)>,
    ) -> Want {
        Want {
            plugin: slot.plugin.clone(),
            instrument,
            state: slot.state.and_then(|id| doc.state_arc(id).map(|b| (id, b))),
            params: slot.params.iter().map(|(k, v)| (*k, *v)).collect(),
            automated: core_model::automation::slot_params(automated, slot.id),
        }
    }
}

/// A value the plugin holds that the document does not have yet: from a
/// gesture in the plugin's UI (open, or reported and not yet committed) or
/// from [`PluginHost::set_param`] (a mixer control that commits later).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Pending {
    /// What the plugin holds.
    value: f64,
    /// The document's overlay value for the parameter when `value` was
    /// recorded. While the document still says this, it has not caught up
    /// and the plugin is left alone; any other value is a newer edit (an
    /// undo, a redo, a mixer edit) that replaces `value`.
    doc: Option<f64>,
}

/// Before an inactive instance that was already activated goes active
/// again (a restart or a new configuration; main thread): the parameters
/// it names ([`PluginInstance::values_to_refresh`], only the bundled
/// Multi-Q, CLAP or AU) are set a step away and back to what it holds, in
/// one call, so its pass filters, rebuilt only when a value changes, do
/// not come back flat (plan 6g Task 5 and final fixes; a state save and
/// load did not revive them reliably). Every other plug-in is left as
/// before.
fn refresh_values(id: PluginInstanceId, live: &mut Live) {
    if live.inst.is_active() {
        return;
    }
    let ids = live.inst.values_to_refresh();
    if ids.is_empty() {
        return;
    }
    let ranges: BTreeMap<ParamId, (f64, f64)> = live
        .inst
        .info()
        .params
        .iter()
        .map(|p| (p.id, (p.min, p.max)))
        .collect();
    let mut away = Vec::with_capacity(ids.len().saturating_mul(2));
    let mut back = Vec::with_capacity(ids.len());
    for id in ids {
        let Some(&(min, max)) = ranges.get(&id) else {
            continue;
        };
        let Some(v) = live.inst.param_value(id).filter(|v| v.is_finite()) else {
            continue;
        };
        let step = (max - min) * 1e-3;
        let other = if v + step <= max { v + step } else { v - step };
        away.push((id, other));
        back.push((id, v));
    }
    if away.is_empty() {
        return;
    }
    away.extend(back);
    crate::plugin_trace!(
        "host",
        "slot={} write cause=refresh params={}",
        id.0,
        trace::values(&away)
    );
    let _ = live.inst.set_params(&away);
}

/// Whether a plug-in reporting `held` holds `v`: equal to single
/// precision, as most plug-ins keep their values.
pub(crate) fn holds(held: f64, v: f64) -> bool {
    (held - v).abs() <= 1e-6 * v.abs().max(1.0)
}

/// A live instance and its main-thread ends.
pub(crate) struct Live {
    pub(crate) inst: Box<dyn PluginInstance>,
    params: ParamSender,
    gestures: GestureReceiver,
    /// The processor is out (on the shelf or in the engine).
    active: bool,
    /// Address of the processor that is out, to recognise it when the
    /// engine gives it back.
    processor: Option<usize>,
    /// The state blob last loaded into it.
    applied_state: Option<StateBlobId>,
    /// Its bytes: a blob whose ID is unchanged but whose bytes differ (a
    /// hash collision from a hostile file) is loaded again, not skipped.
    applied_bytes: Option<Arc<[u8]>>,
    /// The state blob it last refused to load (a newer build's, or one
    /// an updated plug-in cannot read), until a state loads or is adopted.
    refused: Option<StateBlobId>,
    /// Its bytes, as `applied_bytes`: the same state is not tried again.
    refused_bytes: Option<Arc<[u8]>>,
    /// While set and the document still stores `refused`, a capture keeps
    /// that blob rather than storing what the instance plays (its
    /// defaults or an older state) over it. Parameter edits stay in the
    /// overlay, over that blob, so a version that reads it gets both.
    /// Cleared by the instance's own change (a preset it loads), which an
    /// overlay cannot hold, and by a state that loads.
    pub(crate) keep_refused: bool,
    /// Overlay values of the document over the state it refused on an undo
    /// or a redo: they belong to that state, so they do not go over the
    /// sound it plays on with. One counts while the document says it, and
    /// until the parameter is set to it (`own_the_value`).
    withheld: BTreeMap<ParamId, f64>,
    /// Parameter values before the overlay (to restore when an overlay
    /// entry goes away, e.g. on undo).
    pub(crate) base: BTreeMap<ParamId, f64>,
    /// The values it was loaded with when it had no state: restored when an
    /// undo goes back past its first capture (Plan Ruling 15).
    defaults: Option<BTreeMap<ParamId, f64>>,
    /// Overlay values the plugin holds (sent by the host, or set by a
    /// gesture).
    pub(crate) sent: BTreeMap<ParamId, f64>,
    /// Values the document has not caught up with (Plan Ruling 16: never
    /// echoed over).
    pub(crate) pending: BTreeMap<ParamId, Pending>,
    /// Values of the gesture in progress.
    gesture: Vec<(ParamId, f64)>,
    /// Parameters whose gesture is open.
    pub(crate) open: BTreeSet<ParamId>,
    /// When the plugin last reported a parameter event.
    last_event: Option<Instant>,
    /// The plug-in said its values changed outside a gesture: they are
    /// read once no gesture of it is open.
    pub(crate) own_pending: bool,
    /// It said that something changed ([`IdleReport::state_dirty`]) since
    /// its state was last stored in the document or loaded from it.
    unstored: bool,
    /// The values (as [`Live::base`]) it had with an older state: of the
    /// version undo of the open group goes back to, when a capture went
    /// into a later version only.
    before_group: Option<(Option<StateBlobId>, BTreeMap<ParamId, f64>)>,
    /// When it last changed its own values, until the change is reported
    /// ([`IdleReport::own_changes`], after the quiet time).
    pub(crate) own_at: Option<Instant>,
}

/// A removed instance whose processor is still out.
struct Retired {
    plugin: PluginRef,
    instrument: bool,
    live: Box<Live>,
}

pub(crate) enum State {
    /// Waiting for the loader or for the main-thread step.
    Loading(u64),
    /// Running.
    Live(Box<Live>),
    /// Could not load (or is disabled), with why.
    Failed(String),
}

pub(crate) struct Slot {
    pub(crate) want: Want,
    pub(crate) state: State,
}

/// The sound a plug-in plays before a state is loaded into it: the way back
/// when it refuses that state.
pub(crate) struct Held {
    /// Its state (never empty).
    pub(crate) bytes: Arc<[u8]>,
    /// The values that state does not hold yet.
    unsaved: Vec<(ParamId, f64)>,
    /// Every value it plays: the last resort, when no instance takes
    /// `bytes`.
    values: Vec<(ParamId, f64)>,
}

impl Held {
    /// Loads it back into `l`; false when the plug-in refuses it.
    pub(crate) fn put_back(&self, l: &mut Live) -> bool {
        if l.inst.load_state(&self.bytes).is_err() {
            return false;
        }
        for (p, v) in &self.unsaved {
            if !push(l, *p, *v) && l.sent.remove(p).is_none() {
                // Sent again by the next `apply_want`, as below.
                l.sent.insert(*p, *v);
            }
        }
        true
    }
}

/// What loading a state did ([`swap_state`]).
pub(crate) enum Swap {
    /// The plug-in took it.
    Loaded,
    /// Refused, and why: the old sound is back.
    Kept(String),
    /// Refused, and so was the old sound: the instance is of no more use.
    Lost(String),
}

/// The sound a fresh instance gets after the last one refused to take it
/// back.
pub(crate) struct Comeback {
    /// The song's state then: with any other the song's counts.
    pub(crate) song: Option<StateBlobId>,
    pub(crate) held: Held,
}

/// The document's state a running plug-in refused ([`apply_want`]).
struct Refusal {
    why: String,
    /// Set when it did not take its old state back either: the instance is
    /// to be taken down for a fresh one.
    comeback: Option<Comeback>,
}

/// An engine load `service` ran that the engine refused (an error, or a
/// graph it could not plan), and what it was given.
struct Refused {
    doc: Document,
    seq: SeqId,
    block: u32,
}

/// Every automated plug-in parameter of a document, by slot.
type Automated = Arc<BTreeSet<(PluginInstanceId, ParamId)>>;

/// A job for the loader thread.
type Job = (PluginInstanceId, u64, crate::instance::PrepareJob);
type Done = (PluginInstanceId, u64, Result<Prepared, HostError>);

/// The plugin host. Create it on the main thread; drop the engine before
/// it (processors in the engine come back through it).
///
/// What the app must do around it:
/// - Call [`PluginHost::sync`] after every committed edit, and load the
///   engine itself only when it returns true; otherwise
///   [`PluginHost::service`] loads it once the loads are done.
/// - Call [`PluginHost::reconfigure`] when the device's sample rate
///   changes: `service` follows only a grown block size, and the shelf
///   does not check the rate processors were activated at.
/// - Call [`PluginHost::capture`] before committing the removal of a
///   plugin whose state must survive (an undo of the removal restores the
///   captured state; `sync` cannot capture, it has no `History`).
/// - After [`PluginHost::commit_gestures`], call `sync` before an undo,
///   so the host knows the document has the gesture's values and sends the
///   undone ones.
/// - When [`PluginHost::unloads_due`] (a plugin was made unavailable while
///   running), call [`PluginHost::unload_unavailable`]; the engine then
///   drops the instances of [`PluginHost::take_evicted`] and loads
///   (`service` does both).
pub struct PluginHost {
    formats: Vec<Box<dyn PluginFormat>>,
    paths: BTreeMap<(Format, String), PathBuf>,
    unavailable: BTreeMap<(Format, String), String>,
    /// Plugins the user turned off ([`PluginHost::set_disabled`]): their
    /// running instances are unloaded, not only their next loads.
    disabled: BTreeSet<(Format, String)>,
    sample_rate: f64,
    max_frames: u32,
    pub(crate) slots: BTreeMap<PluginInstanceId, Slot>,
    /// Instances removed from the document whose processor is still out
    /// (several per id when an id was reused), oldest first.
    retiring: BTreeMap<PluginInstanceId, Vec<Retired>>,
    /// The report of a `service` whose engine load failed, given out by
    /// the next `idle` or `service` (nothing in it is lost, and the next
    /// call hands it out even when the load fails again).
    carry: Option<IdleReport>,
    /// The engine owes a load: set when processors are shelved, when
    /// `sync` defers an edit, when a load fails and when a restart is due;
    /// cleared only by a load in `service` that published a graph (or when
    /// `idle` handed it to its caller with no load in progress).
    owed_load: bool,
    /// The last load `service` ran was refused: it is not run again until
    /// the document, the sequence or the block size changes, a load
    /// finishes or a restart is due.
    refused: Option<Refused>,
    /// Instances whose processor came back while the load was refused:
    /// deactivated, and activated again only when the refusal ends (no
    /// activation churn for an identical load).
    parked: BTreeSet<PluginInstanceId>,
    /// Prepared loads (with their generation) waiting for their
    /// main-thread step.
    finishing: VecDeque<(PluginInstanceId, u64, Prepared)>,
    generation: u64,
    /// Slots kept from loading (safe mode), with the reason they show.
    held: BTreeMap<PluginInstanceId, String>,
    /// Instances [`PluginHost::unload_unavailable`] unloaded: the engine
    /// keeps a running instance of a slot it still has, so it must be told
    /// to drop them ([`PluginHost::take_evicted`]; `service` does).
    /// So are those taken down ([`PluginHost::take_down`]).
    evicted: BTreeSet<PluginInstanceId>,
    /// What the fresh instances of slots taken down load.
    comebacks: BTreeMap<PluginInstanceId, Comeback>,
    /// Gestures closed by [`PluginHost::end_gestures`], reported by the
    /// next `idle` or `service`.
    ended: Vec<Gesture>,
    /// Every parameter event read since the last report, in the order
    /// read (with the ends the host made itself), reported by the next
    /// `idle` or `service` as `param_events`.
    raw: Vec<(PluginInstanceId, ParamEvent)>,
    /// States `sync` found refused since the last report, reported by the
    /// next `idle` or `service` as `rejected_state`.
    refusals: Vec<(PluginInstanceId, String)>,
    gesture_timeout: Duration,
    own_change_quiet: Duration,
    /// The document's automated plug-in parameters, with the sequences
    /// they were read from: `sync` (60 Hz from `service`) scans the events
    /// again only when the sequences changed.
    automated: Option<(ArcMap<SeqId, Sequence>, Automated)>,
    shelf: Shelf,
    back_tx: Sender<Returned>,
    back_rx: Receiver<Returned>,
    jobs: Option<Sender<Job>>,
    done: Receiver<Done>,
    loader: Option<JoinHandle<()>>,
    /// Instances activated from now on are asked to render offline (a
    /// bounce's copies, plan 5f-2 Ruling 7).
    offline: bool,
    /// What each instance answered when asked to render offline; an entry
    /// goes when its slot is dropped.
    offline_states: BTreeMap<PluginInstanceId, OfflineRender>,
    /// The loops of every looper slot the document has had: a slot keeps
    /// its ID when it is moved, and when its removal is undone.
    loopers: BTreeMap<PluginInstanceId, Arc<LoopStore>>,
}

impl std::fmt::Debug for PluginHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginHost")
            .field("slots", &self.slots.len())
            .finish_non_exhaustive()
    }
}

impl PluginHost {
    /// A host with the CLAP, VST3 and built-in formats, activating plugins at `sample_rate`
    /// for blocks of up to `max_frames`; starts the loader thread.
    pub fn new(sample_rate: f64, max_frames: u32) -> Result<PluginHost, HostError> {
        let (jobs, job_rx) = channel::<Job>();
        let (done_tx, done) = channel::<Done>();
        let loader = std::thread::Builder::new()
            .name("vizdaw-plugin-loader".into())
            .spawn(move || {
                while let Ok((id, generation, job)) = job_rx.recv() {
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job))
                        .unwrap_or_else(|_| {
                            Err(HostError::LoadFailed("the loader panicked".into()))
                        });
                    if done_tx.send((id, generation, r)).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| HostError::LoadFailed(format!("cannot start the loader: {e}")))?;
        let (back_tx, back_rx) = channel();
        Ok(PluginHost {
            formats: vec![
                Box::new(ClapFormat::new()),
                Box::new(Vst3Format::new()),
                Box::new(crate::builtin::BuiltinFormat),
            ],
            paths: BTreeMap::new(),
            unavailable: BTreeMap::new(),
            disabled: BTreeSet::new(),
            sample_rate,
            max_frames: max_frames.max(1),
            slots: BTreeMap::new(),
            retiring: BTreeMap::new(),
            carry: None,
            owed_load: false,
            refused: None,
            parked: BTreeSet::new(),
            finishing: VecDeque::new(),
            generation: 0,
            held: BTreeMap::new(),
            evicted: BTreeSet::new(),
            comebacks: BTreeMap::new(),
            ended: Vec::new(),
            raw: Vec::new(),
            refusals: Vec::new(),
            gesture_timeout: GESTURE_TIMEOUT,
            own_change_quiet: OWN_CHANGE_QUIET,
            automated: None,
            shelf: Shelf::new(),
            back_tx,
            back_rx,
            jobs: Some(jobs),
            done,
            loader: Some(loader),
            offline: false,
            offline_states: BTreeMap::new(),
            loopers: BTreeMap::new(),
        })
    }

    /// Instances activated from now on are asked to render offline (Ruling 7).
    pub fn set_offline_render(&mut self, on: bool) {
        self.offline = on;
    }

    /// What instance `id` answered when asked to render offline; `None` when
    /// it was never asked (a live host, or not activated yet).
    pub fn offline_state(&self, id: PluginInstanceId) -> Option<OfflineRender> {
        self.offline_states.get(&id).copied()
    }

    /// Adds a format (AU on macOS).
    pub fn add_format(&mut self, f: Box<dyn PluginFormat>) {
        self.formats.push(f);
    }

    /// Says where plugin `id` of `format` lives (the catalog does this).
    pub fn register_path(&mut self, format: Format, id: &str, path: PathBuf) {
        self.paths.insert((format, id.to_string()), path);
    }

    /// Where plugin `id` of `format` lives: the path
    /// [`PluginHost::register_path`] last stored.
    pub fn path_of(&self, format: Format, id: &str) -> Option<&Path> {
        self.paths
            .get(&(format, id.to_string()))
            .map(PathBuf::as_path)
    }

    /// Marks a plugin as unavailable (disabled, blocklisted or missing);
    /// its slots become placeholders showing `why` (spec §9) when they
    /// next load: running instances keep running, unless the user turned
    /// the plugin off ([`PluginHost::set_disabled`]). `None` makes it
    /// available again (its slots load at the next `sync`).
    pub fn set_unavailable(&mut self, format: Format, id: &str, why: Option<String>) {
        let key = (format, id.to_string());
        match why {
            Some(w) => {
                self.unavailable.insert(key, w);
            }
            None => {
                self.unavailable.remove(&key);
                for s in self.slots.values_mut() {
                    if s.want.plugin.format == format
                        && s.want.plugin.id == id
                        && matches!(s.state, State::Failed(_))
                    {
                        // `sync` loads it again.
                        s.state = State::Failed(String::new());
                    }
                }
            }
        }
    }

    /// Records whether the user turned a plugin off (the Plugin Manager's
    /// preference, spec §9). Together with [`PluginHost::set_unavailable`]
    /// this makes its running instances due for
    /// [`PluginHost::unload_unavailable`]; a plugin unavailable for another
    /// reason (blocklisted by a rescan, missing) keeps its running
    /// instances until they next load.
    pub fn set_disabled(&mut self, format: Format, id: &str, disabled: bool) {
        let key = (format, id.to_string());
        if disabled {
            self.disabled.insert(key);
        } else {
            self.disabled.remove(&key);
        }
    }

    /// The engine's insert factory (install it with
    /// `Engine::set_insert_factory`).
    pub fn factory(&self) -> ShelfFactory {
        self.shelf.factory()
    }

    /// Rate and block size instances are activated for.
    pub fn config(&self) -> (f64, u32) {
        (self.sample_rate, self.max_frames)
    }

    /// Loads still in progress.
    pub fn pending(&self) -> usize {
        self.slots
            .values()
            .filter(|s| matches!(s.state, State::Loading(_)))
            .count()
    }

    /// Live instances (loaded, not failed).
    pub fn live_count(&self) -> usize {
        self.slots
            .values()
            .filter(|s| matches!(s.state, State::Live(_)))
            .count()
    }

    /// Removed instances whose processor the engine has not given back.
    pub fn retiring(&self) -> usize {
        self.retiring.values().map(Vec::len).sum()
    }

    /// The loops of looper slot `id`: there from the first [`PluginHost::sync`]
    /// with it in the document, whether or not its effect runs, and the same ones
    /// after it was moved, or removed and brought back.
    pub fn looper(&self, id: PluginInstanceId) -> Option<Arc<LoopStore>> {
        self.loopers.get(&id).cloned()
    }

    /// Another song had the audio engine: the loops are stopped now that this
    /// one gets it back ([`LoopStore::rest`]).
    pub fn rest_loopers(&self) {
        for store in self.loopers.values() {
            store.rest();
        }
    }

    /// Instance `id`, if loaded (for its editor and parameter list).
    pub fn instance(&mut self, id: PluginInstanceId) -> Option<&mut dyn PluginInstance> {
        match self.slots.get_mut(&id).map(|s| &mut s.state) {
            Some(State::Live(l)) => Some(l.inst.as_mut()),
            _ => None,
        }
    }

    /// Every parameter of running instance `id` with its value: the one on
    /// its way to the processor when no block has carried it yet (the next
    /// block, or no audio at all), else what the instance reports, else its
    /// default. `None` while it is not running.
    pub fn param_values(&mut self, id: PluginInstanceId) -> Option<Vec<(crate::ParamInfo, f64)>> {
        let l = self.live_mut(id)?;
        let coming = on_the_way(l);
        let infos = l.inst.info().params.clone();
        Some(
            infos
                .into_iter()
                .map(|i| {
                    let v = coming
                        .get(&i.id)
                        .copied()
                        .or_else(|| l.inst.param_value(i.id))
                        .unwrap_or(i.default);
                    (i, v)
                })
                .collect(),
        )
    }

    /// Running instance `id`'s own presets, the current one matched against
    /// the values [`PluginHost::param_values`] gives.
    pub fn presets(&mut self, id: PluginInstanceId) -> Option<crate::Presets> {
        let l = self.live_mut(id)?;
        let coming: Vec<(ParamId, f64)> = on_the_way(l).into_iter().collect();
        Some(l.inst.presets_with(&coming))
    }

    pub(crate) fn live_mut(&mut self, id: PluginInstanceId) -> Option<&mut Live> {
        match self.slots.get_mut(&id).map(|s| &mut s.state) {
            Some(State::Live(l)) => Some(l),
            _ => None,
        }
    }

    /// The state bytes last loaded into running instance `id`, as the
    /// host holds them (a sync that finds equal bytes in another copy
    /// keeps that copy, so the next sync compares pointers).
    pub fn applied_state_bytes(&self, id: PluginInstanceId) -> Option<Arc<[u8]>> {
        match &self.slots.get(&id)?.state {
            State::Live(l) => l.applied_bytes.clone(),
            _ => None,
        }
    }

    /// Why slot `id` has no instance, if it has none.
    pub fn failure(&self, id: PluginInstanceId) -> Option<&str> {
        match self.slots.get(&id).map(|s| &s.state) {
            Some(State::Failed(w)) => Some(w),
            _ => None,
        }
    }

    /// Where slot `id` stands, if the document has it.
    pub fn state(&self, id: PluginInstanceId) -> Option<SlotState> {
        Some(match &self.slots.get(&id)?.state {
            State::Loading(_) => SlotState::Loading,
            State::Live(_) => SlotState::Live,
            State::Failed(w) if w.is_empty() => SlotState::Loading,
            State::Failed(w) => SlotState::Failed(w.clone()),
        })
    }

    /// The plugins loading now (the crash marker names them, spec §10).
    pub fn loading(&self) -> Vec<(PluginInstanceId, PluginRef)> {
        self.slots
            .iter()
            .filter(|(_, s)| matches!(s.state, State::Loading(_)))
            .map(|(id, s)| (*id, s.want.plugin.clone()))
            .collect()
    }

    /// The plugins a [`sync`](Self::sync) of `doc` would start loading
    /// now: slots it gains (or whose plugin changed), and slots waiting
    /// to load again, minus held and unavailable ones. The crash marker
    /// names them before the sync runs any plugin code (spec §10).
    pub fn loads_needed(&self, doc: &Document) -> Vec<PluginRef> {
        let mut wanted: Vec<(PluginInstanceId, &PluginSlot, bool)> = Vec::new();
        for d in doc.instruments().values() {
            if let DestKind::PluginInstrument { slot } = &d.kind {
                wanted.push((slot.id, slot, true));
            }
        }
        for (_, slot) in doc.mixer().slots() {
            wanted.push((slot.id, slot, false));
        }
        wanted
            .into_iter()
            .filter(|(id, slot, instrument)| {
                let p = &slot.plugin;
                let key = (p.format, p.id.clone());
                if self.held.contains_key(id)
                    || self.unavailable.contains_key(&key)
                    || !self.formats.iter().any(|f| f.format() == p.format)
                {
                    return false;
                }
                match self.slots.get(id) {
                    None => true,
                    Some(s) => {
                        let same = s.want.plugin.format == p.format
                            && s.want.plugin.id == p.id
                            && s.want.instrument == *instrument;
                        !same || matches!(&s.state, State::Failed(w) if w.is_empty())
                    }
                }
            })
            .map(|(_, slot, _)| slot.plugin.clone())
            .collect()
    }

    /// Keeps slot `id` from loading (safe mode, spec §10): until released
    /// it plays as a placeholder showing `why`. `None` releases it; it
    /// loads at the next `sync`. A slot already running is not stopped.
    pub fn hold(&mut self, id: PluginInstanceId, why: Option<String>) {
        match why {
            Some(w) => {
                self.held.insert(id, w);
            }
            None => {
                if self.held.remove(&id).is_some() {
                    if let Some(s) = self.slots.get_mut(&id) {
                        if matches!(s.state, State::Failed(_)) {
                            s.state = State::Failed(String::new());
                        }
                    }
                }
            }
        }
    }

    /// The slots kept from loading.
    pub fn held(&self) -> Vec<PluginInstanceId> {
        self.held.keys().copied().collect()
    }

    /// How long an open gesture may go without an event before it is
    /// closed ([`GESTURE_TIMEOUT`] by default).
    pub fn set_gesture_timeout(&mut self, timeout: Duration) {
        self.gesture_timeout = timeout;
    }

    /// How long a plug-in must be quiet after changing its own values
    /// before the change is reported ([`OWN_CHANGE_QUIET`] by default).
    pub fn set_own_change_quiet(&mut self, quiet: Duration) {
        self.own_change_quiet = quiet;
    }

    /// Takes running instance `id`'s own change (a preset it loaded, a
    /// reported [`IdleReport::own_changes`]) into the document. Its values
    /// are read first, as on its notice. With `undo`, one undo step
    /// [`OWN_CHANGE_LABEL`]: `SetPluginState` with its state, plus
    /// `SetPluginParams` with the static values of its automated
    /// parameters and those in `riding`, and of values it does not hold
    /// yet (the overlay a capture keeps, see [`PluginHost::capture_with`]).
    /// Without `undo`, a capture, as a save does (no step). Either way the
    /// host then counts the new state as loaded and the kept values as
    /// sent: the next `sync` loads and sends nothing.
    ///
    /// Returns whether the document changed (with `undo`, no step is made
    /// when it would not). A command the document refuses (empty or
    /// too large state) is `HostError::StateRejected`, with the
    /// transaction aborted and the document unchanged.
    pub fn adopt_own_change(
        &mut self,
        history: &mut History,
        id: PluginInstanceId,
        riding: &BTreeSet<ParamId>,
        undo: bool,
    ) -> Result<bool, HostError> {
        let automated = automated_with(history.doc(), id, riding);
        let Some(Slot { want, state }) = self.slots.get_mut(&id) else {
            return Err(HostError::NotFound(format!("instance {id} is not loaded")));
        };
        let State::Live(live) = state else {
            return Err(HostError::NotFound(format!("instance {id} is not loaded")));
        };
        note_own_values(id, live, &want.params, &automated);
        // Its own change is the user's: a refused state gives way to it.
        live.keep_refused = false;
        // Adopted now: nothing left to report.
        live.own_pending = false;
        live.own_at = None;
        if !undo {
            let before = slot_settings(history.doc(), id);
            self.capture_kept(history, id, &automated)?;
            let changed = slot_settings(history.doc(), id) != before;
            crate::plugin_trace!(
                "host",
                "slot={} own-change adopted undo=false changed={changed}",
                id.0
            );
            return Ok(changed);
        }
        let overlay = overlay_of(history.doc(), id);
        let keep = keep_for(live, overlay.as_ref(), &automated);
        let bytes = live.inst.save_state()?;
        let changed = settings_step(history, id, &Arc::from(bytes), &keep, OWN_CHANGE_LABEL)
            .map_err(|e| {
                crate::plugin_trace!("host", "slot={} own-change refused: {e}", id.0);
                HostError::StateRejected(e.to_string())
            })?;
        let Some(blob) = history.doc().plugin_slot(id).and_then(|s| s.state) else {
            return Err(HostError::StateRejected("no state stored".into()));
        };
        crate::plugin_trace!(
            "host",
            "slot={} own-change adopted undo=true changed={changed} bytes={} keep={}",
            id.0,
            history.doc().state_arc(blob).map_or(0, |b| b.len()),
            map_values(&keep)
        );
        adopt_blob(live, want, history, blob, keep);
        Ok(changed)
    }

    /// The running instances whose own change (a preset they loaded) was
    /// read and is still in its quiet time, with no gesture of theirs
    /// open: what [`IdleReport::own_changes`] will report once they have
    /// been quiet. A save adopts them first, as their undo step, so the
    /// saved song and the undo history agree.
    pub fn pending_own_changes(&self) -> Vec<PluginInstanceId> {
        self.slots
            .iter()
            .filter(|(_, s)| {
                matches!(&s.state, State::Live(l) if l.own_at.is_some() && l.open.is_empty())
            })
            .map(|(id, _)| *id)
            .collect()
    }

    /// Closes instance `id`'s open gesture (its editor window closed): what
    /// it changed so far is reported by the next `idle` or `service`.
    pub fn end_gestures(&mut self, id: PluginInstanceId) {
        let Some(Slot { want, state }) = self.slots.get_mut(&id) else {
            return;
        };
        let State::Live(live) = state else {
            return;
        };
        collect_gestures(id, live, &want.params, &mut self.ended, &mut self.raw);
        end_open(id, live, &mut self.raw);
        live.open.clear();
        flush_gesture(id, live, &mut self.ended);
    }

    /// Sets a parameter now (a mixer control): sent to the running plugin;
    /// the app also records it in the overlay with `SetPluginParams`. Until
    /// the document has that value (or a newer edit of the parameter),
    /// `sync` leaves the plugin's value alone.
    pub fn set_param(&mut self, id: PluginInstanceId, param: ParamId, value: f64) {
        let Some(Slot { want, state }) = self.slots.get_mut(&id) else {
            return;
        };
        if let State::Live(l) = state {
            crate::plugin_trace!(
                "host",
                "slot={} write cause=mixer params={}",
                id.0,
                trace::values(&[(param, value)])
            );
            own_the_value(l, param, value);
            if push(l, param, value) {
                l.sent.insert(param, value);
                l.pending.insert(
                    param,
                    Pending {
                        value,
                        doc: want.params.get(&param).copied(),
                    },
                );
            }
        }
    }

    /// The values running instance `id` was sent that the document does
    /// not have yet ([`PluginHost::set_param`], its own window), by
    /// parameter: what it holds once its processor has run. A bounce's
    /// copies take them as the live state (plan 5f-2 Ruling 6). Read it
    /// before a capture, which counts them as saved.
    pub fn uncommitted(&self, id: PluginInstanceId) -> Vec<(ParamId, f64)> {
        match self.slots.get(&id).map(|s| &s.state) {
            Some(State::Live(l)) => l.pending.iter().map(|(p, v)| (*p, v.value)).collect(),
            _ => Vec::new(),
        }
    }

    /// Puts parameter `param` of running instance `id` back to what the
    /// document says: its overlay value, else its value before the
    /// overlay. A value the document never caught up with (one sent by
    /// [`PluginHost::set_param`] or by the plugin's own window) is dropped
    /// (plan 5e-1 Ruling 15: a ride written as automation leaves the static
    /// value as it was). What does not fit the queue is sent again by the
    /// next `sync` (`apply_want` sends what the document says once nothing
    /// is pending).
    pub fn reset_param(&mut self, id: PluginInstanceId, param: ParamId) {
        let Some(Slot { want, state }) = self.slots.get_mut(&id) else {
            return;
        };
        let State::Live(l) = state else {
            return;
        };
        let overlay = overlay_value(l, &want.params, param);
        let Some(v) = overlay.or_else(|| l.base.get(&param).copied()) else {
            return;
        };
        l.pending.remove(&param);
        crate::plugin_trace!(
            "host",
            "slot={} write cause={} params={}",
            id.0,
            if overlay.is_some() {
                "overlay"
            } else {
                "overlay-removed"
            },
            trace::values(&[(param, v)])
        );
        if push(l, param, v) {
            match overlay {
                Some(v) => {
                    l.sent.insert(param, v);
                }
                None => {
                    l.sent.remove(&param);
                }
            }
        }
    }

    /// Call after every committed edit (and on open): starts loading the
    /// slots `doc` gained, drops the ones it lost, and sends overlay and
    /// state changes to running instances. Returns true when no load is in
    /// progress, i.e. the engine may load `doc` now.
    pub fn sync(&mut self, doc: &Document) -> bool {
        let automated = self.automated_of(doc);
        let mut wanted: BTreeMap<PluginInstanceId, Want> = BTreeMap::new();
        for d in doc.instruments().values() {
            if let DestKind::PluginInstrument { slot } = &d.kind {
                wanted.insert(slot.id, Want::of(doc, slot, true, &automated));
            }
        }
        for (_, slot) in doc.mixer().slots() {
            wanted.insert(slot.id, Want::of(doc, slot, false, &automated));
        }
        // Slots that went, or now hold another plugin.
        let gone: Vec<PluginInstanceId> = self
            .slots
            .iter()
            .filter(|(id, s)| {
                wanted.get(id).is_none_or(|w| {
                    w.plugin.format != s.want.plugin.format
                        || w.plugin.id != s.want.plugin.id
                        || w.instrument != s.want.instrument
                })
            })
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            self.remove(id);
        }
        let mut refused: Vec<(PluginInstanceId, Refusal)> = Vec::new();
        for (id, want) in wanted {
            if !want.instrument && is_looper(&want.plugin) {
                self.loopers.entry(id).or_default();
            }
            let key = (want.plugin.format, want.plugin.id.clone());
            let unavailable = self.unavailable.get(&key).cloned();
            match self.slots.get_mut(&id) {
                Some(s) => {
                    s.want = want;
                    match &mut s.state {
                        State::Live(l) => {
                            refused.extend(apply_want(id, l, &s.want).map(|r| (id, r)));
                        }
                        State::Failed(w) if w.is_empty() => {
                            self.start_load(id);
                        }
                        _ => {}
                    }
                }
                None => {
                    // Back before the engine gave the processor of the
                    // removed instance back (an undo): the engine still
                    // plays it, so keep using it.
                    if let Some(mut live) = self.revive(id, &want) {
                        refused.extend(apply_want(id, &mut live, &want).map(|r| (id, r)));
                        self.slots.insert(
                            id,
                            Slot {
                                want,
                                state: State::Live(live),
                            },
                        );
                        continue;
                    }
                    self.slots.insert(
                        id,
                        Slot {
                            want,
                            state: State::Failed(String::new()),
                        },
                    );
                    match self.held.get(&id).cloned().or(unavailable) {
                        Some(why) => self.fail(id, why),
                        None => self.start_load(id),
                    }
                }
            }
        }
        for (id, r) in refused {
            self.refusals.push((id, r.why));
            if let Some(comeback) = r.comeback {
                self.take_down(id, comeback);
                self.start_load(id);
            }
        }
        let ready = self.pending() == 0;
        if !ready {
            // The caller defers its engine load; `service` runs it once
            // the loads are done, whether they succeed or fail.
            self.owed_load = true;
        }
        ready
    }

    /// The document's automated plug-in parameters (every slot): scanned
    /// again only when its sequences changed since the last call.
    fn automated_of(&mut self, doc: &Document) -> Automated {
        if let Some((seqs, all)) = &self.automated {
            if seqs.ptr_eq(doc.sequences()) {
                return all.clone();
            }
        }
        let all = Arc::new(automated_and(doc, &BTreeSet::new()));
        self.automated = Some((doc.sequences().clone(), all.clone()));
        all
    }

    fn fail(&mut self, id: PluginInstanceId, why: String) {
        self.shelf.set_reason(id, why.clone());
        if let Some(s) = self.slots.get_mut(&id) {
            if let State::Live(l) = &s.state {
                end_open(id, l, &mut self.raw);
            }
            s.state = State::Failed(why);
        }
    }

    fn start_load(&mut self, id: PluginInstanceId) {
        let Some(want) = self.slots.get(&id).map(|s| s.want.clone()) else {
            return;
        };
        if let Some(why) = self.held.get(&id).cloned() {
            self.fail(id, why);
            return;
        }
        if let Some(why) = self
            .unavailable
            .get(&(want.plugin.format, want.plugin.id.clone()))
            .cloned()
        {
            self.fail(id, why);
            return;
        }
        let req = self.request(&want.plugin);
        let Some(format) = self
            .formats
            .iter()
            .find(|f| f.format() == want.plugin.format)
        else {
            self.fail(
                id,
                format!("{:?} plugins are not supported here", want.plugin.format),
            );
            return;
        };
        let job = format.prepare(&req);
        self.generation += 1;
        let generation = self.generation;
        self.shelf
            .set_reason(id, format!("{} is loading", want.plugin.name));
        if let Some(s) = self.slots.get_mut(&id) {
            s.state = State::Loading(generation);
        }
        let sent = self
            .jobs
            .as_ref()
            .is_some_and(|j| j.send((id, generation, job)).is_ok());
        if !sent {
            self.fail(id, "the plugin loader stopped".into());
        }
    }

    fn request(&self, plugin: &PluginRef) -> LoadRequest {
        LoadRequest {
            plugin: plugin.clone(),
            path: self.paths.get(&(plugin.format, plugin.id.clone())).cloned(),
            sample_rate: self.sample_rate,
            max_frames: self.max_frames,
        }
    }

    /// Drops slot `id`: an instance whose processor is out waits in
    /// `retiring` for it.
    fn remove(&mut self, id: PluginInstanceId) {
        self.shelf.clear_reason(id);
        self.parked.remove(&id);
        self.offline_states.remove(&id);
        self.comebacks.remove(&id);
        let Some(Slot { want, state }) = self.slots.remove(&id) else {
            return;
        };
        if let State::Live(mut l) = state {
            end_open(id, &l, &mut self.raw);
            // The editor goes before the instance does (moved to `retiring`
            // it could no longer be reached): the app frees the parent view
            // once the slot is gone, and a plugin GUI must not outlive it.
            if let Some(e) = l.inst.editor() {
                e.close();
            }
            let shelved = self.shelf.take_unwanted(|k| k != id);
            let mut back = false;
            for p in shelved.into_iter().filter_map(Ready::into_processor) {
                back = true;
                l.inst.deactivate(p);
                l.active = false;
                l.processor = None;
            }
            if l.active && !back {
                self.retiring.entry(id).or_default().push(Retired {
                    plugin: want.plugin,
                    instrument: want.instrument,
                    live: l,
                });
            }
        }
    }

    /// Takes the instance of slot `id` down, as an unloaded one goes; the
    /// next `sync` loads a fresh one, which gets `comeback`.
    pub(crate) fn take_down(&mut self, id: PluginInstanceId, comeback: Comeback) {
        let Some(want) = self.slots.get(&id).map(|s| s.want.clone()) else {
            return;
        };
        crate::plugin_trace!("host", "slot={} restart reason=refused-state", id.0);
        self.remove(id);
        self.slots.insert(
            id,
            Slot {
                want,
                state: State::Failed(String::new()),
            },
        );
        self.shelf.set_reason(id, "restarting");
        self.comebacks.insert(id, comeback);
        // The engine still plays the old one.
        self.evicted.insert(id);
        self.owed_load = true;
    }

    /// Takes back a removed instance of `want`'s plugin whose processor is
    /// still out, if there is one.
    fn revive(&mut self, id: PluginInstanceId, want: &Want) -> Option<Box<Live>> {
        let list = self.retiring.get_mut(&id)?;
        let i = list.iter().rposition(|r| {
            r.plugin.format == want.plugin.format
                && r.plugin.id == want.plugin.id
                && r.instrument == want.instrument
        })?;
        let r = (i < list.len()).then(|| list.remove(i));
        if list.is_empty() {
            self.retiring.remove(&id);
        }
        // Shown only if the engine already dropped it: then it comes back,
        // is activated again and shelved.
        self.shelf.set_reason(id, "restarting");
        r.map(|r| r.live)
    }

    /// Takes the removed instance that owns `processor` (or, failing a
    /// match, the oldest one of `id` unless the live slot owns it).
    fn take_retired(&mut self, id: PluginInstanceId, processor: usize) -> Option<Retired> {
        let live_owns = matches!(
            self.slots.get(&id).map(|s| &s.state),
            Some(State::Live(l)) if l.processor == Some(processor)
        );
        let list = self.retiring.get_mut(&id)?;
        let i = list
            .iter()
            .position(|r| r.live.processor == Some(processor))
            .or((!live_owns).then_some(0))?;
        let r = (i < list.len()).then(|| list.remove(i));
        if list.is_empty() {
            self.retiring.remove(&id);
        }
        r
    }

    /// Main-thread servicing (`host_idle`, 60 Hz; spec §5): finishes one
    /// load, deactivates processors the engine gave back, runs plugin
    /// callbacks, and collects restarts and gestures. Use it without an
    /// engine (or with one the caller loads itself); with an engine,
    /// [`PluginHost::service`] calls it. `reload` in its report hands the
    /// owed engine load to the caller: once no load is in progress it is
    /// reported once and then forgotten.
    pub fn idle(&mut self) -> IdleReport {
        let mut r = self.tick();
        r.reload = self.owed_load;
        if self.pending() == 0 && self.finishing.is_empty() {
            self.owed_load = false;
        }
        r
    }

    /// [`PluginHost::idle`]'s work, leaving the owed load to the caller.
    fn tick(&mut self) -> IdleReport {
        let mut r = self.carry.take().unwrap_or_default();
        r.gestures.append(&mut self.ended);
        while let Ok((id, generation, result)) = self.done.try_recv() {
            if !self.is_loading(id, generation) {
                continue;
            }
            match result {
                Ok(p) => self.finishing.push_back((id, generation, p)),
                Err(e) => {
                    let why = format!("failed: {e}");
                    r.failed.push((id, why.clone()));
                    self.fail(id, why);
                    // Its placeholder now shows why; an edit may have
                    // waited for it.
                    self.owed_load = true;
                }
            }
        }
        // Quick loads together, a slow one alone: the caller's window draws
        // between two calls. A prepared load whose slot was removed or
        // started loading again since is dropped.
        let started = Instant::now();
        while let Some((id, generation, prepared)) = self.finishing.pop_front() {
            if !self.is_loading(id, generation) {
                continue;
            }
            // A plug-in's panic costs its own slot, as on the loader thread.
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.finish(id, prepared, &mut r);
            }));
            if done.is_err() {
                let why = "failed: the plug-in panicked".to_string();
                r.failed.push((id, why.clone()));
                self.fail(id, why);
                self.owed_load = true;
            }
            if started.elapsed() >= FINISH_BUDGET {
                break;
            }
        }
        while let Ok(back) = self.back_rx.try_recv() {
            self.returned(back, &mut r);
        }
        let ids: Vec<PluginInstanceId> = self.slots.keys().copied().collect();
        for id in ids {
            self.service_instance(id, &mut r);
        }
        r.param_events.append(&mut self.raw);
        r.rejected_state.append(&mut self.refusals);
        r
    }

    /// Whether slot `id` waits for load `generation`.
    fn is_loading(&self, id: PluginInstanceId, generation: u64) -> bool {
        matches!(
            self.slots.get(&id).map(|s| &s.state),
            Some(State::Loading(g)) if *g == generation
        )
    }

    fn finish(&mut self, id: PluginInstanceId, prepared: Prepared, r: &mut IdleReport) {
        let Some(want) = self.slots.get(&id).map(|s| s.want.clone()) else {
            return;
        };
        let req = self.request(&want.plugin);
        let looper = self.loopers.get(&id).filter(|_| is_looper(&want.plugin));
        let format = self
            .formats
            .iter_mut()
            .find(|f| f.format() == want.plugin.format);
        let made: Result<Box<dyn PluginInstance>, HostError> = match (looper, format) {
            (Some(store), _) => Ok(Box::new(LooperInstance::new(store.clone()))),
            (None, Some(f)) => f.finish(&req, prepared),
            (None, None) => Err(HostError::NotFound(want.plugin.id.clone())),
        };
        let mut inst = match made {
            Ok(i) => i,
            Err(e) => {
                let why = format!("failed: {e}");
                r.failed.push((id, why.clone()));
                self.fail(id, why);
                return;
            }
        };
        inst.set_trace_slot(id.0);
        crate::plugin_trace!(
            "host",
            "slot={} load plugin={} state={} overlay={}",
            id.0,
            want.plugin.id,
            want.state
                .as_ref()
                .map_or_else(|| "none".to_string(), |(_, b)| b.len().to_string()),
            map_values(&want.params)
        );
        let ((params, gestures), _) = param_queues();
        let mut live = Box::new(Live {
            inst,
            params,
            gestures,
            active: false,
            processor: None,
            applied_state: None,
            applied_bytes: None,
            refused: None,
            refused_bytes: None,
            keep_refused: false,
            withheld: BTreeMap::new(),
            base: BTreeMap::new(),
            defaults: None,
            sent: BTreeMap::new(),
            pending: BTreeMap::new(),
            gesture: Vec::new(),
            open: BTreeSet::new(),
            last_event: None,
            own_pending: false,
            own_at: None,
            unstored: false,
            before_group: None,
        });
        let comeback = self
            .comebacks
            .remove(&id)
            .filter(|c| c.song == want.state.as_ref().map(|(sid, _)| *sid));
        // Whether the song itself holds that sound.
        let in_song = comeback.as_ref().is_some_and(|c| {
            want.state
                .as_ref()
                .is_some_and(|(_, b)| b[..] == c.held.bytes[..])
        });
        // State first, then the overlay (spec §4).
        if let Some(c) = comeback.as_ref().filter(|_| !in_song) {
            if let Some((sid, bytes)) = &want.state {
                refuse_state(&mut live, *sid, bytes);
                // As when a refusal leaves it playing (`apply_want`): no
                // stored state holds what it plays, and the document's
                // values go with the refused one.
                live.applied_state = Some(*sid);
                live.applied_bytes = Some(Arc::default());
                live.defaults = Some(current_values(live.inst.as_mut()));
                live.withheld.clone_from(&want.params);
            }
            if !c.held.put_back(&mut live) {
                let _ = live.inst.set_params(&c.held.values);
                let why = "it refused its own settings".to_string();
                r.rejected_state.push((id, why));
            }
        } else if let Some((sid, bytes)) = &want.state {
            match live.inst.load_state(bytes) {
                Ok(()) => {
                    live.applied_state = Some(*sid);
                    live.applied_bytes = Some(bytes.clone());
                }
                Err(e) => {
                    refuse_state(&mut live, *sid, bytes);
                    if let Some(c) = &comeback {
                        let _ = live.inst.set_params(&c.held.values);
                    }
                    r.rejected_state.push((id, e.to_string()));
                }
            }
        }
        live.base = current_values(live.inst.as_mut());
        if live.applied_state.is_none() {
            live.defaults = Some(live.base.clone());
        }
        let params = overlay_to_send(&live, &want.params);
        let overlay: Vec<(ParamId, f64)> = params.iter().map(|(k, v)| (*k, *v)).collect();
        if live.inst.set_params(&overlay).is_ok() {
            live.sent = params;
        }
        match self.activate(id, &mut live, want.instrument) {
            Ok(()) => {
                r.loaded.push(id);
                r.reload = true;
                self.owed_load = true;
                if let Some(s) = self.slots.get_mut(&id) {
                    s.state = State::Live(live);
                }
            }
            Err(e) => {
                let why = format!("failed: {e}");
                r.failed.push((id, why.clone()));
                self.fail(id, why);
            }
        }
    }

    /// Activates `live` and shelves its processor with fresh queues.
    fn activate(
        &mut self,
        id: PluginInstanceId,
        live: &mut Live,
        instrument: bool,
    ) -> Result<(), HostError> {
        // A bounce's copies render offline (plan 5f-2 Ruling 7); the job
        // names those that cannot. The answer is kept only for an instance
        // that activated (`offline_state`: `None` until then).
        let answer = self.offline.then(|| live.inst.set_offline(true));
        let proc = match live.inst.activate(self.sample_rate, self.max_frames) {
            Ok(p) => p,
            Err(e) => {
                self.offline_states.remove(&id);
                return Err(e);
            }
        };
        if let Some(a) = answer {
            self.offline_states.insert(id, a);
        }
        // What the last processor was sent and never got: the plugin does
        // not hold it, so it stays undelivered in the new queue.
        let lost: BTreeSet<ParamId> = live.params.undelivered().into_iter().collect();
        let ((params, gestures), audio) = param_queues();
        live.params = params;
        live.gestures = gestures;
        live.active = true;
        live.processor = Some(address(proc.as_ref()));
        let info = live.inst.info().clone();
        let back = self.back_tx.clone();
        let ready = if instrument {
            Ready::Instrument(PluginSynth::new(
                id,
                proc,
                &info,
                self.max_frames,
                audio,
                back,
            ))
        } else {
            Ready::Effect(PluginEffect::new(
                id,
                proc,
                &info,
                self.max_frames,
                audio,
                back,
            ))
        };
        if let Some(old) = self.shelf.put(id, &info.plugin, self.max_frames, ready) {
            // Unreachable: a slot shelves one processor at a time.
            drop(old);
        }
        // Values the engine never saw must reach the new processor. The
        // bundled Multi-Q is not sent those it already holds (set before
        // activation): an unchanged value turns its pass filters flat
        // (plan 6g Task 5). Every other plug-in gets them all, as before.
        let skip_held = !live.inst.values_to_refresh().is_empty();
        let sent: Vec<(ParamId, f64)> = live
            .sent
            .iter()
            .map(|(k, v)| (*k, *v))
            .filter(|(k, v)| {
                !(skip_held && live.inst.param_value(*k).is_some_and(|h| holds(h, *v)))
            })
            .collect();
        if !sent.is_empty() {
            crate::plugin_trace!(
                "host",
                "slot={} write cause=restart-resend params={}",
                id.0,
                trace::values(&sent)
            );
        }
        for (k, v) in sent {
            if lost.contains(&k) {
                live.params.send(k, v);
            } else {
                live.params.send_held(k, v);
            }
        }
        // A base value queued when an overlay entry went away, which the
        // last processor never got: the plug-in still holds the removed
        // value, so it is sent again (and counted until delivered).
        let back: Vec<(ParamId, f64)> = lost
            .iter()
            .filter(|p| !live.sent.contains_key(p))
            .filter_map(|p| live.base.get(p).map(|v| (*p, *v)))
            .collect();
        if !back.is_empty() {
            crate::plugin_trace!(
                "host",
                "slot={} write cause=restart-lost params={}",
                id.0,
                trace::values(&back)
            );
        }
        for (k, v) in back {
            live.params.send(k, v);
        }
        Ok(())
    }

    fn returned(&mut self, back: Returned, r: &mut IdleReport) {
        let Returned { id, processor } = back;
        if let Some(mut r) = self.take_retired(id, address(processor.as_ref())) {
            r.live.inst.deactivate(processor);
            return;
        }
        let Some((instrument, doc, automated)) = self.slots.get(&id).map(|s| {
            (
                s.want.instrument,
                s.want.params.clone(),
                s.want.automated.clone(),
            )
        }) else {
            drop(processor);
            return;
        };
        let Some(State::Live(mut live)) = self
            .slots
            .get_mut(&id)
            .map(|s| std::mem::replace(&mut s.state, State::Failed(String::new())))
        else {
            drop(processor);
            return;
        };
        live.inst.deactivate(processor);
        live.active = false;
        live.processor = None;
        // Its gesture queue goes with it: report what is in it, and close
        // a gesture the deactivation cut off (its `End` never comes).
        collect_gestures(id, &mut live, &doc, &mut r.gestures, &mut self.raw);
        end_open(id, &live, &mut self.raw);
        live.open.clear();
        flush_gesture(id, &mut live, &mut r.gestures);
        if self.refused.is_some() {
            // The engine refused the load that would have used it: wait
            // for a change instead of activating it for the same load.
            self.parked.insert(id);
            if let Some(s) = self.slots.get_mut(&id) {
                s.state = State::Live(live);
            }
            return;
        }
        // A processor comes back only when the engine dropped it: a
        // restart or a new configuration. Activate it again, after reading
        // what the plug-in holds: a value it changed itself is not sent
        // back to it stale (plan b018 Ruling 4).
        if note_own_values(id, &mut live, &doc, &automated) {
            live.own_at = Some(Instant::now());
        }
        live.own_pending = false;
        refresh_values(id, &mut live);
        match self.activate(id, &mut live, instrument) {
            Ok(()) => {
                crate::plugin_trace!("host", "slot={} reactivated", id.0);
                r.reload = true;
                self.owed_load = true;
                if let Some(s) = self.slots.get_mut(&id) {
                    s.state = State::Live(live);
                }
            }
            Err(e) => {
                let why = format!("failed: {e}");
                r.failed.push((id, why.clone()));
                self.fail(id, why);
            }
        }
    }

    fn service_instance(&mut self, id: PluginInstanceId, r: &mut IdleReport) {
        let Some(Slot { want, state }) = self.slots.get_mut(&id) else {
            return;
        };
        let State::Live(live) = state else {
            return;
        };
        let ev = live.inst.idle();
        collect_gestures(id, live, &want.params, &mut r.gestures, &mut self.raw);
        let stale = live
            .last_event
            .is_some_and(|t| t.elapsed() >= self.gesture_timeout);
        if !live.open.is_empty() && stale {
            // Its `End` was lost: what it changed so far is one gesture.
            end_open(id, live, &mut self.raw);
            live.open.clear();
            flush_gesture(id, live, &mut r.gestures);
        }
        if ev.params_changed {
            r.params_changed.push(id);
            live.own_pending = true;
        }
        // Its own change (a preset it loaded): read once no gesture of it
        // is open, and reported once it has been quiet (plan b018 Rulings
        // 4 and 5). Before a restart below re-sends what the host holds.
        if live.open.is_empty() && live.own_pending {
            live.own_pending = false;
            if note_own_values(id, live, &want.params, &want.automated) {
                live.keep_refused = false;
                live.own_at = Some(Instant::now());
            }
        }
        if live.open.is_empty()
            && live
                .own_at
                .is_some_and(|t| t.elapsed() >= self.own_change_quiet)
        {
            live.own_at = None;
            crate::plugin_trace!("host", "slot={} own-change reported", id.0);
            r.own_changes.push(id);
        }
        if ev.state_dirty {
            live.unstored = true;
            r.state_dirty.push(id);
        }
        if let Some(size) = ev.editor_resize {
            r.editor_resize.push((id, size));
        }
        if ev.restart || ev.latency_changed {
            crate::plugin_trace!(
                "host",
                "slot={} restart reason={}",
                id.0,
                if ev.latency_changed {
                    "latency"
                } else {
                    "plug-in"
                }
            );
            self.shelf.set_reason(id, "restarting");
            // Still on the shelf: restart it here; otherwise the engine
            // must give it back first.
            let shelved = self.shelf.take_unwanted(|k| k != id);
            if shelved.is_empty() {
                r.restart.push(id);
            } else {
                for processor in shelved.into_iter().filter_map(Ready::into_processor) {
                    let _ = self.back_tx.send(Returned { id, processor });
                }
            }
        }
    }

    /// Changes the rate or block size: every instance is activated again
    /// (those in the engine once it gives them back; `service` asks it to).
    /// The app calls it on a sample-rate change; `service` calls it only
    /// for a grown block size.
    pub fn reconfigure(&mut self, sample_rate: f64, max_frames: u32) -> Vec<PluginInstanceId> {
        let reason = if sample_rate == self.sample_rate {
            "block"
        } else {
            "rate"
        };
        self.sample_rate = sample_rate;
        self.max_frames = max_frames.max(1);
        // A new configuration ends a refusal (parked instances are
        // activated for it by the next `service`).
        self.refused = None;
        let mut out_in_engine = Vec::new();
        let ids: Vec<PluginInstanceId> = self.slots.keys().copied().collect();
        for id in ids {
            let Some(State::Live(live)) = self.slots.get_mut(&id).map(|s| &mut s.state) else {
                continue;
            };
            if !live.active {
                continue;
            }
            crate::plugin_trace!("host", "slot={} restart reason={reason}", id.0);
            self.shelf.set_reason(id, "restarting");
            let shelved = self.shelf.take_unwanted(|k| k != id);
            if shelved.is_empty() {
                out_in_engine.push(id);
            }
            for processor in shelved.into_iter().filter_map(Ready::into_processor) {
                let _ = self.back_tx.send(Returned { id, processor });
            }
        }
        out_in_engine
    }

    /// The main-thread timer's step with an engine: [`PluginHost::idle`]'s
    /// work, then asks the engine to drop restarting instances, follows a
    /// grown block size, syncs `doc` and loads it when the engine owes a
    /// load and no load is in progress.
    ///
    /// A load the engine refuses (an error, or `Ok` with
    /// `graph.error` set) is reported once (the `Err`, or `compiled`) and
    /// not run again until something changes: `doc` (an edit), `seq`, the
    /// block size, a plugin load finishing or failing, or a restart. What
    /// the report of a failed load held (gestures, loads, failures) is
    /// handed out by the next call.
    pub fn service(
        &mut self,
        engine: &mut Engine,
        doc: &Document,
        seq: SeqId,
    ) -> Result<IdleReport, EngineError> {
        // What a failed load left is handed out below, but is not news:
        // only this call's events end a refusal.
        let carried = self.carry.take();
        let mut r = self.tick();
        if engine.block_frames() > self.max_frames {
            r.restart
                .extend(self.reconfigure(self.sample_rate, engine.block_frames()));
        }
        for id in &r.restart {
            engine.restart_instance(*id);
        }
        let evicted = self.take_evicted();
        for id in &evicted {
            engine.restart_instance(*id);
        }
        if !r.restart.is_empty() || !evicted.is_empty() {
            self.owed_load = true;
        }
        let ready = self.sync(doc);
        // The ends of gestures the sync closed (a slot that went), and the
        // states refused in it.
        r.param_events.append(&mut self.raw);
        r.rejected_state.append(&mut self.refusals);
        let changed = self.refused.as_ref().is_some_and(|f| {
            !r.loaded.is_empty()
                || !r.failed.is_empty()
                || !r.restart.is_empty()
                || !evicted.is_empty()
                || f.seq != seq
                || f.block != engine.block_frames()
                // Compared only while a load is refused.
                || f.doc != *doc
        });
        if changed {
            self.refused = None;
        }
        if let Some(mut c) = carried {
            c.merge(r);
            r = c;
        }
        if self.refused.is_none() && !self.parked.is_empty() {
            self.unpark(&mut r);
        }
        if ready && self.owed_load && self.refused.is_none() {
            match engine.load(doc, seq) {
                Ok(c) => {
                    if c.graph.error.is_some() {
                        self.refuse(doc, seq, engine);
                    } else {
                        self.owed_load = false;
                    }
                    r.compiled = Some(c);
                }
                Err(e) => {
                    // `Busy` passes: retried by the next call. Anything
                    // else waits for a change.
                    if !matches!(e, EngineError::Busy) {
                        self.refuse(doc, seq, engine);
                    }
                    self.carry = Some(r);
                    return Err(e);
                }
            }
        }
        r.reload = self.owed_load;
        Ok(r)
    }

    fn refuse(&mut self, doc: &Document, seq: SeqId, engine: &Engine) {
        self.refused = Some(Refused {
            doc: doc.clone(),
            seq,
            block: engine.block_frames(),
        });
    }

    /// Activates the instances parked while a load was refused.
    fn unpark(&mut self, r: &mut IdleReport) {
        for id in std::mem::take(&mut self.parked) {
            let Some((instrument, doc, automated)) = self
                .slots
                .get(&id)
                .filter(|s| matches!(&s.state, State::Live(l) if !l.active))
                .map(|s| {
                    (
                        s.want.instrument,
                        s.want.params.clone(),
                        s.want.automated.clone(),
                    )
                })
            else {
                continue;
            };
            let Some(State::Live(mut live)) = self
                .slots
                .get_mut(&id)
                .map(|s| std::mem::replace(&mut s.state, State::Failed(String::new())))
            else {
                continue;
            };
            crate::plugin_trace!("host", "slot={} restart reason=unpark", id.0);
            // A re-activation too: what it changed itself is not sent back.
            if note_own_values(id, &mut live, &doc, &automated) {
                live.own_at = Some(Instant::now());
            }
            live.own_pending = false;
            refresh_values(id, &mut live);
            match self.activate(id, &mut live, instrument) {
                Ok(()) => {
                    self.owed_load = true;
                    if let Some(s) = self.slots.get_mut(&id) {
                        s.state = State::Live(live);
                    }
                }
                Err(e) => {
                    let why = format!("failed: {e}");
                    r.failed.push((id, why.clone()));
                    self.fail(id, why);
                }
            }
        }
    }

    /// Calls [`PluginHost::idle`] until no load is in progress (or
    /// `timeout` passes); merges the reports. For tests and command-line
    /// hosts.
    pub fn wait_ready(&mut self, timeout: Duration) -> IdleReport {
        let start = Instant::now();
        let mut all = IdleReport::default();
        loop {
            all.merge(self.idle());
            if self.pending() == 0 && self.finishing.is_empty() {
                return all;
            }
            if start.elapsed() >= timeout {
                return all;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Stores instance `id`'s state through `History::capture_state` (spec
    /// §4: on save, autosave and before removal; no undo step). The app
    /// calls it before it commits a removal whose plugin state must be
    /// kept: the host cannot capture an instance after `sync` removed it.
    /// An automated parameter keeps its static value in the overlay (see
    /// [`PluginHost::capture_with`]).
    pub fn capture(
        &mut self,
        history: &mut History,
        id: PluginInstanceId,
    ) -> Result<StateBlobId, HostError> {
        self.capture_with(history, id, &BTreeSet::new())
    }

    /// [`PluginHost::capture`] that also keeps the parameters in `riding`
    /// (touched or written in an open pass, whose lane does not exist
    /// yet) like automated ones.
    ///
    /// Spec §7, plan 5e-1 Ruling 15 and Task 9b: for a parameter that is
    /// automated (some lane of the document holds automation of it, in
    /// any take, muted or not) or in `riding`, the overlay is the static
    /// value and the source of truth. Such a parameter keeps its overlay
    /// entry, else gets one holding its value from before the overlay (its
    /// static value, not what a ride or automation sent since); what the
    /// plugin holds now goes into the state blob only, which the overlay
    /// overrides at load. The host then counts that entry as sent, so
    /// the plugin is not snapped back to it while it plays. A parameter
    /// the plugin does not list is never kept. Every other parameter is
    /// folded into the state as before.
    pub fn capture_with(
        &mut self,
        history: &mut History,
        id: PluginInstanceId,
        riding: &BTreeSet<ParamId>,
    ) -> Result<StateBlobId, HostError> {
        let automated = automated_with(history.doc(), id, riding);
        self.capture_kept(history, id, &automated)
    }

    /// [`PluginHost::capture_with`] with the automated set given
    /// (document automation and riding parameters together).
    fn capture_kept(
        &mut self,
        history: &mut History,
        id: PluginInstanceId,
        automated: &BTreeSet<ParamId>,
    ) -> Result<StateBlobId, HostError> {
        let Some(Slot { want, state }) = self.slots.get_mut(&id) else {
            return Err(HostError::NotFound(format!("instance {id} is not loaded")));
        };
        let State::Live(live) = state else {
            return Err(HostError::NotFound(format!("instance {id} is not loaded")));
        };
        // A state it refused stays as stored: what it plays instead is not
        // what the user saved. The user's edits stay in the overlay.
        if let Some(blob) = kept_refused(live, history, id) {
            crate::plugin_trace!("host", "slot={} capture kept a refused state", id.0);
            return keep_refused_state(live, want, history, id, blob, automated);
        }
        let overlay = overlay_of(history.doc(), id);
        let keep = keep_for(live, overlay.as_ref(), automated);
        let bytes = live.inst.save_state()?;
        crate::plugin_trace!(
            "host",
            "slot={} capture bytes={} keep={}",
            id.0,
            bytes.len(),
            map_values(&keep)
        );
        store_capture(live, want, history, id, &bytes, keep)
            .map_err(|e| HostError::StateRejected(e.to_string()))
    }

    /// Whether a slot still runs (or is loading) a plugin the user turned
    /// off since (unavailable and [`PluginHost::set_disabled`]): then
    /// [`PluginHost::unload_unavailable`] is due.
    pub fn unloads_due(&self) -> bool {
        self.slots.values().any(|s| self.unloads(s))
    }

    fn unloads(&self, s: &Slot) -> bool {
        let key = (s.want.plugin.format, s.want.plugin.id.clone());
        matches!(s.state, State::Live(_) | State::Loading(_))
            && self.disabled.contains(&key)
            && self.unavailable.contains_key(&key)
    }

    /// Unloads every instance of a plugin the user turned off (spec §9:
    /// turning a plugin off stops it in every open project; a blocklisted
    /// or missing plugin is left running). Each running
    /// one has its state captured first, through
    /// [`PluginHost::capture`] (no undo step), so the document keeps its
    /// settings; then it goes the way of a removed instance (editor
    /// closed, processor given back by the engine before it is dropped)
    /// and its slot stays as a placeholder showing why. A load in progress
    /// is abandoned. The engine owes a load and must drop the unloaded
    /// instances first ([`PluginHost::take_evicted`]);
    /// [`PluginHost::service`] does both. Returns the running instances
    /// unloaded with what capturing gave: an instance whose state could not
    /// be captured is unloaded all the same (its last saved state stays in
    /// the document).
    pub fn unload_unavailable(
        &mut self,
        history: &mut History,
        riding: &BTreeSet<(PluginInstanceId, ParamId)>,
    ) -> Vec<(PluginInstanceId, Result<StateBlobId, HostError>)> {
        let all = automated_and(history.doc(), riding);
        let due: Vec<PluginInstanceId> = self
            .slots
            .iter()
            .filter(|(_, s)| self.unloads(s))
            .map(|(id, _)| *id)
            .collect();
        if !due.is_empty() {
            // Placeholders now show why.
            self.owed_load = true;
        }
        let mut out = Vec::new();
        for id in due {
            let Some(slot) = self.slots.get(&id) else {
                continue;
            };
            let live = matches!(slot.state, State::Live(_));
            let key = (slot.want.plugin.format, slot.want.plugin.id.clone());
            let why = self
                .held
                .get(&id)
                .or_else(|| self.unavailable.get(&key))
                .cloned()
                .unwrap_or_default();
            if live {
                let mine = core_model::automation::slot_params(&all, id);
                out.push((id, self.capture_kept(history, id, &mine)));
                self.evicted.insert(id);
            }
            // `capture` updated what the slot wants (the captured state).
            let Some(want) = self.slots.get(&id).map(|s| s.want.clone()) else {
                continue;
            };
            self.remove(id);
            self.slots.insert(
                id,
                Slot {
                    want,
                    state: State::Failed(String::new()),
                },
            );
            self.fail(id, why);
        }
        out
    }

    /// The instances [`PluginHost::unload_unavailable`] unloaded since the
    /// last call, which the engine fed by this host must drop
    /// (`Engine::restart_instance` before its next load; otherwise it keeps
    /// playing them). [`PluginHost::service`] does this itself; a caller
    /// that loads the engine on its own calls it first.
    pub fn take_evicted(&mut self) -> Vec<PluginInstanceId> {
        std::mem::take(&mut self.evicted).into_iter().collect()
    }

    /// Captures every live instance with state (before saving), through
    /// [`PluginHost::capture_with`]: the parameters in `riding` (by slot)
    /// are kept like automated ones.
    pub fn capture_all(
        &mut self,
        history: &mut History,
        riding: &BTreeSet<(PluginInstanceId, ParamId)>,
    ) -> Vec<(PluginInstanceId, HostError)> {
        let ids: Vec<PluginInstanceId> = self.slots.keys().copied().collect();
        // One scan of the document for every slot (Task 9b review m4).
        let all = automated_and(history.doc(), riding);
        ids.into_iter()
            .filter_map(|id| {
                let mine = core_model::automation::slot_params(&all, id);
                match self.capture_kept(history, id, &mine) {
                    Ok(_) => None,
                    Err(HostError::NotFound(_)) => None,
                    Err(e) => Some((id, e)),
                }
            })
            .collect()
    }

    /// Commits gestures as undoable `SetPluginParams` commands. Call
    /// [`PluginHost::sync`] afterwards (before any undo), so the plugin's
    /// values count as committed.
    pub fn commit_gestures(history: &mut History, gestures: &[Gesture]) -> core_model::Result<()> {
        for g in gestures {
            history.execute(
                &Command::Mixer(MixerCmd::SetPluginParams {
                    slot: g.slot,
                    params: g.values.clone(),
                }),
                &ViewFilter::default(),
            )?;
        }
        Ok(())
    }
}

/// Slot `id`'s automated parameters in `doc`, and those in `riding`.
pub(crate) fn automated_with(
    doc: &Document,
    id: PluginInstanceId,
    riding: &BTreeSet<ParamId>,
) -> BTreeSet<ParamId> {
    let mut automated = core_model::automation::automated_params(doc, id);
    automated.extend(riding.iter().copied());
    automated
}

/// One undo step `label` that makes slot `id`'s settings `bytes` with
/// overlay `params`. False, without a step, when they are already. On an
/// error the document is unchanged.
pub(crate) fn settings_step(
    history: &mut History,
    id: PluginInstanceId,
    bytes: &Arc<[u8]>,
    params: &BTreeMap<ParamId, f64>,
    label: &str,
) -> core_model::Result<bool> {
    let before = slot_settings(history.doc(), id);
    history.begin(label)?;
    let filter = ViewFilter::default();
    let mut step = history.execute(
        &Command::Mixer(MixerCmd::SetPluginState {
            slot: id,
            bytes: bytes.clone(),
        }),
        &filter,
    );
    if step.is_ok() && !params.is_empty() {
        step = history.execute(
            &Command::Mixer(MixerCmd::SetPluginParams {
                slot: id,
                params: params.iter().map(|(p, v)| (*p, *v)).collect(),
            }),
            &filter,
        );
    }
    if let Err(e) = step {
        let _ = history.abort();
        return Err(e);
    }
    let changed = slot_settings(history.doc(), id) != before;
    if changed {
        history.commit()?;
    } else {
        // The document already has them (a save took them): no empty step.
        history.abort()?;
    }
    Ok(changed)
}

/// What `l` plays now, to go back to; why not, when the plug-in cannot give
/// its state.
pub(crate) fn held_sound(l: &mut Live) -> Result<Held, String> {
    // Asked before the state is taken (see `keep_for`). What is on its way
    // is newer than what the plug-in reports.
    let coming = on_the_way(l);
    let mut unsaved: BTreeMap<ParamId, f64> = l
        .inst
        .unsaved_params()
        .into_iter()
        .filter_map(|p| l.inst.param_value(p).map(|v| (p, v)))
        .filter(|(_, v)| v.is_finite())
        .collect();
    unsaved.extend(&coming);
    let mut values = current_values(l.inst.as_mut());
    values.extend(coming);
    let info = l.inst.info();
    values.retain(|p, v| v.is_finite() && info.param(*p).is_some_and(|i| !i.read_only));
    let bytes = l.inst.save_state().map_err(reason)?;
    if bytes.is_empty() {
        return Err("it gave none".into());
    }
    Ok(Held {
        bytes: Arc::from(bytes),
        unsaved: unsaved.into_iter().collect(),
        values: values.into_iter().collect(),
    })
}

/// Loads `bytes` into `l`; when the plug-in refuses them, loads `old` back
/// (a plug-in may apply part of a state before it gives up).
pub(crate) fn swap_state(l: &mut Live, bytes: &[u8], old: &Held) -> Swap {
    let Err(e) = l.inst.load_state_over(bytes) else {
        return Swap::Loaded;
    };
    if old.put_back(l) {
        Swap::Kept(reason(e))
    } else {
        Swap::Lost(reason(e))
    }
}

/// `l` does not take the document's state `sid`: it is not tried again, and
/// a capture keeps it.
fn refuse_state(l: &mut Live, sid: StateBlobId, bytes: &Arc<[u8]>) {
    l.refused = Some(sid);
    l.refused_bytes = Some(bytes.clone());
    l.keep_refused = true;
}

/// The document's overlay value of `param` that `l` is to have: none while
/// it is withheld.
fn overlay_value(l: &Live, doc: &BTreeMap<ParamId, f64>, param: ParamId) -> Option<f64> {
    doc.get(&param)
        .copied()
        .filter(|v| l.withheld.get(&param) != Some(v))
}

/// `param` was set to `value` here: a withheld value equal to it is the
/// user's from now on. At any other value it stays withheld, so undoing
/// that edit returns to what played.
fn own_the_value(l: &mut Live, param: ParamId, value: f64) {
    if l.withheld.get(&param) == Some(&value) {
        l.withheld.remove(&param);
    }
}

/// The document's overlay `doc` without the values withheld from `l`.
fn overlay_to_send(l: &Live, doc: &BTreeMap<ParamId, f64>) -> BTreeMap<ParamId, f64> {
    doc.keys()
        .filter_map(|p| overlay_value(l, doc, *p).map(|v| (*p, v)))
        .collect()
}

/// The state the document stores for `l`, slot `id`, when `l` refused it
/// and a capture keeps it.
pub(crate) fn kept_refused(
    l: &Live,
    history: &History,
    id: PluginInstanceId,
) -> Option<StateBlobId> {
    let stored = history.doc().plugin_slot(id).and_then(|s| s.state);
    l.refused.filter(|b| l.keep_refused && stored == Some(*b))
}

/// Parameters the queue to `l`'s processor may still carry a value of: it
/// would land on a state loaded now. (A value sent as held is not counted
/// as undelivered, so while the queue is not empty all sent ones count.)
pub(crate) fn queued(l: &mut Live) -> BTreeSet<ParamId> {
    if !l.active || !l.params.carrying() {
        return BTreeSet::new();
    }
    let mut all: BTreeSet<ParamId> = l.params.undelivered().into_iter().collect();
    all.extend(l.sent.keys().copied());
    all
}

/// After a state was loaded (`base` holds its values): sends its values of
/// the parameters in `coming` ([`queued`] before the load) after the older
/// ones, but for those in `overlay`, which get the overlay's.
pub(crate) fn push_loaded(
    l: &mut Live,
    coming: &BTreeSet<ParamId>,
    overlay: &BTreeMap<ParamId, f64>,
) {
    for p in coming.iter().filter(|p| !overlay.contains_key(p)) {
        if let Some(v) = l.base.get(p).copied() {
            if !push(l, *p, v) {
                // The next `apply_want` takes it for an overlay value that
                // went away, and sends the base value: this one.
                l.sent.insert(*p, v);
            }
        }
    }
}

/// Sends `value` to a running instance (or sets it while inactive); false
/// when it did not fit the queue (the caller sends it again later).
pub(crate) fn push(l: &mut Live, param: ParamId, value: f64) -> bool {
    if l.active {
        l.params.send(param, value)
    } else {
        l.inst.set_params(&[(param, value)]).is_ok()
    }
}

/// The values `l`'s processor was sent and no block has carried yet. None
/// while it is inactive: values then go straight to the instance, and the
/// queue its last processor left may hold older ones.
fn on_the_way(l: &mut Live) -> BTreeMap<ParamId, f64> {
    if l.active {
        l.params.undelivered_values().collect()
    } else {
        BTreeMap::new()
    }
}

/// What a capture keeps in the overlay of `live` (spec §7, plan 5e-1
/// Ruling 15, Task 9b; see [`PluginHost::capture_with`]): each parameter
/// in `automated` it lists, at its static value (its `overlay` entry, else
/// its value before the overlay), and each value it does not hold yet.
/// Call it before its state is taken.
pub(crate) fn keep_for(
    live: &mut Live,
    overlay: Option<&BTreeMap<ParamId, f64>>,
    automated: &BTreeSet<ParamId>,
) -> BTreeMap<ParamId, f64> {
    // Asked before the state is taken: what it will not hold. That is
    // what the instance says (a VST3's values before its first block)
    // and what the host queued to a processor that no processed block
    // has carried (the engine stopped, no device, a quick save). Also
    // while inactive: an instance parked after a refused load still
    // has the queue its last processor never drained; while inactive,
    // values go through `set_params` and never touch it.
    let mut unsaved: BTreeSet<ParamId> = live.inst.unsaved_params().into_iter().collect();
    unsaved.extend(live.params.undelivered());
    let mut keep: BTreeMap<ParamId, f64> = automated
        .iter()
        .copied()
        .filter_map(|p| {
            let before = live.base.get(&p).copied()?;
            let static_value = overlay.and_then(|o| overlay_value(live, o, p));
            Some((p, static_value.unwrap_or(before)))
        })
        .filter(|(_, v)| v.is_finite())
        .collect();
    // A value the plugin was given but its state does not hold yet
    // stays in the overlay too: the value the host sent (overlay,
    // `set_param` or gesture values are in `sent`), else the base it
    // went back to when an overlay entry went away. Never the
    // plugin's own reading, which may be a value since removed.
    for p in unsaved {
        if keep.contains_key(&p) {
            continue;
        }
        let v = live.sent.get(&p).or_else(|| live.base.get(&p)).copied();
        if let Some(v) = v.filter(|v| v.is_finite()) {
            keep.insert(p, v);
        }
    }
    keep
}

/// An instance as the version undo of the open group goes back to has it.
pub(crate) struct GroupBase {
    /// Its state there.
    state: Option<StateBlobId>,
    /// Its values there before the overlay.
    values: BTreeMap<ParamId, f64>,
    /// The overlay that brings its present state to its values there.
    keep: BTreeMap<ParamId, f64>,
    /// [`Live::unstored`].
    unstored: bool,
}

impl GroupBase {
    /// For a capture of `live` that keeps `keep`; call it before the
    /// capture. None without such a version, and when the state there is
    /// not one that `live` came from by captures alone: a step in the group
    /// gave it another, and undo has to bring back the old one.
    pub(crate) fn of(
        live: &Live,
        history: &History,
        id: PluginInstanceId,
        keep: &BTreeMap<ParamId, f64>,
    ) -> Option<GroupBase> {
        let slot = history.group_base_slot(id)?;
        let values = match &live.before_group {
            Some((state, values)) if *state == slot.state => values,
            _ if live.applied_state == slot.state => &live.base,
            _ => return None,
        };
        let there: BTreeMap<ParamId, f64> = slot.params.iter().map(|(p, v)| (*p, *v)).collect();
        // What a step, a capture or a held control may have moved since.
        let folded = values.iter().filter(|(p, v)| live.base.get(p) != Some(v));
        let moved: BTreeSet<ParamId> = (keep.keys().chain(live.sent.keys()))
            .chain(live.pending.keys())
            .chain(folded.map(|(p, _)| p))
            .copied()
            .collect();
        let mut back: BTreeMap<ParamId, f64> = moved
            .into_iter()
            .filter_map(|p| values.get(&p).map(|v| (p, *v)))
            .collect();
        back.extend(there);
        Some(GroupBase {
            state: slot.state,
            values: values.clone(),
            keep: back,
            unstored: live.unstored,
        })
    }

    /// After the capture: what the plug-in changed without a step would go
    /// with the open group, so it belongs to the version before it too.
    /// False when it said nothing (`unstored`), or could not be stored.
    pub(crate) fn store(&self, history: &mut History, id: PluginInstanceId) -> bool {
        self.unstored && history.capture_state_in_group_base(id, &self.keep)
    }
}

/// Stores `live`'s state `bytes` with overlay `keep` in the document,
/// without an undo step ([`GroupBase::store`] too).
pub(crate) fn store_capture(
    live: &mut Live,
    want: &mut Want,
    history: &mut History,
    id: PluginInstanceId,
    bytes: &[u8],
    keep: BTreeMap<ParamId, f64>,
) -> core_model::Result<StateBlobId> {
    let group = GroupBase::of(live, history, id, &keep);
    let blob = history.capture_state_keeping(id, bytes, &keep)?;
    adopt_blob(live, want, history, blob, keep);
    if let Some(g) = group
        && !g.store(history, id)
    {
        live.before_group = Some((g.state, g.values));
    }
    Ok(blob)
}

/// After state blob `blob` holding `live`'s state, with overlay `keep`,
/// went into the document: the host counts it as loaded, and `keep` as
/// sent, so `apply_want` neither loads it again nor sends anything.
pub(crate) fn adopt_blob(
    live: &mut Live,
    want: &mut Want,
    history: &History,
    blob: StateBlobId,
    keep: BTreeMap<ParamId, f64>,
) {
    live.applied_state = Some(blob);
    live.unstored = false;
    live.before_group = None;
    live.applied_bytes = history.doc().state_arc(blob);
    live.refused = None;
    live.refused_bytes = None;
    live.keep_refused = false;
    live.withheld.clear();
    // The overlay, and values the document had not caught up with, are
    // now part of the state; a kept parameter's are not.
    let sent = std::mem::take(&mut live.sent);
    live.base
        .extend(sent.into_iter().filter(|(p, _)| !keep.contains_key(p)));
    live.pending.clear();
    // The document's overlay; as sent, so `apply_want` leaves what the
    // plugin plays alone.
    live.sent.clone_from(&keep);
    want.state = history.doc().state_arc(blob).map(|b| (blob, b));
    want.params = keep;
}

/// A capture of `live`, which refused the stored blob `blob`: the blob
/// stays, and values the document has not caught up with (a move still
/// under the mouse) join the overlay, as a capture otherwise folds them
/// into the state. Not those in `automated`: they are no static values,
/// and the static value the refused blob holds is not known.
pub(crate) fn keep_refused_state(
    live: &mut Live,
    want: &mut Want,
    history: &mut History,
    id: PluginInstanceId,
    blob: StateBlobId,
    automated: &BTreeSet<ParamId>,
) -> Result<StateBlobId, HostError> {
    let unrecorded: BTreeMap<ParamId, f64> = live
        .pending
        .iter()
        .filter(|(p, v)| !automated.contains(p) && v.value.is_finite())
        .map(|(p, v)| (*p, v.value))
        .collect();
    let Some(bytes) = history.doc().state_arc(blob) else {
        return Ok(blob);
    };
    if unrecorded.is_empty() {
        return Ok(blob);
    }
    let mut overlay = overlay_of(history.doc(), id).unwrap_or_default();
    overlay.extend(&unrecorded);
    history
        .capture_state_keeping(id, &bytes, &overlay)
        .map_err(|e| HostError::StateRejected(e.to_string()))?;
    live.pending.retain(|p, _| !unrecorded.contains_key(p));
    want.params = overlay;
    Ok(blob)
}

/// Slot `id`'s overlay in `doc`.
pub(crate) fn overlay_of(doc: &Document, id: PluginInstanceId) -> Option<BTreeMap<ParamId, f64>> {
    doc.plugin_slot(id)
        .map(|s| s.params.iter().map(|(k, v)| (*k, *v)).collect())
}

/// Slot `id`'s saved settings in `doc`: its state blob and its overlay.
type Settings = (Option<StateBlobId>, Vec<(ParamId, f64)>);

fn slot_settings(doc: &Document, id: PluginInstanceId) -> Option<Settings> {
    doc.plugin_slot(id)
        .map(|s| (s.state, s.params.iter().map(|(k, v)| (*k, *v)).collect()))
}

/// Whether a plug-in holding `held` holds `v` (plan b018 Ruling 4): for a
/// stepped parameter, rounded; for any other, within 1e-4 of its range
/// (`range`), or equal to single precision.
fn same_value(held: f64, v: f64, stepped: bool, range: f64) -> bool {
    if stepped {
        return held.round() == v.round();
    }
    holds(held, v) || (held - v).abs() <= 1e-4 * range.abs()
}

/// Reads what `l`'s plug-in holds and takes any difference from what the
/// host believes it holds (its overlay value in `sent`, else its `base`
/// value) as the plug-in's own change (plan b018 Ruling 4): a preset it
/// loaded itself. Read-only parameters, parameters in `automated`, values
/// queued and not yet delivered, and values it says it does not hold yet
/// are never read. An
/// overlay parameter's value becomes sent, and pending until the document
/// (`doc`, its overlay) has a newer edit of it, so `apply_want` and a
/// re-activation leave it alone. While active and while the queue still
/// carries a value, it is also queued (as a value the plug-in holds), so a
/// stale value in the queue is followed by it; otherwise the plug-in is
/// not sent its own value back. Any other parameter's becomes its base.
/// Main thread only, on its notice or before a re-activation; never
/// polled. True when it found a difference.
pub(crate) fn note_own_values(
    id: PluginInstanceId,
    l: &mut Live,
    doc: &BTreeMap<ParamId, f64>,
    automated: &BTreeSet<ParamId>,
) -> bool {
    let mut skip: BTreeSet<ParamId> = l.inst.unsaved_params().into_iter().collect();
    skip.extend(l.params.undelivered());
    skip.extend(automated.iter().copied());
    let params: Vec<(ParamId, bool, f64)> = l
        .inst
        .info()
        .params
        .iter()
        // A read-only parameter (a meter) moves on its own by nature.
        .filter(|p| !p.read_only && !skip.contains(&p.id))
        .map(|p| (p.id, p.stepped, p.max - p.min))
        .collect();
    // (parameter, what the host believed, what it holds, in the overlay)
    let mut changes: Vec<(ParamId, f64, f64, bool)> = Vec::new();
    for (p, stepped, range) in params {
        let Some(believed) = l.sent.get(&p).or_else(|| l.base.get(&p)).copied() else {
            continue;
        };
        let Some(held) = l.inst.param_value(p).filter(|v| v.is_finite()) else {
            continue;
        };
        if !believed.is_finite() || same_value(held, believed, stepped, range) {
            continue;
        }
        let overlay = l.sent.contains_key(&p) || doc.contains_key(&p);
        changes.push((p, believed, held, overlay));
    }
    if changes.is_empty() {
        return false;
    }
    crate::plugin_trace!(
        "host",
        "slot={} own-change values={}",
        id.0,
        own_values(&changes)
    );
    // Only a value still in the queue can be stale: with none, the plug-in
    // is never sent its own value (it may be moving it).
    let follow = l.active && l.params.carrying();
    let mut queue = Vec::new();
    for &(p, _, held, overlay) in &changes {
        if overlay {
            own_the_value(l, p, held);
            l.sent.insert(p, held);
            l.pending.insert(
                p,
                Pending {
                    value: held,
                    doc: doc.get(&p).copied(),
                },
            );
            if follow {
                queue.push((p, held));
            }
        } else {
            l.base.insert(p, held);
        }
    }
    if !queue.is_empty() {
        crate::plugin_trace!(
            "host",
            "slot={} write cause=own-change params={}",
            id.0,
            trace::values(&queue)
        );
        // Queued as held: the plug-in holds it already, it only has to
        // follow a stale value the queue may still carry.
        for (p, v) in queue {
            l.params.send_held(p, v);
        }
    }
    true
}

/// A state the document restored (an undo, a redo, its defaults) replaces
/// an own change of `l` not yet reported: it is never reported, so it can
/// make no step (that would throw the redo stack away).
pub(crate) fn forget_own_change(id: PluginInstanceId, l: &mut Live) {
    if l.own_at.is_some() || l.own_pending {
        crate::plugin_trace!(
            "host",
            "slot={} own-change dropped by a state restore",
            id.0
        );
    }
    l.own_at = None;
    l.own_pending = false;
}

/// Own changes as trace values: `[3:0.5->0.8]`, at most 32 (only built
/// inside `plugin_trace!`).
fn own_values(c: &[(ParamId, f64, f64, bool)]) -> String {
    use std::fmt::Write as _;
    const MAX: usize = 32;
    let mut s = String::from("[");
    for (i, (p, old, new, _)) in c.iter().take(MAX).enumerate() {
        if i > 0 {
            s.push(',');
        }
        let _ = write!(s, "{}:{old}->{new}", p.0);
    }
    s.push(']');
    if c.len() > MAX {
        let _ = write!(s, " +{} more", c.len() - MAX);
    }
    s
}

/// The address of a processor, which identifies it while it is out.
fn address(p: &dyn AudioProcessor) -> usize {
    std::ptr::from_ref(p).cast::<()>().addr()
}

/// Groups the plugin's parameter events into gestures (Plan Ruling 16):
/// from the first `Begin` to the `End` that closes the last open
/// parameter; a value while nothing is open is a one-value gesture. A
/// second `Begin` of an open parameter means its `End` was lost: the
/// gesture so far is closed first. An `End` of a parameter that is not
/// open only closes when nothing else is open. Every value counts as sent
/// and is pending until the document has it. Every event read is also
/// appended to `raw`, in order (plan 5e-1 Ruling 15).
fn collect_gestures(
    id: PluginInstanceId,
    l: &mut Live,
    doc: &BTreeMap<ParamId, f64>,
    out: &mut Vec<Gesture>,
    raw: &mut Vec<(PluginInstanceId, ParamEvent)>,
) {
    let mut events = l.gestures.drain();
    events.extend(l.inst.gestures());
    if !events.is_empty() {
        l.last_event = Some(Instant::now());
    }
    raw.extend(events.iter().map(|e| (id, *e)));
    for e in events {
        match e {
            ParamEvent::Begin(p) => {
                if !l.open.insert(p) {
                    flush_gesture(id, l, out);
                }
            }
            ParamEvent::Value(p, v) => {
                own_the_value(l, p, v);
                l.sent.insert(p, v);
                l.pending.insert(
                    p,
                    Pending {
                        value: v,
                        doc: doc.get(&p).copied(),
                    },
                );
                match l.gesture.iter_mut().find(|(k, _)| *k == p) {
                    Some(x) => x.1 = v,
                    None => l.gesture.push((p, v)),
                }
                if l.open.is_empty() {
                    flush_gesture(id, l, out);
                }
            }
            ParamEvent::End(p) => {
                l.open.remove(&p);
                if l.open.is_empty() {
                    flush_gesture(id, l, out);
                }
            }
        }
    }
}

/// Reports an `End` for every parameter of `l`'s open gesture: called
/// wherever the host closes a gesture itself, before `open` is cleared or
/// the instance goes (pre-flight I7, plan 5e-1 Ruling 15), so whoever
/// follows the raw events releases its touches.
fn end_open(id: PluginInstanceId, l: &Live, raw: &mut Vec<(PluginInstanceId, ParamEvent)>) {
    raw.extend(l.open.iter().map(|p| (id, ParamEvent::End(*p))));
}

/// Reports the gesture so far, if it has values.
fn flush_gesture(id: PluginInstanceId, l: &mut Live, out: &mut Vec<Gesture>) {
    if !l.gesture.is_empty() {
        out.push(Gesture {
            slot: id,
            values: std::mem::take(&mut l.gesture),
        });
    }
}

/// Whether the wanted state's bytes are `held` (those last loaded, or last
/// refused), for
/// equal blob IDs (plan 6e Task 3 fix round 1): different bytes (a hash
/// collision) are loaded again. Equal bytes in another copy (a document
/// loaded or restored separately) are kept as `held`, so the next sync is
/// a pointer test, not a byte compare of up to `MAX_STATE_BYTES`.
fn same_bytes(want: &Want, held: &mut Option<Arc<[u8]>>) -> bool {
    match (&want.state, &held) {
        (Some((_, w)), Some(a)) if Arc::ptr_eq(w, a) => true,
        (Some((_, w)), Some(a)) if w[..] == a[..] => {
            *held = Some(w.clone());
            true
        }
        (Some(_), Some(_)) => false,
        _ => true,
    }
}

/// Brings a running instance in line with what the document wants: a new
/// state blob is loaded (an undo past a capture; no blob restores the
/// values it was loaded with), but not one it just refused, then overlay values that changed are sent
/// and removed ones go back to their base values. Values the plugin holds
/// that the document has not caught up with are left alone (Plan Ruling
/// 16) until it has them or a newer edit of that parameter replaces them.
/// What did not fit the queue is sent again by the next call (Plan Ruling
/// 15).
///
/// A state the plug-in refuses is returned, and leaves what it plays, as in
/// [`PluginHost::load_sound`]: the document's overlay goes with that state
/// and is withheld, until an edit sets a parameter. Unlike there, a plug-in
/// that cannot give its settings is given the state all the same: the
/// document has it already, and it normally loads.
#[must_use]
fn apply_want(id: PluginInstanceId, l: &mut Live, want: &Want) -> Option<Refusal> {
    let want_state = want.state.as_ref().map(|(sid, _)| *sid);
    if l.refused.is_some() && l.refused != want_state {
        // Another state is wanted: the refused one is tried again when it
        // is wanted again.
        l.refused = None;
        l.refused_bytes = None;
        l.keep_refused = false;
        l.withheld.clear();
    }
    let mut refusal = None;
    let applied = want_state == l.applied_state && same_bytes(want, &mut l.applied_bytes);
    // A refused state is tried once while it is wanted: a plug-in that
    // applies part of it before giving up would undo the edits made since.
    let refused =
        want_state.is_some() && want_state == l.refused && same_bytes(want, &mut l.refused_bytes);
    if !applied && !refused {
        match &want.state {
            Some((sid, bytes)) => {
                crate::plugin_trace!(
                    "host",
                    "slot={} write cause=state-restore bytes={}",
                    id.0,
                    bytes.len()
                );
                let coming = queued(l);
                let old = held_sound(l).ok();
                let swap = match &old {
                    Some(old) => swap_state(l, bytes, old),
                    None => match l.inst.load_state(bytes) {
                        Ok(()) => Swap::Loaded,
                        Err(e) => Swap::Kept(reason(e)),
                    },
                };
                let (why, lost) = match swap {
                    Swap::Loaded => (None, false),
                    Swap::Kept(why) => (Some(why), false),
                    Swap::Lost(why) => (Some(why), true),
                };
                if let Some(why) = why {
                    crate::plugin_trace!("host", "slot={} state refused: {why}", id.0);
                    let unread = old.is_none();
                    let comeback = old.filter(|_| lost).map(|held| Comeback {
                        song: want_state,
                        held,
                    });
                    if comeback.is_some() {
                        return Some(Refusal { why, comeback });
                    }
                    refusal = Some(Refusal { why, comeback });
                    refuse_state(l, *sid, bytes);
                    let stays = keep_playing(l, want);
                    if unread {
                        // Nothing was put back: it may have part of the
                        // refused state.
                        l.base = current_values(l.inst.as_mut());
                    }
                    if stays || unread {
                        // No stored state holds what it plays: the next
                        // one wanted is loaded, the last one too.
                        l.applied_state = Some(*sid);
                        l.applied_bytes = Some(Arc::default());
                    }
                } else {
                    l.refused = None;
                    l.refused_bytes = None;
                    l.keep_refused = false;
                    l.withheld.clear();
                    l.applied_state = Some(*sid);
                    l.unstored = false;
                    l.before_group = None;
                    l.applied_bytes = Some(bytes.clone());
                    l.base = current_values(l.inst.as_mut());
                    l.sent.clear();
                    l.pending.clear();
                    forget_own_change(id, l);
                    push_loaded(l, &coming, &want.params);
                }
            }
            None => {
                if let Some(defaults) = l.defaults.clone() {
                    let changed: Vec<(ParamId, f64)> = defaults
                        .iter()
                        .filter(|(p, v)| l.base.get(p) != Some(v))
                        .map(|(p, v)| (*p, *v))
                        .collect();
                    if !changed.is_empty() {
                        crate::plugin_trace!(
                            "host",
                            "slot={} write cause=defaults params={}",
                            id.0,
                            trace::values(&changed)
                        );
                    }
                    let mut all = true;
                    for (p, v) in changed {
                        all &= push(l, p, v);
                    }
                    if all {
                        l.applied_state = None;
                        l.before_group = None;
                        l.applied_bytes = None;
                        l.base = defaults;
                        l.pending.clear();
                        forget_own_change(id, l);
                    }
                }
            }
        }
    }
    l.pending.retain(|p, pend| {
        let doc = want.params.get(p).copied();
        doc == pend.doc && doc != Some(pend.value)
    });
    let params = overlay_to_send(l, &want.params);
    let removed: Vec<(ParamId, Option<f64>)> = l
        .sent
        .keys()
        .filter(|k| !params.contains_key(k) && !l.pending.contains_key(k))
        .map(|k| (*k, l.base.get(k).copied()))
        .collect();
    if removed.iter().any(|(_, v)| v.is_some()) {
        crate::plugin_trace!(
            "host",
            "slot={} write cause=overlay-removed params={}",
            id.0,
            trace::values(
                &removed
                    .iter()
                    .filter_map(|(p, v)| v.map(|v| (*p, v)))
                    .collect::<Vec<_>>()
            )
        );
    }
    for (p, base) in removed {
        let done = match base {
            Some(v) => push(l, p, v),
            None => true,
        };
        if done {
            l.sent.remove(&p);
        }
    }
    // Decided before any is sent: a push changes neither `pending` nor
    // another parameter's `sent`.
    let overlay: Vec<(ParamId, f64)> = params
        .iter()
        .filter(|(p, v)| !l.pending.contains_key(p) && l.sent.get(p) != Some(v))
        .map(|(p, v)| (*p, *v))
        .collect();
    if !overlay.is_empty() {
        crate::plugin_trace!(
            "host",
            "slot={} write cause=overlay params={}",
            id.0,
            trace::values(&overlay)
        );
    }
    for (p, v) in overlay {
        if push(l, p, v) {
            l.sent.insert(p, v);
        }
    }
    refusal
}

/// `l` plays on after it refused the document's state: the document's
/// overlay is withheld, and the values it was sent stay, as part of what it
/// plays. True when there was one.
fn keep_playing(l: &mut Live, want: &Want) -> bool {
    l.withheld.clone_from(&want.params);
    let stay: Vec<ParamId> = l
        .sent
        .keys()
        // One the document has yet to catch up with stays pending.
        .filter(|p| {
            l.pending
                .get(p)
                .is_none_or(|x| x.doc != want.params.get(p).copied())
        })
        .copied()
        .collect();
    for p in &stay {
        l.pending.remove(p);
        if let Some(v) = l.sent.remove(p) {
            l.base.insert(*p, v);
        }
    }
    !stay.is_empty()
}

/// An overlay as trace values (only built inside `plugin_trace!`).
fn map_values(m: &BTreeMap<ParamId, f64>) -> String {
    let v: Vec<(ParamId, f64)> = m.iter().map(|(k, v)| (*k, *v)).collect();
    trace::values(&v)
}

/// The document's automated plugin parameters plus `riding` (by slot).
fn automated_and(
    doc: &Document,
    riding: &BTreeSet<(PluginInstanceId, ParamId)>,
) -> BTreeSet<(PluginInstanceId, ParamId)> {
    let mut all = core_model::automation::automated_targets(doc);
    all.extend(riding.iter().copied());
    all
}

pub(crate) fn current_values(inst: &mut dyn PluginInstance) -> BTreeMap<ParamId, f64> {
    let ids: Vec<ParamId> = inst.info().params.iter().map(|p| p.id).collect();
    ids.into_iter()
        .filter_map(|id| inst.param_value(id).map(|v| (id, v)))
        .collect()
}

impl Drop for PluginHost {
    fn drop(&mut self) {
        // Shelved processors and those the engine gave back are deactivated
        // with their instances; the engine must already be gone.
        let mut back: Vec<Returned> = self
            .shelf
            .take_unwanted(|_| false)
            .into_iter()
            .filter_map(|r| {
                let id = r.id();
                r.into_processor()
                    .map(|processor| Returned { id, processor })
            })
            .collect();
        back.extend(self.back_rx.try_iter());
        for Returned { id, processor } in back {
            if let Some(mut r) = self.take_retired(id, address(processor.as_ref())) {
                r.live.inst.deactivate(processor);
            } else if let Some(State::Live(l)) = self.slots.get_mut(&id).map(|s| &mut s.state) {
                l.inst.deactivate(processor);
                l.active = false;
            }
        }
        self.slots.clear();
        self.jobs = None;
        if let Some(h) = self.loader.take() {
            let _ = h.join();
        }
    }
}
